//! Sets or removes one top-level member of a JSON object, or one member of such a member,
//! leaving the rest of the text as it is.
//!
//! The user edits `settings.json` by hand and Claude Code keeps its key order.
//! serde_json without its `preserve_order` feature sorts keys on output, and that
//! feature would change key order for the whole workspace, so the member is edited in
//! the text instead. The result is parsed again and compared before it is returned.

use serde_json::{Map, Value};

/// `text` (a JSON object, or empty) with member `key` set to `value`. An existing
/// member keeps its place; a new one goes last.
pub(crate) fn set_member(text: &str, key: &str, value: &Value) -> Result<String, String> {
    let mut expected = object(text)?.unwrap_or_default();
    expected.insert(key.to_owned(), value.clone());

    let edited = if text.trim().is_empty() {
        format!(
            "{{\n  {}: {}\n}}\n",
            quote(key),
            pretty(value, "  ", "  ", "\n")
        )
    } else {
        edit(text, key, value, None)?
    };

    match serde_json::from_str(&edited) {
        Ok(Value::Object(map)) if map == expected => Ok(edited),
        _ => Err("could not edit the file without changing other members".into()),
    }
}

/// `text` (a JSON object, or empty) with member `key` of its member `outer` set to
/// `value`, or taken out for `None`. The other members of `outer` keep their text. An
/// `outer` that is missing, null or empty is written whole, and one the removal leaves
/// empty goes with it.
pub(crate) fn set_nested(
    text: &str,
    outer: &str,
    key: &str,
    value: Option<&Value>,
) -> Result<String, String> {
    let mut inner = match member(text, outer)? {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(inner)) => inner,
        Some(_) => return Err(format!("`{outer}` is not an object")),
    };
    let was_empty = inner.is_empty();
    match value {
        Some(value) => {
            inner.insert(key.to_owned(), value.clone());
        }
        None if inner.remove(key).is_none() => return Ok(text.to_owned()),
        None => {}
    }
    if inner.is_empty() {
        return remove_member(text, outer);
    }
    if was_empty {
        return set_member(text, outer, &Value::Object(inner));
    }

    let layout = scan(text, outer).ok_or("could not find the members of the object")?;
    let (start, end) = layout.found.ok_or("could not find the member")?;
    let mut within = text[start..end].to_owned();
    match value {
        Some(value) => {
            // One step of indentation is the top level's.
            let unit = layout.indent.as_deref().filter(|unit| !unit.is_empty());
            within = edit(&within, key, value, Some(unit.unwrap_or("  ")))?;
        }
        None => {
            while let Some(found) = scan(&within, key).filter(|inner| inner.found.is_some()) {
                within = without(&within, &found, key);
            }
        }
    }
    let edited = format!("{}{within}{}", &text[..start], &text[end..]);
    let mut expected = object(text)?.unwrap_or_default();
    expected.insert(outer.to_owned(), Value::Object(inner));
    match serde_json::from_str(&edited) {
        Ok(Value::Object(map)) if map == expected => Ok(edited),
        _ => Err("could not edit the file without changing other members".into()),
    }
}

/// `text` (a JSON object, or empty) without member `key`, every copy of it: serde_json
/// reads the last of duplicates, so an earlier one would take its place.
pub(crate) fn remove_member(text: &str, key: &str) -> Result<String, String> {
    let Some(mut expected) = object(text)? else {
        return Ok(text.to_owned());
    };
    expected.remove(key);
    let mut edited = text.to_owned();
    while let Some(layout) = scan(&edited, key).filter(|layout| layout.found.is_some()) {
        edited = without(&edited, &layout, key);
    }
    match serde_json::from_str(&edited) {
        Ok(Value::Object(map)) if map == expected => Ok(edited),
        _ => Err("could not edit the file without changing other members".into()),
    }
}

/// The object in `text`; `None` for empty text.
fn object(text: &str) -> Result<Option<Map<String, Value>>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    match serde_json::from_str(text) {
        Ok(Value::Object(map)) => Ok(Some(map)),
        Ok(_) => Err("not a JSON object".into()),
        Err(err) => Err(format!("not valid JSON: {err}")),
    }
}

/// `text` without the last copy of member `key`, which `layout` found. The member goes
/// with the comma after it, so the next one takes over its line; the last member goes
/// with the comma before it.
fn without(text: &str, layout: &Layout, key: &str) -> String {
    let at = layout
        .members
        .iter()
        .rposition(|member| member.name == key)
        .expect("scan found the member");
    let (start, end) = match (layout.members.get(at + 1), at.checked_sub(1)) {
        (Some(next), _) => (layout.members[at].key_start, next.key_start),
        (None, Some(before)) => (
            layout.members[before].value_end,
            layout.members[at].value_end,
        ),
        // The only member: what is left is an empty object.
        (None, None) => {
            return format!("{}{{}}{}", &text[..layout.open], &text[layout.close + 1..]);
        }
    };
    format!("{}{}", &text[..start], &text[end..])
}

/// The value of top-level member `key`, if the object has one.
pub(crate) fn member(text: &str, key: &str) -> Result<Option<Value>, String> {
    Ok(object(text)?.and_then(|mut map| map.remove(key)))
}

/// `unit` is one step of indentation, for an object that is not the top one: there the
/// keys' own indentation is that step.
fn edit(text: &str, key: &str, value: &Value, unit: Option<&str>) -> Result<String, String> {
    let layout = scan(text, key).ok_or("could not find the members of the object")?;
    // A file with Windows line endings keeps them in the lines added to it.
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let indent = layout.indent.as_deref();
    let new_value = match indent {
        // Keys at the start of the line say nothing about the step of nested levels.
        Some("") => pretty(value, "  ", "", newline),
        Some(indent) => pretty(value, unit.unwrap_or(indent), indent, newline),
        None => value.to_string(),
    };
    let mut out = String::with_capacity(text.len() + new_value.len() + 32);
    match layout.found {
        Some((start, end)) => {
            out.push_str(&text[..start]);
            out.push_str(&new_value);
            out.push_str(&text[end..]);
        }
        None => match layout.last_end {
            Some(end) => {
                out.push_str(&text[..end]);
                match indent {
                    Some(indent) => out.push_str(&format!(",{newline}{indent}")),
                    None => out.push_str(", "),
                }
                out.push_str(&format!("{}: {new_value}", quote(key)));
                out.push_str(&text[end..]);
            }
            None => {
                out.push_str(&text[..layout.open]);
                out.push_str(&format!(
                    "{{{newline}  {}: {}{newline}}}",
                    quote(key),
                    pretty(value, "  ", "  ", newline)
                ));
                out.push_str(&text[layout.close + 1..]);
            }
        },
    }
    Ok(out)
}

struct Layout {
    /// Byte offsets of the top-level `{` and `}`.
    open: usize,
    close: usize,
    /// Span of the last value of member `key`: serde_json keeps the last of duplicates.
    found: Option<(usize, usize)>,
    /// End of the last member's value.
    last_end: Option<usize>,
    /// The whitespace before the first key, when that key starts its own line; `None`
    /// for an object written on one line.
    indent: Option<String>,
    members: Vec<Member>,
}

struct Member {
    name: String,
    key_start: usize,
    value_end: usize,
}

/// Finds the members of the top-level object. `text` is valid JSON, checked before.
fn scan(text: &str, key: &str) -> Option<Layout> {
    let bytes = text.as_bytes();
    let mut at = skip_ws(bytes, 0);
    if bytes.get(at) != Some(&b'{') {
        return None;
    }
    let open = at;
    at += 1;
    let mut layout = Layout {
        open,
        close: 0,
        found: None,
        last_end: None,
        indent: None,
        members: Vec::new(),
    };
    loop {
        at = skip_ws(bytes, at);
        if bytes.get(at) == Some(&b'}') {
            layout.close = at;
            return Some(layout);
        }
        let key_start = at;
        at = skip_string(bytes, at)?;
        if layout.last_end.is_none() {
            layout.indent = line_indent(text, key_start);
        }
        let name: String = serde_json::from_str(&text[key_start..at]).ok()?;
        at = skip_ws(bytes, at);
        if bytes.get(at) != Some(&b':') {
            return None;
        }
        at = skip_ws(bytes, at + 1);
        let value_start = at;
        at = skip_value(bytes, at)?;
        if name == key {
            layout.found = Some((value_start, at));
        }
        layout.last_end = Some(at);
        layout.members.push(Member {
            name,
            key_start,
            value_end: at,
        });
        at = skip_ws(bytes, at);
        match bytes.get(at) {
            Some(b',') => at += 1,
            Some(b'}') => {
                layout.close = at;
                return Some(layout);
            }
            _ => return None,
        }
    }
}

fn line_indent(text: &str, at: usize) -> Option<String> {
    let line_start = text[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let before = &text[line_start..at];
    (line_start > 0 && before.chars().all(|c| c == ' ' || c == '\t')).then(|| before.to_owned())
}

fn skip_ws(bytes: &[u8], mut at: usize) -> usize {
    while matches!(bytes.get(at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        at += 1;
    }
    at
}

/// From the opening quote to just past the closing one.
fn skip_string(bytes: &[u8], at: usize) -> Option<usize> {
    if bytes.get(at) != Some(&b'"') {
        return None;
    }
    let mut at = at + 1;
    loop {
        match bytes.get(at)? {
            b'\\' => at += 2,
            b'"' => return Some(at + 1),
            _ => at += 1,
        }
    }
}

fn skip_value(bytes: &[u8], at: usize) -> Option<usize> {
    match bytes.get(at)? {
        b'"' => skip_string(bytes, at),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut at = at;
            loop {
                match bytes.get(at)? {
                    b'"' => {
                        at = skip_string(bytes, at)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(at + 1);
                        }
                    }
                    _ => {}
                }
                at += 1;
            }
        }
        _ => {
            let mut at = at;
            while !matches!(
                bytes.get(at),
                None | Some(b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r')
            ) {
                at += 1;
            }
            Some(at)
        }
    }
}

fn quote(key: &str) -> String {
    Value::from(key).to_string()
}

/// `value` pretty-printed with `unit` per level, its lines after the first indented by
/// `indent` to sit inside the object and ended by `newline`.
fn pretty(value: &Value, unit: &str, indent: &str, newline: &str) -> String {
    use serde::Serialize;
    let mut buf = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(unit.as_bytes());
    let mut serializer = serde_json::Serializer::with_formatter(&mut buf, formatter);
    value
        .serialize(&mut serializer)
        .expect("a Value serializes");
    let text = String::from_utf8(buf).expect("serde_json writes UTF-8");
    text.replace('\n', &format!("{newline}{indent}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    // serde_json's map sorts keys, so the written value lists them in order.
    fn entry() -> Value {
        json!({"type": "command", "command": "tasket statusline"})
    }

    #[test]
    fn adds_a_member_last_and_keeps_everything_else() {
        let text = "{\n  \"model\": \"opus\",\n  \"hooks\": {\n    \"Stop\": []\n  },\n  \"theme\": \"dark\"\n}\n";
        let out = set_member(text, "statusLine", &entry()).unwrap();
        assert_eq!(
            out,
            "{\n  \"model\": \"opus\",\n  \"hooks\": {\n    \"Stop\": []\n  },\n  \"theme\": \"dark\",\n  \
             \"statusLine\": {\n    \"command\": \"tasket statusline\",\n    \"type\": \"command\"\n  }\n}\n"
        );
    }

    #[test]
    fn replaces_a_member_in_place() {
        let text = "{\n    \"statusLine\": {\"type\": \"command\", \"command\": \"x}\\\"\"},\n    \"z\": [1, {\"a\": \"}\"}]\n}";
        let out = set_member(text, "statusLine", &entry()).unwrap();
        assert_eq!(
            out,
            "{\n    \"statusLine\": {\n        \"command\": \"tasket statusline\",\n        \"type\": \"command\"\n    },\n    \"z\": [1, {\"a\": \"}\"}]\n}"
        );
    }

    #[test]
    fn handles_empty_text_empty_objects_and_one_line_objects() {
        let expected_new = "{\n  \"statusLine\": {\n    \"command\": \"tasket statusline\",\n    \"type\": \"command\"\n  }\n}";
        assert_eq!(
            set_member("", "statusLine", &entry()).unwrap(),
            format!("{expected_new}\n")
        );
        assert_eq!(
            set_member(" {} \n", "statusLine", &entry()).unwrap(),
            format!(" {expected_new} \n")
        );
        assert_eq!(
            set_member("{\"a\": 1}", "statusLine", &entry()).unwrap(),
            "{\"a\": 1, \"statusLine\": {\"command\":\"tasket statusline\",\"type\":\"command\"}}"
        );
        assert_eq!(
            set_member(
                "{\"statusLine\": null, \"a\": 1}",
                "statusLine",
                &json!(true)
            )
            .unwrap(),
            "{\"statusLine\": true, \"a\": 1}"
        );
    }

    #[test]
    fn keeps_tabs_and_escaped_keys() {
        let text = "{\n\t\"st\\u0061tusLine\": 1,\n\t\"b\": \"\\\\\"\n}";
        let out = set_member(text, "statusLine", &json!({"a": 1})).unwrap();
        assert_eq!(
            out,
            "{\n\t\"st\\u0061tusLine\": {\n\t\t\"a\": 1\n\t},\n\t\"b\": \"\\\\\"\n}"
        );
    }

    #[test]
    fn keys_at_the_line_start_still_get_an_indented_value() {
        let out = set_member("{\n\"a\": 1\n}", "statusLine", &json!({"b": 2})).unwrap();
        assert_eq!(out, "{\n\"a\": 1,\n\"statusLine\": {\n  \"b\": 2\n}\n}");
    }

    #[test]
    fn keeps_windows_line_endings() {
        let text = "{\r\n  \"a\": 1\r\n}\r\n";
        let out = set_member(text, "statusLine", &json!({"b": 2})).unwrap();
        assert_eq!(
            out,
            "{\r\n  \"a\": 1,\r\n  \"statusLine\": {\r\n    \"b\": 2\r\n  }\r\n}\r\n"
        );
    }

    #[test]
    fn refuses_what_is_not_an_object() {
        assert!(set_member("[1]", "statusLine", &entry()).is_err());
        assert!(set_member("{\"a\": ", "statusLine", &entry()).is_err());
        assert_eq!(member("[]", "statusLine"), Err("not a JSON object".into()));
        assert_eq!(member("", "statusLine"), Ok(None));
        assert_eq!(
            member("{\"statusLine\": 2}", "statusLine"),
            Ok(Some(json!(2)))
        );
        assert!(remove_member("[1]", "statusLine").is_err());
    }

    #[test]
    fn removes_a_member_and_keeps_everything_else() {
        let first = "{\n  \"statusLine\": {\"command\": \"x\"},\n  \"model\": \"opus\"\n}\n";
        assert_eq!(
            remove_member(first, "statusLine").unwrap(),
            "{\n  \"model\": \"opus\"\n}\n"
        );
        let middle =
            "{\n  \"a\": 1,\n  \"statusLine\": {\n    \"command\": \"x\"\n  },\n  \"b\": 2\n}";
        assert_eq!(
            remove_member(middle, "statusLine").unwrap(),
            "{\n  \"a\": 1,\n  \"b\": 2\n}"
        );
        let last = "{\r\n  \"a\": 1,\r\n  \"statusLine\": 2\r\n}\r\n";
        assert_eq!(
            remove_member(last, "statusLine").unwrap(),
            "{\r\n  \"a\": 1\r\n}\r\n"
        );
        let only = "{\n  \"statusLine\": 2\n}\n";
        assert_eq!(remove_member(only, "statusLine").unwrap(), "{}\n");
        assert_eq!(
            remove_member("{\"a\": 1, \"statusLine\": 2}", "statusLine").unwrap(),
            "{\"a\": 1}"
        );
    }

    #[test]
    fn a_member_of_a_member_is_set_where_it_is() {
        let list = json!(["Bash(ls:*)", "Read(//d/**)"]);
        let text = "{\n  \"permissions\": {\n    \"deny\": [\"Read(./.env)\"],\n    \"allow\": [\n      \"Bash(ls:*)\"\n    ],\n    \"defaultMode\": \"plan\"\n  },\n  \"model\": \"opus\"\n}\n";
        assert_eq!(
            set_nested(text, "permissions", "allow", Some(&list)).unwrap(),
            "{\n  \"permissions\": {\n    \"deny\": [\"Read(./.env)\"],\n    \"allow\": [\n      \"Bash(ls:*)\",\n      \"Read(//d/**)\"\n    ],\n    \"defaultMode\": \"plan\"\n  },\n  \"model\": \"opus\"\n}\n"
        );
        // A member the inner object lacks goes last in it.
        let text = "{\n\t\"permissions\": {\n\t\t\"deny\": []\n\t},\n\t\"model\": \"opus\"\n}";
        assert_eq!(
            set_nested(text, "permissions", "allow", Some(&json!(["a"]))).unwrap(),
            "{\n\t\"permissions\": {\n\t\t\"deny\": [],\n\t\t\"allow\": [\n\t\t\t\"a\"\n\t\t]\n\t},\n\t\"model\": \"opus\"\n}"
        );
        let one_line = "{\n  \"permissions\": {\"deny\": []},\n  \"a\": 1\n}";
        assert_eq!(
            set_nested(one_line, "permissions", "allow", Some(&json!(["a"]))).unwrap(),
            "{\n  \"permissions\": {\"deny\": [], \"allow\": [\"a\"]},\n  \"a\": 1\n}"
        );
    }

    #[test]
    fn a_missing_or_empty_outer_member_is_written_whole() {
        let written =
            "{\n  \"a\": 1,\n  \"permissions\": {\n    \"allow\": [\n      \"a\"\n    ]\n  }\n}\n";
        let list = json!(["a"]);
        assert_eq!(
            set_nested("{\n  \"a\": 1\n}\n", "permissions", "allow", Some(&list)).unwrap(),
            written
        );
        assert_eq!(
            set_nested(
                "{\n  \"a\": 1,\n  \"permissions\": {}\n}\n",
                "permissions",
                "allow",
                Some(&list)
            )
            .unwrap(),
            written
        );
        assert_eq!(
            set_nested("", "permissions", "allow", Some(&list)).unwrap(),
            "{\n  \"permissions\": {\n    \"allow\": [\n      \"a\"\n    ]\n  }\n}\n"
        );
        assert_eq!(
            set_nested("{\"permissions\": []}", "permissions", "allow", Some(&list)),
            Err("`permissions` is not an object".into())
        );
    }

    #[test]
    fn a_member_of_a_member_is_removed_and_an_emptied_outer_one_with_it() {
        let text = "{\n  \"a\": 1,\n  \"permissions\": {\n    \"allow\": [\n      \"a\"\n    ],\n    \"deny\": []\n  }\n}\n";
        assert_eq!(
            set_nested(text, "permissions", "allow", None).unwrap(),
            "{\n  \"a\": 1,\n  \"permissions\": {\n    \"deny\": []\n  }\n}\n"
        );
        assert_eq!(set_nested(text, "permissions", "ask", None).unwrap(), text);
        assert_eq!(set_nested(text, "hooks", "Stop", None).unwrap(), text);
        let only =
            "{\n  \"a\": 1,\n  \"permissions\": {\n    \"allow\": [\n      \"a\"\n    ]\n  }\n}\n";
        assert_eq!(
            set_nested(only, "permissions", "allow", None).unwrap(),
            "{\n  \"a\": 1\n}\n"
        );
    }

    #[test]
    fn removing_leaves_no_copy_and_nothing_to_remove_changes_nothing() {
        let twice = "{\"statusLine\": 1, \"a\": 1, \"statusLine\": 2}";
        assert_eq!(remove_member(twice, "statusLine").unwrap(), "{\"a\": 1}");
        let none = "{\n  \"a\": 1\n}\n";
        assert_eq!(remove_member(none, "statusLine").unwrap(), none);
        assert_eq!(remove_member("", "statusLine").unwrap(), "");
        assert_eq!(remove_member(" {} ", "statusLine").unwrap(), " {} ");
    }
}

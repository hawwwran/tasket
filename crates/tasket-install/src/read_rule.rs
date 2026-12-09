//! The rule in a Claude Code `settings.json` that lets an agent read attachments without
//! being asked (plan section 10).
//!
//! The attachments lie in the data dir, outside every agent's working directory, where
//! `Read` asks first. An entry in `permissions.allow` answers for the folder. It goes
//! into the user's settings, since a plugin cannot ship permission rules.

use std::path::Path;

use serde_json::Value;

use crate::json_edit;

pub(crate) const KEY: &str = "permissions";
const LIST: &str = "allow";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadRuleState {
    Missing,
    /// One of two rules is there: the folder is reached through a symlink.
    Partly {
        there: String,
        missing: String,
    },
    SetUp,
    /// No rule can name the folder (`rules`).
    Unnamed,
    /// `permissions` or its `allow` is not what Claude Code reads there.
    Malformed {
        reason: String,
    },
    /// `settings.json` could not be read or is not a JSON object.
    Unreadable {
        reason: String,
    },
}

impl ReadRuleState {
    pub fn describe(&self) -> String {
        match self {
            Self::Missing | Self::Partly { .. } => {
                "attachments: Claude Code asks before it reads one".to_owned()
            }
            Self::SetUp => "attachments: Claude Code reads them without asking".to_owned(),
            Self::Unnamed => "attachments: Claude Code asks before it reads one, as no rule can \
                              name their folder"
                .to_owned(),
            Self::Malformed { reason } | Self::Unreadable { reason } => {
                format!("attachments: settings.json: {reason}")
            }
        }
    }
}

/// The rules for the files under `attachments`, which is `real` with its symlinks
/// followed: Claude Code wants a file's path and what it leads to both allowed. None when
/// either cannot be named.
pub(crate) fn rules(attachments: &Path, real: &Path) -> Vec<String> {
    let mut rules = Vec::new();
    for dir in [attachments, real] {
        match rule(dir) {
            Some(rule) if !rules.contains(&rule) => rules.push(rule),
            Some(_) => {}
            None => return Vec::new(),
        }
    }
    rules
}

/// None for a folder a rule cannot name: its path is a pattern as in a `.gitignore`,
/// where these characters stand for more than themselves, and has to start at the root.
fn rule(dir: &Path) -> Option<String> {
    let dir = dir.to_str()?;
    let plain = !dir.contains(['(', ')', '*', '?', '[', ']', '{', '}', '\\', '!']);
    // Two slashes make the path absolute; with one it is not.
    (dir.starts_with('/') && plain).then(|| format!("Read(/{dir}/**)"))
}

/// What the `permissions` found in `settings.json` amount to.
pub(crate) fn state(permissions: Option<&Value>, rules: &[String]) -> ReadRuleState {
    let allowed = match allowed(permissions) {
        Ok(allowed) => allowed,
        Err(reason) => return ReadRuleState::Malformed { reason },
    };
    let (there, missing): (Vec<&String>, Vec<&String>) = rules
        .iter()
        .partition(|rule| allowed.iter().any(|entry| entry == *rule));
    match (there.first(), missing.first()) {
        (None, None) => ReadRuleState::Unnamed,
        (None, Some(_)) => ReadRuleState::Missing,
        (Some(_), None) => ReadRuleState::SetUp,
        (Some(there), Some(missing)) => ReadRuleState::Partly {
            there: (*there).clone(),
            missing: (*missing).clone(),
        },
    }
}

/// The settings in `text` with the rules among those allowed, the other ones kept. The
/// list is written anew, an entry a line, where its object's members have their own lines.
pub(crate) fn add(text: &str, rules: &[String]) -> Result<String, String> {
    let mut allowed = allowed(json_edit::member(text, KEY)?.as_ref())?;
    let before = allowed.len();
    for rule in rules {
        if !allowed.iter().any(|entry| entry == rule) {
            allowed.push(rule.as_str().into());
        }
    }
    if allowed.len() == before {
        return Ok(text.to_owned());
    }
    json_edit::set_nested(text, KEY, LIST, Some(&Value::Array(allowed)))
}

/// The settings in `text` without the rules. A list they were alone in goes too, and
/// `permissions` with it, so settings that had none are left with none.
pub(crate) fn remove(text: &str, rules: &[String]) -> Result<String, String> {
    let mut allowed = allowed(json_edit::member(text, KEY)?.as_ref())?;
    let before = allowed.len();
    allowed.retain(|entry| !rules.iter().any(|rule| entry == rule));
    if allowed.len() == before {
        return Ok(text.to_owned());
    }
    let left = (!allowed.is_empty()).then_some(Value::Array(allowed));
    json_edit::set_nested(text, KEY, LIST, left.as_ref())
}

fn allowed(permissions: Option<&Value>) -> Result<Vec<Value>, String> {
    let permissions = match permissions {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Object(permissions)) => permissions,
        Some(_) => return Err(format!("`{KEY}` is not an object")),
    };
    match permissions.get(LIST) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(allowed)) => Ok(allowed.clone()),
        Some(_) => Err(format!("`{KEY}.{LIST}` is not a list")),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const RULE: &str = "Read(//home/u/.local/share/tasket/attachments/**)";

    fn one() -> Vec<String> {
        vec![RULE.to_owned()]
    }

    #[test]
    fn the_rules_name_the_folder_from_the_root_and_what_it_links_to() {
        let dir = Path::new("/home/u/.local/share/tasket/attachments");
        assert_eq!(rules(dir, dir), [RULE]);
        assert_eq!(
            rules(
                dir,
                Path::new("/var/home/u/.local/share/tasket/attachments")
            ),
            [
                RULE,
                "Read(//var/home/u/.local/share/tasket/attachments/**)"
            ]
        );
        let spaced = Path::new("/home/u/my data/attachments");
        assert_eq!(
            rules(spaced, spaced),
            ["Read(//home/u/my data/attachments/**)"]
        );
        for unfit in ["data/attachments", "/home/u/a(1)/attachments", "/d*/x"] {
            assert!(rules(Path::new(unfit), dir).is_empty(), "{unfit}");
            assert!(rules(dir, Path::new(unfit)).is_empty(), "{unfit}");
        }
    }

    #[test]
    fn the_state_is_read_off_the_allowed_rules() {
        assert_eq!(state(None, &one()), ReadRuleState::Missing);
        assert_eq!(
            state(Some(&json!({"deny": []})), &one()),
            ReadRuleState::Missing
        );
        let others = json!({"allow": ["Bash(ls:*)", "Read(//elsewhere/**)"]});
        assert_eq!(state(Some(&others), &one()), ReadRuleState::Missing);
        let with = json!({"allow": ["Bash(ls:*)", RULE]});
        assert_eq!(state(Some(&with), &one()), ReadRuleState::SetUp);
        let two = [RULE.to_owned(), "Read(//real/attachments/**)".to_owned()];
        assert_eq!(
            state(Some(&with), &two),
            ReadRuleState::Partly {
                there: RULE.into(),
                missing: two[1].clone()
            }
        );
        assert_eq!(state(Some(&with), &[]), ReadRuleState::Unnamed);
        assert_eq!(
            state(Some(&json!({"allow": "all"})), &one()),
            ReadRuleState::Malformed {
                reason: "`permissions.allow` is not a list".into()
            }
        );
        assert_eq!(
            state(Some(&json!([])), &one()),
            ReadRuleState::Malformed {
                reason: "`permissions` is not an object".into()
            }
        );
    }

    #[test]
    fn adding_and_removing_leave_the_users_rules_alone() {
        let text = "{\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(ls:*)\"\n    ],\n    \"deny\": [\"Read(./.env)\"]\n  },\n  \"model\": \"opus\"\n}\n";
        let added = add(text, &one()).unwrap();
        assert_eq!(
            added,
            format!(
                "{{\n  \"permissions\": {{\n    \"allow\": [\n      \"Bash(ls:*)\",\n      \"{RULE}\"\n    ],\n    \"deny\": [\"Read(./.env)\"]\n  }},\n  \"model\": \"opus\"\n}}\n"
            )
        );
        assert_eq!(add(&added, &one()).unwrap(), added, "once is enough");
        assert_eq!(remove(&added, &one()).unwrap(), text);
        assert_eq!(remove(text, &one()).unwrap(), text, "nothing to take out");

        // The second rule joins the one that is there, and both leave together.
        let two = [RULE.to_owned(), "Read(//real/attachments/**)".to_owned()];
        let both = add(&added, &two).unwrap();
        let settings: Value = serde_json::from_str(&both).unwrap();
        assert_eq!(
            settings["permissions"]["allow"],
            json!(["Bash(ls:*)", RULE, "Read(//real/attachments/**)"])
        );
        assert_eq!(remove(&both, &two).unwrap(), text);
    }

    #[test]
    fn settings_without_permissions_get_them_and_lose_them_again() {
        let text = "{\n  \"model\": \"opus\"\n}\n";
        let added = add(text, &one()).unwrap();
        let settings: Value = serde_json::from_str(&added).unwrap();
        assert_eq!(
            settings,
            json!({"model": "opus", "permissions": {"allow": [RULE]}})
        );
        assert_eq!(remove(&added, &one()).unwrap(), text);
        let created = add("", &one()).unwrap();
        assert_eq!(remove(&created, &one()).unwrap(), "{}\n");
        assert!(add("{\"permissions\": {\"allow\": 1}}", &one()).is_err());
    }
}

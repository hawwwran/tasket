//! POSIX shell words: quoting a path for a command line, and reading a simple
//! command back.

/// `text` as one shell word: unchanged when it holds only safe characters, else in
/// single quotes.
pub(crate) fn quote(text: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "/._-+:,@%=".contains(c);
    if !text.is_empty() && text.chars().all(safe) {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// The words of a simple shell command, with POSIX quoting removed. `None` when it
/// uses anything else a shell would interpret (pipes, variables, globs, comments,
/// unclosed quotes), so the words are exactly what the program gets.
pub(crate) fn split(command: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            c @ ('"' | '\\' | '$' | '`') => word.push(c),
                            c => {
                                word.push('\\');
                                word.push(c);
                            }
                        },
                        '$' | '`' => return None,
                        c => word.push(c),
                    }
                }
            }
            '\\' => {
                in_word = true;
                word.push(chars.next()?);
            }
            '|' | '&' | ';' | '<' | '>' | '(' | ')' | '$' | '`' | '\n' | '#' | '*' | '?' | '['
            | '{' => return None,
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_only_what_needs_it_and_reads_it_back() {
        assert_eq!(quote("/usr/bin/tasket"), "/usr/bin/tasket");
        assert_eq!(quote("/a/it's"), r"'/a/it'\''s'");
        assert_eq!(
            split(&format!("{} statusline", quote("/my apps/it's"))).unwrap(),
            ["/my apps/it's", "statusline"]
        );
    }

    #[test]
    fn anything_a_shell_expands_is_refused() {
        for command in [
            "tasket statusline | head",
            "tasket statusline # later",
            "tasket statusline *",
            "tasket statusline {a,b}",
            "\"$HOME/tasket\" statusline",
            "tasket 'statusline",
        ] {
            assert_eq!(split(command), None, "{command}");
        }
        assert_eq!(split("tasket 'a#b*'").unwrap(), ["tasket", "a#b*"]);
    }
}

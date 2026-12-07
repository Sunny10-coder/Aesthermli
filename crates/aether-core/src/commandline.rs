//! Splitting a command line into a program and its arguments.
//!
//! Desktop entries and launcher input both arrive as one string. Splitting on
//! whitespace breaks any application installed under a path with a space
//! (`/opt/My App/app`), so quotes are honoured here: a double- or single-quoted
//! run is one token with the quotes removed, and a backslash escapes the next
//! character. No shell is involved and nothing is ever evaluated.

/// Splits `line` into tokens, honouring quotes and backslash escapes.
///
/// An unterminated quote keeps the text it has read, which is what a person
/// typing into the launcher expects to see.
pub fn split(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else {
                    current.push(c);
                }
            }
            None => match c {
                '"' | '\'' => {
                    quote = Some(c);
                    started = true;
                }
                '\\' => {
                    if let Some(next) = chars.next() {
                        current.push(next);
                        started = true;
                    }
                }
                c if c.is_whitespace() => {
                    if started {
                        tokens.push(std::mem::take(&mut current));
                        started = false;
                    }
                }
                c => {
                    current.push(c);
                    started = true;
                }
            },
        }
    }
    if started {
        tokens.push(current);
    }
    tokens
}

/// Quotes `token` for [`split`] when it contains whitespace or quotes.
pub fn quote(token: &str) -> String {
    if token.is_empty() {
        return "\"\"".to_string();
    }
    if token
        .chars()
        .any(|c| c.is_whitespace() || c == '"' || c == '\'')
    {
        let escaped = token.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\"")
    } else {
        token.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_split_on_whitespace() {
        assert_eq!(split("code --new-window"), vec!["code", "--new-window"]);
    }

    #[test]
    fn a_quoted_path_with_spaces_stays_one_token() {
        assert_eq!(
            split("\"/opt/My App/app\" --flag"),
            vec!["/opt/My App/app", "--flag"]
        );
        assert_eq!(split("'/opt/My App/app'"), vec!["/opt/My App/app"]);
    }

    #[test]
    fn a_quoted_argument_keeps_its_spaces() {
        assert_eq!(
            split("app --title \"Hello there\""),
            vec!["app", "--title", "Hello there"]
        );
    }

    #[test]
    fn escapes_are_removed_and_kept_for_the_program() {
        assert_eq!(split(r"a\ b"), vec!["a b"]);
        assert_eq!(split(r#""say \"hi\"""#), vec![r#"say "hi""#]);
    }

    #[test]
    fn quoting_round_trips_through_split() {
        for token in ["app", "/opt/My App/app", "say \"hi\"", ""] {
            let line = quote(token);
            assert_eq!(split(&line), vec![token.to_string()], "token {token:?}");
        }
    }
}

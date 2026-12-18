//! Valve's KeyValues text format, as used by libraryfolders.vdf, registry.vdf and appmanifest files.

#[derive(Debug, Clone, PartialEq)]
pub enum Vdf {
    Str(String),
    Obj(Vec<(String, Vdf)>),
}

impl Vdf {
    /// Steam isn't consistent about key case ("SteamPath" vs "steampath"), so lookups ignore it.
    pub fn get(&self, key: &str) -> Option<&Vdf> {
        match self {
            Vdf::Obj(entries) => entries
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v),
            Vdf::Str(_) => None,
        }
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Vdf::Str(s) => Some(s),
            Vdf::Obj(_) => None,
        }
    }

    pub fn path(&self, keys: &[&str]) -> Option<&Vdf> {
        keys.iter().try_fold(self, |node, key| node.get(key))
    }

    pub fn entries(&self) -> &[(String, Vdf)] {
        match self {
            Vdf::Obj(entries) => entries,
            Vdf::Str(_) => &[],
        }
    }
}

/// Parses a whole file. The result is the root object, so `root.get("libraryfolders")` etc.
pub fn parse(text: &str) -> Option<Vdf> {
    let mut tokens = Tokens { rest: text };
    let entries = parse_entries(&mut tokens, false)?;
    Some(Vdf::Obj(entries))
}

fn parse_entries(tokens: &mut Tokens, nested: bool) -> Option<Vec<(String, Vdf)>> {
    let mut entries = Vec::new();
    loop {
        let key = match tokens.next() {
            Some(Token::Str(key)) => key,
            Some(Token::Close) if nested => return Some(entries),
            None if !nested => return Some(entries),
            _ => return None,
        };
        let value = match tokens.next()? {
            Token::Str(value) => Vdf::Str(value),
            Token::Open => Vdf::Obj(parse_entries(tokens, true)?),
            Token::Close => return None,
        };
        entries.push((key, value));
    }
}

enum Token {
    Str(String),
    Open,
    Close,
}

struct Tokens<'a> {
    rest: &'a str,
}

impl Tokens<'_> {
    fn next(&mut self) -> Option<Token> {
        loop {
            self.rest = self.rest.trim_start();
            if let Some(comment) = self.rest.strip_prefix("//") {
                self.rest = comment.split_once('\n').map_or("", |(_, after)| after);
                continue;
            }
            break;
        }
        let mut chars = self.rest.chars();
        match chars.next()? {
            '{' => {
                self.rest = chars.as_str();
                Some(Token::Open)
            }
            '}' => {
                self.rest = chars.as_str();
                Some(Token::Close)
            }
            '"' => {
                let mut value = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => {
                            self.rest = chars.as_str();
                            return Some(Token::Str(value));
                        }
                        '\\' => match chars.next()? {
                            'n' => value.push('\n'),
                            't' => value.push('\t'),
                            other => value.push(other),
                        },
                        c => value.push(c),
                    }
                }
                None
            }
            // Unquoted tokens show up in some files, they end at whitespace or a brace.
            _ => {
                let end = self
                    .rest
                    .find(|c: char| c.is_whitespace() || c == '{' || c == '}' || c == '"')
                    .unwrap_or(self.rest.len());
                let (word, rest) = self.rest.split_at(end);
                self.rest = rest;
                Some(Token::Str(word.to_string()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_objects_and_escapes() {
        let text = r#"
            "libraryfolders"
            {
                // a comment
                "0"
                {
                    "path"  "/home/me/.local/share/Steam"
                    "apps" { "228980" "1" }
                }
                "1" { "path" "D:\\Games" }
            }
        "#;
        let root = parse(text).unwrap();
        let folders = root.get("LibraryFolders").unwrap();
        assert_eq!(folders.entries().len(), 2);
        assert_eq!(
            folders.path(&["0"]).unwrap().str("path"),
            Some("/home/me/.local/share/Steam")
        );
        assert_eq!(folders.path(&["1"]).unwrap().str("path"), Some("D:\\Games"));
        assert_eq!(
            folders.path(&["0", "apps"]).unwrap().str("228980"),
            Some("1")
        );
    }

    #[test]
    fn rejects_unclosed_object() {
        assert!(parse(r#""a" { "b" "c""#).is_none());
    }
}

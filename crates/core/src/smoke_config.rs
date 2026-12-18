//! smoke.config.zon, Smoke's optional config next to its library. ZON is Zig's data format. The
//! whole file is parsed and written back, so options set by hand survive, comments don't.

use std::{collections::BTreeSet, fmt::Write as _, fs, io, path::Path};

use anyhow::{Context, bail};

use crate::dlc::Dlc;

pub const FILE_NAME: &str = "smoke.config.zon";
/// SmokeAPI v4's config. v5 ignores it, an update carries what it can over.
pub const OLD_FILE_NAME: &str = "SmokeAPI.config.json";
const SCHEMA_VERSION: i64 = 4;

#[derive(Debug, Clone, PartialEq)]
enum Zon {
    Struct(Vec<(String, Zon)>),
    /// Also an empty `.{}`, which is both an empty list and an empty struct.
    List(Vec<Zon>),
    Enum(String),
    Int(i64),
    Str(String),
    Bool(bool),
    Null,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    fields: Vec<(String, Zon)>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            fields: vec![("version".into(), Zon::Int(SCHEMA_VERSION))],
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let mut parser = Parser { text, at: 0 };
        let value = parser.value()?;
        parser.skip_space();
        if parser.at != text.len() {
            bail!("unexpected text after the config at byte {}", parser.at);
        }
        match value {
            Zon::Struct(fields) => Ok(Self { fields }),
            Zon::List(items) if items.is_empty() => Ok(Self::default()),
            _ => bail!("the config isn't a struct"),
        }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        render(&Zon::Struct(self.fields.clone()), 0, &mut out);
        out.push('\n');
        out
    }

    /// True when the file would change nothing, so it can go.
    pub fn is_default(&self) -> bool {
        self.fields.iter().all(|(name, value)| match name.as_str() {
            "version" => true,
            "logging" => *value == Zon::Bool(false),
            "auto_inject_inventory" => *value == Zon::Bool(true),
            "default_app_status" => *value == Zon::Enum("unlocked".into()),
            _ => matches!(value, Zon::List(items) if items.is_empty()),
        })
    }

    fn get(&self, name: &str) -> Option<&Zon> {
        self.fields.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    fn set(&mut self, name: &str, value: Zon) {
        match self.fields.iter_mut().find(|(n, _)| n == name) {
            Some((_, slot)) => *slot = value,
            None => self.fields.push((name.to_string(), value)),
        }
    }

    pub fn logging(&self) -> bool {
        self.get("logging") == Some(&Zon::Bool(true))
    }

    pub fn set_logging(&mut self, on: bool) {
        self.set("logging", Zon::Bool(on));
    }

    pub fn inventory(&self) -> bool {
        self.get("auto_inject_inventory") != Some(&Zon::Bool(false))
    }

    pub fn set_inventory(&mut self, on: bool) {
        self.set("auto_inject_inventory", Zon::Bool(on));
    }

    /// DLCs set to `.locked`.
    pub fn locked(&self) -> BTreeSet<u32> {
        list(self.get("override_dlc_status"))
            .iter()
            .filter(|item| field(item, "status") == Some(&Zon::Enum("locked".into())))
            .filter_map(|item| id(field(item, "id")?))
            .collect()
    }

    /// Replaces the `.locked` overrides, other statuses set by hand stay.
    pub fn set_locked(&mut self, locked: &BTreeSet<u32>) {
        let mut items: Vec<Zon> = list(self.get("override_dlc_status"))
            .iter()
            .filter(|item| field(item, "status") != Some(&Zon::Enum("locked".into())))
            .cloned()
            .collect();
        items.extend(locked.iter().map(|id| {
            Zon::Struct(vec![
                ("id".into(), Zon::Int(i64::from(*id))),
                ("status".into(), Zon::Enum("locked".into())),
            ])
        }));
        self.set("override_dlc_status", Zon::List(items));
    }

    /// DLCs added by hand for `app_id`.
    pub fn extra_dlcs(&self, app_id: u32) -> Vec<Dlc> {
        list(self.get("extra_dlcs"))
            .iter()
            .filter(|group| field(group, "app_id").and_then(id) == Some(app_id))
            .flat_map(|group| list(field(group, "dlcs")))
            .filter_map(|dlc| {
                Some(Dlc {
                    id: id(field(dlc, "id")?)?,
                    name: match field(dlc, "name") {
                        Some(Zon::Str(name)) => name.clone(),
                        _ => String::new(),
                    },
                })
            })
            .collect()
    }

    pub fn set_extra_dlcs(&mut self, app_id: u32, dlcs: &[Dlc]) {
        let mut groups: Vec<Zon> = list(self.get("extra_dlcs"))
            .iter()
            .filter(|group| field(group, "app_id").and_then(id) != Some(app_id))
            .cloned()
            .collect();
        if !dlcs.is_empty() {
            let items = dlcs
                .iter()
                .map(|dlc| {
                    Zon::Struct(vec![
                        ("id".into(), Zon::Int(i64::from(dlc.id))),
                        ("name".into(), Zon::Str(dlc.name.clone())),
                    ])
                })
                .collect();
            groups.push(Zon::Struct(vec![
                ("app_id".into(), Zon::Int(i64::from(app_id))),
                ("dlcs".into(), Zon::List(items)),
            ]));
        }
        self.set("extra_dlcs", Zon::List(groups));
    }

    /// What can be kept from a v4 JSON config: logging, inventory and locked DLCs.
    pub fn from_old_json(text: &str) -> anyhow::Result<Self> {
        let json: serde_json::Value = serde_json::from_str(text)?;
        let mut config = Self::default();
        if let Some(on) = json.get("logging").and_then(serde_json::Value::as_bool) {
            config.set_logging(on);
        }
        if let Some(on) = json
            .get("auto_inject_inventory")
            .and_then(serde_json::Value::as_bool)
        {
            config.set_inventory(on);
        }
        let locked = json
            .get("override_dlc_status")
            .and_then(serde_json::Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(_, status)| status.as_str() == Some("locked"))
            .filter_map(|(id, _)| id.parse().ok())
            .collect();
        config.set_locked(&locked);
        Ok(config)
    }
}

fn list(value: Option<&Zon>) -> &[Zon] {
    match value {
        Some(Zon::List(items)) => items,
        _ => &[],
    }
}

fn field<'a>(value: &'a Zon, name: &str) -> Option<&'a Zon> {
    match value {
        Zon::Struct(fields) => fields.iter().find(|(n, _)| n == name).map(|(_, v)| v),
        _ => None,
    }
}

fn id(value: &Zon) -> Option<u32> {
    match value {
        Zon::Int(n) => u32::try_from(*n).ok(),
        _ => None,
    }
}

/// The config in `dir`. A missing file is the defaults.
pub fn read(dir: &Path) -> anyhow::Result<Config> {
    match fs::read_to_string(dir.join(FILE_NAME)) {
        Ok(text) => Config::parse(&text).with_context(|| format!("can't read {}", dir.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
        Err(error) => Err(error.into()),
    }
}

/// Writes the config into `dir`, or removes the file when it would only repeat the defaults.
pub fn write(dir: &Path, config: &Config) -> anyhow::Result<()> {
    let path = dir.join(FILE_NAME);
    if config.is_default() {
        match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    } else {
        fs::write(&path, config.render()).with_context(|| format!("can't write {}", path.display()))
    }
}

fn render(value: &Zon, depth: usize, out: &mut String) {
    let pad = "    ".repeat(depth + 1);
    let close = "    ".repeat(depth);
    match value {
        Zon::Struct(fields) => {
            out.push_str(".{\n");
            for (name, value) in fields {
                let _ = write!(out, "{pad}.{name} = ");
                render(value, depth + 1, out);
                out.push_str(",\n");
            }
            let _ = write!(out, "{close}}}");
        }
        Zon::List(items) if items.is_empty() => out.push_str(".{}"),
        // A list of small structs reads best one per line, like Smoke's own example.
        Zon::List(items) => {
            out.push_str(".{\n");
            for item in items {
                out.push_str(&pad);
                render_inline(item, depth + 1, out);
                out.push_str(",\n");
            }
            let _ = write!(out, "{close}}}");
        }
        other => render_inline(other, depth, out),
    }
}

fn render_inline(value: &Zon, depth: usize, out: &mut String) {
    match value {
        Zon::Struct(fields)
            if fields
                .iter()
                .all(|(_, v)| !matches!(v, Zon::List(l) if !l.is_empty())) =>
        {
            out.push_str(".{ ");
            for (ix, (name, value)) in fields.iter().enumerate() {
                if ix > 0 {
                    out.push_str(", ");
                }
                let _ = write!(out, ".{name} = ");
                render_inline(value, depth, out);
            }
            out.push_str(" }");
        }
        Zon::Struct(_) | Zon::List(_) => render(value, depth, out),
        Zon::Enum(name) => {
            let _ = write!(out, ".{name}");
        }
        Zon::Int(n) => {
            let _ = write!(out, "{n}");
        }
        Zon::Str(text) => {
            out.push('"');
            for c in text.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    c => out.push(c),
                }
            }
            out.push('"');
        }
        Zon::Bool(on) => out.push_str(if *on { "true" } else { "false" }),
        Zon::Null => out.push_str("null"),
    }
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn skip_space(&mut self) {
        loop {
            let rest = self.rest();
            let trimmed = rest.trim_start();
            self.at += rest.len() - trimmed.len();
            if trimmed.starts_with("//") {
                self.at += trimmed.find('\n').unwrap_or(trimmed.len());
            } else {
                return;
            }
        }
    }

    fn eat(&mut self, token: &str) -> bool {
        self.skip_space();
        if self.rest().starts_with(token) {
            self.at += token.len();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, token: &str) -> anyhow::Result<()> {
        if !self.eat(token) {
            bail!("expected `{token}` at byte {}", self.at);
        }
        Ok(())
    }

    fn ident(&mut self) -> anyhow::Result<String> {
        let rest = self.rest();
        let len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        if len == 0 {
            bail!("expected a name at byte {}", self.at);
        }
        self.at += len;
        Ok(rest[..len].to_string())
    }

    fn value(&mut self) -> anyhow::Result<Zon> {
        if self.eat(".{") {
            return self.container();
        }
        if self.eat(".") {
            return Ok(Zon::Enum(self.ident()?));
        }
        if self.eat("\"") {
            return self.string();
        }
        self.skip_space();
        let rest = self.rest();
        let len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(rest.len());
        let word = &rest[..len];
        let value = match word {
            "true" => Zon::Bool(true),
            "false" => Zon::Bool(false),
            "null" => Zon::Null,
            _ => Zon::Int(
                word.replace('_', "")
                    .parse()
                    .with_context(|| format!("unexpected `{word}` at byte {}", self.at))?,
            ),
        };
        self.at += len;
        Ok(value)
    }

    fn container(&mut self) -> anyhow::Result<Zon> {
        if self.eat("}") {
            return Ok(Zon::List(Vec::new()));
        }
        // `.name =` starts a struct, anything else a list.
        let start = self.at;
        let is_struct = self.eat(".") && self.ident().is_ok() && self.eat("=");
        self.at = start;
        if is_struct {
            let mut fields = Vec::new();
            while !self.eat("}") {
                self.expect(".")?;
                let name = self.ident()?;
                self.expect("=")?;
                fields.push((name, self.value()?));
                if !self.eat(",") {
                    self.expect("}")?;
                    break;
                }
            }
            Ok(Zon::Struct(fields))
        } else {
            let mut items = Vec::new();
            while !self.eat("}") {
                items.push(self.value()?);
                if !self.eat(",") {
                    self.expect("}")?;
                    break;
                }
            }
            Ok(Zon::List(items))
        }
    }

    fn string(&mut self) -> anyhow::Result<Zon> {
        let mut text = String::new();
        let mut chars = self.rest().char_indices();
        while let Some((ix, c)) = chars.next() {
            match c {
                '"' => {
                    self.at += ix + 1;
                    return Ok(Zon::Str(text));
                }
                '\\' => match chars.next() {
                    Some((_, 'n')) => text.push('\n'),
                    Some((_, 't')) => text.push('\t'),
                    Some((_, other)) => text.push(other),
                    None => break,
                },
                c => text.push(c),
            }
        }
        bail!("unterminated string at byte {}", self.at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Smoke v5.0.1's example config, cut down. It has to parse as shipped.
    const EXAMPLE: &str = r#".{
    // smoke configuration.
    .version = 4,
    .logging = false,
    .default_app_status = .unlocked,
    .auto_inject_inventory = true,
    //   .override_app_status = .{
    //       .{ .id = 1234, .status = .unlocked },
    //   },
    .override_app_status = .{},
    .override_dlc_status = .{
        .{ .id = 247295, .status = .locked },
        .{ .id = 5, .status = .original },
    },
    .extra_dlcs = .{
        .{ .app_id = 1234, .dlcs = .{
            .{ .id = 1235, .name = "Soundtrack \"OST\"" },
        } },
    },
    .extra_inventory_items = .{ 101, 102 },
}
"#;

    #[test]
    fn reads_edits_and_round_trips() {
        let mut config = Config::parse(EXAMPLE).unwrap();
        assert!(!config.logging());
        assert!(config.inventory());
        assert_eq!(config.locked(), BTreeSet::from([247295]));
        assert_eq!(
            config.extra_dlcs(1234),
            [Dlc {
                id: 1235,
                name: "Soundtrack \"OST\"".into()
            }]
        );

        config.set_locked(&BTreeSet::from([7, 8]));
        config.set_logging(true);
        let again = Config::parse(&config.render()).unwrap();
        assert_eq!(again, config);
        assert_eq!(again.locked(), BTreeSet::from([7, 8]));
        // The `.original` override set by hand stays.
        assert!(again.render().contains(".{ .id = 5, .status = .original }"));
        assert!(
            again
                .render()
                .contains(".extra_inventory_items = .{\n        101,")
        );
    }

    #[test]
    fn defaults_mean_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.set_locked(&BTreeSet::new());
        config.set_extra_dlcs(10, &[]);
        assert!(config.is_default());
        write(dir.path(), &config).unwrap();
        assert!(!dir.path().join(FILE_NAME).exists());

        config.set_locked(&BTreeSet::from([11]));
        write(dir.path(), &config).unwrap();
        assert_eq!(read(dir.path()).unwrap().locked(), BTreeSet::from([11]));
    }

    #[test]
    fn carries_over_a_v4_config() {
        let config = Config::from_old_json(
            r#"{"logging": true, "override_dlc_status": {"10": "locked", "11": "unlocked"}}"#,
        )
        .unwrap();
        assert!(config.logging());
        assert_eq!(config.locked(), BTreeSet::from([10]));
    }
}

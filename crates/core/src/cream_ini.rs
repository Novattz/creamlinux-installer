//! The `[dlc]` section of CreamLinux's cream_api.ini: `id = name` per DLC, `#` in front when off.

use std::{fs, path::Path};

use crate::dlc::Dlc;

pub const FILE_NAME: &str = "cream_api.ini";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub dlc: Dlc,
    pub enabled: bool,
}

pub fn read(game_dir: &Path) -> anyhow::Result<Vec<Entry>> {
    Ok(parse(&fs::read_to_string(game_dir.join(FILE_NAME))?))
}

/// The whole file. DLCs that are off stay listed, commented out.
pub fn render(app_id: u32, entries: &[Entry]) -> String {
    let mut text = format!(
        "APPID = {app_id}\n[config]\nissubscribedapp_on_false_use_real = true\n[methods]\ndisable_steamapps_issubscribedapp = false\n[dlc]\n"
    );
    for entry in entries {
        let off = if entry.enabled { "" } else { "# " };
        text.push_str(&format!("{off}{} = {}\n", entry.dlc.id, entry.dlc.name));
    }
    text
}

pub fn write(game_dir: &Path, app_id: u32, entries: &[Entry]) -> anyhow::Result<()> {
    fs::write(game_dir.join(FILE_NAME), render(app_id, entries))?;
    Ok(())
}

pub fn parse(text: &str) -> Vec<Entry> {
    let mut in_dlc = false;
    let mut entries = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            in_dlc = line.eq_ignore_ascii_case("[dlc]");
            continue;
        }
        if !in_dlc || line.is_empty() || line.starts_with(';') {
            continue;
        }
        let (enabled, line) = match line.strip_prefix('#') {
            Some(rest) => (false, rest.trim()),
            None => (true, line),
        };
        let Some((id, name)) = line.split_once('=') else {
            continue;
        };
        let Ok(id) = id.trim().parse() else {
            continue;
        };
        entries.push(Entry {
            dlc: Dlc {
                id,
                name: name.trim().trim_matches('"').to_string(),
            },
            enabled,
        });
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_on_and_off_entries_from_the_dlc_section_only() {
        let text = "[config]\nissubscribedapp_on_false_use_real = true\n\n[dlc]\n; comment\n100 = First\n# 200 = \"Second\"\nnot a dlc\n\n[extra]\n300 = Elsewhere\n";
        let entries = parse(text);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].dlc.id, 100);
        assert!(entries[0].enabled);
        assert_eq!(entries[1].dlc.name, "Second");
        assert!(!entries[1].enabled);
    }

    #[test]
    fn render_reads_back() {
        let entries = parse("[dlc]\n1 = One\n# 2 = Two\n");
        assert_eq!(parse(&render(10, &entries)), entries);
    }
}

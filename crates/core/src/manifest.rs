//! `creamlinux.json`, written into each game folder. Other versions of the app read it, keep the
//! field names.

use std::{fs, io, path::Path};

use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "creamlinux.json";

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct GameManifest {
    pub smokeapi_version: Option<String>,
    pub creamlinux_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smokeapi_hook: Option<SmokeHook>,
    /// Smoke's Linux hook mode: the libraries put in the game folder for `LD_PRELOAD`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smoke_preload: Option<Vec<String>>,
}

/// A SmokeAPI hook mode install leaves no backups, so this is the only record of its files.
/// Paths are relative to the game folder.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SmokeHook {
    pub exe: String,
    pub smoke_file: String,
    pub proxy_file: Option<String>,
    pub override_dll: String,
    pub is_64bit: bool,
    #[serde(default)]
    pub proxy_choice: ProxyChoice,
    /// The game's own DLL a manual pick replaced, renamed to `<dll>.creamlinux-orig`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_backup: Option<String>,
}

/// Which DLL hook mode stands in for: picked from the exe's imports, or by hand.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(tag = "mode", content = "dll", rename_all = "snake_case")]
pub enum ProxyChoice {
    #[default]
    Auto,
    /// A lowercase file name like `winhttp.dll`.
    Manual(String),
}

/// A missing file is an empty manifest, not an error.
pub fn read(game_dir: &Path) -> anyhow::Result<GameManifest> {
    match fs::read_to_string(game_dir.join(FILE_NAME)) {
        Ok(text) => Ok(serde_json::from_str(&text)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(GameManifest::default()),
        Err(error) => Err(error.into()),
    }
}

/// Writes the manifest, or deletes the file once nothing is recorded in it.
pub fn write(game_dir: &Path, manifest: &GameManifest) -> anyhow::Result<()> {
    let path = game_dir.join(FILE_NAME);
    if manifest.smokeapi_version.is_none() && manifest.creamlinux_version.is_none() {
        match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => return Ok(()),
        }
    }
    fs::write(path, serde_json::to_string_pretty(manifest)?)?;
    Ok(())
}

pub fn update(game_dir: &Path, change: impl FnOnce(&mut GameManifest)) -> anyhow::Result<()> {
    let mut manifest = read(game_dir)?;
    change(&mut manifest);
    write(game_dir, &manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_entries_from_v1_and_from_pr_157_read() {
        let v1 = r#"{"exe":"Game.exe","smoke_file":"version.dll","proxy_file":null,"override_dll":"version.dll","is_64bit":true}"#;
        let hook: SmokeHook = serde_json::from_str(v1).unwrap();
        assert_eq!(hook.proxy_choice, ProxyChoice::Auto);
        assert_eq!(hook.proxy_backup, None);

        let pr = r#"{"exe":"bin/Game.exe","smoke_file":"bin/smoke_api64.dll","proxy_file":"bin/winhttp.dll","override_dll":"winhttp.dll","is_64bit":true,"proxy_choice":{"mode":"manual","dll":"winhttp.dll"},"proxy_backup":"bin/winhttp.dll.creamlinux-orig"}"#;
        let hook: SmokeHook = serde_json::from_str(pr).unwrap();
        assert_eq!(hook.proxy_choice, ProxyChoice::Manual("winhttp.dll".into()));
        let written = serde_json::to_value(&hook).unwrap();
        assert_eq!(
            written,
            serde_json::from_str::<serde_json::Value>(pr).unwrap()
        );
    }
}

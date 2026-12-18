//! The app's own settings in ~/.config/creamlinux/config.json. Other versions of the app share
//! the file, so the field names stay and unknown fields are kept.

use std::{collections::BTreeMap, fs, io, path::PathBuf};

use creamlinux_core::manifest::ProxyChoice;
use serde::{Deserialize, Serialize};

const FILE_NAME: &str = "config.json";

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// True until the first run page was seen.
    pub show_disclaimer: bool,
    pub reporting_opted_in: bool,
    pub reporting_has_seen_prompt: bool,
    /// Library folders Steam's own config doesn't list.
    pub custom_steam_paths: Vec<String>,
    /// Hook mode DLLs picked by hand, by app id, so a reinstall picks the same.
    pub hook_proxy_prefs: BTreeMap<String, String>,
    pub icon_style: IconStyle,
    /// Fields a newer version wrote, kept so saving here doesn't drop them.
    #[serde(flatten)]
    other: serde_json::Map<String, serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            show_disclaimer: true,
            reporting_opted_in: false,
            reporting_has_seen_prompt: false,
            custom_steam_paths: Vec::new(),
            hook_proxy_prefs: BTreeMap::new(),
            icon_style: IconStyle::default(),
            other: serde_json::Map::new(),
        }
    }
}

/// Which look icons have. Without the Pro icons every style shows the same free set.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum IconStyle {
    Stroke,
    #[default]
    Solid,
    Duotone,
}

impl IconStyle {
    pub const ALL: [IconStyle; 3] = [IconStyle::Solid, IconStyle::Stroke, IconStyle::Duotone];

    pub fn value(self) -> &'static str {
        match self {
            IconStyle::Stroke => "stroke",
            IconStyle::Solid => "solid",
            IconStyle::Duotone => "duotone",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            IconStyle::Stroke => "Outline",
            IconStyle::Solid => "Solid",
            IconStyle::Duotone => "Duotone",
        }
    }

    pub fn variant(self) -> piece_native::IconVariant {
        match self {
            IconStyle::Stroke => piece_native::IconVariant::Stroke,
            IconStyle::Solid => piece_native::IconVariant::Solid,
            IconStyle::Duotone => piece_native::IconVariant::Duotone,
        }
    }
}

impl Settings {
    pub fn custom_libraries(&self) -> Vec<PathBuf> {
        self.custom_steam_paths.iter().map(PathBuf::from).collect()
    }

    pub fn proxy_pref(&self, app_id: u32) -> ProxyChoice {
        self.hook_proxy_prefs
            .get(&app_id.to_string())
            .map_or(ProxyChoice::Auto, |dll| ProxyChoice::Manual(dll.clone()))
    }

    pub fn remember_proxy(&mut self, app_id: u32, choice: &ProxyChoice) {
        match choice {
            ProxyChoice::Auto => self.hook_proxy_prefs.remove(&app_id.to_string()),
            ProxyChoice::Manual(dll) => self
                .hook_proxy_prefs
                .insert(app_id.to_string(), dll.clone()),
        };
    }
}

fn path() -> Option<PathBuf> {
    Some(crate::paths::config_dir()?.join(FILE_NAME))
}

/// The saved settings. A missing or broken file means the defaults, so the first run page shows.
pub fn load() -> Settings {
    let Some(path) = path() else {
        return Settings::default();
    };
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
            log::warn!("can't read {}: {error}", path.display());
            Settings::default()
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Settings::default(),
        Err(error) => {
            log::warn!("can't read {}: {error}", path.display());
            Settings::default()
        }
    }
}

pub fn save(settings: &Settings) -> anyhow::Result<()> {
    let path = path().ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(&path, serde_json::to_string_pretty(settings)?)?;
    Ok(())
}

/// What "Clear" in the settings deletes: downloads and DLC lists, which come back on demand. The
/// reporting salt and the log in the same folder stay.
const CACHE_ENTRIES: &[&str] = &[
    "creamlinux",
    "smokeapi",
    "koaloader",
    "screamapi",
    "dlc",
    "versions.json",
];

pub fn cache_size() -> u64 {
    let Some(cache) = crate::paths::cache_dir() else {
        return 0;
    };
    CACHE_ENTRIES
        .iter()
        .map(|entry| size_of(&cache.join(entry)))
        .sum()
}

fn size_of(path: &std::path::Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| size_of(&entry.path()))
        .sum()
}

pub fn clear_cache() -> anyhow::Result<()> {
    let cache = crate::paths::cache_dir().ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
    for entry in CACHE_ENTRIES {
        let path = cache.join(entry);
        let result = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        match result {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    Ok(())
}

/// Deletes the random salt behind the reporting hash, so a later opt-in can't be linked to
/// earlier reports.
pub fn forget_reporting_id() {
    if let Some(cache) = crate::paths::cache_dir()
        && let Err(error) = fs::remove_file(cache.join("salt"))
        && error.kind() != io::ErrorKind::NotFound
    {
        log::warn!("can't delete the reporting salt: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_v1_and_keeps_unknown_fields() {
        let text = r#"{"show_disclaimer": false, "reporting_opted_in": true, "reporting_has_seen_prompt": true, "custom_steam_paths": ["/games"], "later": 1}"#;
        let settings: Settings = serde_json::from_str(text).unwrap();
        assert!(!settings.show_disclaimer);
        assert_eq!(settings.custom_libraries(), [PathBuf::from("/games")]);
        let again = serde_json::to_string(&settings).unwrap();
        assert!(again.contains("\"later\":1"));
        // A file from before a field existed gets that field's default.
        let old: Settings = serde_json::from_str(r#"{"show_disclaimer": false}"#).unwrap();
        assert!(!old.reporting_opted_in);
    }
}

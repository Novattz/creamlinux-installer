//! Epic games installed through Heroic, read from its Legendary config.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::Deserialize;

use crate::{
    art::Art,
    game::{Game, Runtime, Store},
    inspect,
};

/// Native Heroic and Flatpak Heroic. The Flatpak keeps its config inside its sandbox, even though
/// the games themselves live on normal host paths.
pub fn legendary_dir(home: &Path) -> Option<PathBuf> {
    [
        ".config/heroic",
        ".var/app/com.heroicgameslauncher.hgl/config/heroic",
    ]
    .iter()
    .map(|relative| home.join(relative).join("legendaryConfig/legendary"))
    .find(|dir| dir.is_dir())
}

#[derive(Deserialize)]
struct InstalledEntry {
    title: String,
    install_path: PathBuf,
    #[serde(default)]
    is_dlc: bool,
    #[serde(default)]
    platform: String,
}

pub fn scan(legendary_dir: &Path) -> Vec<Game> {
    let installed_path = legendary_dir.join("installed.json");
    let installed: serde_json::Map<String, serde_json::Value> =
        match fs::read_to_string(&installed_path)
            .map_err(anyhow::Error::from)
            .and_then(|text| Ok(serde_json::from_str(&text)?))
        {
            Ok(installed) => installed,
            Err(error) => {
                log::warn!("can't read {}: {error:#}", installed_path.display());
                return Vec::new();
            }
        };

    let mut games = Vec::new();
    for (app_name, value) in installed {
        let entry: InstalledEntry = match serde_json::from_value(value) {
            Ok(entry) => entry,
            Err(error) => {
                log::warn!("skipping Epic entry {app_name}: {error}");
                continue;
            }
        };
        if entry.is_dlc {
            continue;
        }
        if !entry.install_path.is_dir() {
            log::warn!(
                "{} has no folder at {}",
                entry.title,
                entry.install_path.display()
            );
            continue;
        }
        let inspection = inspect::inspect(&entry.install_path);
        let art = Art {
            url: box_art(legendary_dir, &app_name),
            ..Art::default()
        };
        games.push(Game {
            store: Store::Epic { app_name },
            title: entry.title,
            runtime: if entry.platform.eq_ignore_ascii_case("linux") {
                Runtime::Native
            } else {
                Runtime::Proton
            },
            path: entry.install_path,
            api_files: inspection.api_files,
            installed: inspection.installed,
            art,
        });
    }
    games.sort_by_key(|game| game.title.to_lowercase());
    games
}

/// Reads the top level keyImages only, the DLC list in the same file has its own.
fn box_art(legendary_dir: &Path, app_name: &str) -> Option<String> {
    let text = fs::read_to_string(
        legendary_dir
            .join("metadata")
            .join(format!("{app_name}.json")),
    )
    .ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let images = value.pointer("/metadata/keyImages")?.as_array()?;
    ["DieselGameBoxTall", "DieselGameBox", "DieselGameBoxLogo"]
        .iter()
        .find_map(|wanted| {
            images.iter().find_map(|image| {
                (image.get("type")?.as_str()? == *wanted)
                    .then(|| image.get("url")?.as_str().map(str::to_owned))
                    .flatten()
            })
        })
}

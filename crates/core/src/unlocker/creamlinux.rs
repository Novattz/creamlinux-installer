//! CreamLinux for native games: its files next to the game, cream_api.ini listing the DLCs, and
//! a Steam launch option that starts the game through cream.sh.

use std::path::Path;

use crate::{
    cream_ini::{self, Entry},
    manifest,
};

use super::{copy, make_executable, remove_if_present};

pub const LAUNCH_OPTION: &str = "sh ./cream.sh %command%";
const BINARIES: &[&str] = &["cream.sh", "lib32Creamlinux.so", "lib64Creamlinux.so"];

pub fn install(
    game_dir: &Path,
    files: &Path,
    version: &str,
    app_id: u32,
    dlcs: &[Entry],
) -> anyhow::Result<()> {
    copy_binaries(game_dir, files)?;
    cream_ini::write(game_dir, app_id, dlcs)?;
    manifest::update(game_dir, |m| {
        m.creamlinux_version = Some(version.to_string())
    })
}

/// New binaries, the DLC list stays as it is.
pub fn update(game_dir: &Path, files: &Path, version: &str) -> anyhow::Result<()> {
    copy_binaries(game_dir, files)?;
    manifest::update(game_dir, |m| {
        m.creamlinux_version = Some(version.to_string())
    })
}

pub fn remove(game_dir: &Path) -> anyhow::Result<()> {
    for file in BINARIES.iter().chain([&cream_ini::FILE_NAME]) {
        remove_if_present(&game_dir.join(file))?;
    }
    manifest::update(game_dir, |m| m.creamlinux_version = None)
}

fn copy_binaries(game_dir: &Path, files: &Path) -> anyhow::Result<()> {
    for file in BINARIES {
        copy(&files.join(file), &game_dir.join(file))?;
    }
    make_executable(&game_dir.join("cream.sh"))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{dlc::Dlc, game::Unlocker, inspect};

    #[test]
    fn install_update_remove() {
        let cache = tempfile::tempdir().unwrap();
        for file in BINARIES {
            fs::write(cache.path().join(file), file.as_bytes()).unwrap();
        }
        let game = tempfile::tempdir().unwrap();
        fs::write(game.path().join("game.x86_64"), b"\x7FELF").unwrap();
        let dlcs = vec![Entry {
            dlc: Dlc {
                id: 5,
                name: "Five".into(),
            },
            enabled: false,
        }];

        install(game.path(), cache.path(), "1.0", 7, &dlcs).unwrap();
        let found = inspect::inspect(game.path());
        assert_eq!(found.installed[0].unlocker, Unlocker::CreamLinux);
        assert_eq!(found.installed[0].version.as_deref(), Some("1.0"));
        assert_eq!(cream_ini::read(game.path()).unwrap(), dlcs);

        update(game.path(), cache.path(), "2.0").unwrap();
        assert_eq!(cream_ini::read(game.path()).unwrap(), dlcs);
        assert_eq!(
            manifest::read(game.path())
                .unwrap()
                .creamlinux_version
                .as_deref(),
            Some("2.0")
        );

        remove(game.path()).unwrap();
        assert!(inspect::inspect(game.path()).installed.is_empty());
        assert!(!game.path().join(manifest::FILE_NAME).exists());
        assert!(game.path().join("game.x86_64").exists());
    }
}

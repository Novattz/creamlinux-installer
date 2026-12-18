use std::path::PathBuf;

use creamlinux_core::{Game, epic, steam};

/// What one scan found. Blocking, run it off the UI thread.
pub struct Scan {
    pub games: Vec<Game>,
    /// The Steam library folders that were scanned.
    pub folders: Vec<PathBuf>,
}

/// `custom` are library folders from the settings, on top of the ones Steam lists.
pub fn scan(custom: &[PathBuf]) -> Scan {
    let Some(home) = crate::paths::home() else {
        log::error!("HOME is not set, nothing to scan");
        return Scan {
            games: Vec::new(),
            folders: Vec::new(),
        };
    };
    let roots = steam::install_roots(&home);
    let libraries = steam::libraries(&roots, custom);
    let mut games = steam::scan(&libraries, &roots);
    if let Some(dir) = epic::legendary_dir(&home) {
        games.extend(epic::scan(&dir));
    }
    games.sort_by_key(|game| game.title.to_lowercase());
    Scan {
        games,
        folders: libraries,
    }
}

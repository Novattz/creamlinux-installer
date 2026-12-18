//! Finding Steam libraries and the games installed in them.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use anyhow::{Context, bail};

use crate::{
    art,
    game::{Game, Store},
    inspect, vdf,
};

/// Where Steam itself may be installed. Native, the ~/.steam symlinks, and Flatpak.
pub fn install_roots(home: &Path) -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = [
        ".steam/steam",
        ".steam/root",
        ".local/share/Steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
        ".var/app/com.valvesoftware.Steam/data/Steam",
    ]
    .iter()
    .map(|relative| home.join(relative))
    .collect();

    for registry in [".steam/registry.vdf", ".steam/steam/registry.vdf"] {
        let Some(root) = read_vdf(&home.join(registry)) else {
            continue;
        };
        let steam = root.path(&["Registry", "HKCU", "Software", "Valve", "Steam"]);
        if let Some(path) = steam.and_then(|steam| steam.str("SteamPath")) {
            candidates.push(PathBuf::from(path));
        }
    }

    unique_dirs(candidates)
}

/// Every steamapps folder: the ones in the install roots, the ones their libraryfolders.vdf lists,
/// and the ones the user added. A Steam Deck SD card is checked too.
pub fn libraries(install_roots: &[PathBuf], custom: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let roots = install_roots
        .iter()
        .chain(custom)
        .cloned()
        .chain([PathBuf::from("/run/media/mmcblk0p1")]);
    for root in roots {
        let steamapps = root.join("steamapps");
        if !steamapps.is_dir() {
            continue;
        }
        for listing in [
            steamapps.join("libraryfolders.vdf"),
            root.join("config/libraryfolders.vdf"),
        ] {
            let Some(listing) = read_vdf(&listing) else {
                continue;
            };
            let Some(folders) = listing.get("libraryfolders") else {
                continue;
            };
            for (_, folder) in folders.entries() {
                if let Some(path) = folder.str("path") {
                    found.push(Path::new(path).join("steamapps"));
                }
            }
        }
        found.push(steamapps);
    }
    unique_dirs(found)
}

/// Checks a folder the user picked and returns the library root, the folder holding `steamapps`.
pub fn normalize_library(path: &Path) -> anyhow::Result<PathBuf> {
    if !path.is_dir() {
        bail!("{} is not a folder", path.display());
    }
    if path.join("steamapps").is_dir() {
        return Ok(path.to_path_buf());
    }
    if path.file_name().is_some_and(|name| name == "steamapps")
        && let Some(parent) = path.parent()
    {
        return Ok(parent.to_path_buf());
    }
    bail!(
        "No Steam library at {} (expected a steamapps folder in it)",
        path.display()
    )
}

// Tools and runtimes Steam installs next to games. Nothing to unlock in them.
const SKIP_IDS: &[u32] = &[228980, 1070560, 1391110, 1628350, 1493710, 2180100];
const SKIP_NAMES: &[&str] = &[
    "steam linux runtime",
    "proton",
    "steamworks common",
    "redistributable",
    "dotnet",
    "vc redist",
];

// Scanning waits on the disk, not the CPU. Many walkers on one hard drive just make it seek
// back and forth, so each library gets a couple of its own.
const SCANNERS_PER_LIBRARY: usize = 2;

pub struct AppManifest {
    pub app_id: u32,
    pub name: String,
    pub install_dir: String,
}

pub fn read_app_manifest(path: &Path) -> anyhow::Result<AppManifest> {
    let text = fs::read_to_string(path)?;
    let root = vdf::parse(&text).context("not a valid vdf file")?;
    let state = root.get("AppState").context("no AppState")?;
    Ok(AppManifest {
        app_id: state.str("appid").context("no appid")?.parse()?,
        name: state.str("name").context("no name")?.to_string(),
        install_dir: state
            .str("installdir")
            .context("no installdir")?
            .to_string(),
    })
}

/// Scans every game in the given steamapps folders. `install_roots` is where the art cache lives.
pub fn scan(libraries: &[PathBuf], install_roots: &[PathBuf]) -> Vec<Game> {
    let per_library: Vec<(PathBuf, Vec<AppManifest>)> = libraries
        .iter()
        .map(|library| (library.clone(), library_manifests(library)))
        .collect();

    let cursors: Vec<AtomicUsize> = per_library.iter().map(|_| AtomicUsize::new(0)).collect();
    let games = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for ((library, manifests), next) in per_library.iter().zip(&cursors) {
            for _ in 0..SCANNERS_PER_LIBRARY {
                let games = &games;
                scope.spawn(move || {
                    while let Some(manifest) = manifests.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if let Some(game) = scan_game(library, manifest, install_roots) {
                            games.lock().unwrap_or_else(|e| e.into_inner()).push(game);
                        }
                    }
                });
            }
        }
    });

    let mut games = games.into_inner().unwrap_or_else(|e| e.into_inner());
    // The same game can be listed twice when two library paths point at one folder.
    let mut seen = HashSet::new();
    games.retain(|game| seen.insert(game.store.clone()));
    games.sort_by_key(|game| game.title.to_lowercase());
    games
}

fn library_manifests(library: &Path) -> Vec<AppManifest> {
    let Ok(entries) = fs::read_dir(library) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("appmanifest_") && name.ends_with(".acf"))
        })
        .filter_map(|path| match read_app_manifest(&path) {
            Ok(manifest) => Some(manifest),
            Err(error) => {
                log::warn!("skipping {}: {error:#}", path.display());
                None
            }
        })
        .filter(|manifest| {
            let name = manifest.name.to_lowercase();
            !SKIP_IDS.contains(&manifest.app_id)
                && !SKIP_NAMES.iter().any(|skip| name.contains(skip))
        })
        .collect()
}

fn scan_game(library: &Path, manifest: &AppManifest, install_roots: &[PathBuf]) -> Option<Game> {
    let path = library.join("common").join(&manifest.install_dir);
    if !path.is_dir() {
        log::warn!("{} has no folder at {}", manifest.name, path.display());
        return None;
    }
    let inspection = inspect::inspect(&path);
    Some(Game {
        store: Store::Steam {
            app_id: manifest.app_id,
        },
        title: manifest.name.clone(),
        path,
        runtime: inspection.runtime,
        api_files: inspection.api_files,
        installed: inspection.installed,
        art: art::steam(install_roots, manifest.app_id),
    })
}

fn read_vdf(path: &Path) -> Option<vdf::Vdf> {
    vdf::parse(&fs::read_to_string(path).ok()?)
}

/// ~/.steam/steam and ~/.steam/root usually link to the same folder, so compare real paths.
fn unique_dirs(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    paths
        .into_iter()
        .filter(|path| path.is_dir())
        .map(|path| fs::canonicalize(&path).unwrap_or(path))
        .filter(|path| seen.insert(path.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_accepts_folder_containing_steamapps() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("steamapps")).unwrap();
        assert_eq!(normalize_library(dir.path()).unwrap(), dir.path());
    }

    #[test]
    fn normalize_accepts_steamapps_itself() {
        let dir = tempfile::tempdir().unwrap();
        let steamapps = dir.path().join("steamapps");
        fs::create_dir(&steamapps).unwrap();
        assert_eq!(normalize_library(&steamapps).unwrap(), dir.path());
    }

    #[test]
    fn normalize_rejects_other_folders() {
        let dir = tempfile::tempdir().unwrap();
        assert!(normalize_library(dir.path()).is_err());
        assert!(normalize_library(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn libraries_follow_libraryfolders_vdf() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Steam");
        let other = dir.path().join("Other");
        fs::create_dir_all(root.join("steamapps")).unwrap();
        fs::create_dir_all(other.join("steamapps")).unwrap();
        fs::write(
            root.join("steamapps/libraryfolders.vdf"),
            format!(
                "\"libraryfolders\" {{ \"0\" {{ \"path\" \"{}\" }} \"1\" {{ \"path\" \"{}\" }} \"2\" {{ \"path\" \"/nope\" }} }}",
                root.display(),
                other.display()
            ),
        )
        .unwrap();

        let found = libraries(std::slice::from_ref(&root), &[]);
        assert_eq!(found.len(), 2);
        assert!(found.contains(&fs::canonicalize(other.join("steamapps")).unwrap()));
    }
}

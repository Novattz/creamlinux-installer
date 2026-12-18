//! Steam keeps every library image on disk in appcache/librarycache/<appid>/, so nothing is downloaded.

use std::{fs, path::Path, path::PathBuf};

#[derive(Debug, Clone, Default)]
pub struct Art {
    /// Portrait cover, 600x900.
    pub capsule: Option<PathBuf>,
    pub header: Option<PathBuf>,
    pub hero: Option<PathBuf>,
    pub hero_blur: Option<PathBuf>,
    pub logo: Option<PathBuf>,
    pub icon: Option<PathBuf>,
    /// Epic games only have art online, from Heroic's metadata.
    pub url: Option<String>,
}

/// Older caches keep the files flat in the app folder, newer ones put each in a hashed subfolder.
pub fn steam(steam_roots: &[PathBuf], app_id: u32) -> Art {
    let mut art = Art::default();
    for root in steam_roots {
        let dir = root.join("appcache/librarycache").join(app_id.to_string());
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                for inner in fs::read_dir(&path).into_iter().flatten().flatten() {
                    assign(&mut art, inner.path());
                }
            } else if is_icon(&path) {
                art.icon.get_or_insert(path);
            } else {
                assign(&mut art, path);
            }
        }
        if art.capsule.is_some() || art.header.is_some() {
            break;
        }
    }
    art
}

fn assign(art: &mut Art, path: PathBuf) {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let slot = match name {
        "library_600x900.jpg" | "library_capsule.jpg" => &mut art.capsule,
        "header.jpg" | "library_header.jpg" => &mut art.header,
        "library_hero.jpg" => &mut art.hero,
        "library_hero_blur.jpg" => &mut art.hero_blur,
        "logo.png" => &mut art.logo,
        _ => return,
    };
    slot.get_or_insert(path);
}

/// The icon has no fixed name, it's the only file named by a 40 character hash.
fn is_icon(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "jpg")
        && path
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

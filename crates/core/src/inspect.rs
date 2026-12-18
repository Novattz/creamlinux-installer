//! One walk over a game folder: is it a Linux or a Windows build, where are the files an unlocker replaces,
//! and which unlockers already left files behind.

use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

use walkdir::WalkDir;

use crate::{
    game::{Installed, Runtime, Unlocker},
    manifest,
};

#[derive(Debug)]
pub struct Inspection {
    pub runtime: Runtime,
    pub api_files: Vec<PathBuf>,
    pub installed: Vec<Installed>,
}

// Big asset folders never hold binaries, and walking them is what makes a scan slow on a hard drive.
const SKIP_DIRS: &[&str] = &[
    "videos",
    "video",
    "movies",
    "movie",
    "sound",
    "sounds",
    "audio",
    "textures",
    "music",
    "localization",
    "shaders",
    "logs",
];
const MAX_DEPTH: usize = 8;
const WINDOWS_EXTENSIONS: &[&str] = &["exe", "bat", "cmd", "msi"];
const LINUX_EXTENSIONS: &[&str] = &["so", "bin", "sh", "x86", "x86_64"];
// Windows files that ship with native games too, so they say nothing about the build.
const INSTALLER_PATTERNS: &[&str] = &[
    "setup",
    "install",
    "launcher",
    "uninstall",
    "redist",
    "vcredist",
    "directx",
    "_commonredist",
    "dotnet",
    "physx",
];

#[derive(Default)]
struct Evidence {
    libsteam_api: bool,
    linux_steam_lib: bool,
    linux_binaries: usize,
    windows_exes: usize,
    root_exe: bool,
    smoke_backup: bool,
    scream_backup: bool,
    koaloader_config: bool,
}

pub fn inspect(game_dir: &Path) -> Inspection {
    let mut evidence = Evidence::default();
    let mut api_files = Vec::new();

    let walk = WalkDir::new(game_dir)
        .max_depth(MAX_DEPTH)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            !entry.file_type().is_dir()
                || !SKIP_DIRS.contains(&entry.file_name().to_string_lossy().to_lowercase().as_str())
        })
        .filter_map(Result::ok);

    for entry in walk {
        let path = entry.path();
        // The walk already knows the type, only symlinks need a stat.
        let file_type = entry.file_type();
        if !(file_type.is_file() || (file_type.is_symlink() && path.is_file())) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let extension = path
            .extension()
            .map(|ext| ext.to_string_lossy().to_lowercase());

        if name == "libsteam_api_o.so"
            || (name.starts_with("steam_api") && name.ends_with("_o.dll"))
        {
            evidence.smoke_backup = true;
        }
        if name.starts_with("eossdk-win") && name.ends_with("_o.dll") {
            evidence.scream_backup = true;
        }
        if name == "koaloader.config.json" {
            evidence.koaloader_config = true;
        }
        if name == "libsteam_api.so" {
            evidence.libsteam_api = true;
        }
        if name.starts_with("lib") && name.contains("steam") && name.ends_with(".so") {
            evidence.linux_steam_lib = true;
        }
        if (name == "steam_api.dll" || name == "steam_api64.dll")
            && let Ok(relative) = path.strip_prefix(game_dir)
        {
            api_files.push(relative.to_path_buf());
        }

        match extension.as_deref() {
            Some(ext) if WINDOWS_EXTENSIONS.contains(&ext) => {
                if !INSTALLER_PATTERNS.iter().any(|p| name.contains(p)) {
                    evidence.windows_exes += 1;
                    if path.parent() == Some(game_dir) {
                        evidence.root_exe = true;
                    }
                }
            }
            Some(ext) if LINUX_EXTENSIONS.contains(&ext) => evidence.linux_binaries += 1,
            Some(_) => {}
            None => {
                if is_executable(path) && is_elf(path) {
                    evidence.linux_binaries += 1;
                }
            }
        }
    }

    api_files.sort();
    let runtime = runtime(&evidence, !api_files.is_empty());
    Inspection {
        runtime,
        api_files,
        installed: installed(game_dir, &evidence),
    }
}

/// Ordered from the strongest hint to the weakest. No binaries at all counts as Proton.
fn runtime(evidence: &Evidence, has_api_dll: bool) -> Runtime {
    let linux = evidence.linux_binaries > 0;
    if evidence.libsteam_api || evidence.linux_steam_lib {
        Runtime::Native
    } else if has_api_dll {
        Runtime::Proton
    } else if linux
        && !evidence.root_exe
        && (evidence.linux_binaries >= 3 || evidence.windows_exes <= 2)
    {
        Runtime::Native
    } else {
        Runtime::Proton
    }
}

fn installed(game_dir: &Path, evidence: &Evidence) -> Vec<Installed> {
    let manifest = match manifest::read(game_dir) {
        Ok(manifest) => manifest,
        Err(error) => {
            log::warn!(
                "unreadable {} in {}: {error:#}",
                manifest::FILE_NAME,
                game_dir.display()
            );
            Default::default()
        }
    };
    let mut found = Vec::new();

    let cream_files = ["cream.sh", "cream_api.ini", "cream_api.so"];
    if cream_files.iter().any(|file| game_dir.join(file).exists()) {
        found.push(Installed {
            unlocker: Unlocker::CreamLinux,
            version: manifest.creamlinux_version.clone(),
            launch_option: Some(crate::unlocker::creamlinux::LAUNCH_OPTION.to_string()),
        });
    }
    if evidence.smoke_backup || manifest.smokeapi_hook.is_some() || manifest.smoke_preload.is_some()
    {
        let launch_option = match (&manifest.smokeapi_hook, &manifest.smoke_preload) {
            (Some(hook), _) => Some(crate::unlocker::smoke::wine_override(hook)),
            (None, Some(_)) => Some(crate::unlocker::smoke::PRELOAD_OPTION.to_string()),
            (None, None) => None,
        };
        found.push(Installed {
            unlocker: Unlocker::Smoke,
            version: manifest.smokeapi_version.clone(),
            launch_option,
        });
    }
    if evidence.scream_backup {
        found.push(Installed {
            unlocker: Unlocker::ScreamApi,
            version: None,
            launch_option: None,
        });
    }
    // A SmokeAPI hook install can use Koaloader as its loader, that's part of SmokeAPI then.
    if evidence.koaloader_config && manifest.smokeapi_hook.is_none() {
        found.push(Installed {
            unlocker: Unlocker::Koaloader,
            version: None,
            launch_option: None,
        });
    }
    found
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
}

fn is_elf(path: &Path) -> bool {
    let mut magic = [0u8; 4];
    File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .is_ok()
        && &magic == b"\x7FELF"
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn finds_api_files_and_smokeapi_backups() {
        let dir = tempfile::tempdir().unwrap();
        let plugins = dir.path().join("Game_Data/Plugins/x86_64");
        fs::create_dir_all(&plugins).unwrap();
        fs::write(plugins.join("steam_api64.dll"), b"x").unwrap();

        let found = inspect(dir.path());
        assert_eq!(
            found.api_files,
            vec![PathBuf::from("Game_Data/Plugins/x86_64/steam_api64.dll")]
        );
        assert_eq!(found.runtime, Runtime::Proton);
        assert!(found.installed.is_empty());

        fs::write(plugins.join("steam_api64_o.dll"), b"x").unwrap();
        let found = inspect(dir.path());
        assert_eq!(found.api_files.len(), 1);
        assert_eq!(found.installed[0].unlocker, Unlocker::Smoke);
    }

    #[test]
    fn native_backup_and_cream_with_version() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("libsteam_api.so"), b"x").unwrap();
        fs::write(dir.path().join("cream.sh"), b"x").unwrap();
        fs::write(
            dir.path().join(manifest::FILE_NAME),
            r#"{"smokeapi_version":null,"creamlinux_version":"v1.3.5"}"#,
        )
        .unwrap();

        let found = inspect(dir.path());
        assert_eq!(found.runtime, Runtime::Native);
        assert_eq!(
            found.installed,
            vec![Installed {
                unlocker: Unlocker::CreamLinux,
                version: Some("v1.3.5".into()),
                launch_option: Some(crate::unlocker::creamlinux::LAUNCH_OPTION.into())
            }]
        );
    }

    #[test]
    fn follows_file_symlinks_only() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        fs::write(real.join("target.dll"), b"x").unwrap();
        std::os::unix::fs::symlink(real.join("target.dll"), dir.path().join("steam_api64.dll"))
            .unwrap();
        std::os::unix::fs::symlink(&real, dir.path().join("steam_api.dll")).unwrap();

        assert_eq!(
            inspect(dir.path()).api_files,
            vec![PathBuf::from("steam_api64.dll")]
        );
    }
}

//! Puts a desktop entry and icon in ~/.local/share, pointing at the running binary, so the app
//! shows up in launchers after the first run. Packaged installs bring their own and are skipped.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use crate::brand;

const ICON: &[u8] = include_bytes!("../../packaging/creamlinux.png");

pub fn install() {
    // A dev build would point the launcher at target/debug.
    if cfg!(debug_assertions) {
        return;
    }
    if let Err(error) = try_install() {
        log::warn!("can't add the desktop entry: {error:#}");
    }
}

fn try_install() -> anyhow::Result<()> {
    let exe = env::current_exe()?.canonicalize()?;
    if exe.starts_with("/nix/store") || packaged_entry_exists() {
        return Ok(());
    }
    let data = data_home().ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
    write_if_changed(
        &data.join(format!("icons/hicolor/256x256/apps/{}.png", brand::BINARY)),
        ICON,
    )?;
    let entry = data.join(format!("applications/{}.desktop", brand::APP_ID));
    if write_if_changed(&entry, entry_text(&exe).as_bytes())? {
        log::info!("desktop entry written to {}", entry.display());
    }
    Ok(())
}

fn data_home() -> Option<PathBuf> {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| crate::paths::home().map(|home| home.join(".local/share")))
}

/// An entry under a system data folder, from a distro package or Flatpak.
fn packaged_entry_exists() -> bool {
    let dirs = env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    dirs.split(':').filter(|dir| !dir.is_empty()).any(|dir| {
        Path::new(dir)
            .join(format!("applications/{}.desktop", brand::APP_ID))
            .exists()
    })
}

fn write_if_changed(path: &Path, contents: &[u8]) -> anyhow::Result<bool> {
    if fs::read(path).is_ok_and(|old| old == contents) {
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, contents)?;
    Ok(true)
}

fn entry_text(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={name}\n\
         Comment=Install DLC unlockers into Steam games\n\
         Exec={exec}\n\
         Icon={icon}\n\
         Terminal=false\n\
         Categories=Game;Utility;\n\
         StartupWMClass={app_id}\n",
        name = brand::NAME,
        exec = quote_exec(&exe.to_string_lossy()),
        icon = brand::BINARY,
        app_id = brand::APP_ID,
    )
}

/// The desktop entry spec's quoting: a path with spaces or special characters goes in double
/// quotes, with `"`, `` ` ``, `$` and `\` escaped by a backslash.
fn quote_exec(path: &str) -> String {
    let plain = path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c));
    if plain {
        return path.to_string();
    }
    let mut quoted = String::from("\"");
    for c in path.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_paths_are_quoted_when_needed() {
        assert_eq!(quote_exec("/opt/app/creamlinux"), "/opt/app/creamlinux");
        assert_eq!(quote_exec("/home/a b/$x\"y"), r#""/home/a b/\$x\"y""#);
    }

    #[test]
    fn rewrites_only_on_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b.desktop");
        assert!(write_if_changed(&path, b"one").unwrap());
        assert!(!write_if_changed(&path, b"one").unwrap());
        assert!(write_if_changed(&path, b"two").unwrap());
    }
}

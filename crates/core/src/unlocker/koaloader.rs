//! Koaloader, a DLL that stands in for a system DLL the game loads (version.dll and the like)
//! and loads an unlocker from the game's folder. Smoke's hook mode uses it when the game imports
//! nothing Smoke can stand in for itself.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::Context;

use crate::pe;

/// Every DLL Koaloader is built as, the common ones first.
pub const VARIANTS: &[&str] = &[
    "version.dll",
    "winmm.dll",
    "winhttp.dll",
    "iphlpapi.dll",
    "dinput8.dll",
    "d3d11.dll",
    "dxgi.dll",
    "d3d9.dll",
    "d3d10.dll",
    "dwmapi.dll",
    "hid.dll",
    "msimg32.dll",
    "mswsock.dll",
    "opengl32.dll",
    "profapi.dll",
    "propsys.dll",
    "textshaping.dll",
    "glu32.dll",
    "audioses.dll",
    "msasn1.dll",
    "wldp.dll",
    "xinput9_1_0.dll",
];

/// Proton swaps these for DXVK, a Koaloader copy would fight it.
pub const PROTON_SKIP: &[&str] = &["d3d9.dll", "d3d10.dll", "d3d11.dll", "dxgi.dll"];

pub const CONFIG: &str = "Koaloader.config.json";

pub struct Proxy {
    pub name: &'static str,
    /// Nothing in the folder imports it, so the game may never load it.
    pub fallback: bool,
}

/// The DLL Koaloader should be: one the exe imports, else one another PE file next to it
/// imports (`skip` aside), else version.dll (or the first one not excluded).
pub fn pick_proxy(exe: &Path, exclude: &[&str], skip: &[PathBuf]) -> Proxy {
    let allowed: Vec<&'static str> = VARIANTS
        .iter()
        .copied()
        .filter(|v| !exclude.contains(v))
        .collect();
    let own: HashSet<String> = pe::imports(exe).into_iter().collect();
    if let Some(name) = allowed.iter().find(|v| own.contains(**v)) {
        return Proxy {
            name,
            fallback: false,
        };
    }
    let siblings: HashSet<String> = exe
        .parent()
        .and_then(|dir| fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path != exe && !skip.contains(path) && is_pe_file(path))
        .flat_map(|path| pe::imports(&path))
        .collect();
    if let Some(name) = allowed.iter().find(|v| siblings.contains(**v)) {
        return Proxy {
            name,
            fallback: false,
        };
    }
    Proxy {
        name: allowed.first().copied().unwrap_or("version.dll"),
        fallback: true,
    }
}

fn is_pe_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    (ext == "exe" || ext == "dll") && pe::is_pe(path)
}

/// Where the cache keeps one build: `<files>/version-64/version.dll`.
pub fn build(files: &Path, proxy: &str, is_64bit: bool) -> PathBuf {
    let stem = proxy.trim_end_matches(".dll");
    let bits = if is_64bit { 64 } else { 32 };
    files.join(format!("{stem}-{bits}")).join(proxy)
}

/// Points Koaloader at the game's exe and has it load `module`, a file next to the exe.
/// Auto-loading only knows the old unlocker names, Smoke's `smoke64.dll` isn't one of them.
pub fn write_config(exe: &Path, module: &str) -> anyhow::Result<()> {
    let dir = exe.parent().context("the game exe has no folder")?;
    let name = exe.file_name().unwrap_or_default().to_string_lossy();
    let config = serde_json::json!({
        "logging": false,
        "enabled": true,
        "auto_load": false,
        "targets": [name],
        "modules": [{ "path": module, "required": true }]
    });
    fs::write(dir.join(CONFIG), serde_json::to_string_pretty(&config)?)
        .with_context(|| format!("can't write {CONFIG}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe::tests::fake_exe;

    #[test]
    fn picks_an_import_then_a_sibling_import_then_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Game.exe");

        fs::write(&exe, fake_exe(&["kernel32.dll", "winmm.dll"], 0x8664)).unwrap();
        let proxy = pick_proxy(&exe, &[], &[]);
        assert_eq!((proxy.name, proxy.fallback), ("winmm.dll", false));

        fs::write(&exe, fake_exe(&["d3d11.dll"], 0x8664)).unwrap();
        fs::write(
            dir.path().join("engine.dll"),
            fake_exe(&["hid.dll"], 0x8664),
        )
        .unwrap();
        let proxy = pick_proxy(&exe, PROTON_SKIP, &[]);
        let skipped = pick_proxy(&exe, PROTON_SKIP, &[dir.path().join("engine.dll")]);
        assert!(skipped.fallback);
        assert_eq!((proxy.name, proxy.fallback), ("hid.dll", false));

        fs::remove_file(dir.path().join("engine.dll")).unwrap();
        let proxy = pick_proxy(&exe, &["version.dll", "d3d11.dll"], &[]);
        assert_eq!((proxy.name, proxy.fallback), ("winmm.dll", true));
    }
}

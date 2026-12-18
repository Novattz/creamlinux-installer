//! Smoke, called SmokeAPI before v5. Three ways to install it:
//! - proxy: it replaces steam_api.dll, steam_api64.dll or libsteam_api.so, and the original is kept
//!   next to it with `_o` added, which is also how the install is recognized.
//! - hook in a Proton game: steam_api stays, Smoke goes next to the game exe as a DLL the exe
//!   imports, or Koaloader loads it.
//! - hook in a native game: the libraries go in the game folder and an `LD_PRELOAD` launch option
//!   loads them.
//!
//! v4 named its files smoke_api*, v5 smoke*. Installs of either are recognized and updated.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use walkdir::WalkDir;

use crate::{
    game::Runtime,
    manifest::{self, ProxyChoice, SmokeHook},
    smoke_config::{self, Config},
};

use super::{copy, koaloader, remove_if_present};

const MAX_DEPTH: usize = 8;

/// DLLs Smoke itself can stand in for, so Koaloader isn't needed when the exe imports one.
const SELF_HOOK: &[&str] = &["version.dll", "winhttp.dll", "winmm.dll"];

/// Both builds go in, the loader skips the one with the wrong bitness. The paths have to stay
/// relative: `LD_PRELOAD` splits at spaces and can't escape them.
pub const PRELOAD_OPTION: &str =
    r#"LD_PRELOAD="./libsmoke64.so:./libsmoke32.so:$LD_PRELOAD" %command%"#;
const PRELOAD_FILES: [&str; 2] = ["libsmoke64.so", "libsmoke32.so"];

fn dll(is_64bit: bool) -> &'static str {
    if is_64bit {
        "smoke64.dll"
    } else {
        "smoke32.dll"
    }
}

pub struct HookInstall {
    pub hook: SmokeHook,
    /// Koaloader went in as a DLL nothing imports, so the game may never load it.
    pub proxy_fallback: bool,
}

/// The launch option Proton needs to load our DLL over its own build of it.
pub fn wine_override(hook: &SmokeHook) -> String {
    wine_override_for(&hook.override_dll)
}

pub fn wine_override_for(dll: &str) -> String {
    let dll = dll.trim_end_matches(".dll");
    format!("WINEDLLOVERRIDES=\"{dll}=n,b\" %command%")
}

/// Installs over whatever steam_api the game has, or updates an install that's already there,
/// whichever way it went in.
/// `api_files` are relative to `game_dir`, as the scan found them.
pub fn install(
    game_dir: &Path,
    runtime: Runtime,
    api_files: &[PathBuf],
    files: &Path,
    version: &str,
) -> anyhow::Result<()> {
    let manifest = manifest::read(game_dir)?;
    if let Some(hook) = manifest.smokeapi_hook {
        update_hook(game_dir, &hook, files)?;
    } else if manifest.smoke_preload.is_some() {
        copy_preload(game_dir, files)?;
    } else {
        match runtime {
            Runtime::Proton => install_proxy(game_dir, api_files, files)?,
            Runtime::Native => install_native(game_dir, files)?,
        }
    }
    carry_over_old_config(game_dir)?;
    manifest::update(game_dir, |m| m.smokeapi_version = Some(version.to_string()))
}

fn refuse_second_install(game_dir: &Path) -> anyhow::Result<()> {
    if manifest::read(game_dir)?.smokeapi_version.is_some() {
        bail!("Smoke is already installed here, remove it first");
    }
    Ok(())
}

/// What hook mode in a Proton game would do, so the choice can be shown before installing.
pub struct HookPlan {
    pub exe: PathBuf,
    pub is_64bit: bool,
    /// What Automatic picks.
    pub auto: Pick,
    /// Every DLL a manual pick can be, Smoke's own first.
    pub choices: Vec<Choice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub dll: String,
    /// Koaloader goes in as `dll` and loads Smoke. Otherwise Smoke goes in as `dll` itself.
    pub koaloader: bool,
    /// Nothing in the folder imports it, so the game may never load it.
    pub fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub dll: &'static str,
    pub koaloader: bool,
    /// The game has its own copy next to the exe, picking it replaces that.
    pub shipped: bool,
}

/// Appended to a game DLL a manual pick replaced.
const BACKUP_SUFFIX: &str = ".creamlinux-orig";

/// DLLs a manual pick can be: Smoke's own names, then Koaloader's that don't fight DXVK.
fn manual_dlls() -> impl Iterator<Item = &'static str> {
    SELF_HOOK.iter().copied().chain(
        koaloader::VARIANTS
            .iter()
            .copied()
            .filter(|v| !SELF_HOOK.contains(v) && !koaloader::PROTON_SKIP.contains(v)),
    )
}

/// The files a hook install that's already there put next to the exe.
fn our_files(game_dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    Ok(manifest::read(game_dir)?
        .smokeapi_hook
        .map(|hook| {
            [Some(hook.smoke_file), hook.proxy_file]
                .into_iter()
                .flatten()
                .map(|file| game_dir.join(file))
                .collect()
        })
        .unwrap_or_default())
}

/// The DLLs next to the exe that came with the game, lowercase name to path. The files of an
/// install that's already there don't count, and a backed up original counts as its original.
fn shipped_dlls(game_dir: &Path, exe_dir: &Path) -> anyhow::Result<Vec<(String, PathBuf)>> {
    let ours = our_files(game_dir)?;
    Ok(fs::read_dir(exe_dir)
        .with_context(|| format!("can't read {}", exe_dir.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| !ours.contains(path))
        .filter_map(|path| {
            let name = path.file_name()?.to_string_lossy().to_lowercase();
            let name = name
                .strip_suffix(BACKUP_SUFFIX)
                .unwrap_or(&name)
                .to_string();
            Some((name, path))
        })
        .collect())
}

fn is_shipped(shipped: &[(String, PathBuf)], dll: &str) -> bool {
    shipped.iter().any(|(name, _)| name == dll)
}

/// Automatic: Smoke itself as a DLL the exe imports, else Koaloader as whatever it picks. A DLL
/// the game ships is never replaced. `ours` are left out of the import scan, Smoke's own imports
/// say nothing about what the game loads.
fn auto_pick(exe: &Path, shipped: &[(String, PathBuf)], ours: &[PathBuf]) -> Pick {
    let imports = crate::pe::imports(exe);
    if let Some(dll) = SELF_HOOK
        .iter()
        .find(|dll| imports.iter().any(|i| i == *dll) && !is_shipped(shipped, dll))
    {
        return Pick {
            dll: dll.to_string(),
            koaloader: false,
            fallback: false,
        };
    }
    let mut exclude: Vec<&str> = koaloader::PROTON_SKIP.to_vec();
    exclude.extend(shipped.iter().map(|(name, _)| name.as_str()));
    let proxy = koaloader::pick_proxy(exe, &exclude, ours);
    Pick {
        dll: proxy.name.to_string(),
        koaloader: true,
        fallback: proxy.fallback,
    }
}

fn pick(
    exe: &Path,
    shipped: &[(String, PathBuf)],
    ours: &[PathBuf],
    choice: &ProxyChoice,
) -> anyhow::Result<Pick> {
    match choice {
        ProxyChoice::Auto => Ok(auto_pick(exe, shipped, ours)),
        ProxyChoice::Manual(dll) => {
            let dll = dll.to_lowercase();
            // The name ends up in a path, so only known names get that far.
            if !manual_dlls().any(|known| known == dll) {
                bail!("{dll} can't be used for hook mode");
            }
            Ok(Pick {
                koaloader: !SELF_HOOK.contains(&dll.as_str()),
                dll,
                fallback: false,
            })
        }
    }
}

pub fn plan_hook(game_dir: &Path, exe: &Path) -> anyhow::Result<HookPlan> {
    let exe_dir = exe.parent().context("the game exe has no folder")?;
    let shipped = shipped_dlls(game_dir, exe_dir)?;
    Ok(HookPlan {
        exe: exe.to_path_buf(),
        is_64bit: crate::pe::is_64bit(exe),
        auto: auto_pick(exe, &shipped, &our_files(game_dir)?),
        choices: manual_dlls()
            .map(|dll| Choice {
                dll,
                koaloader: !SELF_HOOK.contains(&dll),
                shipped: is_shipped(&shipped, dll),
            })
            .collect(),
    })
}

/// Hook mode in a Proton game. `koaloader` hands over the Koaloader files and is only called
/// when the pick needs it. A manual pick of a DLL the game ships needs `replace_shipped`, the
/// original is renamed and comes back on remove.
pub fn install_hook(
    game_dir: &Path,
    exe: &Path,
    files: &Path,
    koaloader: impl FnOnce() -> anyhow::Result<PathBuf>,
    version: &str,
    choice: &ProxyChoice,
    replace_shipped: bool,
) -> anyhow::Result<HookInstall> {
    refuse_second_install(game_dir)?;
    let done = place_hook(game_dir, exe, files, koaloader, choice, replace_shipped)?;
    manifest::update(game_dir, |m| {
        m.smokeapi_version = Some(version.to_string());
        m.smokeapi_hook = Some(done.hook.clone());
    })?;
    Ok(done)
}

/// Swaps the DLL a hook install stands in for. Smoke's config next to the exe stays.
pub fn change_proxy(
    game_dir: &Path,
    files: &Path,
    koaloader: impl FnOnce() -> anyhow::Result<PathBuf>,
    version: &str,
    choice: &ProxyChoice,
    replace_shipped: bool,
) -> anyhow::Result<HookInstall> {
    let hook = manifest::read(game_dir)?
        .smokeapi_hook
        .context("Smoke isn't installed in hook mode here")?;
    let exe = game_dir.join(&hook.exe);
    // Checked before anything is removed, so a refused pick leaves the install as it was.
    let shipped = shipped_dlls(
        game_dir,
        exe.parent().context("the game exe has no folder")?,
    )?;
    let next = pick(&exe, &shipped, &our_files(game_dir)?, choice)?;
    if is_shipped(&shipped, &next.dll) && !replace_shipped {
        bail!("the game has its own {}, confirm to replace it", next.dll);
    }
    remove_hook(game_dir, &hook)?;
    manifest::update(game_dir, |m| m.smokeapi_hook = None)?;
    let done = place_hook(game_dir, &exe, files, koaloader, choice, replace_shipped)?;
    manifest::update(game_dir, |m| {
        m.smokeapi_version = Some(version.to_string());
        m.smokeapi_hook = Some(done.hook.clone());
    })?;
    Ok(done)
}

fn place_hook(
    game_dir: &Path,
    exe: &Path,
    files: &Path,
    koaloader: impl FnOnce() -> anyhow::Result<PathBuf>,
    choice: &ProxyChoice,
    replace_shipped: bool,
) -> anyhow::Result<HookInstall> {
    let exe_dir = exe.parent().context("the game exe has no folder")?;
    let is_64bit = crate::pe::is_64bit(exe);
    let smoke = files.join(dll(is_64bit));
    let shipped = shipped_dlls(game_dir, exe_dir)?;
    let pick = pick(exe, &shipped, &our_files(game_dir)?, choice)?;
    // Koaloader is fetched before the game's DLL is moved, a failed download changes nothing.
    let koaloader_files = if pick.koaloader {
        Some(koaloader()?)
    } else {
        None
    };

    let mut proxy_backup = None;
    if let Some((_, original)) = shipped.iter().find(|(name, _)| *name == pick.dll) {
        if !replace_shipped {
            bail!("the game has its own {}, confirm to replace it", pick.dll);
        }
        let name = original.file_name().unwrap_or_default().to_string_lossy();
        let backup = if name.to_lowercase().ends_with(BACKUP_SUFFIX) {
            original.clone()
        } else {
            let backup = original.with_file_name(format!("{name}{BACKUP_SUFFIX}"));
            if backup.exists() {
                bail!("{} is in the way", backup.display());
            }
            fs::rename(original, &backup)
                .with_context(|| format!("can't back up {}", original.display()))?;
            backup
        };
        proxy_backup = Some(relative(game_dir, &backup));
    }

    let target = exe_dir.join(&pick.dll);
    let (smoke_dest, proxy_file) = match &koaloader_files {
        None => {
            copy(&smoke, &target)?;
            (target, None)
        }
        Some(koaloader_files) => {
            copy(
                &koaloader::build(koaloader_files, &pick.dll, is_64bit),
                &target,
            )?;
            let dest = exe_dir.join(dll(is_64bit));
            copy(&smoke, &dest)?;
            koaloader::write_config(exe, dll(is_64bit))?;
            (dest, Some(target))
        }
    };

    Ok(HookInstall {
        hook: SmokeHook {
            exe: relative(game_dir, exe),
            smoke_file: relative(game_dir, &smoke_dest),
            proxy_file: proxy_file.as_deref().map(|p| relative(game_dir, p)),
            override_dll: pick.dll,
            is_64bit,
            proxy_choice: choice.clone(),
            proxy_backup,
        },
        proxy_fallback: pick.fallback,
    })
}

/// Hook mode in a native game: the libraries go in the game folder, see [`PRELOAD_OPTION`].
pub fn install_preload(game_dir: &Path, files: &Path, version: &str) -> anyhow::Result<()> {
    refuse_second_install(game_dir)?;
    copy_preload(game_dir, files)?;
    manifest::update(game_dir, |m| {
        m.smokeapi_version = Some(version.to_string());
        m.smoke_preload = Some(PRELOAD_FILES.iter().map(|f| f.to_string()).collect());
    })
}

fn copy_preload(game_dir: &Path, files: &Path) -> anyhow::Result<()> {
    for file in PRELOAD_FILES {
        copy(&files.join(file), &game_dir.join(file))?;
    }
    Ok(())
}

fn relative(game_dir: &Path, path: &Path) -> String {
    path.strip_prefix(game_dir)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

fn install_proxy(game_dir: &Path, api_files: &[PathBuf], files: &Path) -> anyhow::Result<()> {
    if api_files.is_empty() {
        bail!("this game has no steam_api DLL for Smoke to replace");
    }
    for relative in api_files {
        let target = game_dir.join(relative);
        let name = target
            .file_name()
            .context("steam_api path has no file name")?
            .to_string_lossy()
            .to_lowercase();
        back_up(&target, &backup_of(&target))?;
        copy(&files.join(dll(name.contains("64"))), &target)?;
    }
    Ok(())
}

fn install_native(game_dir: &Path, files: &Path) -> anyhow::Result<()> {
    let target = find(game_dir, |name| name == "libsteam_api.so")
        .into_iter()
        .next()
        .context("this game has no libsteam_api.so for Smoke to replace")?;
    // The original lib's own ELF class, it has to match the game that loads it.
    let source = backup_of(&target);
    let class_from = if source.exists() { &source } else { &target };
    let smoke = match elf_class(class_from) {
        Some(32) => "libsmoke32.so",
        Some(_) => "libsmoke64.so",
        None => bail!("{} isn't a Linux library", target.display()),
    };
    back_up(&target, &source)?;
    copy(&files.join(smoke), &target)
}

/// Swaps in the new build. A Koaloader install from v4 had Koaloader auto-load
/// `smoke_api64.dll`, v5's file gets its own name and an explicit config entry instead.
fn update_hook(game_dir: &Path, hook: &SmokeHook, files: &Path) -> anyhow::Result<()> {
    let source = files.join(dll(hook.is_64bit));
    let current = game_dir.join(&hook.smoke_file);
    if hook.proxy_file.is_none() {
        return copy(&source, &current);
    }
    let exe = game_dir.join(&hook.exe);
    let target = exe
        .parent()
        .context("hook install has no game exe folder")?
        .join(dll(hook.is_64bit));
    copy(&source, &target)?;
    koaloader::write_config(&exe, dll(hook.is_64bit))?;
    if target != current {
        remove_if_present(&current)?;
        let smoke_file = relative(game_dir, &target);
        manifest::update(game_dir, |m| {
            if let Some(hook) = &mut m.smokeapi_hook {
                hook.smoke_file = smoke_file;
            }
        })?;
    }
    Ok(())
}

/// Where Smoke looks for its config: next to its library, in every folder it went into.
pub fn config_dirs(game_dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let manifest = manifest::read(game_dir)?;
    if let Some(hook) = manifest.smokeapi_hook {
        let exe = game_dir.join(&hook.exe);
        return Ok(exe.parent().map(Path::to_path_buf).into_iter().collect());
    }
    if manifest.smoke_preload.is_some() {
        return Ok(vec![game_dir.to_path_buf()]);
    }
    let dirs: BTreeSet<PathBuf> = find(game_dir, is_backup)
        .iter()
        .filter_map(|backup| backup.parent().map(Path::to_path_buf))
        .collect();
    Ok(dirs.into_iter().collect())
}

/// The config of an installed Smoke. Every folder gets the same one, so the first is enough.
/// A v4 install not updated yet still has its JSON config, that one counts until then.
pub fn read_config(game_dir: &Path) -> anyhow::Result<Config> {
    let Some(dir) = config_dirs(game_dir)?.into_iter().next() else {
        return Ok(Config::default());
    };
    if !dir.join(smoke_config::FILE_NAME).exists()
        && let Ok(text) = fs::read_to_string(dir.join(smoke_config::OLD_FILE_NAME))
    {
        return Config::from_old_json(&text);
    }
    smoke_config::read(&dir)
}

pub fn write_config(game_dir: &Path, config: &Config) -> anyhow::Result<()> {
    let dirs = config_dirs(game_dir)?;
    if dirs.is_empty() {
        bail!("Smoke isn't installed here");
    }
    for dir in dirs {
        smoke_config::write(&dir, config)?;
    }
    Ok(())
}

/// v5 ignores v4's JSON config. What it said is moved into a ZON one, unless there's one already.
fn carry_over_old_config(game_dir: &Path) -> anyhow::Result<()> {
    for dir in config_dirs(game_dir)? {
        let old = dir.join(smoke_config::OLD_FILE_NAME);
        let Ok(text) = fs::read_to_string(&old) else {
            continue;
        };
        if !dir.join(smoke_config::FILE_NAME).exists() {
            match Config::from_old_json(&text) {
                Ok(config) => smoke_config::write(&dir, &config)?,
                Err(error) => log::warn!("can't read {}: {error:#}", old.display()),
            }
        }
        remove_if_present(&old)?;
    }
    Ok(())
}

/// Puts every backed up original back and takes out what any install mode added. Works whichever
/// build the files were for, so it also cleans up Windows leftovers in a game that's native now.
pub fn remove(game_dir: &Path) -> anyhow::Result<()> {
    let manifest = manifest::read(game_dir)?;
    for dir in config_dirs(game_dir)? {
        remove_if_present(&dir.join(smoke_config::FILE_NAME))?;
        remove_if_present(&dir.join(smoke_config::OLD_FILE_NAME))?;
    }
    if let Some(hook) = &manifest.smokeapi_hook {
        remove_hook(game_dir, hook)?;
    }
    for file in manifest.smoke_preload.iter().flatten() {
        // Only plain names were written, don't follow anything else out of the folder.
        if Path::new(file).file_name() == Some(file.as_ref()) {
            remove_if_present(&game_dir.join(file))?;
        }
    }
    for backup in find(game_dir, is_backup) {
        let name = backup
            .file_name()
            .context("backup has no file name")?
            .to_string_lossy()
            .into_owned();
        let original = backup.with_file_name(name.replacen("_o.", ".", 1));
        fs::rename(&backup, &original)
            .with_context(|| format!("can't restore {}", original.display()))?;
    }
    manifest::update(game_dir, |m| {
        m.smokeapi_version = None;
        m.smokeapi_hook = None;
        m.smoke_preload = None;
    })
}

fn remove_hook(game_dir: &Path, hook: &SmokeHook) -> anyhow::Result<()> {
    let exe_dir = game_dir
        .join(&hook.exe)
        .parent()
        .map(Path::to_path_buf)
        .context("hook install has no game exe folder")?;
    remove_if_present(&game_dir.join(&hook.smoke_file))?;
    if let Some(proxy) = &hook.proxy_file {
        remove_if_present(&game_dir.join(proxy))?;
        remove_if_present(&exe_dir.join(koaloader::CONFIG))?;
    }
    if let Some(backup) = &hook.proxy_backup {
        let backup = game_dir.join(backup);
        let name = backup.file_name().unwrap_or_default().to_string_lossy();
        if let Some(original) = name.strip_suffix(BACKUP_SUFFIX)
            && backup.exists()
        {
            let original = backup.with_file_name(original);
            fs::rename(&backup, &original)
                .with_context(|| format!("can't restore {}", original.display()))?;
        }
    }
    Ok(())
}

fn is_backup(name: &str) -> bool {
    name == "libsteam_api_o.so" || (name.starts_with("steam_api") && name.ends_with("_o.dll"))
}

fn backup_of(original: &Path) -> PathBuf {
    let name = original.file_name().unwrap_or_default().to_string_lossy();
    let backup = match name.rsplit_once('.') {
        Some((stem, ext)) => format!("{stem}_o.{ext}"),
        None => format!("{name}_o"),
    };
    original.with_file_name(backup)
}

/// Only the real library gets backed up. After a game update Steam puts the real one back, and
/// the backup has to follow, an old one would be stale.
fn back_up(original: &Path, backup: &Path) -> anyhow::Result<()> {
    if original.exists() && !is_smoke(original) {
        copy(original, backup)?;
    }
    Ok(())
}

/// v4 builds carry their name, v5 builds the name of their config file.
fn is_smoke(path: &Path) -> bool {
    fs::read(path).is_ok_and(|data| {
        let has = |marker: &[u8]| data.windows(marker.len()).any(|w| w == marker);
        has(b"SmokeAPI") || has(smoke_config::FILE_NAME.as_bytes())
    })
}

fn find(game_dir: &Path, matches: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    WalkDir::new(game_dir)
        .max_depth(MAX_DEPTH)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter(|entry| matches(&entry.file_name().to_string_lossy().to_lowercase()))
        .map(|entry| entry.into_path())
        .collect()
}

fn elf_class(path: &Path) -> Option<u8> {
    use std::io::Read;
    let mut header = [0u8; 5];
    fs::File::open(path).ok()?.read_exact(&mut header).ok()?;
    if &header[..4] != b"\x7FELF" {
        return None;
    }
    match header[4] {
        1 => Some(32),
        2 => Some(64),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{game::Unlocker, inspect, pe::tests::fake_exe};

    /// A v5 release, marked the way the real builds are.
    fn cache() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (file, bytes) in [
            ("smoke32.dll", b"MZ smoke.config.zon 32".as_slice()),
            ("smoke64.dll", b"MZ smoke.config.zon 64"),
            ("libsmoke32.so", b"\x7FELF\x01 smoke.config.zon"),
            ("libsmoke64.so", b"\x7FELF\x02 smoke.config.zon"),
        ] {
            fs::write(dir.path().join(file), bytes).unwrap();
        }
        dir
    }

    #[test]
    fn proxy_update_from_v4_keeps_the_original_and_its_config() {
        let cache = cache();
        let game = tempfile::tempdir().unwrap();
        let plugins = game.path().join("Data/Plugins");
        fs::create_dir_all(&plugins).unwrap();
        // A SmokeAPI 4 install.
        fs::write(plugins.join("steam_api64.dll"), b"MZ SmokeAPI v4").unwrap();
        fs::write(plugins.join("steam_api64_o.dll"), b"real").unwrap();
        fs::write(
            plugins.join(smoke_config::OLD_FILE_NAME),
            r#"{"override_dlc_status": {"42": "locked"}}"#,
        )
        .unwrap();
        manifest::update(game.path(), |m| m.smokeapi_version = Some("v4.1.3".into())).unwrap();
        let api = vec![PathBuf::from("Data/Plugins/steam_api64.dll")];

        assert_eq!(
            read_config(game.path()).unwrap().locked(),
            BTreeSet::from([42])
        );
        // Twice: v5 has to be recognized too, or the second run backs it up over the original.
        install(game.path(), Runtime::Proton, &api, cache.path(), "v5.0.1").unwrap();
        install(game.path(), Runtime::Proton, &api, cache.path(), "v5.0.2").unwrap();
        assert_eq!(
            fs::read(plugins.join("steam_api64.dll")).unwrap(),
            b"MZ smoke.config.zon 64"
        );
        assert_eq!(
            fs::read(plugins.join("steam_api64_o.dll")).unwrap(),
            b"real"
        );
        assert!(!plugins.join(smoke_config::OLD_FILE_NAME).exists());
        assert_eq!(
            read_config(game.path()).unwrap().locked(),
            BTreeSet::from([42])
        );
        let found = inspect::inspect(game.path());
        assert_eq!(found.installed[0].unlocker, Unlocker::Smoke);
        assert_eq!(found.installed[0].version.as_deref(), Some("v5.0.2"));

        remove(game.path()).unwrap();
        assert_eq!(fs::read(plugins.join("steam_api64.dll")).unwrap(), b"real");
        assert!(!plugins.join(smoke_config::FILE_NAME).exists());
        assert!(inspect::inspect(game.path()).installed.is_empty());
    }

    #[test]
    fn native_install_matches_the_library_class() {
        let cache = cache();
        let game = tempfile::tempdir().unwrap();
        fs::write(game.path().join("libsteam_api.so"), b"\x7FELF\x01 real").unwrap();
        install(game.path(), Runtime::Native, &[], cache.path(), "v1").unwrap();
        assert_eq!(
            fs::read(game.path().join("libsteam_api.so")).unwrap(),
            b"\x7FELF\x01 smoke.config.zon"
        );
        remove(game.path()).unwrap();
        assert_eq!(
            fs::read(game.path().join("libsteam_api.so")).unwrap(),
            b"\x7FELF\x01 real"
        );
    }

    #[test]
    fn preload_install_update_and_remove() {
        let cache = cache();
        let game = tempfile::tempdir().unwrap();
        fs::write(game.path().join("libsteam_api.so"), b"\x7FELF\x02 real").unwrap();
        install_preload(game.path(), cache.path(), "v1").unwrap();
        assert!(install_preload(game.path(), cache.path(), "v1").is_err());
        assert!(game.path().join("libsmoke32.so").is_file());
        // The game's own library is left alone.
        assert_eq!(
            fs::read(game.path().join("libsteam_api.so")).unwrap(),
            b"\x7FELF\x02 real"
        );
        let found = inspect::inspect(game.path());
        assert_eq!(found.installed[0].unlocker, Unlocker::Smoke);
        assert_eq!(
            found.installed[0].launch_option.as_deref(),
            Some(PRELOAD_OPTION)
        );

        let mut config = Config::default();
        config.set_locked(&BTreeSet::from([9]));
        write_config(game.path(), &config).unwrap();
        assert!(game.path().join(smoke_config::FILE_NAME).is_file());

        install(game.path(), Runtime::Native, &[], cache.path(), "v2").unwrap();
        assert!(!game.path().join("libsteam_api_o.so").exists());
        remove(game.path()).unwrap();
        assert!(!game.path().join("libsmoke64.so").exists());
        assert!(!game.path().join(smoke_config::FILE_NAME).exists());
        assert!(!game.path().join(manifest::FILE_NAME).exists());
    }

    #[test]
    fn hook_installs_as_an_import_or_through_koaloader_and_removes_cleanly() {
        let cache = cache();
        let koa = tempfile::tempdir().unwrap();
        fs::create_dir_all(koa.path().join("hid-64")).unwrap();
        fs::write(koa.path().join("hid-64/hid.dll"), b"Koaloader").unwrap();

        let game = tempfile::tempdir().unwrap();
        let bin = game.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("Game.exe");

        // The exe imports winmm.dll, so Smoke goes in as that and Koaloader isn't asked for.
        fs::write(&exe, fake_exe(&["winmm.dll"], 0x8664)).unwrap();
        let done = install_hook(
            game.path(),
            &exe,
            cache.path(),
            || panic!("Koaloader isn't needed"),
            "v1",
            &ProxyChoice::Auto,
            false,
        )
        .unwrap();
        assert_eq!(done.hook.smoke_file, "bin/winmm.dll");
        assert_eq!(
            wine_override(&done.hook),
            "WINEDLLOVERRIDES=\"winmm=n,b\" %command%"
        );
        assert_eq!(
            config_dirs(game.path()).unwrap(),
            std::slice::from_ref(&bin)
        );
        remove(game.path()).unwrap();
        assert!(!bin.join("winmm.dll").exists());
        assert!(!game.path().join(manifest::FILE_NAME).exists());

        // The game ships its own winmm.dll and imports hid.dll, so Koaloader stands in for hid.
        fs::write(&exe, fake_exe(&["winmm.dll", "hid.dll"], 0x8664)).unwrap();
        fs::write(bin.join("winmm.dll"), b"the game's").unwrap();
        let done = install_hook(
            game.path(),
            &exe,
            cache.path(),
            || Ok(koa.path().to_path_buf()),
            "v1",
            &ProxyChoice::Auto,
            false,
        )
        .unwrap();
        assert_eq!(done.hook.proxy_file.as_deref(), Some("bin/hid.dll"));
        assert!(!done.proxy_fallback);
        assert!(bin.join("smoke64.dll").is_file());
        let koa_config = fs::read_to_string(bin.join(koaloader::CONFIG)).unwrap();
        assert!(koa_config.contains("\"path\": \"smoke64.dll\""));
        remove(game.path()).unwrap();
        assert!(!bin.join("hid.dll").exists());
        assert!(!bin.join("smoke64.dll").exists());
        assert!(!bin.join(koaloader::CONFIG).exists());
        assert_eq!(fs::read(bin.join("winmm.dll")).unwrap(), b"the game's");
    }

    #[test]
    fn manual_picks_replace_shipped_dlls_only_when_told_and_change_in_place() {
        let cache = cache();
        let koa = tempfile::tempdir().unwrap();
        fs::create_dir_all(koa.path().join("dinput8-64")).unwrap();
        fs::write(koa.path().join("dinput8-64/dinput8.dll"), b"Koaloader").unwrap();

        let game = tempfile::tempdir().unwrap();
        let exe = game.path().join("Game.exe");
        fs::write(&exe, fake_exe(&["version.dll"], 0x8664)).unwrap();
        fs::write(game.path().join("WinHttp.dll"), b"the game's").unwrap();

        let plan = plan_hook(game.path(), &exe).unwrap();
        assert_eq!(plan.auto.dll, "version.dll");
        assert!(!plan.auto.koaloader);
        let winhttp = plan
            .choices
            .iter()
            .find(|c| c.dll == "winhttp.dll")
            .unwrap();
        assert!(winhttp.shipped && !winhttp.koaloader);
        assert!(plan.choices.iter().all(|c| c.dll != "d3d11.dll"));

        let winhttp = ProxyChoice::Manual("winhttp.dll".into());
        let refused = install_hook(
            game.path(),
            &exe,
            cache.path(),
            || unreachable!(),
            "v1",
            &winhttp,
            false,
        );
        assert!(refused.is_err());
        assert!(!game.path().join(manifest::FILE_NAME).exists());

        let done = install_hook(
            game.path(),
            &exe,
            cache.path(),
            || unreachable!(),
            "v1",
            &winhttp,
            true,
        )
        .unwrap();
        assert_eq!(done.hook.override_dll, "winhttp.dll");
        assert_eq!(
            done.hook.proxy_backup.as_deref(),
            Some("WinHttp.dll.creamlinux-orig")
        );
        assert!(is_smoke(&game.path().join("winhttp.dll")));
        fs::write(game.path().join(smoke_config::FILE_NAME), ".{}").unwrap();

        // The game's winhttp.dll is no longer in the way of its own plan.
        let plan = plan_hook(game.path(), &exe).unwrap();
        assert!(
            plan.choices
                .iter()
                .find(|c| c.dll == "winhttp.dll")
                .unwrap()
                .shipped
        );
        assert!(
            !plan
                .choices
                .iter()
                .find(|c| c.dll == "winmm.dll")
                .unwrap()
                .shipped
        );

        let dinput = ProxyChoice::Manual("dinput8.dll".into());
        let done = change_proxy(
            game.path(),
            cache.path(),
            || Ok(koa.path().to_path_buf()),
            "v2",
            &dinput,
            false,
        )
        .unwrap();
        assert_eq!(done.hook.proxy_file.as_deref(), Some("dinput8.dll"));
        assert_eq!(done.hook.proxy_choice, dinput);
        assert_eq!(
            fs::read(game.path().join("WinHttp.dll")).unwrap(),
            b"the game's"
        );
        assert!(!game.path().join("WinHttp.dll.creamlinux-orig").exists());
        assert!(game.path().join(smoke_config::FILE_NAME).exists());
        let saved = manifest::read(game.path()).unwrap();
        assert_eq!(saved.smokeapi_version.as_deref(), Some("v2"));

        assert!(
            change_proxy(
                game.path(),
                cache.path(),
                || unreachable!(),
                "v2",
                &winhttp,
                false
            )
            .is_err()
        );
        assert!(game.path().join("dinput8.dll").exists());

        remove(game.path()).unwrap();
        assert!(!game.path().join("dinput8.dll").exists());
        assert!(!game.path().join("smoke64.dll").exists());
        assert_eq!(
            fs::read(game.path().join("WinHttp.dll")).unwrap(),
            b"the game's"
        );
        assert!(!game.path().join(manifest::FILE_NAME).exists());
    }

    #[test]
    fn plan_after_install_ignores_our_own_files() {
        let cache = cache();
        let koa = tempfile::tempdir().unwrap();
        fs::create_dir_all(koa.path().join("version-64")).unwrap();
        // Koaloader's own build imports winmm.dll, which must not count as the game's import.
        fs::write(
            koa.path().join("version-64/version.dll"),
            fake_exe(&["winmm.dll"], 0x8664),
        )
        .unwrap();
        let game = tempfile::tempdir().unwrap();
        let exe = game.path().join("Game.exe");
        fs::write(&exe, fake_exe(&[], 0x8664)).unwrap();

        let before = plan_hook(game.path(), &exe).unwrap().auto;
        assert!(before.koaloader && before.fallback);
        let done = install_hook(
            game.path(),
            &exe,
            cache.path(),
            || Ok(koa.path().to_path_buf()),
            "v1",
            &ProxyChoice::Auto,
            false,
        )
        .unwrap();
        assert!(done.proxy_fallback);
        assert_eq!(plan_hook(game.path(), &exe).unwrap().auto, before);
    }

    #[test]
    fn manual_picks_outside_the_list_are_refused() {
        let cache = cache();
        let game = tempfile::tempdir().unwrap();
        let exe = game.path().join("Game.exe");
        fs::write(&exe, fake_exe(&[], 0x8664)).unwrap();
        for bad in ["d3d11.dll", "../evil.dll", "kernel32.dll"] {
            let choice = ProxyChoice::Manual(bad.into());
            assert!(
                install_hook(
                    game.path(),
                    &exe,
                    cache.path(),
                    || unreachable!(),
                    "v1",
                    &choice,
                    true
                )
                .is_err()
            );
        }
        assert!(!game.path().join(manifest::FILE_NAME).exists());
    }

    #[test]
    fn v4_koaloader_hook_moves_to_the_v5_name_on_update() {
        let cache = cache();
        let game = tempfile::tempdir().unwrap();
        fs::write(game.path().join("Game.exe"), fake_exe(&[], 0x8664)).unwrap();
        fs::write(game.path().join("smoke_api64.dll"), b"MZ SmokeAPI").unwrap();
        fs::write(game.path().join("hid.dll"), b"Koaloader").unwrap();
        manifest::update(game.path(), |m| {
            m.smokeapi_version = Some("v4.1.3".into());
            m.smokeapi_hook = Some(SmokeHook {
                exe: "Game.exe".into(),
                smoke_file: "smoke_api64.dll".into(),
                proxy_file: Some("hid.dll".into()),
                override_dll: "hid.dll".into(),
                is_64bit: true,
                proxy_choice: ProxyChoice::Auto,
                proxy_backup: None,
            });
        })
        .unwrap();

        install(game.path(), Runtime::Proton, &[], cache.path(), "v5.0.1").unwrap();
        assert!(!game.path().join("smoke_api64.dll").exists());
        assert!(game.path().join("smoke64.dll").is_file());
        let hook = manifest::read(game.path()).unwrap().smokeapi_hook.unwrap();
        assert_eq!(hook.smoke_file, "smoke64.dll");
        assert!(
            fs::read_to_string(game.path().join(koaloader::CONFIG))
                .unwrap()
                .contains("smoke64.dll")
        );
    }

    #[test]
    fn proxy_install_without_dlls_fails() {
        let cache = cache();
        let game = tempfile::tempdir().unwrap();
        assert!(install(game.path(), Runtime::Proton, &[], cache.path(), "v1").is_err());
        assert!(!game.path().join(manifest::FILE_NAME).exists());
    }
}

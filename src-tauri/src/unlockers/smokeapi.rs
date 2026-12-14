use super::Unlocker;
use async_trait::async_trait;
use log::{error, info, warn};
use reqwest;
use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;
use tempfile::tempdir;
use zip::ZipArchive;

const SMOKEAPI_REPO: &str = "acidicoala/SmokeAPI";

// DLL names SmokeAPI can be loaded as on its own, without Koaloader
const SELF_HOOK_DLLS: &[&str] = &["version.dll", "winhttp.dll", "winmm.dll"];

// Result of a hook mode install
pub struct HookInstall {
    pub hook: crate::cache::SmokeHook,
    pub proxy_fallback: bool,
}

// What hook mode will do, decided before touching any files
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HookPlan {
    SelfHook { dll: String },
    Koaloader { proxy: String, is_fallback: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HookPlanError {
    ProxyExists(String),
    InvalidProxy(String),
}

impl std::fmt::Display for HookPlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HookPlanError::ProxyExists(dll) => write!(
                f,
                "{} already exists next to the game executable. Confirm the overwrite to back it up and replace it.",
                dll
            ),
            HookPlanError::InvalidProxy(msg) => write!(f, "{}", msg),
        }
    }
}

/// Decide how hook mode installs SmokeAPI without touching the filesystem.
/// `existing` holds the lowercase file names already in the exe folder.
pub(crate) fn plan_hook(
    choice: &crate::pe_inspector::ProxyChoice,
    imports: &[String],
    existing: &[String],
    scan: impl FnOnce(&[&str]) -> crate::pe_inspector::ProxyScanResult,
) -> Result<HookPlan, HookPlanError> {
    use crate::pe_inspector::ProxyChoice;

    match choice {
        ProxyChoice::Auto => {
            let self_hook = SELF_HOOK_DLLS.iter().find(|dll| {
                imports.iter().any(|i| i == *dll) && !existing.iter().any(|e| e == *dll)
            });

            match self_hook {
                Some(dll) => Ok(HookPlan::SelfHook { dll: dll.to_string() }),
                None => {
                    let mut exclude: Vec<&str> = crate::pe_inspector::PROTON_SKIP_PROXIES.to_vec();
                    exclude.extend(existing.iter().map(|e| e.as_str()));
                    let scan = scan(&exclude);
                    Ok(HookPlan::Koaloader {
                        proxy: scan.proxy_name,
                        is_fallback: scan.is_fallback,
                    })
                }
            }
        }
        ProxyChoice::Manual(name) => {
            let proxy = crate::pe_inspector::validate_proxy(name)
                .map_err(HookPlanError::InvalidProxy)?;
            if existing.iter().any(|e| e == &proxy) {
                return Err(HookPlanError::ProxyExists(proxy));
            }
            Ok(HookPlan::Koaloader { proxy, is_fallback: false })
        }
    }
}

pub struct SmokeAPI;

#[async_trait]
impl Unlocker for SmokeAPI {
    async fn get_latest_version() -> Result<String, String> {
        info!("Fetching latest SmokeAPI version...");

        let client = reqwest::Client::new();
        let releases_url = format!(
            "https://api.github.com/repos/{}/releases/latest",
            SMOKEAPI_REPO
        );

        let response = client
            .get(&releases_url)
            .header("User-Agent", "CreamLinux")
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| format!("Failed to fetch SmokeAPI releases: {}", e))?;

        if !response.status().is_success() {
            return Err(format!(
                "Failed to fetch SmokeAPI releases: HTTP {}",
                response.status()
            ));
        }

        let release_info: serde_json::Value = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse release info: {}", e))?;

        let version = release_info
            .get("tag_name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "Failed to extract version from release info".to_string())?
            .to_string();

        info!("Latest SmokeAPI version: {}", version);
        Ok(version)
    }

    async fn download_to_cache() -> Result<String, String> {
        let version = Self::get_latest_version().await?;
        info!("Downloading SmokeAPI version {}...", version);

        let client = reqwest::Client::new();
        let zip_url = format!(
            "https://github.com/{}/releases/download/{}/SmokeAPI-{}.zip",
            SMOKEAPI_REPO, version, version
        );

        // Download the zip
        let response = client
            .get(&zip_url)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|e| format!("Failed to download SmokeAPI: {}", e))?;

        if !response.status().is_success() {
            return Err(format!(
                "Failed to download SmokeAPI: HTTP {}",
                response.status()
            ));
        }

        // Save to temporary file
        let temp_dir = tempdir().map_err(|e| format!("Failed to create temp dir: {}", e))?;
        let zip_path = temp_dir.path().join("smokeapi.zip");
        let content = response
            .bytes()
            .await
            .map_err(|e| format!("Failed to read response bytes: {}", e))?;
        fs::write(&zip_path, &content).map_err(|e| format!("Failed to write zip file: {}", e))?;

        // Extract to cache directory
        let version_dir = crate::cache::get_smokeapi_version_dir(&version)?;
        let file = fs::File::open(&zip_path).map_err(|e| format!("Failed to open zip: {}", e))?;
        let mut archive =
            ZipArchive::new(file).map_err(|e| format!("Failed to read zip archive: {}", e))?;

        // Extract both DLL files (for Proton) and .so files (for native Linux)
        for i in 0..archive.len() {
            let mut file = archive
                .by_index(i)
                .map_err(|e| format!("Failed to access zip entry: {}", e))?;

            let file_name = file.name();

            // Extract DLL files for Proton and .so files for native Linux
            let should_extract = file_name.to_lowercase().ends_with(".dll") 
                || file_name.to_lowercase().ends_with(".so");

            if should_extract {
                let output_path = version_dir.join(
                    Path::new(file_name)
                        .file_name()
                        .unwrap_or_else(|| std::ffi::OsStr::new(file_name)),
                );

                let mut outfile = fs::File::create(&output_path)
                    .map_err(|e| format!("Failed to create output file: {}", e))?;
                io::copy(&mut file, &mut outfile)
                    .map_err(|e| format!("Failed to extract file: {}", e))?;

                info!("Extracted: {}", output_path.display());
            }
        }

        info!(
            "SmokeAPI version {} downloaded to cache successfully",
            version
        );
        Ok(version)
    }

    async fn install_to_game(game_path: &str, api_files_str: &str) -> Result<(), String> {
        // Check if this is a native Linux game or Proton game
        // Native games have empty api_files_str, Proton games have DLL paths
        let is_native = api_files_str.is_empty();

        if is_native {
            Self::install_to_native_game(game_path).await
        } else {
            Self::install_to_proton_game(game_path, api_files_str).await
        }
    }

    async fn uninstall_from_game(game_path: &str, api_files_str: &str) -> Result<(), String> {
        // Check if this is a native Linux game or Proton game
        let is_native = api_files_str.is_empty();

        if is_native {
            Self::uninstall_from_native_game(game_path).await
        } else {
            Self::uninstall_from_proton_game(game_path, api_files_str).await
        }
    }

    fn name() -> &'static str {
        "SmokeAPI"
    }
}

impl SmokeAPI {
    /// Install SmokeAPI to a Proton/Windows game
    async fn install_to_proton_game(game_path: &str, api_files_str: &str) -> Result<(), String> {
        // Parse api_files from the context string (comma-separated)
        let api_files: Vec<String> = api_files_str.split(',').map(|s| s.to_string()).collect();

        info!(
            "Installing SmokeAPI (Proton) to {} for {} API files",
            game_path,
            api_files.len()
        );

        // Get the cached SmokeAPI DLLs
        let cached_files = crate::cache::list_smokeapi_files()?;
        if cached_files.is_empty() {
            return Err("No SmokeAPI files found in cache".to_string());
        }

        let cached_dlls: Vec<_> = cached_files
            .iter()
            .filter(|f| f.extension().and_then(|e| e.to_str()) == Some("dll"))
            .collect();
        
        if cached_dlls.is_empty() {
            return Err("No SmokeAPI DLLs found in cache".to_string());
        }

        for api_file in &api_files {
            let api_dir = Path::new(game_path).join(
                Path::new(api_file)
                    .parent()
                    .unwrap_or_else(|| Path::new("")),
            );
            let api_name = Path::new(api_file).file_name().unwrap_or_default();

            // Backup original file
            let original_path = api_dir.join(api_name);
            let backup_path = api_dir.join(api_name.to_string_lossy().replace(".dll", "_o.dll"));

            info!("Processing: {}", original_path.display());

            // Back up whenever the current file is the real one. After a game update the
            // real steam_api is back and an old backup would be stale.
            if original_path.exists() && !Self::is_smokeapi_file(&original_path) {
                fs::copy(&original_path, &backup_path)
                    .map_err(|e| format!("Failed to backup original file: {}", e))?;
                info!("Created backup: {}", backup_path.display());
            }

            // Determine if we need 32-bit or 64-bit SmokeAPI DLL
            let is_64bit = api_name.to_string_lossy().contains("64");
            let target_arch = if is_64bit { "64" } else { "32" };

            // Find the matching DLL
            let matching_dll = cached_dlls
                .iter()
                .find(|dll| {
                    let dll_name = dll.file_name().unwrap_or_default().to_string_lossy();
                    dll_name.to_lowercase().contains("smoke")
                        && dll_name
                            .to_lowercase()
                            .contains(&format!("{}.dll", target_arch))
                })
                .ok_or_else(|| {
                    format!(
                        "No matching {}-bit SmokeAPI DLL found in cache",
                        target_arch
                    )
                })?;

            // Copy the DLL to the game directory
            fs::copy(matching_dll, &original_path)
                .map_err(|e| format!("Failed to install SmokeAPI DLL: {}", e))?;

            info!(
                "Installed {} as: {}",
                matching_dll.display(),
                original_path.display()
            );
        }

        info!("SmokeAPI (Proton) installation completed for: {}", game_path);
        Ok(())
    }

    /// Install SmokeAPI to a native Linux game
    async fn install_to_native_game(game_path: &str) -> Result<(), String> {
        info!("Installing SmokeAPI (native) to {}", game_path);

        // Detect game bitness
        let bitness = crate::utils::bitness::detect_game_bitness(game_path)?;
        info!("Detected game bitness: {:?}", bitness);

        // Get the cached SmokeAPI files
        let cached_files = crate::cache::list_smokeapi_files()?;
        if cached_files.is_empty() {
            return Err("No SmokeAPI files found in cache".to_string());
        }

        // Determine which .so file to use based on bitness
        let target_so = match bitness {
            crate::utils::bitness::Bitness::Bit32 => "libsmoke_api32.so",
            crate::utils::bitness::Bitness::Bit64 => "libsmoke_api64.so",
        };

        // Find the matching .so file in cache
        let matching_so = cached_files
            .iter()
            .find(|file| {
                file.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    == target_so
            })
            .ok_or_else(|| format!("No matching {} found in cache", target_so))?;

        let game_path_obj = Path::new(game_path);

        // Look for libsteam_api.so in the game directory (scan up to depth 3)
        let libsteam_path = Self::find_libsteam_api(game_path_obj)?;
        
        info!("Found libsteam_api.so at: {}", libsteam_path.display());

        // Create backup of original libsteam_api.so
        let backup_path = libsteam_path.with_file_name("libsteam_api_o.so");
        
        // Back up whenever the current file is the real one, same as Proton
        if libsteam_path.exists() && !Self::is_smokeapi_file(&libsteam_path) {
            fs::copy(&libsteam_path, &backup_path)
                .map_err(|e| format!("Failed to backup libsteam_api.so: {}", e))?;
            info!("Created backup: {}", backup_path.display());
        }

        // Replace libsteam_api.so with SmokeAPI's libsmoke_api.so
        fs::copy(matching_so, &libsteam_path)
            .map_err(|e| format!("Failed to replace libsteam_api.so: {}", e))?;

        info!(
            "Replaced libsteam_api.so with {}",
            target_so
        );

        info!("SmokeAPI (native) installation completed for: {}", game_path);
        Ok(())
    }

    /// Uninstall SmokeAPI from a Proton/Windows game
    async fn uninstall_from_proton_game(game_path: &str, api_files_str: &str) -> Result<(), String> {
        // Parse api_files from the context string (comma-separated)
        let api_files: Vec<String> = api_files_str.split(',').map(|s| s.to_string()).collect();

        info!("Uninstalling SmokeAPI (Proton) from: {}", game_path);

        for api_file in &api_files {
            let api_path = Path::new(game_path).join(api_file);
            let api_dir = api_path.parent().unwrap_or_else(|| Path::new(game_path));
            let api_name = api_path.file_name().unwrap_or_default();

            let original_path = api_dir.join(api_name);
            let backup_path = api_dir.join(api_name.to_string_lossy().replace(".dll", "_o.dll"));

            info!("Processing: {}", original_path.display());

            if backup_path.exists() {
                // Remove the SmokeAPI version
                if original_path.exists() {
                    match fs::remove_file(&original_path) {
                        Ok(_) => info!("Removed SmokeAPI file: {}", original_path.display()),
                        Err(e) => warn!(
                            "Failed to remove SmokeAPI file: {}, error: {}",
                            original_path.display(),
                            e
                        ),
                    }
                }

                // Restore the original file
                match fs::rename(&backup_path, &original_path) {
                    Ok(_) => info!("Restored original file: {}", original_path.display()),
                    Err(e) => {
                        warn!(
                            "Failed to restore original file: {}, error: {}",
                            original_path.display(),
                            e
                        );
                        // Try to copy instead if rename fails
                        if let Err(copy_err) = fs::copy(&backup_path, &original_path)
                            .and_then(|_| fs::remove_file(&backup_path))
                        {
                            error!("Failed to copy backup file: {}", copy_err);
                        }
                    }
                }
            } else {
                info!("No backup found for: {}", api_file);
            }
        }

        info!("SmokeAPI (Proton) uninstallation completed for: {}", game_path);
        Ok(())
    }

    /// Uninstall SmokeAPI from a native Linux game
    async fn uninstall_from_native_game(game_path: &str) -> Result<(), String> {
        info!("Uninstalling SmokeAPI (native) from: {}", game_path);

        let game_path_obj = Path::new(game_path);

        // Look for libsteam_api.so (which is actually our SmokeAPI now)
        let libsteam_path = match Self::find_libsteam_api(game_path_obj) {
            Ok(path) => path,
            Err(_) => {
                warn!("libsteam_api.so not found, nothing to uninstall");
                return Ok(());
            }
        };

        // Look for backup
        let backup_path = libsteam_path.with_file_name("libsteam_api_o.so");

        if backup_path.exists() {
            // Remove the SmokeAPI version
            if libsteam_path.exists() {
                match fs::remove_file(&libsteam_path) {
                    Ok(_) => info!("Removed SmokeAPI version: {}", libsteam_path.display()),
                    Err(e) => warn!("Failed to remove SmokeAPI file: {}", e),
                }
            }

            // Restore the original file
            match fs::rename(&backup_path, &libsteam_path) {
                Ok(_) => info!("Restored original libsteam_api.so"),
                Err(e) => {
                    warn!("Failed to restore original file: {}", e);
                    // Try to copy instead if rename fails
                    if let Err(copy_err) = fs::copy(&backup_path, &libsteam_path)
                        .and_then(|_| fs::remove_file(&backup_path))
                    {
                        error!("Failed to copy backup file: {}", copy_err);
                    }
                }
            }
        } else {
            warn!("No backup found (libsteam_api_o.so), cannot restore original");
        }

        info!("SmokeAPI (native) uninstallation completed for: {}", game_path);
        Ok(())
    }

    /// Hook mode for Proton games. steam_api stays untouched, SmokeAPI is loaded as
    /// version/winhttp/winmm.dll if the exe imports one, otherwise through Koaloader.
    /// A manual choice always goes through Koaloader.
    pub(crate) fn install_hook(
        game_path: &str,
        exe_path: &Path,
        choice: &crate::pe_inspector::ProxyChoice,
        allow_overwrite: bool,
    ) -> Result<HookInstall, String> {
        use crate::pe_inspector::ProxyChoice;

        let game_dir = Path::new(game_path);
        let exe_dir = exe_path.parent().ok_or("Failed to get executable directory")?;
        let is_64bit = crate::pe_inspector::is_64bit_exe(exe_path);
        let smoke_src = Self::cached_smoke_dll(is_64bit)?;

        info!(
            "Installing SmokeAPI (hook) for {} ({}-bit)",
            exe_path.display(),
            if is_64bit { 64 } else { 32 }
        );

        // DLLs the game already ships next to the exe, never overwrite those
        // unless the user confirmed the overwrite
        let existing: Vec<String> = fs::read_dir(exe_dir)
            .map_err(|e| format!("Failed to read executable directory: {}", e))?
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().to_lowercase())
            .collect();

        let imports = crate::pe_inspector::get_pe_imports(exe_path);
        let plan = match plan_hook(choice, &imports, &existing, |exclude| {
            crate::pe_inspector::find_best_proxy(exe_path, exclude)
        }) {
            Ok(plan) => plan,
            Err(HookPlanError::ProxyExists(dll)) if allow_overwrite => {
                HookPlan::Koaloader { proxy: dll, is_fallback: false }
            }
            Err(e) => return Err(e.to_string()),
        };

        let rel = |p: &Path| p.strip_prefix(game_dir).unwrap_or(p).to_string_lossy().to_string();
        let mut proxy_backup: Option<String> = None;

        let (smoke_dest, proxy_file, proxy_name, proxy_fallback, proxy_choice) = match plan {
            HookPlan::SelfHook { dll } => {
                let dest = exe_dir.join(&dll);
                fs::copy(&smoke_src, &dest)
                    .map_err(|e| format!("Failed to install SmokeAPI as {}: {}", dll, e))?;
                info!("Self hook: installed SmokeAPI as {}", dest.display());
                (dest, None, dll, false, ProxyChoice::Auto)
            }
            HookPlan::Koaloader { proxy, is_fallback } => {
                let proxy_path = exe_dir.join(&proxy);
                if proxy_path.exists() {
                    // Back up the game's own DLL so uninstall can put it back
                    let backup_name = format!("{}.creamlinux-orig", proxy);
                    let backup_path = exe_dir.join(&backup_name);
                    fs::copy(&proxy_path, &backup_path)
                        .map_err(|e| format!("Failed to back up existing {}: {}", proxy, e))?;
                    proxy_backup = Some(rel(&backup_path));
                    info!("Backed up existing {} to {}", proxy, backup_path.display());
                }

                crate::unlockers::Koaloader::install_proxy_named(exe_path, &proxy)?;

                let smoke_name = if is_64bit { "smoke_api64.dll" } else { "smoke_api32.dll" };
                let dest = exe_dir.join(smoke_name);
                fs::copy(&smoke_src, &dest)
                    .map_err(|e| format!("Failed to copy {}: {}", smoke_name, e))?;
                crate::unlockers::Koaloader::write_koaloader_config(exe_path)?;
                info!("Koaloader: proxy {} loads {}", proxy, dest.display());

                let recorded_choice = match choice {
                    ProxyChoice::Manual(_) => ProxyChoice::Manual(proxy.clone()),
                    ProxyChoice::Auto => ProxyChoice::Auto,
                };
                (dest, Some(proxy_path), proxy, is_fallback, recorded_choice)
            }
        };

        Ok(HookInstall {
            hook: crate::cache::SmokeHook {
                exe: rel(exe_path),
                smoke_file: rel(&smoke_dest),
                proxy_file: proxy_file.as_deref().map(rel),
                override_dll: proxy_name.trim_end_matches(".dll").to_string(),
                is_64bit,
                proxy_choice,
                proxy_backup,
            },
            proxy_fallback,
        })
    }

    /// Removes everything a hook mode install placed
    pub(crate) fn uninstall_hook(game_path: &str, hook: &crate::cache::SmokeHook) -> Result<(), String> {
        let game_dir = Path::new(game_path);
        let exe_dir = game_dir
            .join(&hook.exe)
            .parent()
            .map(|p| p.to_path_buf())
            .ok_or("Failed to get executable directory")?;

        let mut files = vec![game_dir.join(&hook.smoke_file), exe_dir.join("SmokeAPI.config.json")];
        if let Some(proxy) = &hook.proxy_file {
            files.push(game_dir.join(proxy));
            files.push(exe_dir.join("Koaloader.config.json"));
        }

        for file in files {
            if file.exists() {
                fs::remove_file(&file)
                    .map_err(|e| format!("Failed to remove {}: {}", file.display(), e))?;
                info!("Removed {}", file.display());
            }
        }

        // Put the game's original DLL back if we backed it up
        if let (Some(proxy), Some(backup)) = (&hook.proxy_file, &hook.proxy_backup) {
            let proxy_path = game_dir.join(proxy);
            let backup_path = game_dir.join(backup);
            if backup_path.exists() {
                match fs::rename(&backup_path, &proxy_path) {
                    Ok(_) => info!("Restored original {}", proxy_path.display()),
                    Err(e) => {
                        warn!(
                            "Failed to restore original {}: {}",
                            proxy_path.display(),
                            e
                        );
                        if let Err(copy_err) = fs::copy(&backup_path, &proxy_path)
                            .and_then(|_| fs::remove_file(&backup_path))
                        {
                            error!("Failed to restore backup file: {}", copy_err);
                        }
                    }
                }
            }
        }

        info!("SmokeAPI (hook) uninstalled from: {}", game_path);
        Ok(())
    }

    /// Swaps in the latest cached SmokeAPI for a hook mode install
    pub(crate) fn update_hook(game_path: &str, hook: &crate::cache::SmokeHook) -> Result<(), String> {
        let src = Self::cached_smoke_dll(hook.is_64bit)?;
        let dest = Path::new(game_path).join(&hook.smoke_file);
        fs::copy(&src, &dest).map_err(|e| format!("Failed to update {}: {}", dest.display(), e))?;
        info!("Updated SmokeAPI (hook) at {}", dest.display());

        // Refresh the Koaloader proxy too if hook mode installed one
        if let Some(proxy_file) = &hook.proxy_file {
            let proxy_dest = Path::new(game_path).join(proxy_file);
            match crate::unlockers::Koaloader::get_proxy_dll(&hook.override_dll, hook.is_64bit)
                .and_then(|proxy_src| {
                    fs::copy(&proxy_src, &proxy_dest)
                        .map(|_| ())
                        .map_err(|e| format!("Failed to update {}: {}", proxy_dest.display(), e))
                }) {
                Ok(_) => info!("Updated Koaloader proxy at {}", proxy_dest.display()),
                Err(e) => warn!("Failed to update Koaloader proxy: {}", e),
            }
        }

        Ok(())
    }

    fn cached_smoke_dll(is_64bit: bool) -> Result<std::path::PathBuf, String> {
        let name = if is_64bit { "smoke_api64.dll" } else { "smoke_api32.dll" };
        crate::cache::list_smokeapi_files()?
            .into_iter()
            .find(|f| f.file_name().map(|n| n == name).unwrap_or(false))
            .ok_or_else(|| format!("{} not found in cache", name))
    }

    // SmokeAPI builds have "SmokeAPI" in them, the real steam_api does not
    fn is_smokeapi_file(path: &Path) -> bool {
        fs::read(path)
            .map(|data| data.windows(8).any(|w| w == b"SmokeAPI"))
            .unwrap_or(false)
    }

    /// Find libsteam_api.so in the game directory
    fn find_libsteam_api(game_path: &Path) -> Result<std::path::PathBuf, String> {
        use walkdir::WalkDir;

        // Scan for libsteam_api.so (some games place it several subdirectories deep)
        for entry in WalkDir::new(game_path)
            .max_depth(8)
            .into_iter()
            .filter_map(Result::ok)
        {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }

            let filename = path.file_name().unwrap_or_default().to_string_lossy();
            if filename == "libsteam_api.so" {
                return Ok(path.to_path_buf());
            }
        }

        Err("libsteam_api.so not found in game directory".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe_inspector::{ProxyChoice, ProxyScanResult};

    #[test]
    fn plan_auto_self_hooks_imported_dll() {
        let plan = plan_hook(
            &ProxyChoice::Auto,
            &["version.dll".to_string()],
            &["game.exe".to_string()],
            |_| panic!("scan should not run for a self hook"),
        )
        .unwrap();
        assert_eq!(plan, HookPlan::SelfHook { dll: "version.dll".to_string() });
    }

    #[test]
    fn plan_auto_skips_existing_dll_and_scans() {
        let plan = plan_hook(
            &ProxyChoice::Auto,
            &["version.dll".to_string()],
            &["version.dll".to_string()],
            |exclude| {
                assert!(exclude.contains(&"version.dll"));
                ProxyScanResult { proxy_name: "winmm.dll".to_string(), is_fallback: false }
            },
        )
        .unwrap();
        assert_eq!(
            plan,
            HookPlan::Koaloader { proxy: "winmm.dll".to_string(), is_fallback: false }
        );
    }

    #[test]
    fn plan_auto_keeps_fallback_flag() {
        let plan = plan_hook(&ProxyChoice::Auto, &[], &[], |_| ProxyScanResult {
            proxy_name: "version.dll".to_string(),
            is_fallback: true,
        })
        .unwrap();
        assert_eq!(
            plan,
            HookPlan::Koaloader { proxy: "version.dll".to_string(), is_fallback: true }
        );
    }

    #[test]
    fn plan_manual_skips_scan_even_when_imported() {
        let plan = plan_hook(
            &ProxyChoice::Manual("winhttp.dll".to_string()),
            &["version.dll".to_string()],
            &[],
            |_| panic!("manual choice must not scan"),
        )
        .unwrap();
        assert_eq!(
            plan,
            HookPlan::Koaloader { proxy: "winhttp.dll".to_string(), is_fallback: false }
        );
    }

    #[test]
    fn plan_manual_existing_dll_returns_proxy_exists() {
        let err = plan_hook(
            &ProxyChoice::Manual("WINHTTP.DLL".to_string()),
            &[],
            &["winhttp.dll".to_string()],
            |_| panic!("manual choice must not scan"),
        )
        .unwrap_err();
        assert_eq!(err, HookPlanError::ProxyExists("winhttp.dll".to_string()));
    }

    #[test]
    fn plan_manual_rejects_invalid_dll() {
        let err = plan_hook(
            &ProxyChoice::Manual("d3d11.dll".to_string()),
            &[],
            &[],
            |_| panic!("manual choice must not scan"),
        )
        .unwrap_err();
        assert!(matches!(err, HookPlanError::InvalidProxy(_)));
    }

    #[test]
    fn uninstall_restores_backup_and_leaves_other_dlls() {
        let temp = tempdir().unwrap();
        let exe_dir = temp.path().join("bin");
        fs::create_dir_all(&exe_dir).unwrap();

        fs::write(exe_dir.join("winhttp.dll"), b"koaloader").unwrap();
        fs::write(exe_dir.join("winhttp.dll.creamlinux-orig"), b"original").unwrap();
        fs::write(exe_dir.join("smoke_api64.dll"), b"smoke").unwrap();
        fs::write(exe_dir.join("Koaloader.config.json"), b"{}").unwrap();
        fs::write(exe_dir.join("SmokeAPI.config.json"), b"{}").unwrap();
        fs::write(exe_dir.join("dinput8.dll"), b"game dll").unwrap();

        let hook = crate::cache::SmokeHook {
            exe: "bin/Game.exe".to_string(),
            smoke_file: "bin/smoke_api64.dll".to_string(),
            proxy_file: Some("bin/winhttp.dll".to_string()),
            override_dll: "winhttp".to_string(),
            is_64bit: true,
            proxy_choice: ProxyChoice::Manual("winhttp.dll".to_string()),
            proxy_backup: Some("bin/winhttp.dll.creamlinux-orig".to_string()),
        };

        SmokeAPI::uninstall_hook(temp.path().to_str().unwrap(), &hook).unwrap();

        assert_eq!(fs::read(exe_dir.join("winhttp.dll")).unwrap(), b"original");
        assert!(!exe_dir.join("winhttp.dll.creamlinux-orig").exists());
        assert!(!exe_dir.join("smoke_api64.dll").exists());
        assert!(!exe_dir.join("Koaloader.config.json").exists());
        assert!(!exe_dir.join("SmokeAPI.config.json").exists());
        assert_eq!(fs::read(exe_dir.join("dinput8.dll")).unwrap(), b"game dll");
    }
}
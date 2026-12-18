//! Updating the app itself from GitHub releases. A release counts only if it carries a build for
//! this machine and its checksum.

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use creamlinux_core::dlc;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::brand;

const MAX_DOWNLOAD: u64 = 200 * 1024 * 1024;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    binary_url: String,
    checksum_url: String,
}

/// Why the app can't replace itself, when it can't.
pub fn blocked() -> Option<&'static str> {
    let exe = std::env::current_exe().ok()?;
    if exe.starts_with("/nix/store") {
        return Some("Installed with Nix, update it there");
    }
    None
}

fn asset_name() -> String {
    format!("{}-{}-linux", brand::BINARY, std::env::consts::ARCH)
}

/// The newest release if it's newer than this build.
pub fn check(agent: &dlc::Agent) -> anyhow::Result<Option<Release>> {
    let url = format!(
        "https://api.github.com/repos/{}/releases/latest",
        brand::REPO
    );
    let info: Value = agent.get(&url).call()?.body_mut().read_json()?;
    let tag = info
        .get("tag_name")
        .and_then(Value::as_str)
        .context("GitHub answered without a tag name")?;
    let version = tag.trim_start_matches('v');
    if !is_newer(version, CURRENT) {
        return Ok(None);
    }
    let asset = asset_name();
    let url_of = |name: &str| {
        info.get("assets")?
            .as_array()?
            .iter()
            .find(|a| a.get("name").and_then(Value::as_str) == Some(name))?
            .get("browser_download_url")?
            .as_str()
            .map(str::to_string)
    };
    let (Some(binary_url), Some(checksum_url)) =
        (url_of(&asset), url_of(&format!("{asset}.sha256")))
    else {
        return Ok(None);
    };
    Ok(Some(Release {
        version: version.to_string(),
        binary_url,
        checksum_url,
    }))
}

/// Downloads the release, checks it against its checksum and puts it in place of the running
/// binary. Returns the binary's path, to restart from.
pub fn install(agent: &dlc::Agent, release: &Release) -> anyhow::Result<PathBuf> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let checksum = agent
        .get(&release.checksum_url)
        .call()?
        .body_mut()
        .read_to_string()?;
    let expected = checksum
        .split_whitespace()
        .next()
        .context("the checksum file is empty")?
        .to_lowercase();
    let binary = agent
        .get(&release.binary_url)
        .call()?
        .body_mut()
        .with_config()
        .limit(MAX_DOWNLOAD)
        .read_to_vec()?;
    let actual: String = Sha256::digest(&binary)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if actual != expected {
        bail!("the download doesn't match its checksum");
    }
    replace(&exe, &binary)?;
    Ok(exe)
}

/// Written next to the binary first and renamed over it, so the running process keeps its old
/// file and a failed write never leaves half a binary.
fn replace(exe: &Path, binary: &[u8]) -> anyhow::Result<()> {
    let name = exe.file_name().context("the binary has no file name")?;
    let staged = exe.with_file_name(format!(".{}.new", name.to_string_lossy()));
    fs::write(&staged, binary).with_context(|| format!("can't write next to {}", exe.display()))?;
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))?;
    fs::rename(&staged, exe).inspect_err(|_| {
        let _ = fs::remove_file(&staged);
    })?;
    Ok(())
}

/// Compares `1.2.3` style versions. A pre-release (`2.0.0-beta.1`) is older than its release.
fn is_newer(candidate: &str, current: &str) -> bool {
    fn parse(version: &str) -> (Vec<u64>, bool) {
        let (core, pre) = match version.split_once('-') {
            Some((core, _)) => (core, true),
            None => (version, false),
        };
        let numbers = core.split('.').map(|n| n.parse().unwrap_or(0)).collect();
        (numbers, pre)
    }
    let (new, new_pre) = parse(candidate);
    let (old, old_pre) = parse(current);
    let width = new.len().max(old.len());
    let pad = |v: Vec<u64>| -> Vec<u64> {
        let mut v = v;
        v.resize(width, 0);
        v
    };
    match pad(new).cmp(&pad(old)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => old_pre && !new_pre,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare() {
        assert!(is_newer("2.0.0", "1.8.0"));
        assert!(is_newer("2.0.1", "2.0"));
        assert!(is_newer("2.0.0", "2.0.0-beta.2"));
        assert!(!is_newer("2.0.0-beta.2", "2.0.0"));
        assert!(!is_newer("1.8.0", "2.0.0"));
        assert!(!is_newer("2.0.0", "2.0.0"));
    }

    #[test]
    fn replace_swaps_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("app");
        fs::write(&exe, b"old").unwrap();
        replace(&exe, b"new").unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        assert_eq!(
            fs::metadata(&exe).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

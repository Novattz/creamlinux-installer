//! Downloaded unlocker releases in ~/.cache/creamlinux/<unlocker>/<version>/, with versions.json
//! naming the newest of each.

use std::{
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::game::Unlocker;

pub struct Release {
    repo: &'static str,
    folder: &'static str,
    /// Every file an install needs. A version folder missing one is downloaded again.
    pub files: &'static [&'static str],
    asset: fn(&str) -> String,
    /// Where a file from the zip goes in the version folder, None to leave it out.
    place: fn(&Path) -> Option<PathBuf>,
}

pub fn release(unlocker: Unlocker) -> Option<&'static Release> {
    match unlocker {
        Unlocker::CreamLinux => Some(&CREAMLINUX),
        Unlocker::Smoke => Some(&SMOKE),
        Unlocker::Koaloader => Some(&KOALOADER),
        Unlocker::ScreamApi => None,
    }
}

static CREAMLINUX: Release = Release {
    repo: "anticitizn/creamlinux",
    folder: "creamlinux",
    files: &[
        "cream.sh",
        "cream_api.ini",
        "lib32Creamlinux.so",
        "lib64Creamlinux.so",
    ],
    asset: |_| "creamlinux.zip".to_string(),
    place: |path| base_name(path).map(PathBuf::from),
};

/// SmokeAPI moved to its own repo as Smoke with v5. The cache folder keeps the old name.
static SMOKE: Release = Release {
    repo: "acidicoala/smoke",
    folder: "smokeapi",
    files: &[
        "smoke32.dll",
        "smoke64.dll",
        "libsmoke32.so",
        "libsmoke64.so",
    ],
    asset: |version| format!("smoke-{version}.zip"),
    place: |path| {
        let name = base_name(path)?;
        let lower = name.to_lowercase();
        (lower.ends_with(".dll") || lower.ends_with(".so")).then(|| PathBuf::from(name))
    },
};

/// One build per DLL name and bitness, each in its own folder: `version-64/version.dll`.
static KOALOADER: Release = Release {
    repo: "acidicoala/Koaloader",
    folder: "koaloader",
    files: &["version-32/version.dll", "version-64/version.dll"],
    asset: |version| format!("Koaloader-{version}.zip"),
    place: |path| {
        let name = base_name(path)?;
        let folder = base_name(path.parent()?)?;
        let stem = name.strip_suffix(".dll")?;
        let expected = [format!("{stem}-32"), format!("{stem}-64")];
        expected
            .contains(&folder)
            .then(|| Path::new(&folder).join(&name))
    },
};

fn base_name(path: &Path) -> Option<String> {
    Some(path.file_name()?.to_string_lossy().into_owned())
}

// Koaloader's zip is about 75 MB, this only stops a runaway download.
const MAX_DOWNLOAD: u64 = 128 * 1024 * 1024;

#[derive(Serialize, Deserialize, Default)]
struct Versions {
    #[serde(default)]
    smokeapi: Latest,
    #[serde(default)]
    creamlinux: Latest,
    #[serde(default)]
    screamapi: Latest,
    #[serde(default)]
    koaloader: Latest,
}

#[derive(Serialize, Deserialize, Default)]
struct Latest {
    #[serde(default)]
    latest: String,
}

impl Versions {
    fn slot(&mut self, unlocker: Unlocker) -> &mut Latest {
        match unlocker {
            Unlocker::CreamLinux => &mut self.creamlinux,
            Unlocker::Smoke => &mut self.smokeapi,
            Unlocker::ScreamApi => &mut self.screamapi,
            Unlocker::Koaloader => &mut self.koaloader,
        }
    }
}

pub struct UnlockerCache {
    root: PathBuf,
}

impl UnlockerCache {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// The newest version on disk with every file present.
    pub fn latest(&self, unlocker: Unlocker) -> Option<String> {
        let version = std::mem::take(&mut self.versions().slot(unlocker).latest);
        (!version.is_empty() && self.is_complete(unlocker, &version)).then_some(version)
    }

    /// The folder holding the files of `latest`.
    pub fn files(&self, unlocker: Unlocker) -> Option<(String, PathBuf)> {
        let version = self.latest(unlocker)?;
        let dir = self.dir(unlocker, &version)?;
        Some((version, dir))
    }

    fn dir(&self, unlocker: Unlocker, version: &str) -> Option<PathBuf> {
        Some(self.root.join(release(unlocker)?.folder).join(version))
    }

    fn is_complete(&self, unlocker: Unlocker, version: &str) -> bool {
        let (Some(release), Some(dir)) = (release(unlocker), self.dir(unlocker, version)) else {
            return false;
        };
        release.files.iter().all(|file| dir.join(file).is_file())
    }

    fn versions(&self) -> Versions {
        fs::read_to_string(self.root.join("versions.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn set_latest(&self, unlocker: Unlocker, version: &str) -> anyhow::Result<()> {
        let mut versions = self.versions();
        versions.slot(unlocker).latest = version.to_string();
        fs::create_dir_all(&self.root)?;
        fs::write(
            self.root.join("versions.json"),
            serde_json::to_string_pretty(&versions)?,
        )?;
        Ok(())
    }

    /// Asks GitHub for the newest release and downloads it unless it's already here.
    /// Returns the version that's now the latest.
    pub fn refresh(&self, agent: &ureq::Agent, unlocker: Unlocker) -> anyhow::Result<String> {
        let release = release(unlocker).context("no download for this unlocker yet")?;
        let url = format!(
            "https://api.github.com/repos/{}/releases/latest",
            release.repo
        );
        let info: Value = agent.get(&url).call()?.body_mut().read_json()?;
        let version = info
            .get("tag_name")
            .and_then(Value::as_str)
            .context("GitHub answered without a tag name")?
            .to_string();
        if version.is_empty() || version.contains(['/', '\\']) || version.starts_with('.') {
            bail!("unexpected release tag {version:?}");
        }
        if !self.is_complete(unlocker, &version) {
            let url = format!(
                "https://github.com/{}/releases/download/{version}/{}",
                release.repo,
                (release.asset)(&version)
            );
            log::info!("downloading {} {version}", unlocker.name());
            let zip = agent
                .get(&url)
                .call()?
                .body_mut()
                .with_config()
                .limit(MAX_DOWNLOAD)
                .read_to_vec()?;
            let dir = self.root.join(release.folder).join(&version);
            extract(&zip, release, &dir)?;
            if !self.is_complete(unlocker, &version) {
                bail!(
                    "the {} {version} download is missing files",
                    unlocker.name()
                );
            }
        }
        self.set_latest(unlocker, &version)?;
        Ok(version)
    }
}

/// Unpacks into a temporary folder next to `dir` first, so a failed download never leaves a
/// half-filled version folder that looks complete.
fn extract(zip: &[u8], release: &Release, dir: &Path) -> anyhow::Result<()> {
    let parent = dir.parent().context("cache folder has no parent")?;
    fs::create_dir_all(parent)?;
    let partial = parent.join(format!(
        ".{}.partial",
        dir.file_name().unwrap_or_default().to_string_lossy()
    ));
    let _ = fs::remove_dir_all(&partial);
    fs::create_dir_all(&partial)?;

    let mut archive = zip::ZipArchive::new(Cursor::new(zip))?;
    for ix in 0..archive.len() {
        let mut file = archive.by_index(ix)?;
        if file.is_dir() {
            continue;
        }
        let raw = file.name()?.into_owned();
        let Some(relative) = (release.place)(Path::new(&raw)) else {
            continue;
        };
        // Built from plain names only, so nothing in the zip can write outside the folder.
        if !relative
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            continue;
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let target = partial.join(&relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&target, bytes)?;
        if relative.extension().is_some_and(|ext| ext == "sh") {
            super::make_executable(&target)?;
        }
    }

    let _ = fs::remove_dir_all(dir);
    fs::rename(&partial, dir)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in files {
            out.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            out.write_all(bytes).unwrap();
        }
        out.finish().unwrap().into_inner()
    }

    #[test]
    fn extracts_flat_and_keeps_old_versions_json_fields() {
        let dir = tempfile::tempdir().unwrap();
        let cache = UnlockerCache::new(dir.path().to_path_buf());
        fs::write(
            dir.path().join("versions.json"),
            r#"{"smokeapi":{"latest":""},"creamlinux":{"latest":""},"screamapi":{"latest":""},"koaloader":{"latest":"v3.0.4"}}"#,
        )
        .unwrap();

        let zip = zip_of(&[
            ("smoke64.dll", b"a"),
            ("smoke32.dll", b"b"),
            ("libsmoke64.so", b"c"),
            ("libsmoke32.so", b"d"),
            ("README.txt", b"e"),
            ("../../escape.dll", b"f"),
        ]);
        let target = dir.path().join("smokeapi/v9");
        extract(&zip, &SMOKE, &target).unwrap();
        assert!(target.join("smoke64.dll").is_file());
        assert!(target.join("escape.dll").is_file());
        assert!(!target.join("README.txt").exists());
        assert!(!dir.path().join("escape.dll").exists());

        cache.set_latest(Unlocker::Smoke, "v9").unwrap();
        assert_eq!(cache.latest(Unlocker::Smoke).as_deref(), Some("v9"));
        assert_eq!(cache.latest(Unlocker::CreamLinux), None);
        let text = fs::read_to_string(dir.path().join("versions.json")).unwrap();
        assert!(text.contains("v3.0.4"));
    }

    #[test]
    fn koaloader_keeps_its_build_folders() {
        let dir = tempfile::tempdir().unwrap();
        let zip = zip_of(&[
            ("Koaloader.config.json", b"{}"),
            ("version-32/version.dll", b"a"),
            ("version-64/version.dll", b"b"),
            ("winmm-64/winmm.dll", b"c"),
            ("winmm-64/../../evil.dll", b"d"),
            ("other/version.dll", b"e"),
        ]);
        let target = dir.path().join("koaloader/v3");
        extract(&zip, &KOALOADER, &target).unwrap();
        assert_eq!(
            fs::read(target.join("version-64/version.dll")).unwrap(),
            b"b"
        );
        assert!(target.join("winmm-64/winmm.dll").is_file());
        assert!(!target.join("Koaloader.config.json").exists());
        assert!(!target.join("other").exists());
        assert!(!dir.path().join("evil.dll").exists());
        let cache = UnlockerCache::new(dir.path().to_path_buf());
        cache.set_latest(Unlocker::Koaloader, "v3").unwrap();
        assert_eq!(cache.latest(Unlocker::Koaloader).as_deref(), Some("v3"));
    }
}

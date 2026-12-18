//! Votes and reports, see `creamlinux_core::votes`. The salt and a copy of your own reports are
//! kept in the cache folder.

use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    thread,
};

use anyhow::Context;
use creamlinux_core::{
    Unlocker, dlc,
    votes::{self, Report, Votes},
};
use serde::{Deserialize, Serialize};

const SALT_FILE: &str = "salt";
const SALT_LENGTH: usize = 32;
const REPORTS_FILE: &str = "reports.json";

/// One of your own reports, kept so the page shows how you voted.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct LocalReport {
    pub game_id: String,
    pub unlocker: String,
    pub worked: bool,
}

fn reports_path() -> Option<PathBuf> {
    Some(crate::paths::cache_dir()?.join(REPORTS_FILE))
}

pub fn load_local() -> Vec<LocalReport> {
    reports_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Your vote for this game and unlocker, if you sent one.
pub fn own_vote(reports: &[LocalReport], app_id: u32, unlocker: Unlocker) -> Option<bool> {
    let name = votes::api_name(unlocker)?;
    let id = app_id.to_string();
    reports
        .iter()
        .find(|r| r.game_id == id && r.unlocker == name)
        .map(|r| r.worked)
}

fn save_local(report: LocalReport) -> anyhow::Result<Vec<LocalReport>> {
    let path = reports_path().context("HOME is not set")?;
    let mut reports = load_local();
    match reports
        .iter_mut()
        .find(|r| r.game_id == report.game_id && r.unlocker == report.unlocker)
    {
        Some(existing) => *existing = report,
        None => reports.push(report),
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(&path, serde_json::to_string_pretty(&reports)?)?;
    Ok(reports)
}

/// The salt, made on first use.
fn salt(cache: &Path) -> anyhow::Result<String> {
    let path = cache.join(SALT_FILE);
    match fs::read_to_string(&path) {
        Ok(salt) if salt.trim().len() == SALT_LENGTH => return Ok(salt.trim().to_string()),
        Ok(_) => log::warn!("the reporting salt is malformed, making a new one"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut bytes = [0u8; SALT_LENGTH];
    fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    // 256 isn't a multiple of 62, the slight bias doesn't matter for a salt.
    let salt: String = bytes
        .iter()
        .map(|b| ALPHABET[*b as usize % ALPHABET.len()] as char)
        .collect();
    fs::create_dir_all(cache)?;
    fs::write(&path, &salt)?;
    Ok(salt)
}

pub fn fetch(agent: dlc::Agent, app_id: u32) -> async_channel::Receiver<Vec<Votes>> {
    let (tx, rx) = async_channel::bounded(1);
    thread::spawn(move || {
        let found = votes::fetch(&agent, app_id).unwrap_or_else(|error| {
            log::warn!("no votes for {app_id}: {error:#}");
            Vec::new()
        });
        let _ = tx.send_blocking(found);
    });
    rx
}

/// Sends a report and keeps a copy. Returns your reports as they are now.
pub fn send(
    agent: dlc::Agent,
    app_id: u32,
    game_path: PathBuf,
    unlocker: Unlocker,
    worked: bool,
) -> async_channel::Receiver<Result<Vec<LocalReport>, String>> {
    let (tx, rx) = async_channel::bounded(1);
    thread::spawn(move || {
        let result = (|| {
            let name = votes::api_name(unlocker).context("this unlocker isn't reported")?;
            let cache = crate::paths::cache_dir().context("HOME is not set")?;
            let machine_id =
                fs::read_to_string("/etc/machine-id").context("can't read /etc/machine-id")?;
            let report = Report {
                user_hash: votes::user_hash(
                    &machine_id,
                    &game_path.to_string_lossy(),
                    &salt(&cache)?,
                ),
                game_id: app_id.to_string(),
                unlocker: name.to_string(),
                worked,
            };
            votes::send(&agent, &report)?;
            save_local(LocalReport {
                game_id: report.game_id,
                unlocker: report.unlocker,
                worked,
            })
        })()
        .map_err(|error: anyhow::Error| format!("{error:#}"));
        if let Err(error) = &result {
            log::warn!("report for {app_id} failed: {error}");
        }
        let _ = tx.send_blocking(result);
    });
    rx
}

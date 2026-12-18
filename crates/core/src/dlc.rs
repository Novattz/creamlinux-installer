//! DLC lists from api.steamcmd.net, cached on disk. The API answers one app per request, so a
//! game with 60 DLCs is 61 requests the first time. Names never change, so the cache keeps them.

use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dlc {
    pub id: u32,
    pub name: String,
}

/// How long a cached list counts as fresh. After that it's still shown, then refreshed.
pub const FRESH_FOR: Duration = Duration::from_secs(24 * 60 * 60);
// steamcmd.net is a free service, don't hammer it.
const REQUEST_GAP: Duration = Duration::from_millis(100);

pub use ureq::Agent;

pub fn agent(user_agent: &str) -> Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .user_agent(user_agent)
        .build()
        .into()
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CachedList {
    /// Unix seconds.
    pub fetched_at: u64,
    pub dlcs: Vec<Dlc>,
}

impl CachedList {
    pub fn is_fresh(&self) -> bool {
        now().saturating_sub(self.fetched_at) < FRESH_FOR.as_secs()
    }
}

/// One JSON file per game in `dir`.
pub struct Cache {
    dir: PathBuf,
}

impl Cache {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn path(&self, app_id: u32) -> PathBuf {
        self.dir.join(format!("{app_id}.json"))
    }

    pub fn load(&self, app_id: u32) -> Option<CachedList> {
        let text = fs::read_to_string(self.path(app_id)).ok()?;
        match serde_json::from_str(&text) {
            Ok(list) => Some(list),
            Err(error) => {
                log::warn!("ignoring broken DLC cache for {app_id}: {error}");
                None
            }
        }
    }

    pub fn save(&self, app_id: u32, dlcs: &[Dlc]) -> anyhow::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let list = CachedList {
            fetched_at: now(),
            dlcs: dlcs.to_vec(),
        };
        write_atomic(&self.path(app_id), &serde_json::to_vec_pretty(&list)?)
    }
}

/// Every DLC of a game, calling `on_found` as each name comes in. Names already in `known` aren't
/// fetched again. DLCs Steam has no name for (unreleased or removed) are left out.
pub fn fetch(
    agent: &ureq::Agent,
    app_id: u32,
    known: &HashMap<u32, String>,
    mut on_found: impl FnMut(&Dlc),
) -> anyhow::Result<Vec<Dlc>> {
    let info = app_info(agent, app_id)?;
    let ids = dlc_ids(&info);
    let mut found = Vec::with_capacity(ids.len());
    for id in ids {
        let name = match known.get(&id) {
            Some(name) => Some(name.clone()),
            None => {
                thread::sleep(REQUEST_GAP);
                match app_info(agent, id) {
                    Ok(info) => app_name(&info),
                    Err(error) => {
                        log::warn!("no name for DLC {id}: {error:#}");
                        None
                    }
                }
            }
        };
        if let Some(name) = name {
            let dlc = Dlc { id, name };
            on_found(&dlc);
            found.push(dlc);
        }
    }
    Ok(found)
}

fn app_info(agent: &ureq::Agent, app_id: u32) -> anyhow::Result<Value> {
    let url = format!("https://api.steamcmd.net/v1/info/{app_id}");
    let mut body: Value = agent.get(&url).call()?.body_mut().read_json()?;
    if body.get("status").and_then(Value::as_str) != Some("success") {
        bail!("steamcmd.net had no data for {app_id}");
    }
    body.get_mut("data")
        .and_then(|data| data.get_mut(app_id.to_string()))
        .map(Value::take)
        .context("steamcmd.net answer has no data for the app")
}

/// One app's store name, for a DLC added by id. None when steamcmd.net has no name for it.
pub fn name(agent: &ureq::Agent, app_id: u32) -> anyhow::Result<Option<String>> {
    Ok(app_name(&app_info(agent, app_id)?))
}

/// The exe Steam starts the Windows build with, relative to the game folder. Also from
/// steamcmd.net, since Steam's own appinfo.vdf is a binary format.
pub fn launch_exe(agent: &ureq::Agent, app_id: u32) -> anyhow::Result<Option<String>> {
    Ok(windows_launch_exe(&app_info(agent, app_id)?))
}

/// A launch entry with no oslist runs everywhere. A 64-bit one wins.
fn windows_launch_exe(info: &Value) -> Option<String> {
    let entries: Vec<&Value> = info
        .pointer("/config/launch")?
        .as_object()?
        .values()
        .filter(|entry| {
            entry
                .pointer("/config/oslist")
                .and_then(Value::as_str)
                .is_none_or(|os| os.contains("windows"))
        })
        .filter(|entry| entry.get("executable").and_then(Value::as_str).is_some())
        .collect();
    let is_64 =
        |entry: &&&Value| entry.pointer("/config/osarch").and_then(Value::as_str) == Some("64");
    entries
        .iter()
        .find(is_64)
        .or(entries.first())
        .and_then(|entry| entry.get("executable")?.as_str())
        .map(str::to_string)
}

/// Two places list DLC and neither is complete: `extended.listofdlc` and each depot's `dlcappid`.
fn dlc_ids(info: &Value) -> BTreeSet<u32> {
    let mut ids = BTreeSet::new();
    if let Some(list) = info.pointer("/extended/listofdlc").and_then(Value::as_str) {
        ids.extend(
            list.split(',')
                .filter_map(|id| id.trim().parse::<u32>().ok()),
        );
    }
    if let Some(depots) = info.get("depots").and_then(Value::as_object) {
        for depot in depots.values() {
            let id = depot.get("dlcappid").and_then(|value| {
                value
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .or_else(|| value.as_str()?.parse().ok())
            });
            ids.extend(id);
        }
    }
    ids
}

fn app_name(info: &Value) -> Option<String> {
    let name = info.pointer("/common/name")?.as_str()?.trim();
    (!name.is_empty() && !name.eq_ignore_ascii_case("unknown")).then(|| name.to_string())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let temp = path.with_extension("tmp");
    fs::write(&temp, bytes)?;
    fs::rename(&temp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dlc_ids_merge_both_sources() {
        let info = serde_json::json!({
            "extended": { "listofdlc": "30, 10,abc" },
            "depots": {
                "1": { "dlcappid": "20" },
                "2": { "dlcappid": 10 },
                "branches": {}
            }
        });
        assert_eq!(dlc_ids(&info).into_iter().collect::<Vec<_>>(), [10, 20, 30]);
    }

    #[test]
    fn launch_exe_prefers_windows_64() {
        let info = serde_json::json!({"config": {"launch": {
            "0": {"executable": "game.sh", "config": {"oslist": "linux"}},
            "1": {"executable": "bin\\Game32.exe", "config": {"oslist": "windows", "osarch": "32"}},
            "2": {"executable": "bin\\Game64.exe", "config": {"oslist": "windows", "osarch": "64"}}
        }}});
        assert_eq!(
            windows_launch_exe(&info).as_deref(),
            Some("bin\\Game64.exe")
        );
        assert_eq!(windows_launch_exe(&serde_json::json!({})), None);
    }

    #[test]
    fn unknown_names_are_skipped() {
        assert_eq!(
            app_name(&serde_json::json!({"common": {"name": "Unknown"}})),
            None
        );
        assert_eq!(
            app_name(&serde_json::json!({"common": {"name": " Expansion "}})),
            Some("Expansion".into())
        );
    }

    #[test]
    fn cache_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().join("dlc"));
        assert!(cache.load(1).is_none());
        let dlcs = vec![Dlc {
            id: 2,
            name: "Two".into(),
        }];
        cache.save(1, &dlcs).unwrap();
        let loaded = cache.load(1).unwrap();
        assert_eq!(loaded.dlcs, dlcs);
        assert!(loaded.is_fresh());
    }
}

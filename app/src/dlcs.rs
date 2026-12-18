//! A game's DLC list: loaded off the UI thread from the unlocker's own file and the disk cache
//! first, so something shows at once, then from steamcmd.net when the cache is missing or stale.
//! Also where on and off are saved back to the unlocker.

use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    thread,
};

use creamlinux_core::{
    Game, Store, Unlocker,
    cream_ini::{self, Entry},
    dlc::{self, Dlc},
    unlocker::smoke,
};

use crate::jobs::Dlcs;

pub enum DlcEvent {
    /// Smoke's settings and the DLCs added to it by id.
    Smoke {
        added: Vec<Dlc>,
        options: SmokeOptions,
    },
    /// The whole list as known so far, from local files.
    Replace(Vec<Entry>),
    Found(Entry),
    Finished(Result<(), String>),
}

#[derive(Clone, Copy)]
pub struct SmokeOptions {
    pub logging: bool,
    pub inventory: bool,
}

/// Which unlocker keeps the on and off state. Without one everything starts on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    Nowhere,
    CreamLinux,
    Smoke,
}

impl Saved {
    pub fn of(game: &Game) -> Self {
        let has = |unlocker| {
            game.installed.iter().any(|i| i.unlocker == unlocker)
                && game.conflict() != Some(unlocker)
        };
        if has(Unlocker::CreamLinux) {
            Saved::CreamLinux
        } else if has(Unlocker::Smoke) {
            Saved::Smoke
        } else {
            Saved::Nowhere
        }
    }
}

pub struct Request {
    pub app_id: u32,
    pub game_dir: PathBuf,
    pub saved: Saved,
    pub cache_dir: Option<PathBuf>,
    pub agent: dlc::Agent,
}

pub fn load(request: Request) -> async_channel::Receiver<DlcEvent> {
    let (tx, rx) = async_channel::unbounded();
    thread::spawn(move || {
        let result = run(&request, &tx).map_err(|error| format!("{error:#}"));
        if let Err(error) = &result {
            log::warn!("DLC list for {}: {error}", request.app_id);
        }
        let _ = tx.send_blocking(DlcEvent::Finished(result));
    });
    rx
}

fn run(request: &Request, tx: &async_channel::Sender<DlcEvent>) -> anyhow::Result<()> {
    // Listed DLCs with their state, and whether one missing from the list is on.
    let (listed, missing_on): (Vec<Entry>, bool) = match request.saved {
        Saved::Nowhere => (Vec::new(), true),
        // CreamLinux only unlocks what's listed.
        Saved::CreamLinux => match cream_ini::read(&request.game_dir) {
            Ok(entries) => (entries, false),
            Err(error) => {
                log::warn!("can't read {}: {error:#}", cream_ini::FILE_NAME);
                (Vec::new(), true)
            }
        },
        // Smoke unlocks everything it isn't told to lock.
        Saved::Smoke => match smoke::read_config(&request.game_dir) {
            Ok(config) => {
                let locked = config.locked();
                let added = config.extra_dlcs(request.app_id);
                let listed = added
                    .iter()
                    .map(|dlc| Entry {
                        dlc: dlc.clone(),
                        enabled: !locked.contains(&dlc.id),
                    })
                    .chain(locked.iter().map(|id| Entry {
                        dlc: Dlc {
                            id: *id,
                            name: String::new(),
                        },
                        enabled: false,
                    }))
                    .collect();
                let _ = tx.send_blocking(DlcEvent::Smoke {
                    added,
                    options: SmokeOptions {
                        logging: config.logging(),
                        inventory: config.inventory(),
                    },
                });
                (listed, true)
            }
            Err(error) => {
                log::warn!("can't read the Smoke config: {error:#}");
                (Vec::new(), true)
            }
        },
    };
    let states: HashMap<u32, bool> = listed.iter().map(|e| (e.dlc.id, e.enabled)).collect();
    let entry = |dlc: dlc::Dlc| Entry {
        enabled: states.get(&dlc.id).copied().unwrap_or(missing_on),
        dlc,
    };

    let cache = request
        .cache_dir
        .as_ref()
        .map(|dir| dlc::Cache::new(dir.join("dlc")));
    let cached = cache.as_ref().and_then(|cache| cache.load(request.app_id));

    // A locked DLC from Smoke's config has no name, the cache or steamcmd.net fills it in.
    let mut known: HashMap<u32, String> = HashMap::new();
    for dlc in listed
        .iter()
        .map(|e| &e.dlc)
        .chain(cached.iter().flat_map(|c| &c.dlcs))
    {
        let name = known.entry(dlc.id).or_default();
        if name.is_empty() {
            name.clone_from(&dlc.name);
        }
    }
    let mut initial: Vec<Entry> = known
        .iter()
        .filter(|(_, name)| !name.is_empty())
        .map(|(id, name)| {
            entry(dlc::Dlc {
                id: *id,
                name: name.clone(),
            })
        })
        .collect();
    initial.sort_by_key(|e| e.dlc.id);
    let _ = tx.send_blocking(DlcEvent::Replace(initial));

    if cached.as_ref().is_some_and(|cached| cached.is_fresh()) {
        return Ok(());
    }
    known.retain(|_, name| !name.is_empty());
    let fetched = dlc::fetch(&request.agent, request.app_id, &known, |dlc| {
        let _ = tx.send_blocking(DlcEvent::Found(entry(dlc.clone())));
    })?;
    if let Some(cache) = &cache {
        cache.save(request.app_id, &fetched)?;
    }
    Ok(())
}

/// Writes on and off where the installed unlocker reads it. Nothing to do without one.
pub fn save(game: &Game, dlcs: &Dlcs) -> anyhow::Result<()> {
    let Store::Steam { app_id } = game.store else {
        return Ok(());
    };
    match Saved::of(game) {
        Saved::Nowhere => Ok(()),
        Saved::CreamLinux => cream_ini::write(&game.path, app_id, &dlcs.entries),
        Saved::Smoke => {
            let mut config = smoke::read_config(&game.path)?;
            let locked: BTreeSet<u32> = dlcs
                .entries
                .iter()
                .filter(|e| !e.enabled)
                .map(|e| e.dlc.id)
                .collect();
            config.set_locked(&locked);
            config.set_extra_dlcs(app_id, &dlcs.added);
            smoke::write_config(&game.path, &config)
        }
    }
}

/// Sets Smoke's logging and inventory options.
pub fn save_smoke_options(game: &Game, options: SmokeOptions) -> anyhow::Result<()> {
    let mut config = smoke::read_config(&game.path)?;
    config.set_logging(options.logging);
    config.set_inventory(options.inventory);
    smoke::write_config(&game.path, &config)
}

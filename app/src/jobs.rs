//! Installs, updates and removes, one thread per job. Each reports its steps so the game page,
//! the library and the status bar can show what's happening.

use std::{path::PathBuf, thread};

use anyhow::{Context, bail};
use creamlinux_core::{
    Game, Runtime, Store, Unlocker,
    cream_ini::{self, Entry},
    dlc::{self, Dlc},
    manifest::{self, ProxyChoice},
    unlocker::{cache::UnlockerCache, creamlinux, smoke},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Install(Unlocker),
    /// Smoke in hook mode: steam_api stays. In Proton games Smoke goes next to the game exe, in
    /// native ones a launch option preloads it.
    InstallHook,
    /// Moves a Proton hook install to another DLL, see [`HookOptions`].
    ChangeProxy,
    Update(Unlocker),
    Remove(Unlocker),
}

impl Action {
    pub fn unlocker(self) -> Unlocker {
        match self {
            Action::Install(u) | Action::Update(u) | Action::Remove(u) => u,
            Action::InstallHook | Action::ChangeProxy => Unlocker::Smoke,
        }
    }

    pub fn verb(self) -> &'static str {
        match self {
            Action::Install(_) | Action::InstallHook => "Installing",
            Action::Update(_) => "Updating",
            Action::ChangeProxy => "Changing",
            Action::Remove(_) => "Removing",
        }
    }
}

pub struct Request {
    pub game: Game,
    pub action: Action,
    /// The DLC list with on and off, saved for the unlocker on install.
    pub dlcs: Dlcs,
    /// Which DLL a Proton hook install stands in for.
    pub hook: HookOptions,
    pub cache_root: PathBuf,
    pub agent: dlc::Agent,
}

pub struct Done {
    pub game: Game,
    /// How to put back what a remove took away. None when it can't be undone.
    pub undo: Option<Undo>,
    /// Something left for the user to do in Steam.
    pub note: Option<LaunchNote>,
}

pub struct Undo {
    pub action: Action,
    pub dlcs: Dlcs,
    pub hook: HookOptions,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct HookOptions {
    pub choice: ProxyChoice,
    /// The user confirmed replacing the game's own copy of the picked DLL.
    pub replace_shipped: bool,
}

/// A game's DLCs as the page shows them.
#[derive(Clone, Default)]
pub struct Dlcs {
    pub entries: Vec<Entry>,
    /// Added by id. Smoke finds the store's DLCs itself and only needs to be told about these.
    pub added: Vec<Dlc>,
}

pub struct LaunchNote {
    pub text: String,
    /// A launch option to copy.
    pub option: Option<String>,
}

pub enum JobEvent {
    Step(String),
    Finished(Result<Box<Done>, String>),
}

pub fn start(request: Request) -> async_channel::Receiver<JobEvent> {
    let (tx, rx) = async_channel::unbounded();
    thread::spawn(move || {
        let step = |text: &str| {
            let _ = tx.send_blocking(JobEvent::Step(text.to_string()));
        };
        let title = request.game.title.clone();
        let result = run(request, &step)
            .map(Box::new)
            .map_err(|error| format!("{error:#}"));
        if let Err(error) = &result {
            log::warn!("job for {title} failed: {error}");
        }
        let _ = tx.send_blocking(JobEvent::Finished(result));
    });
    rx
}

fn run(request: Request, step: &dyn Fn(&str)) -> anyhow::Result<Done> {
    let Request {
        mut game,
        action,
        dlcs,
        hook,
        cache_root,
        agent,
    } = request;
    let unlocker = action.unlocker();
    let dir = game.path.clone();
    let cache = UnlockerCache::new(cache_root);
    let mut undo = None;
    let mut note = None;

    match action {
        Action::Remove(Unlocker::CreamLinux) => {
            step("Removing CreamLinux files");
            let entries = cream_ini::read(&dir).unwrap_or_else(|_| dlcs.entries.clone());
            creamlinux::remove(&dir)?;
            undo = Some(Undo {
                action: Action::Install(Unlocker::CreamLinux),
                dlcs: Dlcs {
                    entries,
                    added: Vec::new(),
                },
                hook: HookOptions::default(),
            });
        }
        Action::Remove(Unlocker::Smoke) => {
            let manifest = manifest::read(&dir)?;
            let option = match (&manifest.smokeapi_hook, &manifest.smoke_preload) {
                (Some(hook), _) => Some(smoke::wine_override(hook)),
                (None, Some(_)) => Some(smoke::PRELOAD_OPTION.to_string()),
                (None, None) => None,
            };
            step(if option.is_some() {
                "Removing Smoke files"
            } else {
                "Putting the original steam_api back"
            });
            smoke::remove(&dir)?;
            let undo_hook = manifest
                .smokeapi_hook
                .map(|hook| HookOptions {
                    choice: hook.proxy_choice,
                    replace_shipped: hook.proxy_backup.is_some(),
                })
                .unwrap_or_default();
            if let Some(option) = option {
                undo = Some(Undo {
                    action: Action::InstallHook,
                    dlcs: dlcs.clone(),
                    hook: undo_hook,
                });
                note = Some(LaunchNote {
                    text: format!("Also take {option} out of the game's launch options in Steam."),
                    option: None,
                });
            } else {
                undo = Some(Undo {
                    action: Action::Install(Unlocker::Smoke),
                    dlcs: dlcs.clone(),
                    hook: undo_hook,
                });
            }
        }
        Action::InstallHook if game.runtime == Runtime::Native => {
            let (version, files) = cached(&cache, &agent, Unlocker::Smoke, step)?;
            step(&format!("Copying Smoke {version}"));
            smoke::install_preload(&dir, &files, &version)?;
            note = Some(LaunchNote {
                text: format!(
                    "Last step: add {} to the game's launch options in Steam.",
                    smoke::PRELOAD_OPTION
                ),
                option: Some(smoke::PRELOAD_OPTION.to_string()),
            });
        }
        Action::InstallHook => {
            step("Finding the game exe");
            let exe = crate::hooks::find_exe(&agent, &game)?;
            let (version, files) = cached(&cache, &agent, Unlocker::Smoke, step)?;
            step(&format!("Copying Smoke {version}"));
            let done = smoke::install_hook(
                &dir,
                &exe,
                &files,
                || cached(&cache, &agent, Unlocker::Koaloader, step).map(|(_, dir)| dir),
                &version,
                &hook.choice,
                hook.replace_shipped,
            )?;
            let mut text = format!(
                "Last step: add {} to the game's launch options in Steam.",
                smoke::wine_override(&done.hook)
            );
            if done.proxy_fallback {
                text.push_str(" Nothing in the game loads that DLL, so it may not work.");
            }
            note = Some(LaunchNote {
                text,
                option: Some(smoke::wine_override(&done.hook)),
            });
        }
        Action::ChangeProxy => {
            let before = manifest::read(&dir)?
                .smokeapi_hook
                .map(|hook| smoke::wine_override(&hook));
            let (version, files) = cached(&cache, &agent, Unlocker::Smoke, step)?;
            step("Swapping the DLL");
            let done = smoke::change_proxy(
                &dir,
                &files,
                || cached(&cache, &agent, Unlocker::Koaloader, step).map(|(_, dir)| dir),
                &version,
                &hook.choice,
                hook.replace_shipped,
            )?;
            let option = smoke::wine_override(&done.hook);
            if before.as_ref() != Some(&option) {
                let mut text = format!("Change the game's launch options in Steam to {option}.");
                if done.proxy_fallback {
                    text.push_str(" Nothing in the game loads that DLL, so it may not work.");
                }
                note = Some(LaunchNote {
                    text,
                    option: Some(option),
                });
            }
        }
        Action::Install(_) | Action::Update(_) => {
            let (version, files) = cached(&cache, &agent, unlocker, step)?;
            step(&format!("Copying {} {version}", unlocker.name()));
            match (action, unlocker) {
                (Action::Install(_), Unlocker::CreamLinux) => {
                    let Store::Steam { app_id } = game.store else {
                        bail!("CreamLinux is for Steam games");
                    };
                    creamlinux::install(&dir, &files, &version, app_id, &dlcs.entries)?;
                    note = Some(LaunchNote {
                        text: format!(
                            "Last step: add {} to the game's launch options in Steam.",
                            creamlinux::LAUNCH_OPTION
                        ),
                        option: Some(creamlinux::LAUNCH_OPTION.to_string()),
                    });
                }
                (Action::Update(_), Unlocker::CreamLinux) => {
                    creamlinux::update(&dir, &files, &version)?;
                }
                (_, Unlocker::Smoke) => {
                    smoke::install(&dir, game.runtime, &game.api_files, &files, &version)?;
                }
                _ => bail!("{} can't be installed yet", unlocker.name()),
            }
        }
        Action::Remove(other) => bail!("{} can't be removed yet", other.name()),
    }

    step("Checking the game folder");
    game.refresh();
    // A fresh Smoke install starts with the page's on and off. CreamLinux wrote its ini already.
    if matches!(
        action,
        Action::Install(Unlocker::Smoke) | Action::InstallHook
    ) {
        crate::dlcs::save(&game, &dlcs)?;
    }
    Ok(Done { game, undo, note })
}

/// The newest downloaded release, downloaded first if there's none yet.
fn cached(
    cache: &UnlockerCache,
    agent: &dlc::Agent,
    unlocker: Unlocker,
    step: &dyn Fn(&str),
) -> anyhow::Result<(String, PathBuf)> {
    if let Some(found) = cache.files(unlocker) {
        return Ok(found);
    }
    step(&format!("Downloading {}", unlocker.name()));
    cache.refresh(agent, unlocker)?;
    cache
        .files(unlocker)
        .context("the download didn't end up in the cache")
}

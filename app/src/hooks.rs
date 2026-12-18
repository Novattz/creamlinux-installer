//! What Smoke's hook mode would do in a Proton game, worked out on a thread so the page can show
//! the DLL choice before installing. Finding the exe can take a steamcmd.net request.

use std::{path::PathBuf, thread};

use anyhow::Context;
use creamlinux_core::{
    Game, Store, dlc,
    manifest::{self, SmokeHook},
    pe,
    unlocker::smoke::{self, HookPlan},
};

pub struct HookInfo {
    pub plan: HookPlan,
    /// The hook install that's already there.
    pub installed: Option<SmokeHook>,
}

/// The exe hook mode targets: the installed one's, else Steam's launch config plus guessing.
pub fn find_exe(agent: &dlc::Agent, game: &Game) -> anyhow::Result<PathBuf> {
    if let Some(hook) = manifest::read(&game.path)?.smokeapi_hook {
        return Ok(game.path.join(hook.exe));
    }
    let Store::Steam { app_id } = game.store else {
        anyhow::bail!("hook mode is for Steam games");
    };
    let launch = dlc::launch_exe(agent, app_id).unwrap_or_else(|error| {
        log::warn!("no launch config for {app_id}: {error:#}");
        None
    });
    pe::game_exe(&game.path, launch.as_deref()).context("no Windows exe found in the game folder")
}

pub fn load(agent: dlc::Agent, game: Game) -> async_channel::Receiver<Result<HookInfo, String>> {
    let (tx, rx) = async_channel::bounded(1);
    thread::spawn(move || {
        let result = (|| {
            let exe = find_exe(&agent, &game)?;
            Ok(HookInfo {
                plan: smoke::plan_hook(&game.path, &exe)?,
                installed: manifest::read(&game.path)?.smokeapi_hook,
            })
        })()
        .map_err(|error: anyhow::Error| format!("{error:#}"));
        if let Err(error) = &result {
            log::warn!("hook plan for {}: {error}", game.title);
        }
        let _ = tx.send_blocking(result);
    });
    rx
}

use std::path::PathBuf;

use crate::art::Art;

#[derive(Debug, Clone)]
pub struct Game {
    pub store: Store,
    pub title: String,
    pub path: PathBuf,
    pub runtime: Runtime,
    /// steam_api.dll and steam_api64.dll, relative to `path`. Where SmokeAPI goes for Proton games.
    pub api_files: Vec<PathBuf>,
    pub installed: Vec<Installed>,
    pub art: Art,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Store {
    Steam { app_id: u32 },
    Epic { app_name: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runtime {
    Native,
    Proton,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unlocker {
    CreamLinux,
    Smoke,
    ScreamApi,
    Koaloader,
}

impl Unlocker {
    pub fn name(self) -> &'static str {
        match self {
            Unlocker::CreamLinux => "CreamLinux",
            Unlocker::Smoke => "Smoke",
            Unlocker::ScreamApi => "ScreamAPI",
            Unlocker::Koaloader => "Koaloader",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub unlocker: Unlocker,
    /// From the game's `creamlinux.json`. None when the files were found without a manifest entry.
    pub version: Option<String>,
    /// What the game needs in its Steam launch options for this to load.
    pub launch_option: Option<String>,
}

impl Game {
    pub fn is_unlocked(&self) -> bool {
        !self.installed.is_empty()
    }

    /// Files left over from an unlocker for the other build, usually after the game switched
    /// between native and Proton: CreamLinux in a Proton game, or Windows SmokeAPI DLLs in a native one.
    pub fn conflict(&self) -> Option<Unlocker> {
        self.installed
            .iter()
            .map(|installed| installed.unlocker)
            .find(|unlocker| match (unlocker, self.runtime) {
                (Unlocker::CreamLinux, Runtime::Proton) => true,
                (Unlocker::Smoke, Runtime::Native) => !self.api_files.is_empty(),
                _ => false,
            })
    }
}

impl Game {
    /// Looks at the folder again after something was installed or removed.
    pub fn refresh(&mut self) {
        let inspection = crate::inspect::inspect(&self.path);
        if let Store::Steam { .. } = self.store {
            self.runtime = inspection.runtime;
        }
        self.api_files = inspection.api_files;
        self.installed = inspection.installed;
    }

    pub fn installed_version(&self, unlocker: Unlocker) -> Option<&str> {
        self.installed
            .iter()
            .find(|installed| installed.unlocker == unlocker)
            .and_then(|installed| installed.version.as_deref())
    }
}

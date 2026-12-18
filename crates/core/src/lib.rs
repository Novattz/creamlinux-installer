//! Game scanning, unlocker installs and config. No UI in here.

pub mod art;
pub mod cream_ini;
pub mod dlc;
pub mod epic;
pub mod game;
pub mod inspect;
pub mod manifest;
pub mod pe;
pub mod smoke_config;
pub mod steam;
pub mod unlocker;
pub mod vdf;
pub mod votes;

pub use game::{Game, Installed, Runtime, Store, Unlocker};

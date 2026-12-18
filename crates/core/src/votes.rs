//! Community reports on api.shibe.fun: whether an unlocker worked for a game.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Unlocker;

const API: &str = "https://api.shibe.fun/v1";

#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Votes {
    pub unlocker: String,
    pub success: u32,
    pub fail: u32,
}

#[derive(Serialize, Debug)]
pub struct Report {
    pub user_hash: String,
    pub game_id: String,
    pub unlocker: String,
    pub worked: bool,
}

/// The API's name for an unlocker. Hook mode is Smoke too. Epic unlockers aren't reported.
pub fn api_name(unlocker: Unlocker) -> Option<&'static str> {
    match unlocker {
        Unlocker::CreamLinux => Some("creamlinux"),
        Unlocker::Smoke => Some("smokeapi"),
        Unlocker::ScreamApi | Unlocker::Koaloader => None,
    }
}

pub fn fetch(agent: &ureq::Agent, app_id: u32) -> anyhow::Result<Vec<Votes>> {
    Ok(agent
        .get(format!("{API}/votes/{app_id}"))
        .call()?
        .body_mut()
        .read_json()?)
}

pub fn send(agent: &ureq::Agent, report: &Report) -> anyhow::Result<()> {
    agent.post(format!("{API}/report")).send_json(report)?;
    Ok(())
}

/// The anonymous id: sha256 of the machine id, the game's folder and a random salt kept on this
/// machine. Deleting the salt makes later reports unlinkable to earlier ones. Changing how it's
/// made would count every user again.
pub fn user_hash(machine_id: &str, game_path: &str, salt: &str) -> String {
    let digest = Sha256::digest(format!("{}{game_path}{salt}", machine_id.trim()));
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_matches_v1() {
        // printf '%s' 'abc/games/xsalt' | sha256sum
        assert_eq!(
            user_hash("abc\n", "/games/x", "salt"),
            "315819860ec1690d14e2976d112fced267543c074ed193ccdb476b21a016ffaf"
        );
    }
}

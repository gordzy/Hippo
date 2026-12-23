//! Optional Hippo accounts: "Sign in with Discord".
//!
//! Signing in is never required. When signed in, Hippo's social features (friends, invites)
//! go by the Discord name; capes stay with whichever Minecraft account is being played.
//!
//! Sign-in: a random state and PKCE verifier are made here, the browser opens Hippo's server at
//! `/auth/discord/start` with the state and the verifier's SHA-256, and this polls `/auth/poll`
//! with the verifier until the token is ready. Only this launcher can collect it.
//!
//! The token is kept in an owner-only file next to the launcher's accounts, and copied the same
//! way into each Hippo game folder (`config/hippo/hippo-account.json`) so the game can send it
//! with its presence check-in. It never goes on a command line or into logs, and the recording
//! mirror's folder never gets it.

use std::path::PathBuf;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

const SERVER: &str = "https://hippo.gordzyy.workers.dev";
const FILE: &str = "hippo-account.json";
const POLL_EVERY: Duration = Duration::from_secs(2);
const GIVE_UP_AFTER: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HippoAccount {
    pub token: String,
    pub id: String,
    pub name: String,
    pub username: String,
    pub avatar: Option<String>,
}

#[derive(serde::Deserialize)]
struct PollReply {
    token: String,
    account: Option<PublicAccount>,
}

#[derive(serde::Deserialize)]
struct PublicAccount {
    id: String,
    username: String,
    name: String,
    avatar: Option<String>,
}

fn store_path() -> Option<PathBuf> {
    oneclient_common::paths::auth_file().ok().map(|p| p.with_file_name(FILE))
}

/// The signed-in account, if any
pub fn current() -> Option<HippoAccount> {
    let bytes = std::fs::read(store_path()?).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn random_b64(bytes: usize) -> String {
    let mut out = Vec::with_capacity(bytes);
    while out.len() < bytes {
        out.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    }
    out.truncate(bytes);
    URL_SAFE_NO_PAD.encode(out)
}

/// The PKCE pair: the verifier kept here and the challenge sent to the browser
pub(crate) fn pkce() -> (String, String) {
    let verifier = random_b64(32);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())
}

/// Opens Discord in the browser and waits until the person has approved (or it times out)
pub async fn sign_in() -> Result<HippoAccount, String> {
    let state = random_b64(32);
    let (verifier, challenge) = pkce();
    crate::platform::open_url(&format!(
        "{SERVER}/auth/discord/start?state={state}&challenge={challenge}"
    ));

    let http = client()?;
    let started = std::time::Instant::now();
    loop {
        tokio::time::sleep(POLL_EVERY).await;
        if started.elapsed() > GIVE_UP_AFTER {
            return Err("Sign-in timed out. Try again.".into());
        }
        let reply = http
            .post(format!("{SERVER}/auth/poll"))
            .json(&serde_json::json!({ "state": state, "verifier": verifier }))
            .send()
            .await;
        let Ok(reply) = reply else { continue };
        match reply.status().as_u16() {
            200 => {
                let poll: PollReply = reply.json().await.map_err(|e| e.to_string())?;
                let account = poll.account.ok_or("Hippo's server didn't send your account")?;
                let signed_in = HippoAccount {
                    token: poll.token,
                    id: account.id,
                    name: account.name,
                    username: account.username,
                    avatar: account.avatar,
                };
                save(&signed_in).await?;
                return Ok(signed_in);
            }
            202 => continue,
            410 if started.elapsed() < Duration::from_secs(20) => {
                return Err("Discord sign-in isn't switched on yet.".into());
            }
            410 => return Err("Sign-in expired or was cancelled. Try again.".into()),
            _ => return Err("Hippo's server refused the sign-in. Try again.".into()),
        }
    }
}

/// Signs out here and on Hippo's server, and removes the token from every game folder
pub async fn sign_out() {
    if let Some(account) = current()
        && let Ok(http) = client()
    {
        let _ = http
            .post(format!("{SERVER}/auth/signout"))
            .bearer_auth(&account.token)
            .send()
            .await;
    }
    if let Some(path) = store_path() {
        let _ = std::fs::remove_file(path);
    }
    for dir in crate::view::hippo_game_dirs() {
        let _ = std::fs::remove_file(dir.join("config").join("hippo").join(FILE));
    }
}

async fn save(account: &HippoAccount) -> Result<(), String> {
    let path = store_path().ok_or("Couldn't find the launcher's data folder")?;
    polyio::write_json_atomic_private(&path, account)
        .await
        .map_err(|e| e.to_string())?;
    sync_to_games().await;
    Ok(())
}

/// What the game gets: only what it needs to say who's signed in
#[derive(serde::Serialize)]
struct GameCopy<'a> {
    token: &'a str,
    name: &'a str,
}

/// Copies the sign-in into every Hippo game folder (new instances included). Runs at start-up.
pub async fn sync_to_games() {
    let Some(account) = current() else { return };
    let copy = GameCopy { token: &account.token, name: &account.name };
    for dir in crate::view::hippo_game_dirs() {
        let path = dir.join("config").join("hippo").join(FILE);
        if let Err(err) = polyio::write_json_atomic_private(&path, &copy).await {
            tracing::warn!(%err, "could not share the Hippo sign-in with a game folder");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_server_rules() {
        let (verifier, challenge) = pkce();
        assert_eq!(verifier.len(), 43);
        assert_eq!(challenge.len(), 43);
        assert!(verifier.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        assert_eq!(challenge, URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())));
        assert_ne!(pkce().0, verifier);
    }

    #[test]
    fn game_copy_has_no_discord_ids() {
        let json = serde_json::to_string(&GameCopy { token: "t", name: "G" }).unwrap();
        assert_eq!(json, r#"{"token":"t","name":"G"}"#);
    }
}

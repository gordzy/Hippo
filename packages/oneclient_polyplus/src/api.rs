use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use tokio::sync::Mutex;
use uuid::Uuid;

use oneclient_auth::MinecraftAccount;

use crate::session::{build_socket_client, login, refresh};
use crate::{PlusError, REQUEST_TIMEOUT, base_url, plus_blocked};

pub(crate) const TOKEN_LIFETIME: Duration = Duration::from_secs(100 * 60);
const TOKEN_EXPIRY: Duration = Duration::from_secs(115 * 60);
const HANDOFF_TIMEOUT: Duration = Duration::from_secs(5);

static CLIENT: LazyLock<Result<reqwest::Client, String>> =
    LazyLock::new(|| build_socket_client().map_err(|err| err.to_string()));

type CachedTokens = HashMap<(String, Uuid), (String, Instant)>;

static TOKENS: LazyLock<Mutex<CachedTokens>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn client() -> Result<&'static reqwest::Client, PlusError> {
    CLIENT
        .as_ref()
        .map_err(|err| PlusError::Client(err.clone()))
}

pub(crate) async fn token_for(
    account: &MinecraftAccount,
    stale: Option<&str>,
) -> Result<String, PlusError> {
    let key = (base_url(), account.id);
    let mut tokens = TOKENS.lock().await;
    let cached = tokens
        .get(&key)
        .filter(|(token, _)| stale != Some(token.as_str()))
        .cloned();
    if let Some((token, issued)) = &cached
        && issued.elapsed() < TOKEN_LIFETIME
    {
        return Ok(token.clone());
    }

    let renewable = cached
        .filter(|(_, issued)| issued.elapsed() < TOKEN_EXPIRY)
        .map(|(token, _)| token);
    let token = match renewable {
        Some(token) => match refresh(client()?, &token).await {
            Ok(token) => token,
            Err(err) if err.status().is_some_and(|status| (400..500).contains(&status)) => {
                login(client()?, account).await?
            }
            Err(err) => return Err(err),
        },
        None => login(client()?, account).await?,
    };
    tokens.insert(key, (token.clone(), Instant::now()));
    Ok(token)
}

pub async fn launch_token(account: &MinecraftAccount) -> Option<String> {
    if plus_blocked() || !account.is_microsoft() {
        return None;
    }

    match tokio::time::timeout(HANDOFF_TIMEOUT, token_for(account, None)).await {
        Ok(Ok(token)) => Some(token),
        Ok(Err(err)) => {
            tracing::debug!("[plus] no token to hand to the game: {err}");
            None
        }
        Err(_) => None,
    }
}

pub(crate) async fn forget_token(account: Uuid) {
    TOKENS
        .lock()
        .await
        .retain(|(_, owner), _| *owner != account);
}

pub(crate) async fn send_authorized(
    account: &MinecraftAccount,
    method: Method,
    path: &str,
    body: Option<&serde_json::Value>,
) -> Result<reqwest::Response, PlusError> {
    send_to(account, method, &format!("{}{path}", base_url()), body).await
}

pub(crate) async fn send_to(
    account: &MinecraftAccount,
    method: Method,
    url: &str,
    body: Option<&serde_json::Value>,
) -> Result<reqwest::Response, PlusError> {
    if plus_blocked() {
        return Err(PlusError::ConsentRequired);
    }
    if !account.is_microsoft() {
        return Err(PlusError::OfflineAccount);
    }

    let mut stale: Option<String> = None;
    loop {
        let token = token_for(account, stale.as_deref()).await?;
        let mut request = client()?
            .request(method.clone(), url)
            .timeout(REQUEST_TIMEOUT)
            .bearer_auth(&token)
            .header("Accept", "application/json");
        if let Some(body) = body {
            request = request.json(body);
        }

        let response = request.send().await?;
        if response.status() == StatusCode::UNAUTHORIZED && stale.is_none() {
            stale = Some(token);
            continue;
        }
        if !response.status().is_success() {
            return Err(PlusError::Api {
                status: response.status().as_u16(),
                body: response.text().await.unwrap_or_default(),
            });
        }
        return Ok(response);
    }
}

pub(crate) async fn json_authorized<T: DeserializeOwned>(
    account: &MinecraftAccount,
    method: Method,
    path: &str,
    body: Option<&serde_json::Value>,
) -> Result<T, PlusError> {
    Ok(send_authorized(account, method, path, body)
        .await?
        .json::<T>()
        .await?)
}

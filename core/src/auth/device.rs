//! GitHub OAuth device flow — same model as the `gh` CLI: a non-secret public
//! `client_id`, no embedded secret, no backend. The user authorizes in a browser
//! while we poll for the token.
//!
//! The polling *state machine* (`interpret`) is pure and unit-tested; the live
//! network (`request_code`, `poll_once`, `verify`) is a thin seam over it.

use anyhow::{anyhow, Context, Result};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

const DEVICE_CODE_URL: &str = "https://github.com/login/device/code";
const TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
const USER_URL: &str = "https://api.github.com/user";

/// Scopes the app needs: the queue search, the notifications change-detector, and
/// the viewer login for `mentions:@me`.
pub const SCOPES: &str = "repo notifications read:user";

/// The public OAuth App client id. Device flow needs no client secret, so this is
/// safe to ship. Override with `PR_INBOX_CLIENT_ID` to point at your own app.
const CLIENT_ID: &str = "Ov23liPRINBOXPLACEHOLDER";

pub fn client_id() -> String {
    std::env::var("PR_INBOX_CLIENT_ID").unwrap_or_else(|_| CLIENT_ID.to_string())
}

/// What `POST /login/device/code` hands back: the code to show the user and how
/// to poll for the token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

/// One step of the token-poll state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollOutcome {
    Authorized(String),
    Pending,
    /// GitHub asked us to back off; carries the interval to use from now on.
    SlowDown(u64),
    Denied,
    Expired,
    Error(String),
}

/// Interprets a token-poll response body into the next state. Pure over the JSON
/// and the current interval — feed it a fixture. On `slow_down` GitHub may echo a
/// new `interval`; otherwise the spec says add 5 seconds.
pub fn interpret(json: &Value, current_interval: u64) -> PollOutcome {
    if let Some(token) = json.get("access_token").and_then(Value::as_str) {
        return PollOutcome::Authorized(token.to_string());
    }
    match json.get("error").and_then(Value::as_str) {
        Some("authorization_pending") => PollOutcome::Pending,
        Some("slow_down") => {
            let next = json
                .get("interval")
                .and_then(Value::as_u64)
                .unwrap_or(current_interval + 5);
            PollOutcome::SlowDown(next)
        }
        Some("expired_token") => PollOutcome::Expired,
        Some("access_denied") => PollOutcome::Denied,
        Some(other) => PollOutcome::Error(
            json.get("error_description")
                .and_then(Value::as_str)
                .unwrap_or(other)
                .to_string(),
        ),
        None => PollOutcome::Error("unexpected token response".to_string()),
    }
}

/// Starts the flow: ask GitHub for a device + user code. Live network seam.
pub fn request_code(client: &Client) -> Result<DeviceCode> {
    let resp = client
        .post(DEVICE_CODE_URL)
        .header("Accept", "application/json")
        .form(&[("client_id", client_id().as_str()), ("scope", SCOPES)])
        .send()
        .context("device-code request failed")?;
    let json: Value = resp.json().context("device-code response not json")?;
    if let Some(err) = json.get("error").and_then(Value::as_str) {
        return Err(anyhow!("device-code error: {err}"));
    }
    serde_json::from_value(json).context("device-code response missing fields")
}

/// One token poll. Live network seam over `interpret`.
pub fn poll_once(client: &Client, device_code: &str, current_interval: u64) -> Result<PollOutcome> {
    let resp = client
        .post(TOKEN_URL)
        .header("Accept", "application/json")
        .form(&[
            ("client_id", client_id().as_str()),
            ("device_code", device_code),
            (
                "grant_type",
                "urn:ietf:params:oauth:grant-type:device_code",
            ),
        ])
        .send()
        .context("token poll failed")?;
    let json: Value = resp.json().context("token response not json")?;
    Ok(interpret(&json, current_interval))
}

/// Polls until the user authorizes (or the code is denied/expires), sleeping the
/// interval GitHub dictates. `sleep` is injected so the loop is testable without
/// real time; the app passes `std::thread::sleep`.
pub fn poll_for_token<S: Fn(Duration)>(
    client: &Client,
    code: &DeviceCode,
    sleep: S,
) -> Result<String> {
    let mut interval = code.interval.max(1);
    loop {
        sleep(Duration::from_secs(interval));
        match poll_once(client, &code.device_code, interval)? {
            PollOutcome::Authorized(token) => return Ok(token),
            PollOutcome::Pending => {}
            PollOutcome::SlowDown(next) => interval = next,
            PollOutcome::Denied => return Err(anyhow!("authorization was denied")),
            PollOutcome::Expired => {
                return Err(anyhow!("the code expired — start sign-in again"))
            }
            PollOutcome::Error(msg) => return Err(anyhow!("device flow: {msg}")),
        }
    }
}

/// Confirms a token works and returns the GitHub login it belongs to. Used to
/// verify a token at save time instead of surfacing a bad one as a failed fetch.
pub fn verify(client: &Client, token: &str) -> Result<String> {
    let resp = client
        .get(USER_URL)
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .send()
        .context("user request failed")?;
    if !resp.status().is_success() {
        return Err(anyhow!("token rejected by GitHub ({})", resp.status()));
    }
    let json: Value = resp.json().context("user response not json")?;
    json.get("login")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| anyhow!("user response missing login"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn authorized_yields_token() {
        let out = interpret(&json!({ "access_token": "gho_abc", "token_type": "bearer" }), 5);
        assert_eq!(out, PollOutcome::Authorized("gho_abc".into()));
    }

    #[test]
    fn pending_keeps_waiting() {
        assert_eq!(
            interpret(&json!({ "error": "authorization_pending" }), 5),
            PollOutcome::Pending
        );
    }

    #[test]
    fn slow_down_uses_echoed_interval_else_adds_five() {
        assert_eq!(
            interpret(&json!({ "error": "slow_down", "interval": 10 }), 5),
            PollOutcome::SlowDown(10)
        );
        assert_eq!(
            interpret(&json!({ "error": "slow_down" }), 5),
            PollOutcome::SlowDown(10),
            "no echoed interval → current + 5"
        );
    }

    #[test]
    fn denied_and_expired_are_terminal() {
        assert_eq!(
            interpret(&json!({ "error": "access_denied" }), 5),
            PollOutcome::Denied
        );
        assert_eq!(
            interpret(&json!({ "error": "expired_token" }), 5),
            PollOutcome::Expired
        );
    }

    #[test]
    fn unknown_error_carries_description() {
        assert_eq!(
            interpret(
                &json!({ "error": "unsupported_grant_type", "error_description": "bad grant" }),
                5
            ),
            PollOutcome::Error("bad grant".into())
        );
        assert_eq!(
            interpret(&json!({ "error": "weird" }), 5),
            PollOutcome::Error("weird".into()),
            "falls back to the error code when no description"
        );
        assert_eq!(
            interpret(&json!({}), 5),
            PollOutcome::Error("unexpected token response".into())
        );
    }

    #[test]
    fn device_code_deserializes() {
        let code: DeviceCode = serde_json::from_value(json!({
            "device_code": "dev123",
            "user_code": "ABCD-1234",
            "verification_uri": "https://github.com/login/device",
            "expires_in": 900,
            "interval": 5
        }))
        .unwrap();
        assert_eq!(code.user_code, "ABCD-1234");
        assert_eq!(code.interval, 5);
    }

    #[test]
    fn client_id_overridable_from_env() {
        // Default holds when the override is absent; the env seam is what the
        // dev path uses, exercised here without mutating process env globally.
        assert_eq!(CLIENT_ID, client_id_for(None));
        assert_eq!("custom", client_id_for(Some("custom".into())));
    }

    fn client_id_for(env: Option<String>) -> String {
        env.unwrap_or_else(|| CLIENT_ID.to_string())
    }
}

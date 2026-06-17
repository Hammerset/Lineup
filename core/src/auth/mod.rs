//! Token source. `GITHUB_TOKEN` wins when set so dev runs never touch the
//! keychain (an ad-hoc-signed dev build re-prompts on every rebuild); the OS
//! keychain is the source of truth for end users who store a token via settings.
//! Device flow (Phase 2) will write into the same keychain entry.

pub mod device;

use anyhow::{anyhow, Result};

pub const TOKEN_ENV: &str = "GITHUB_TOKEN";
const KEYCHAIN_SERVICE: &str = "dev.lineup.github-token";
const KEYCHAIN_ACCOUNT: &str = "github";

/// Where a resolved token came from — surfaced to the settings UI so it can show
/// "stored in keychain" vs. "using GITHUB_TOKEN env var".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenSource {
    Keychain,
    Env,
}

/// The OS keychain entry holding the user's GitHub token. A thin wrapper over
/// `keyring` so the rest of core never names the backend.
pub struct Keychain {
    entry: keyring::Entry,
}

impl Keychain {
    pub fn new() -> Result<Keychain> {
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)
            .map_err(|e| anyhow!("open keychain: {e}"))?;
        Ok(Keychain { entry })
    }

    /// The stored token, or `None` if the user hasn't set one yet.
    pub fn get(&self) -> Result<Option<String>> {
        match self.entry.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(anyhow!("read keychain: {e}")),
        }
    }

    /// Validates then stores the token, replacing any existing one.
    pub fn set(&self, token: &str) -> Result<()> {
        let token = validate_token(Some(token.to_string()))?;
        self.entry
            .set_password(&token)
            .map_err(|e| anyhow!("write keychain: {e}"))
    }

    /// Removes the stored token. Clearing an already-empty entry is a no-op.
    pub fn clear(&self) -> Result<()> {
        match self.entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(anyhow!("clear keychain: {e}")),
        }
    }
}

/// Resolves the token to use, env over keychain. Pure over its inputs so the
/// precedence is testable without touching the real keychain or process env.
fn resolve(
    keychain_token: Option<String>,
    env_token: Option<String>,
) -> Result<(String, TokenSource)> {
    if let Ok(token) = validate_token(env_token) {
        return Ok((token, TokenSource::Env));
    }
    match validate_token(keychain_token) {
        Ok(token) => Ok((token, TokenSource::Keychain)),
        Err(_) => Err(anyhow!(
            "no GitHub token — add one in settings, or set {TOKEN_ENV}"
        )),
    }
}

/// The live token + where it came from. A valid `GITHUB_TOKEN` short-circuits
/// before the keychain is ever opened, so dev runs don't trigger a prompt.
pub fn resolve_with_source() -> Result<(String, TokenSource)> {
    if let Ok(token) = validate_token(std::env::var(TOKEN_ENV).ok()) {
        return Ok((token, TokenSource::Env));
    }
    resolve(Keychain::new()?.get()?, None)
}

/// The live token to authenticate with. `GITHUB_TOKEN` first, keychain fallback.
pub fn resolve_token() -> Result<String> {
    resolve_with_source().map(|(token, _)| token)
}

fn validate_token(raw: Option<String>) -> Result<String> {
    match raw.map(|t| t.trim().to_string()) {
        Some(t) if !t.is_empty() => Ok(t),
        _ => Err(anyhow!(
            "set {TOKEN_ENV} to a GitHub PAT (needs repo + notifications scope)"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_and_blank() {
        assert!(validate_token(None).is_err());
        assert!(validate_token(Some("   ".into())).is_err());
    }

    #[test]
    fn accepts_and_trims() {
        assert_eq!(validate_token(Some(" ghp_abc ".into())).unwrap(), "ghp_abc");
    }

    #[test]
    fn env_wins_over_keychain() {
        let (token, source) =
            resolve(Some("ghp_keychain".into()), Some("ghp_env".into())).unwrap();
        assert_eq!(token, "ghp_env");
        assert_eq!(source, TokenSource::Env);
    }

    #[test]
    fn falls_back_to_keychain_when_env_blank_or_missing() {
        let (token, source) = resolve(Some("ghp_keychain".into()), None).unwrap();
        assert_eq!(token, "ghp_keychain");
        assert_eq!(source, TokenSource::Keychain);

        let (token, source) = resolve(Some("ghp_keychain".into()), Some("  ".into())).unwrap();
        assert_eq!(token, "ghp_keychain", "blank env var falls through to keychain");
        assert_eq!(source, TokenSource::Keychain);
    }

    #[test]
    fn errors_when_neither_is_set() {
        assert!(resolve(None, None).is_err());
        assert!(resolve(Some(" ".into()), Some("".into())).is_err());
    }
}

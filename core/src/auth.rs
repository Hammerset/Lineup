//! Token source. Env-var now; OS keychain + device flow later (see brief).

use anyhow::{anyhow, Result};

pub const TOKEN_ENV: &str = "GITHUB_TOKEN";

/// Reads the PAT from `GITHUB_TOKEN`.
pub fn token_from_env() -> Result<String> {
    validate_token(std::env::var(TOKEN_ENV).ok())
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
}

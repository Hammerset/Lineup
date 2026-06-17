//! User settings: repo/org scope, a poll-interval override, and per-category
//! notification toggles. Persisted as JSON in the store's meta table. The pure
//! helpers (scope qualifiers, effective interval, category gating) live here so
//! they're testable without I/O; the shell only reads and writes the struct.

use crate::model::Category;
use crate::store::Store;
use anyhow::Result;
use serde::{Deserialize, Serialize};

const CONFIG_KEY: &str = "config";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Scope entries limiting the search. `owner/name` → `repo:owner/name`; a
    /// bare `owner` → `org:owner`. Empty means every repo the token can see.
    pub scope: Vec<String>,
    /// Seconds the user wants between polls. Only ever slows polling down — the
    /// effective interval is `max(github_floor, this)`.
    pub poll_interval_override_secs: Option<u64>,
    /// Category keys the user has muted (no native notification). Empty = all on.
    pub muted_categories: Vec<String>,
}

impl Config {
    /// Whether a moved PR in this category should fire a native notification.
    pub fn notifies(&self, category: Category) -> bool {
        !self.muted_categories.iter().any(|k| k == category.key())
    }
}

/// The qualifier suffix appended to each GraphQL search query. Leading space so
/// it slots straight after the base query; empty string when nothing is scoped.
pub fn scope_qualifiers(scope: &[String]) -> String {
    scope
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s.contains('/') {
                format!(" repo:{s}")
            } else {
                format!(" org:{s}")
            }
        })
        .collect()
}

/// The user can only slow polling down, never below GitHub's requested floor.
pub fn effective_poll_interval(github_secs: u64, override_secs: Option<u64>) -> u64 {
    github_secs.max(override_secs.unwrap_or(0))
}

pub fn load(store: &Store) -> Result<Config> {
    match store.get_meta(CONFIG_KEY)? {
        Some(json) => Ok(serde_json::from_str(&json)?),
        None => Ok(Config::default()),
    }
}

pub fn save(store: &Store, config: &Config) -> Result<()> {
    store.set_meta(CONFIG_KEY, &serde_json::to_string(config)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_scope_yields_no_qualifiers() {
        assert_eq!(scope_qualifiers(&[]), "");
        assert_eq!(scope_qualifiers(&["  ".into(), "".into()]), "", "blanks ignored");
    }

    #[test]
    fn repo_and_org_scopes_map_to_qualifiers() {
        let q = scope_qualifiers(&["owner/repo".into(), "myorg".into()]);
        assert_eq!(q, " repo:owner/repo org:myorg");
    }

    #[test]
    fn override_only_slows_polling_never_below_floor() {
        assert_eq!(effective_poll_interval(60, None), 60, "no override → github's value");
        assert_eq!(effective_poll_interval(60, Some(300)), 300, "slower override honored");
        assert_eq!(effective_poll_interval(120, Some(60)), 120, "can't poll below github's floor");
    }

    #[test]
    fn muted_category_does_not_notify() {
        let config = Config {
            muted_categories: vec![Category::MentionedYou.key().to_string()],
            ..Config::default()
        };
        assert!(config.notifies(Category::NeedsReview));
        assert!(!config.notifies(Category::MentionedYou));
    }

    #[test]
    fn default_config_notifies_every_category() {
        let config = Config::default();
        assert!(config.notifies(Category::NeedsReview));
        assert!(config.notifies(Category::MentionedYou));
        assert!(config.notifies(Category::YourPrWithActivity));
    }

    #[test]
    fn load_returns_default_when_unset_and_round_trips() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(load(&store).unwrap(), Config::default(), "missing → default");

        let config = Config {
            scope: vec!["owner/repo".into()],
            poll_interval_override_secs: Some(300),
            muted_categories: vec![Category::YourPrWithActivity.key().to_string()],
        };
        save(&store, &config).unwrap();
        assert_eq!(load(&store).unwrap(), config);
    }

    #[test]
    fn missing_fields_deserialize_to_defaults() {
        let store = Store::open_in_memory().unwrap();
        store.set_meta(CONFIG_KEY, "{\"scope\":[\"o/r\"]}").unwrap();
        let config = load(&store).unwrap();
        assert_eq!(config.scope, vec!["o/r".to_string()]);
        assert_eq!(config.poll_interval_override_secs, None);
        assert!(config.muted_categories.is_empty());
    }
}

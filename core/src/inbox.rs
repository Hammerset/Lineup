//! The entry points the UI shell consumes. `fetch` is the manual refresh: pull
//! the queue, diff it against the last-seen snapshot, persist the new baseline,
//! and return it grouped for display. Orchestration only — the pieces it ties
//! together are each tested in their own module. The shared search+diff+persist
//! step also feeds the background poller (`crate::poll`).

use crate::auth;
use crate::diff::{diff, Change};
use crate::github::{self, graphql, quota::Quota};
use crate::model::{AttentionItem, PrKey};
use crate::store::Store;
use crate::view::{group, Inbox};
use crate::unseen;
use anyhow::Result;
use std::collections::HashSet;
use std::path::Path;

/// One pass of the authoritative source: the live queue, the per-item diff
/// against the last-seen snapshot, and the refreshed unseen set. The new
/// snapshot and unseen set are already persisted.
pub(crate) struct Collected {
    pub items: Vec<AttentionItem>,
    pub changes: Vec<Change>,
    pub unseen: HashSet<PrKey>,
}

/// Fetch live (GraphQL search-led) → load snapshot → diff → persist new baseline,
/// then fold the diff into the unseen set (add New/Changed, prune vanished PRs)
/// — the unseen set is independent of the diff baseline and only the user clears
/// individual entries.
pub(crate) fn collect(
    client: &reqwest::blocking::Client,
    token: &str,
    store: &mut Store,
    quota: &mut Quota,
) -> Result<Collected> {
    let config = crate::config::load(store)?;
    let items = graphql::run(client, token, quota, &config.scope)?;
    let previous = store.load()?;
    let changes = diff(&previous, &items);
    store.save(&items)?;

    store.add_unseen(&unseen::additions(&items, &changes, &config))?;
    let current_keys: HashSet<PrKey> = items.iter().map(|it| it.key()).collect();
    store.retain_unseen(&current_keys)?;
    let unseen = store.load_unseen()?;

    Ok(Collected { items, changes, unseen })
}

/// Fetches the live queue, diffs it against the snapshot at `db_path`, persists
/// the new baseline, refreshes the unseen set, and returns the grouped inbox
/// with per-item unseen marks. The shell supplies `db_path` from its app-data
/// dir — core never assumes a desktop directory.
pub fn fetch(db_path: &Path) -> Result<Inbox> {
    let token = auth::resolve_token()?;
    let client = github::client();
    let mut quota = Quota::start("app fetch");
    let mut store = Store::open(db_path)?;
    let Collected { items, unseen, .. } = collect(&client, &token, &mut store, &mut quota)?;
    Ok(group(&items, &unseen))
}

/// Acknowledges one PR — the user opened it from its row. Clears its unseen mark
/// and returns how many remain (so the shell can update the tray dot). Repo is
/// normalized to match the snapshot key.
pub fn acknowledge(db_path: &Path, repo: &str, number: u64) -> Result<usize> {
    let store = Store::open(db_path)?;
    store.acknowledge(&(repo.to_lowercase(), number))?;
    Ok(store.load_unseen()?.len())
}

/// Clear all — empties the unseen set. Returns 0 (the new count).
pub fn clear_unseen(db_path: &Path) -> Result<usize> {
    let store = Store::open(db_path)?;
    store.clear_unseen()?;
    Ok(0)
}

/// How many PRs are currently unseen — lets the shell set the tray dot without
/// re-fetching (e.g. on the cheap 304 poll path, or at startup).
pub fn unseen_count(db_path: &Path) -> Result<usize> {
    Ok(Store::open(db_path)?.load_unseen()?.len())
}

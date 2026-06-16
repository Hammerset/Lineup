//! The entry points the UI shell consumes. `fetch` is the manual refresh: pull
//! the queue, diff it against the last-seen snapshot, persist the new baseline,
//! and return it grouped for display. Orchestration only — the pieces it ties
//! together are each tested in their own module. The shared search+diff+persist
//! step also feeds the background poller (`crate::poll`).

use crate::auth;
use crate::diff::{diff, Change};
use crate::github::{self, graphql, quota::Quota};
use crate::model::AttentionItem;
use crate::store::Store;
use crate::view::{group, Inbox};
use anyhow::Result;
use std::path::Path;

/// One pass of the authoritative source: the live queue and the per-item diff
/// against the last-seen snapshot. The new snapshot is already persisted.
pub(crate) struct Collected {
    pub items: Vec<AttentionItem>,
    pub changes: Vec<Change>,
}

/// Fetch live (GraphQL search-led) → load snapshot → diff → persist new baseline.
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
    Ok(Collected { items, changes })
}

/// Fetches the live queue, diffs it against the snapshot at `db_path`, persists
/// the new baseline, and returns the grouped inbox with per-item new/changed
/// flags. The shell supplies `db_path` from its app-data dir — core never
/// assumes a desktop directory.
pub fn fetch(db_path: &Path) -> Result<Inbox> {
    let token = auth::resolve_token()?;
    let client = github::client();
    let mut quota = Quota::start("app fetch");
    let mut store = Store::open(db_path)?;
    let Collected { items, changes, .. } = collect(&client, &token, &mut store, &mut quota)?;
    Ok(group(&items, &changes))
}

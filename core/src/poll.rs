//! The background poller: a cheap conditional notifications check decides
//! whether to escalate to the authoritative search, and the resulting diff
//! becomes the native-notification feed. Runs without the desktop UI so it can
//! later run server-side. The shell drives the timer and renders the events.

use crate::auth;
use crate::config::{self, Config};
use crate::diff::{Change, ChangeKind};
use crate::github::{self, notifications, quota::Quota};
use crate::inbox::{collect, Collected};
use crate::model::AttentionItem;
use crate::store::Store;
use crate::view::{group, Inbox};
use anyhow::Result;
use serde::Serialize;
use std::path::Path;

const ETAG_KEY: &str = "notifications_etag";
const PRIMED_KEY: &str = "primed";

/// A single PR worth a native notification, ready for the shell to render.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NotifyEvent {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    /// `"new"` or `"updated"` — drives the notification wording.
    pub kind: &'static str,
}

/// The result of one poll. `inbox` is `Some` only when we re-fetched (so the
/// panel can refresh live); on the cheap unchanged path it's `None`. `events`
/// is what to surface as native notifications. `poll_interval_secs` is how long
/// the shell should wait before the next poll.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct PollOutcome {
    pub inbox: Option<Inbox>,
    pub events: Vec<NotifyEvent>,
    pub poll_interval_secs: u64,
    /// How many PRs are unseen now — set on every path (even the cheap 304 one)
    /// so the shell can keep the menu-bar dot in sync without re-fetching.
    pub unseen_count: usize,
}

/// Turns the diff into the notification feed. `primed` guards the cold start:
/// the very first populated poll surfaces the whole backlog as `New`, which we
/// must not fire as a notification storm — only changes *after* priming notify.
pub fn notifiable_events(
    items: &[AttentionItem],
    changes: &[Change],
    primed: bool,
    config: &Config,
) -> Vec<NotifyEvent> {
    if !primed {
        return Vec::new();
    }
    let by_key: std::collections::HashMap<_, _> =
        items.iter().map(|it| (it.key(), it)).collect();
    changes
        .iter()
        .filter_map(|c| {
            let kind = match c.kind {
                ChangeKind::New => "new",
                ChangeKind::Changed => "updated",
                ChangeKind::Unchanged => return None,
            };
            let it = by_key.get(&c.key)?;
            if !config.notifies(it.category) {
                return None;
            }
            Some(NotifyEvent {
                repo: it.repo.clone(),
                number: it.number,
                title: it.title.clone(),
                url: it.url.clone(),
                kind,
            })
        })
        .collect()
}

/// One background poll. Conditional-checks the notifications stream first; only
/// runs the authoritative search when something changed (or we've never primed,
/// so the panel has data on first launch). Persists the ETag and primed flag.
pub fn poll(db_path: &Path) -> Result<PollOutcome> {
    let token = auth::resolve_token()?;
    let client = github::client();
    let mut quota = Quota::start("app poll");
    let mut store = Store::open(db_path)?;

    let config = config::load(&store)?;

    let prev_etag = store.get_meta(ETAG_KEY)?;
    let check = notifications::check(&client, &token, &mut quota, prev_etag.as_deref())?;
    if let Some(etag) = &check.etag {
        store.set_meta(ETAG_KEY, etag)?;
    }
    let poll_interval_secs =
        config::effective_poll_interval(check.poll_interval_secs, config.poll_interval_override_secs);

    let primed = store.get_meta(PRIMED_KEY)?.is_some();
    // First launch must populate even if notifications report no change.
    if !check.changed && primed {
        return Ok(PollOutcome {
            inbox: None,
            events: Vec::new(),
            poll_interval_secs,
            unseen_count: store.load_unseen()?.len(),
        });
    }

    let Collected { items, changes, unseen } = collect(&client, &token, &mut store, &mut quota)?;
    let events = notifiable_events(&items, &changes, primed, &config);
    store.set_meta(PRIMED_KEY, "1")?;
    Ok(PollOutcome {
        unseen_count: unseen.len(),
        inbox: Some(group(&items, &unseen)),
        events,
        poll_interval_secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{diff, Snapshot, SnapshotEntry};
    use crate::model::{Category, CiState, ReviewState};

    fn item(number: u64, ci: CiState, updated_at: &str) -> AttentionItem {
        AttentionItem {
            repo: "o/r".into(),
            number,
            title: format!("PR {number}"),
            url: format!("https://github.com/o/r/pull/{number}"),
            category: Category::NeedsReview,
            ci,
            review: ReviewState::ReviewRequired,
            approvals: 0,
            is_draft: false,
            updated_at: updated_at.into(),
            source_reason: "r".into(),
        }
    }

    fn snapshot_of(items: &[AttentionItem]) -> Snapshot {
        items
            .iter()
            .map(|it| {
                (
                    it.key(),
                    SnapshotEntry {
                        updated_at: it.updated_at.clone(),
                        content_hash: it.content_hash(),
                    },
                )
            })
            .collect()
    }

    #[test]
    fn cold_start_suppresses_the_backlog() {
        let items = vec![item(1, CiState::Success, "t0"), item(2, CiState::Pending, "t0")];
        let changes = diff(&Snapshot::new(), &items); // all New
        assert!(
            notifiable_events(&items, &changes, false, &Config::default()).is_empty(),
            "unprimed first poll must not storm"
        );
    }

    #[test]
    fn primed_poll_fires_new_and_changed_not_unchanged() {
        let prev_items = vec![item(1, CiState::Success, "t0"), item(2, CiState::Pending, "t0")];
        let prev = snapshot_of(&prev_items);
        let current = vec![
            item(1, CiState::Success, "t0"),        // unchanged
            item(2, CiState::Failure, "t0"),        // CI flipped → Changed
            item(3, CiState::Pending, "t1"),        // New
        ];
        let changes = diff(&prev, &current);
        let events = notifiable_events(&current, &changes, true, &Config::default());

        assert_eq!(events.len(), 2, "unchanged PR 1 excluded");
        let kind_of = |n: u64| events.iter().find(|e| e.number == n).map(|e| e.kind);
        assert_eq!(kind_of(2), Some("updated"));
        assert_eq!(kind_of(3), Some("new"));
        let three = events.iter().find(|e| e.number == 3).unwrap();
        assert_eq!(three.url, "https://github.com/o/r/pull/3", "carries the PR url to open");
    }

    #[test]
    fn muted_category_is_filtered_from_events() {
        use crate::model::Category;
        let mut moved = item(4, CiState::Pending, "t1");
        moved.category = Category::MentionedYou;
        let current = vec![moved];
        let changes = diff(&Snapshot::new(), &current); // New
        let config = Config {
            muted_categories: vec![Category::MentionedYou.key().to_string()],
            ..Config::default()
        };
        assert!(
            notifiable_events(&current, &changes, true, &config).is_empty(),
            "muted category fires no notification"
        );
        assert_eq!(
            notifiable_events(&current, &changes, true, &Config::default()).len(),
            1,
            "unmuted, the same change notifies"
        );
    }
}

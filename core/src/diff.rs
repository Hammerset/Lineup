//! Pure change detection: diff the live queue against the last-seen snapshot.
//! No I/O — the snapshot comes from `store`, the items from the GitHub client.
//! Kept pure so it's TDD'd with fixtures and stays UI-free.

use crate::model::{AttentionItem, PrKey};
use std::collections::HashMap;

/// What we remember about a PR between polls: enough to tell whether it moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotEntry {
    pub updated_at: String,
    pub content_hash: i64,
}

/// Last-seen state, keyed by PR identity.
pub type Snapshot = HashMap<PrKey, SnapshotEntry>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    New,
    Changed,
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub key: PrKey,
    pub kind: ChangeKind,
}

/// Classifies each current item against the previous snapshot. An item moved
/// when either its `updated_at` advanced or its surfaced content changed — the
/// latter catches a flipped CI on a PR GitHub didn't re-timestamp.
pub fn diff(previous: &Snapshot, current: &[AttentionItem]) -> Vec<Change> {
    current
        .iter()
        .map(|item| {
            let key = item.key();
            let kind = match previous.get(&key) {
                None => ChangeKind::New,
                Some(prev)
                    if prev.updated_at != item.updated_at
                        || prev.content_hash != item.content_hash() =>
                {
                    ChangeKind::Changed
                }
                Some(_) => ChangeKind::Unchanged,
            };
            Change { key, kind }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Category, CiState, ReviewState};

    fn item(number: u64, ci: CiState, updated_at: &str) -> AttentionItem {
        AttentionItem {
            repo: "o/r".into(),
            number,
            title: "t".into(),
            url: "u".into(),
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

    fn kind_for(changes: &[Change], number: u64) -> ChangeKind {
        changes
            .iter()
            .find(|c| c.key.1 == number)
            .map(|c| c.kind)
            .unwrap()
    }

    #[test]
    fn absent_from_snapshot_is_new() {
        let current = vec![item(1, CiState::Success, "2026-06-16T00:00:00Z")];
        let changes = diff(&Snapshot::new(), &current);
        assert_eq!(kind_for(&changes, 1), ChangeKind::New);
    }

    #[test]
    fn identical_item_is_unchanged() {
        let current = vec![item(1, CiState::Success, "2026-06-16T00:00:00Z")];
        let changes = diff(&snapshot_of(&current), &current);
        assert_eq!(kind_for(&changes, 1), ChangeKind::Unchanged);
    }

    #[test]
    fn advanced_timestamp_is_changed() {
        let prev = snapshot_of(&[item(1, CiState::Success, "2026-06-16T00:00:00Z")]);
        let current = vec![item(1, CiState::Success, "2026-06-16T09:00:00Z")];
        assert_eq!(kind_for(&diff(&prev, &current), 1), ChangeKind::Changed);
    }

    #[test]
    fn changed_ci_with_same_timestamp_is_changed() {
        let prev = snapshot_of(&[item(1, CiState::Pending, "2026-06-16T00:00:00Z")]);
        let current = vec![item(1, CiState::Failure, "2026-06-16T00:00:00Z")];
        assert_eq!(kind_for(&diff(&prev, &current), 1), ChangeKind::Changed);
    }
}

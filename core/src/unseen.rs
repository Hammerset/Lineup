//! Which PRs become "unseen" after a poll. Pure interpretation of the diff,
//! kept separate from `poll::notifiable_events`: unlike notifications, there is
//! no `primed` gate, so the first populated fetch lights the dot (a gentle
//! indicator, not a banner storm). The muted-category filter is shared — a
//! muted category silences both the banner and the dot.

use crate::config::Config;
use crate::diff::{Change, ChangeKind};
use crate::model::{AttentionItem, PrKey};
use std::collections::HashMap;

/// The keys to add to the unseen set this poll: every New or Changed PR whose
/// category the user hasn't muted.
pub fn additions(items: &[AttentionItem], changes: &[Change], config: &Config) -> Vec<PrKey> {
    let by_key: HashMap<_, _> = items.iter().map(|it| (it.key(), it)).collect();
    changes
        .iter()
        .filter_map(|c| match c.kind {
            ChangeKind::Unchanged => None,
            ChangeKind::New | ChangeKind::Changed => {
                let it = by_key.get(&c.key)?;
                config.notifies(it.category).then(|| c.key.clone())
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{diff, Snapshot, SnapshotEntry};
    use crate::model::{Category, CiState, ReviewState};

    fn item(number: u64, ci: CiState, updated_at: &str, category: Category) -> AttentionItem {
        AttentionItem {
            repo: "o/r".into(),
            number,
            title: "t".into(),
            url: "u".into(),
            category,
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
    fn cold_start_backlog_is_unseen_unlike_notifications() {
        let items = vec![
            item(1, CiState::Success, "t0", Category::NeedsReview),
            item(2, CiState::Pending, "t0", Category::NeedsReview),
        ];
        let changes = diff(&Snapshot::new(), &items); // all New, no prime
        let adds = additions(&items, &changes, &Config::default());
        assert_eq!(adds.len(), 2, "first fetch lights the whole backlog");
    }

    #[test]
    fn new_and_changed_added_unchanged_skipped() {
        let prev = snapshot_of(&[
            item(1, CiState::Success, "t0", Category::NeedsReview),
            item(2, CiState::Pending, "t0", Category::NeedsReview),
        ]);
        let current = vec![
            item(1, CiState::Success, "t0", Category::NeedsReview), // unchanged
            item(2, CiState::Failure, "t0", Category::NeedsReview), // CI flip → Changed
            item(3, CiState::Pending, "t1", Category::NeedsReview), // New
        ];
        let adds = additions(&current, &diff(&prev, &current), &Config::default());
        assert_eq!(adds.len(), 2);
        assert!(adds.contains(&("o/r".into(), 2)));
        assert!(adds.contains(&("o/r".into(), 3)));
        assert!(!adds.contains(&("o/r".into(), 1)), "unchanged not unseen");
    }

    #[test]
    fn muted_category_is_not_unseen() {
        let current = vec![item(4, CiState::Pending, "t1", Category::MentionedYou)];
        let changes = diff(&Snapshot::new(), &current); // New
        let config = Config {
            muted_categories: vec![Category::MentionedYou.key().to_string()],
            ..Config::default()
        };
        assert!(
            additions(&current, &changes, &config).is_empty(),
            "muted category never lights the dot"
        );
        assert_eq!(
            additions(&current, &changes, &Config::default()).len(),
            1,
            "unmuted, the same PR is unseen"
        );
    }
}

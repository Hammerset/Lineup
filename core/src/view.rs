//! Frontend-facing view model: the inbox grouped by category, serialized for the UI.
//! The `core` produces this; the Tauri shell is a thin consumer of it.

use crate::diff::{Change, ChangeKind};
use crate::model::{AttentionItem, Category, PrKey, ReviewState};
use crate::rank::{self, Scored};
use serde::Serialize;
use std::collections::HashMap;

const CATEGORY_ORDER: [Category; 3] = [
    Category::NeedsReview,
    Category::MentionedYou,
    Category::YourPrWithActivity,
];

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct InboxItem {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub ci: &'static str,
    pub ci_label: String,
    pub review: &'static str,
    pub review_label: String,
    pub updated_at: String,
    /// First time we've surfaced this PR — badge it.
    pub is_new: bool,
    /// Surfaced before but moved since the last poll — badge it.
    pub changed: bool,
    /// Short, explainable why-this-rank, shown on the row.
    pub reason: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct InboxGroup {
    pub category: &'static str,
    pub label: String,
    pub items: Vec<InboxItem>,
}

#[derive(Debug, Serialize, PartialEq, Eq, Default)]
pub struct Inbox {
    pub groups: Vec<InboxGroup>,
    pub total: usize,
}

/// Groups items by category in canonical order, dropping empty categories,
/// ranks each group so the most attention-worthy PR sits on top, and folds in
/// the diff result so the UI can badge new and changed PRs.
pub fn group(items: &[AttentionItem], changes: &[Change]) -> Inbox {
    let by_key: HashMap<&PrKey, ChangeKind> =
        changes.iter().map(|c| (&c.key, c.kind)).collect();
    let ranked = rank::rank(items);
    let mut groups = Vec::new();
    for category in CATEGORY_ORDER {
        let in_cat: Vec<InboxItem> = ranked
            .iter()
            .filter(|(it, _)| it.category == category)
            .map(|(it, scored)| to_item(it, by_key.get(&it.key()).copied(), scored.clone()))
            .collect();
        if in_cat.is_empty() {
            continue;
        }
        groups.push(InboxGroup {
            category: category.key(),
            label: category.to_string(),
            items: in_cat,
        });
    }
    Inbox {
        groups,
        total: items.len(),
    }
}

/// Human label for review state: prefer a concrete approval count over a bare
/// "unknown" (the Phase 0 carry-forward). Changes-requested always wins.
fn review_label(it: &AttentionItem) -> String {
    match it.review {
        ReviewState::ChangesRequested => "changes requested".to_string(),
        ReviewState::Unknown => it.review.to_string(),
        ReviewState::Approved | ReviewState::ReviewRequired => {
            let plural = if it.approvals == 1 { "" } else { "s" };
            format!("{} approval{plural}", it.approvals)
        }
    }
}

fn to_item(it: &AttentionItem, change: Option<ChangeKind>, scored: Scored) -> InboxItem {
    InboxItem {
        repo: it.repo.clone(),
        number: it.number,
        title: it.title.clone(),
        url: it.url.clone(),
        ci: it.ci.key(),
        ci_label: it.ci.to_string(),
        review: it.review.key(),
        review_label: review_label(it),
        updated_at: it.updated_at.clone(),
        is_new: change == Some(ChangeKind::New),
        changed: change == Some(ChangeKind::Changed),
        reason: scored.reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CiState, ReviewState};

    fn item(number: u64, category: Category) -> AttentionItem {
        AttentionItem {
            repo: "o/r".into(),
            number,
            title: "t".into(),
            url: "u".into(),
            category,
            ci: CiState::Success,
            review: ReviewState::Approved,
            approvals: 1,
            is_draft: false,
            updated_at: "2026-06-16T00:00:00Z".into(),
            source_reason: "r".into(),
        }
    }

    use crate::diff::Change;

    fn changes_for(items: &[AttentionItem]) -> Vec<Change> {
        crate::diff::diff(&crate::diff::Snapshot::new(), items)
    }

    #[test]
    fn groups_in_canonical_order_and_drops_empty() {
        let items = vec![
            item(1, Category::YourPrWithActivity),
            item(2, Category::NeedsReview),
            item(3, Category::NeedsReview),
        ];
        let inbox = group(&items, &[]);
        assert_eq!(inbox.total, 3);
        assert_eq!(inbox.groups.len(), 2, "MentionedYou is empty, dropped");
        assert_eq!(inbox.groups[0].category, "needs_review");
        assert_eq!(inbox.groups[0].items.len(), 2);
        assert_eq!(inbox.groups[1].category, "your_prs");
    }

    #[test]
    fn carries_machine_keys_and_approval_count_label() {
        let inbox = group(&[item(1, Category::NeedsReview)], &[]);
        let it = &inbox.groups[0].items[0];
        assert_eq!(it.ci, "success");
        assert_eq!(it.ci_label, "✓ CI");
        assert_eq!(it.review, "approved");
        assert_eq!(it.review_label, "1 approval", "concrete count, not a bare state");
    }

    #[test]
    fn review_required_reads_zero_approvals_not_unknown() {
        let mut it = item(1, Category::NeedsReview);
        it.review = ReviewState::ReviewRequired;
        it.approvals = 0;
        let inbox = group(&[it], &[]);
        assert_eq!(inbox.groups[0].items[0].review_label, "0 approvals");
    }

    #[test]
    fn folds_diff_into_new_and_changed_flags() {
        let items = vec![item(1, Category::NeedsReview)];
        let new_inbox = group(&items, &changes_for(&items));
        let row = &new_inbox.groups[0].items[0];
        assert!(row.is_new);
        assert!(!row.changed);

        // No matching change → neither flag set.
        let plain = group(&items, &[]);
        let row = &plain.groups[0].items[0];
        assert!(!row.is_new && !row.changed);
    }

    #[test]
    fn ranks_within_category_and_surfaces_the_reason() {
        let mut failing = item(1, Category::NeedsReview);
        failing.ci = CiState::Failure;
        failing.review = ReviewState::ReviewRequired;
        let mut green = item(2, Category::NeedsReview);
        green.ci = CiState::Success;
        green.review = ReviewState::ReviewRequired;

        let inbox = group(&[failing, green], &[]);
        let rows = &inbox.groups[0].items;
        assert_eq!(rows[0].number, 2, "green review request ranks above failing");
        assert_eq!(rows[0].reason, "Ready for your review — CI green");
    }

    #[test]
    fn empty_input_yields_empty_inbox() {
        let inbox = group(&[], &[]);
        assert_eq!(inbox.total, 0);
        assert!(inbox.groups.is_empty());
    }
}

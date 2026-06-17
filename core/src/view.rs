//! Frontend-facing view model: the inbox grouped by category, serialized for the UI.
//! The `core` produces this; the Tauri shell is a thin consumer of it.

use crate::model::{AttentionItem, Category, PrKey, ReviewState};
use crate::rank::{self, Scored};
use serde::Serialize;
use std::collections::HashSet;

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
    /// Has activity the user hasn't acknowledged yet — drives the per-row dot.
    /// Persisted (the unseen set), so it survives polls until the user acts.
    pub unseen: bool,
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
    /// How many surfaced items are unseen — drives the header count and the
    /// menu-bar dot (dot shown iff this is non-zero).
    pub unseen_count: usize,
}

/// Groups items by category in canonical order, dropping empty categories,
/// ranks each group so the most attention-worthy PR sits on top, and marks the
/// items in the unseen set so the UI can dot them.
pub fn group(items: &[AttentionItem], unseen: &HashSet<PrKey>) -> Inbox {
    let ranked = rank::rank(items);
    let mut groups = Vec::new();
    for category in CATEGORY_ORDER {
        let in_cat: Vec<InboxItem> = ranked
            .iter()
            .filter(|(it, _)| it.category == category)
            .map(|(it, scored)| to_item(it, unseen.contains(&it.key()), scored.clone()))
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
    let unseen_count = items.iter().filter(|it| unseen.contains(&it.key())).count();
    Inbox {
        groups,
        total: items.len(),
        unseen_count,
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

fn to_item(it: &AttentionItem, unseen: bool, scored: Scored) -> InboxItem {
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
        unseen,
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

    #[test]
    fn groups_in_canonical_order_and_drops_empty() {
        let items = vec![
            item(1, Category::YourPrWithActivity),
            item(2, Category::NeedsReview),
            item(3, Category::NeedsReview),
        ];
        let inbox = group(&items, &HashSet::new());
        assert_eq!(inbox.total, 3);
        assert_eq!(inbox.groups.len(), 2, "MentionedYou is empty, dropped");
        assert_eq!(inbox.groups[0].category, "needs_review");
        assert_eq!(inbox.groups[0].items.len(), 2);
        assert_eq!(inbox.groups[1].category, "your_prs");
    }

    #[test]
    fn carries_machine_keys_and_approval_count_label() {
        let inbox = group(&[item(1, Category::NeedsReview)], &HashSet::new());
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
        let inbox = group(&[it], &HashSet::new());
        assert_eq!(inbox.groups[0].items[0].review_label, "0 approvals");
    }

    #[test]
    fn marks_unseen_items_and_counts_them() {
        let items = vec![item(1, Category::NeedsReview), item(2, Category::NeedsReview)];
        let unseen: HashSet<PrKey> = [items[0].key()].into_iter().collect();
        let inbox = group(&items, &unseen);
        assert_eq!(inbox.unseen_count, 1);
        let rows = &inbox.groups[0].items;
        let one = rows.iter().find(|r| r.number == 1).unwrap();
        let two = rows.iter().find(|r| r.number == 2).unwrap();
        assert!(one.unseen, "in the set → dotted");
        assert!(!two.unseen, "not in the set → no dot");

        // Empty set → nothing unseen.
        let plain = group(&items, &HashSet::new());
        assert_eq!(plain.unseen_count, 0);
        assert!(plain.groups[0].items.iter().all(|r| !r.unseen));
    }

    #[test]
    fn ranks_within_category_and_surfaces_the_reason() {
        let mut failing = item(1, Category::NeedsReview);
        failing.ci = CiState::Failure;
        failing.review = ReviewState::ReviewRequired;
        let mut green = item(2, Category::NeedsReview);
        green.ci = CiState::Success;
        green.review = ReviewState::ReviewRequired;

        let inbox = group(&[failing, green], &HashSet::new());
        let rows = &inbox.groups[0].items;
        assert_eq!(rows[0].number, 2, "green review request ranks above failing");
        assert_eq!(rows[0].reason, "Ready for your review — CI green");
    }

    #[test]
    fn empty_input_yields_empty_inbox() {
        let inbox = group(&[], &HashSet::new());
        assert_eq!(inbox.total, 0);
        assert!(inbox.groups.is_empty());
    }
}

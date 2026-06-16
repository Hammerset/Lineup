//! Frontend-facing view model: the inbox grouped by category, serialized for the UI.
//! The `core` produces this; the Tauri shell is a thin consumer of it.

use crate::model::{AttentionItem, Category};
use serde::Serialize;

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

/// Groups items by category in canonical order, dropping empty categories.
pub fn group(items: &[AttentionItem]) -> Inbox {
    let mut groups = Vec::new();
    for category in CATEGORY_ORDER {
        let in_cat: Vec<InboxItem> = items
            .iter()
            .filter(|it| it.category == category)
            .map(to_item)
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

fn to_item(it: &AttentionItem) -> InboxItem {
    InboxItem {
        repo: it.repo.clone(),
        number: it.number,
        title: it.title.clone(),
        url: it.url.clone(),
        ci: it.ci.key(),
        ci_label: it.ci.to_string(),
        review: it.review.key(),
        review_label: it.review.to_string(),
        updated_at: it.updated_at.clone(),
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
        let inbox = group(&items);
        assert_eq!(inbox.total, 3);
        assert_eq!(inbox.groups.len(), 2, "MentionedYou is empty, dropped");
        assert_eq!(inbox.groups[0].category, "needs_review");
        assert_eq!(inbox.groups[0].items.len(), 2);
        assert_eq!(inbox.groups[1].category, "your_prs");
    }

    #[test]
    fn carries_machine_keys_and_human_labels() {
        let inbox = group(&[item(1, Category::NeedsReview)]);
        let it = &inbox.groups[0].items[0];
        assert_eq!(it.ci, "success");
        assert_eq!(it.ci_label, "✓ CI");
        assert_eq!(it.review, "approved");
        assert_eq!(it.review_label, "approved");
    }

    #[test]
    fn empty_input_yields_empty_inbox() {
        let inbox = group(&[]);
        assert_eq!(inbox.total, 0);
        assert!(inbox.groups.is_empty());
    }
}

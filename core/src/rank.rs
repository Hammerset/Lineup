//! Pure prioritization — the differentiator. Orders the queue by what's actually
//! waiting on the user and attaches a short, explainable *why* to each item.
//! No I/O: TDD'd over fixtures, scored only from signals already on `AttentionItem`.

use crate::model::{AttentionItem, Category, CiState, ReviewState};

/// Category sets the floor; the per-item signal moves it within the band. The
/// bands don't overlap, so a flattened ranking still reads needs-review first.
const NEEDS_REVIEW_BASE: i32 = 1000;
const YOUR_PR_BASE: i32 = 600;
const MENTION_BASE: i32 = 300;
/// A draft isn't asking for anything yet — sink it below every live item.
const DRAFT: i32 = -1000;

/// A priority score and the single most salient reason for it, for the UI to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scored {
    pub score: i32,
    pub reason: String,
}

/// Scores one item from its category and inline CI/review signals.
pub fn score(it: &AttentionItem) -> Scored {
    if it.is_draft {
        return Scored { score: DRAFT, reason: "Draft — not ready".into() };
    }
    let (score, reason) = match it.category {
        Category::NeedsReview => needs_review(it),
        Category::YourPrWithActivity => your_pr(it),
        Category::MentionedYou => (MENTION_BASE, "You were mentioned"),
    };
    Scored { score, reason: reason.into() }
}

/// Items in priority order: score descending, then most-recent-first so stale
/// items sink, then by number for a stable total order.
pub fn rank(items: &[AttentionItem]) -> Vec<(&AttentionItem, Scored)> {
    let mut scored: Vec<_> = items.iter().map(|it| (it, score(it))).collect();
    scored.sort_by(|a, b| {
        b.1.score
            .cmp(&a.1.score)
            .then_with(|| b.0.updated_at.cmp(&a.0.updated_at))
            .then_with(|| a.0.number.cmp(&b.0.number))
    });
    scored
}

/// A PR waiting on your review: a fresh one with green CI is what you should
/// look at first; one already approved or with failing CI can wait.
fn needs_review(it: &AttentionItem) -> (i32, &'static str) {
    let b = NEEDS_REVIEW_BASE;
    match (it.review, it.ci) {
        (ReviewState::ChangesRequested, _) => (b + 30, "Changes already requested"),
        (ReviewState::Approved, _) => (b + 20, "Already approved by others"),
        (_, CiState::Success) => (b + 200, "Ready for your review — CI green"),
        (_, CiState::None) => (b + 150, "Ready for your review"),
        (_, CiState::Pending) => (b + 100, "Review requested — CI still running"),
        (_, CiState::Failure) => (b + 40, "Review requested — CI failing"),
        (_, CiState::Unknown) => (b, "Review requested"),
    }
}

/// Your own PR with activity: failing CI is on you to fix, requested changes
/// block you next, an approval means it's ready to merge.
fn your_pr(it: &AttentionItem) -> (i32, &'static str) {
    let b = YOUR_PR_BASE;
    match (it.ci, it.review) {
        (CiState::Failure, _) => (b + 120, "Your CI is failing"),
        (_, ReviewState::ChangesRequested) => (b + 100, "Changes requested on your PR"),
        (_, ReviewState::Approved) => (b + 60, "Approved — ready to merge"),
        (CiState::Pending, _) => (b + 20, "Your PR — CI still running"),
        _ => (b, "Activity on your PR"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(category: Category, ci: CiState, review: ReviewState) -> AttentionItem {
        AttentionItem {
            repo: "o/r".into(),
            number: 1,
            title: "t".into(),
            url: "u".into(),
            category,
            ci,
            review,
            approvals: 0,
            is_draft: false,
            updated_at: "2026-06-16T00:00:00Z".into(),
            source_reason: "r".into(),
        }
    }

    #[test]
    fn fresh_green_review_request_is_the_top_priority() {
        let green = score(&item(Category::NeedsReview, CiState::Success, ReviewState::ReviewRequired));
        let failing = score(&item(Category::NeedsReview, CiState::Failure, ReviewState::ReviewRequired));
        let approved = score(&item(Category::NeedsReview, CiState::Success, ReviewState::Approved));
        assert!(green.score > failing.score);
        assert!(green.score > approved.score);
        assert_eq!(green.reason, "Ready for your review — CI green");
    }

    #[test]
    fn your_pr_with_failing_ci_outranks_an_approved_one() {
        let failing = score(&item(Category::YourPrWithActivity, CiState::Failure, ReviewState::ReviewRequired));
        let approved = score(&item(Category::YourPrWithActivity, CiState::Success, ReviewState::Approved));
        assert!(failing.score > approved.score);
        assert_eq!(failing.reason, "Your CI is failing");
    }

    #[test]
    fn category_bands_dont_overlap() {
        let needs = score(&item(Category::NeedsReview, CiState::Unknown, ReviewState::ReviewRequired));
        let yours = score(&item(Category::YourPrWithActivity, CiState::None, ReviewState::ReviewRequired));
        let mention = score(&item(Category::MentionedYou, CiState::Unknown, ReviewState::Unknown));
        let needs_best = score(&item(Category::NeedsReview, CiState::Success, ReviewState::ReviewRequired));
        let yours_best = score(&item(Category::YourPrWithActivity, CiState::Failure, ReviewState::ReviewRequired));
        assert!(needs.score > yours_best.score, "any needs-review beats any your-PR");
        assert!(yours.score > mention.score, "any your-PR beats any mention");
        assert!(needs_best.score > needs.score);
    }

    #[test]
    fn drafts_sink_below_every_live_item() {
        let mut draft = item(Category::NeedsReview, CiState::Success, ReviewState::ReviewRequired);
        draft.is_draft = true;
        let live_mention = score(&item(Category::MentionedYou, CiState::Unknown, ReviewState::Unknown));
        let drafted = score(&draft);
        assert!(drafted.score < live_mention.score);
        assert_eq!(drafted.reason, "Draft — not ready");
    }

    #[test]
    fn rank_orders_by_score_then_recency() {
        let mut older = item(Category::NeedsReview, CiState::Success, ReviewState::ReviewRequired);
        older.number = 1;
        older.updated_at = "2026-06-10T00:00:00Z".into();
        let mut newer = item(Category::NeedsReview, CiState::Success, ReviewState::ReviewRequired);
        newer.number = 2;
        newer.updated_at = "2026-06-16T00:00:00Z".into();
        let failing = item(Category::NeedsReview, CiState::Failure, ReviewState::ReviewRequired);

        let items = [older.clone(), failing.clone(), newer.clone()];
        let ranked = rank(&items);
        let order: Vec<u64> = ranked.iter().map(|(it, _)| it.number).collect();
        assert_eq!(order, vec![2, 1, failing.number], "newer green, older green, then failing");
    }
}

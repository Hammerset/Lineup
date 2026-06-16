//! The normalized domain both probes emit, so their output is directly comparable.

use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::{Hash, Hasher};

/// Why an item is in the inbox, from the user's perspective.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    NeedsReview,
    MentionedYou,
    YourPrWithActivity,
}

impl Category {
    /// Stable machine token for the UI to key off (icons, CSS), distinct from the human label.
    pub fn key(&self) -> &'static str {
        match self {
            Category::NeedsReview => "needs_review",
            Category::MentionedYou => "mentioned",
            Category::YourPrWithActivity => "your_prs",
        }
    }
}

impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Category::NeedsReview => "needs your review",
            Category::MentionedYou => "mentioned you",
            Category::YourPrWithActivity => "your PRs with activity",
        };
        f.write_str(s)
    }
}

/// CI rollup for a PR's latest commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CiState {
    Success,
    Failure,
    Pending,
    /// No checks configured / reported for the commit.
    None,
    Unknown,
}

impl CiState {
    /// Maps a GraphQL `statusCheckRollup.state` (or `null`) to a `CiState`.
    pub fn from_rollup_state(state: Option<&str>) -> CiState {
        match state {
            Some("SUCCESS") => CiState::Success,
            Some("FAILURE") | Some("ERROR") => CiState::Failure,
            Some("PENDING") | Some("EXPECTED") => CiState::Pending,
            None => CiState::None,
            Some(_) => CiState::Unknown,
        }
    }

    /// Stable machine token for the UI.
    pub fn key(&self) -> &'static str {
        match self {
            CiState::Success => "success",
            CiState::Failure => "failure",
            CiState::Pending => "pending",
            CiState::None => "none",
            CiState::Unknown => "unknown",
        }
    }

    /// Maps a REST combined-status `state` (`success`/`failure`/`pending`) to a `CiState`.
    pub fn from_combined_status(state: Option<&str>) -> CiState {
        match state {
            Some("success") => CiState::Success,
            Some("failure") | Some("error") => CiState::Failure,
            Some("pending") => CiState::Pending,
            None => CiState::None,
            Some(_) => CiState::Unknown,
        }
    }
}

impl fmt::Display for CiState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            CiState::Success => "✓ CI",
            CiState::Failure => "✗ CI",
            CiState::Pending => "• CI",
            CiState::None => "— CI",
            CiState::Unknown => "? CI",
        };
        f.write_str(s)
    }
}

/// Aggregate review decision for a PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReviewState {
    Approved,
    ChangesRequested,
    ReviewRequired,
    Unknown,
}

impl ReviewState {
    /// Stable machine token for the UI.
    pub fn key(&self) -> &'static str {
        match self {
            ReviewState::Approved => "approved",
            ReviewState::ChangesRequested => "changes_requested",
            ReviewState::ReviewRequired => "review_required",
            ReviewState::Unknown => "unknown",
        }
    }

    /// Maps a GraphQL `reviewDecision` (or `null`) to a `ReviewState`.
    pub fn from_review_decision(decision: Option<&str>) -> ReviewState {
        match decision {
            Some("APPROVED") => ReviewState::Approved,
            Some("CHANGES_REQUESTED") => ReviewState::ChangesRequested,
            Some("REVIEW_REQUIRED") => ReviewState::ReviewRequired,
            _ => ReviewState::Unknown,
        }
    }

    /// Derives review state from actual review counts — the Phase 0 carry-forward.
    /// `reviewDecision` is `null` unless branch protection requires review, so it
    /// read "unknown" for most real PRs; counts give an answer every time.
    /// Changes-requested outranks approvals.
    pub fn from_review_counts(approvals: u32, changes_requested: u32) -> ReviewState {
        if changes_requested > 0 {
            ReviewState::ChangesRequested
        } else if approvals > 0 {
            ReviewState::Approved
        } else {
            ReviewState::ReviewRequired
        }
    }
}

impl fmt::Display for ReviewState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            ReviewState::Approved => "approved",
            ReviewState::ChangesRequested => "changes requested",
            ReviewState::ReviewRequired => "review required",
            ReviewState::Unknown => "review state unknown",
        };
        f.write_str(s)
    }
}

/// A single piece of GitHub activity that may be waiting on the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttentionItem {
    /// `owner/repo`.
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub category: Category,
    pub ci: CiState,
    pub review: ReviewState,
    /// Number of distinct reviewers whose latest review is an approval — drives
    /// the "N approvals" label so the UI never shows a bare "unknown".
    pub approvals: u32,
    /// A draft PR isn't asking for action yet — the ranker sinks it.
    pub is_draft: bool,
    /// RFC3339 timestamp, kept as-is from the source.
    pub updated_at: String,
    /// The raw signal that surfaced this item, verbatim from the source.
    pub source_reason: String,
}

/// Identity used to join items across probes: `(owner/repo, number)`, case-insensitive on repo.
pub type PrKey = (String, u64);

impl AttentionItem {
    pub fn key(&self) -> PrKey {
        (self.repo.to_lowercase(), self.number)
    }

    /// Stable hash over the fields we surface, so a changed-CI-but-same-`updated_at`
    /// still registers as a change. `DefaultHasher` uses a fixed seed, so this is
    /// stable across process runs — safe to persist and compare against next poll.
    pub fn content_hash(&self) -> i64 {
        let mut h = DefaultHasher::new();
        self.title.hash(&mut h);
        self.ci.key().hash(&mut h);
        self.review.key().hash(&mut h);
        self.approvals.hash(&mut h);
        self.is_draft.hash(&mut h);
        h.finish() as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollup_state_maps_ci() {
        assert_eq!(CiState::from_rollup_state(Some("SUCCESS")), CiState::Success);
        assert_eq!(CiState::from_rollup_state(Some("FAILURE")), CiState::Failure);
        assert_eq!(CiState::from_rollup_state(Some("ERROR")), CiState::Failure);
        assert_eq!(CiState::from_rollup_state(Some("PENDING")), CiState::Pending);
        assert_eq!(CiState::from_rollup_state(None), CiState::None);
        assert_eq!(CiState::from_rollup_state(Some("WAT")), CiState::Unknown);
    }

    #[test]
    fn combined_status_maps_ci() {
        assert_eq!(CiState::from_combined_status(Some("success")), CiState::Success);
        assert_eq!(CiState::from_combined_status(Some("failure")), CiState::Failure);
        assert_eq!(CiState::from_combined_status(Some("pending")), CiState::Pending);
        assert_eq!(CiState::from_combined_status(None), CiState::None);
    }

    #[test]
    fn review_decision_maps_review() {
        assert_eq!(
            ReviewState::from_review_decision(Some("APPROVED")),
            ReviewState::Approved
        );
        assert_eq!(
            ReviewState::from_review_decision(Some("CHANGES_REQUESTED")),
            ReviewState::ChangesRequested
        );
        assert_eq!(
            ReviewState::from_review_decision(Some("REVIEW_REQUIRED")),
            ReviewState::ReviewRequired
        );
        assert_eq!(ReviewState::from_review_decision(None), ReviewState::Unknown);
    }

    fn sample() -> AttentionItem {
        AttentionItem {
            repo: "Owner/Repo".into(),
            number: 7,
            title: "t".into(),
            url: "u".into(),
            category: Category::NeedsReview,
            ci: CiState::None,
            review: ReviewState::Unknown,
            approvals: 0,
            is_draft: false,
            updated_at: "2026-06-16T00:00:00Z".into(),
            source_reason: "review_requested".into(),
        }
    }

    #[test]
    fn key_is_case_insensitive_on_repo() {
        assert_eq!(sample().key(), ("owner/repo".to_string(), 7));
    }

    #[test]
    fn review_counts_rank_changes_over_approvals() {
        assert_eq!(ReviewState::from_review_counts(0, 0), ReviewState::ReviewRequired);
        assert_eq!(ReviewState::from_review_counts(2, 0), ReviewState::Approved);
        assert_eq!(ReviewState::from_review_counts(2, 1), ReviewState::ChangesRequested);
    }

    #[test]
    fn content_hash_tracks_surfaced_fields_not_timestamp() {
        let base = sample();
        let mut later = base.clone();
        later.updated_at = "2027-01-01T00:00:00Z".into();
        assert_eq!(base.content_hash(), later.content_hash(), "timestamp is not surfaced");

        let mut ci_changed = base.clone();
        ci_changed.ci = CiState::Failure;
        assert_ne!(base.content_hash(), ci_changed.content_hash(), "CI is surfaced");
    }
}

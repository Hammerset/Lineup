//! Grouped terminal output and the Phase 0 diff report — the artifact that
//! makes the "then decide" call on numbers, not a guess.

use crate::github::quota::QuotaReport;
use crate::model::{AttentionItem, Category, PrKey};
use std::collections::BTreeMap;

const CATEGORIES: [Category; 3] = [
    Category::NeedsReview,
    Category::MentionedYou,
    Category::YourPrWithActivity,
];

/// A PR surfaced by both probes but where they disagree on interpretation.
#[derive(Debug, PartialEq, Eq)]
pub struct InterpretationGap {
    pub key: PrKey,
    pub differences: Vec<String>,
}

#[derive(Debug, Default)]
pub struct DiffReport {
    pub a_only: Vec<AttentionItem>,
    pub b_only: Vec<AttentionItem>,
    pub both: usize,
    pub interpretation_gaps: Vec<InterpretationGap>,
}

/// Joins the two probes' output on PR identity and computes coverage +
/// interpretation gaps.
pub fn diff(a: &[AttentionItem], b: &[AttentionItem]) -> DiffReport {
    let a_map = index(a);
    let b_map = index(b);
    let mut report = DiffReport::default();

    for (key, item) in &a_map {
        match b_map.get(key) {
            None => report.a_only.push((*item).clone()),
            Some(b_item) => {
                report.both += 1;
                let differences = compare(item, b_item);
                if !differences.is_empty() {
                    report.interpretation_gaps.push(InterpretationGap {
                        key: key.clone(),
                        differences,
                    });
                }
            }
        }
    }
    for (key, item) in &b_map {
        if !a_map.contains_key(key) {
            report.b_only.push((*item).clone());
        }
    }
    report
}

fn index(items: &[AttentionItem]) -> BTreeMap<PrKey, &AttentionItem> {
    let mut map = BTreeMap::new();
    for item in items {
        map.entry(item.key()).or_insert(item);
    }
    map
}

fn compare(a: &AttentionItem, b: &AttentionItem) -> Vec<String> {
    let mut diffs = Vec::new();
    if a.category != b.category {
        diffs.push(format!("category: A={} / B={}", a.category, b.category));
    }
    if a.ci != b.ci {
        diffs.push(format!("ci: A={} / B={}", a.ci, b.ci));
    }
    if a.review != b.review {
        diffs.push(format!("review: A={} / B={}", a.review, b.review));
    }
    diffs
}

pub fn print_grouped(label: &str, items: &[AttentionItem]) {
    println!("\n=== {label} ({} items) ===", items.len());
    for category in CATEGORIES {
        let group: Vec<&AttentionItem> = items.iter().filter(|i| i.category == category).collect();
        if group.is_empty() {
            continue;
        }
        println!("\n  {category} ({})", group.len());
        for it in group {
            println!(
                "    {}#{}  [{} · {}]  {}",
                it.repo, it.number, it.ci, it.review, it.title
            );
            println!("      {} — {}", it.url, it.source_reason);
        }
    }
}

pub fn print_diff(report: &DiffReport, qa: &QuotaReport, qb: &QuotaReport) {
    println!("\n========== DIFF REPORT ==========");
    println!("\nCoverage (joined on owner/repo#number):");
    println!("  found by both : {}", report.both);
    println!("  A-only        : {}  (probe A reached, probe B missed)", report.a_only.len());
    println!("  B-only        : {}  (probe B reached, probe A missed)", report.b_only.len());

    print_coverage_gap("A-only (GraphQL search saw, notifications missed)", &report.a_only);
    print_coverage_gap("B-only (notifications saw, GraphQL search missed)", &report.b_only);

    println!(
        "\nInterpretation gaps (same PR, probes disagree): {}",
        report.interpretation_gaps.len()
    );
    for gap in &report.interpretation_gaps {
        println!("  {}#{}", gap.key.0, gap.key.1);
        for d in &gap.differences {
            println!("    - {d}");
        }
    }

    println!("\nQuota (the number that decides the architecture):");
    println!("  {:<22} {:>8} {:>14} {:>10}", "probe", "requests", "rl-consumed", "latency");
    print_quota_row(qa);
    print_quota_row(qb);
    println!("=================================");
}

fn print_coverage_gap(title: &str, items: &[AttentionItem]) {
    if items.is_empty() {
        return;
    }
    println!("\n  {title}:");
    for it in items {
        println!("    {}#{}  {} — {}", it.repo, it.number, it.title, it.source_reason);
    }
}

fn print_quota_row(q: &QuotaReport) {
    println!(
        "  {:<22} {:>8} {:>14} {:>9}ms",
        q.label,
        q.requests,
        q.rate_limit_consumed,
        q.elapsed.as_millis()
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CiState, ReviewState};

    fn item(repo: &str, number: u64, category: Category, ci: CiState, review: ReviewState) -> AttentionItem {
        AttentionItem {
            repo: repo.into(),
            number,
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
    fn splits_coverage_into_a_only_b_only_and_both() {
        let a = vec![
            item("o/r", 1, Category::NeedsReview, CiState::Success, ReviewState::Approved),
            item("o/r", 2, Category::MentionedYou, CiState::None, ReviewState::Unknown),
        ];
        let b = vec![
            item("o/r", 1, Category::NeedsReview, CiState::Success, ReviewState::Approved),
            item("o/r", 3, Category::YourPrWithActivity, CiState::None, ReviewState::Unknown),
        ];
        let r = diff(&a, &b);
        assert_eq!(r.both, 1);
        assert_eq!(r.a_only.len(), 1);
        assert_eq!(r.a_only[0].number, 2);
        assert_eq!(r.b_only.len(), 1);
        assert_eq!(r.b_only[0].number, 3);
        assert!(r.interpretation_gaps.is_empty());
    }

    #[test]
    fn flags_interpretation_gaps_on_shared_prs() {
        let a = vec![item("o/r", 1, Category::NeedsReview, CiState::Success, ReviewState::Approved)];
        let b = vec![item("O/R", 1, Category::MentionedYou, CiState::Failure, ReviewState::Approved)];
        let r = diff(&a, &b);
        assert_eq!(r.both, 1, "case-insensitive repo join");
        assert_eq!(r.interpretation_gaps.len(), 1);
        let gap = &r.interpretation_gaps[0];
        assert_eq!(gap.differences.len(), 2, "category + ci differ, review agrees");
        assert!(gap.differences.iter().any(|d| d.starts_with("category:")));
        assert!(gap.differences.iter().any(|d| d.starts_with("ci:")));
    }
}

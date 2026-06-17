//! Probe A — GraphQL search-led. Three aliased searches in one round trip,
//! each PR node carrying CI + approval state inline.

use crate::github::quota::Quota;
use crate::model::{AttentionItem, Category, CiState, ReviewState};
use anyhow::{anyhow, Context, Result};
use reqwest::blocking::Client;
use serde_json::Value;

const ENDPOINT: &str = "https://api.github.com/graphql";

/// `(alias, search query, resulting category)`.
const SEARCHES: [(&str, &str, Category); 3] = [
    (
        "reviewRequested",
        "is:open is:pr review-requested:@me",
        Category::NeedsReview,
    ),
    (
        "mentioned",
        "is:open is:pr mentions:@me",
        Category::MentionedYou,
    ),
    (
        "authored",
        "is:open is:pr author:@me",
        Category::YourPrWithActivity,
    ),
];

pub fn build_query(scope: &[String]) -> String {
    let qualifiers = crate::config::scope_qualifiers(scope);
    let aliases: String = SEARCHES
        .iter()
        .map(|(alias, q, _)| {
            format!(
                "  {alias}: search(query: \"{q}{qualifiers}\", type: ISSUE, first: 50) {{ nodes {{ ...prFields }} }}\n"
            )
        })
        .collect();
    format!(
        "query {{\n  rateLimit {{ cost }}\n{aliases}}}\n\
         fragment prFields on PullRequest {{\n\
         \x20 number title url isDraft updatedAt\n\
         \x20 latestReviews(first: 100) {{ nodes {{ state }} }}\n\
         \x20 repository {{ nameWithOwner }}\n\
         \x20 commits(last: 1) {{ nodes {{ commit {{ statusCheckRollup {{ state }} }} }} }}\n\
         }}\n"
    )
}

pub fn run(
    client: &Client,
    token: &str,
    quota: &mut Quota,
    scope: &[String],
) -> Result<Vec<AttentionItem>> {
    let body = serde_json::json!({ "query": build_query(scope) });
    quota.record_request();
    let resp = client
        .post(ENDPOINT)
        .bearer_auth(token)
        .header("User-Agent", "lineup")
        .json(&body)
        .send()
        .context("graphql request failed")?;
    let json: Value = resp.json().context("graphql response not json")?;
    if let Some(errors) = json.get("errors") {
        return Err(anyhow!("graphql errors: {errors}"));
    }
    if let Some(cost) = json
        .pointer("/data/rateLimit/cost")
        .and_then(Value::as_u64)
    {
        quota.add_consumed(cost);
    }
    parse_response(&json)
}

/// Maps the aliased-search response to normalized items. Pure: feed it a fixture.
pub fn parse_response(json: &Value) -> Result<Vec<AttentionItem>> {
    let data = json
        .get("data")
        .ok_or_else(|| anyhow!("graphql response missing `data`"))?;
    let mut items = Vec::new();
    // A PR can match more than one search (e.g. mentioned on one you authored).
    // The snapshot is keyed by `(repo, number)`, so collapse to one item — the
    // first search wins, which prioritizes needs-review > mentioned > your-PRs.
    let mut seen = std::collections::HashSet::new();
    for (alias, query, category) in SEARCHES {
        let nodes = data
            .pointer(&format!("/{alias}/nodes"))
            .and_then(Value::as_array);
        let Some(nodes) = nodes else { continue };
        for node in nodes {
            if let Some(item) = node_to_item(node, category, query) {
                if seen.insert(item.key()) {
                    items.push(item);
                }
            }
        }
    }
    Ok(items)
}

fn node_to_item(node: &Value, category: Category, query: &str) -> Option<AttentionItem> {
    // Non-PR search hits (e.g. issues) come back as `{}` under a PullRequest fragment.
    let number = node.get("number").and_then(Value::as_u64)?;
    let repo = node.pointer("/repository/nameWithOwner")?.as_str()?.to_string();
    let rollup = node
        .pointer("/commits/nodes/0/commit/statusCheckRollup/state")
        .and_then(Value::as_str);
    let (approvals, changes_requested) = count_reviews(node);
    Some(AttentionItem {
        repo,
        number,
        title: node.get("title").and_then(Value::as_str).unwrap_or_default().to_string(),
        url: node.get("url").and_then(Value::as_str).unwrap_or_default().to_string(),
        category,
        ci: CiState::from_rollup_state(rollup),
        review: ReviewState::from_review_counts(approvals, changes_requested),
        approvals,
        is_draft: node.get("isDraft").and_then(Value::as_bool).unwrap_or(false),
        updated_at: node.get("updatedAt").and_then(Value::as_str).unwrap_or_default().to_string(),
        source_reason: format!("graphql-search: {query}"),
    })
}

/// Tallies `latestReviews` (the most recent review per reviewer) into
/// `(approvals, changes_requested)`.
fn count_reviews(node: &Value) -> (u32, u32) {
    let Some(nodes) = node.pointer("/latestReviews/nodes").and_then(Value::as_array) else {
        return (0, 0);
    };
    let mut approvals = 0;
    let mut changes_requested = 0;
    for review in nodes {
        match review.get("state").and_then(Value::as_str) {
            Some("APPROVED") => approvals += 1,
            Some("CHANGES_REQUESTED") => changes_requested += 1,
            _ => {}
        }
    }
    (approvals, changes_requested)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_includes_all_three_searches() {
        let q = build_query(&[]);
        assert!(q.contains("review-requested:@me"));
        assert!(q.contains("mentions:@me"));
        assert!(q.contains("author:@me"));
        assert!(q.contains("statusCheckRollup"));
        assert!(q.contains("latestReviews"));
    }

    #[test]
    fn scope_qualifiers_append_to_every_search() {
        let q = build_query(&["owner/repo".into()]);
        assert!(q.contains("review-requested:@me repo:owner/repo"));
        assert!(q.contains("mentions:@me repo:owner/repo"));
        assert!(q.contains("author:@me repo:owner/repo"));
    }

    #[test]
    fn parses_pr_nodes_with_ci_and_review() {
        let json = serde_json::json!({
            "data": {
                "reviewRequested": { "nodes": [{
                    "number": 12,
                    "title": "Fix the thing",
                    "url": "https://github.com/o/r/pull/12",
                    "isDraft": false,
                    "updatedAt": "2026-06-16T10:00:00Z",
                    "latestReviews": { "nodes": [
                        { "state": "APPROVED" },
                        { "state": "APPROVED" },
                        { "state": "COMMENTED" }
                    ]},
                    "repository": { "nameWithOwner": "o/r" },
                    "commits": { "nodes": [{ "commit": {
                        "statusCheckRollup": { "state": "FAILURE" }
                    }}]}
                }]},
                "mentioned": { "nodes": [] },
                "authored": { "nodes": [] }
            }
        });
        let items = parse_response(&json).unwrap();
        assert_eq!(items.len(), 1);
        let it = &items[0];
        assert_eq!(it.repo, "o/r");
        assert_eq!(it.number, 12);
        assert_eq!(it.category, Category::NeedsReview);
        assert_eq!(it.ci, CiState::Failure);
        assert_eq!(it.review, ReviewState::Approved);
        assert_eq!(it.approvals, 2);
        assert_eq!(it.source_reason, "graphql-search: is:open is:pr review-requested:@me");
    }

    #[test]
    fn dedups_a_pr_surfaced_by_multiple_searches_first_category_wins() {
        let node = serde_json::json!({
            "number": 9, "title": "t", "url": "u", "updatedAt": "t",
            "latestReviews": { "nodes": [] }, "repository": { "nameWithOwner": "o/r" },
            "commits": { "nodes": [{ "commit": { "statusCheckRollup": null }}]}
        });
        let json = serde_json::json!({
            "data": {
                "reviewRequested": { "nodes": [node] },
                "mentioned": { "nodes": [node] },
                "authored": { "nodes": [] }
            }
        });
        let items = parse_response(&json).unwrap();
        assert_eq!(items.len(), 1, "same PR in two searches collapses to one");
        assert_eq!(items[0].category, Category::NeedsReview, "first search wins");
    }

    #[test]
    fn skips_non_pr_nodes_and_handles_missing_rollup() {
        let json = serde_json::json!({
            "data": {
                "reviewRequested": { "nodes": [
                    {},
                    {
                        "number": 5,
                        "title": "t",
                        "url": "u",
                        "updatedAt": "2026-06-16T10:00:00Z",
                        "latestReviews": { "nodes": [] },
                        "repository": { "nameWithOwner": "o/r" },
                        "commits": { "nodes": [{ "commit": { "statusCheckRollup": null }}]}
                    }
                ]},
                "mentioned": { "nodes": [] },
                "authored": { "nodes": [] }
            }
        });
        let items = parse_response(&json).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].ci, CiState::None);
        assert_eq!(items[0].review, ReviewState::ReviewRequired, "no reviews → review required, not unknown");
        assert_eq!(items[0].approvals, 0);
    }
}

//! Probe B — notifications-led. Read the notifications stream, parse each PR
//! thread, then N+1 enrich for CI + approval. REST search fills the gaps
//! notifications miss.

use crate::github::quota::{ratelimit_consumed, Quota};
use crate::model::{AttentionItem, Category, CiState, ReviewState};
use anyhow::{Context, Result};
use reqwest::blocking::{Client, Response};
use serde_json::Value;
use std::collections::BTreeMap;

const API: &str = "https://api.github.com";

/// `(search query, resulting category)` — the gap-fillers, run over REST.
const SEARCHES: [(&str, Category); 3] = [
    ("is:open is:pr review-requested:@me", Category::NeedsReview),
    ("is:open is:pr mentions:@me", Category::MentionedYou),
    ("is:open is:pr author:@me", Category::YourPrWithActivity),
];

/// `https://api.github.com/repos/{owner}/{repo}/pulls/{n}` → `(owner, repo, n)`.
/// Returns `None` for non-PR subjects (issues, releases, ...).
pub fn parse_subject_url(url: &str) -> Option<(String, String, u64)> {
    let tail = url.split("/repos/").nth(1)?;
    let parts: Vec<&str> = tail.split('/').collect();
    match parts.as_slice() {
        [owner, repo, "pulls", number] => {
            Some((owner.to_string(), repo.to_string(), number.parse().ok()?))
        }
        _ => None,
    }
}

/// `https://api.github.com/repos/{owner}/{repo}` → `owner/repo`.
pub fn repo_from_repository_url(url: &str) -> Option<String> {
    url.split("/repos/").nth(1).map(str::to_string)
}

/// Best-effort mapping from a notifications `reason` to a category. Reasons that
/// don't name one of our three categories are treated as attention-worthy
/// (`MentionedYou`) — a deliberate interpretation choice the diff report exposes.
pub fn category_for_reason(reason: &str) -> Category {
    match reason {
        "review_requested" => Category::NeedsReview,
        "author" => Category::YourPrWithActivity,
        _ => Category::MentionedYou,
    }
}

/// Collapses a PR's reviews (chronological) to one decision: latest decisive
/// state per reviewer wins; any changes-requested outranks approvals.
pub fn aggregate_reviews(reviews: &[(&str, &str)]) -> ReviewState {
    let mut latest: BTreeMap<&str, &str> = BTreeMap::new();
    for (login, state) in reviews {
        if matches!(*state, "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED") {
            latest.insert(login, state);
        }
    }
    let states: Vec<&&str> = latest.values().collect();
    if states.iter().any(|s| ***s == *"CHANGES_REQUESTED") {
        ReviewState::ChangesRequested
    } else if states.iter().any(|s| ***s == *"APPROVED") {
        ReviewState::Approved
    } else {
        ReviewState::ReviewRequired
    }
}

pub fn run(client: &Client, token: &str, quota: &mut Quota) -> Result<Vec<AttentionItem>> {
    let mut used_window = UsedWindow::default();
    let mut items: BTreeMap<(String, u64), AttentionItem> = BTreeMap::new();

    for (query, category) in SEARCHES {
        let resp = get(client, token, quota, &format!("{API}/search/issues"), &[
            ("q", query),
            ("per_page", "50"),
        ])?;
        used_window.observe(&resp);
        let json: Value = resp.json().context("search response not json")?;
        for item in search_items(&json, category, query) {
            items.entry(item.key()).or_insert(item);
        }
    }

    let resp = get(client, token, quota, &format!("{API}/notifications"), &[])?;
    note_conditional_headers(&resp);
    used_window.observe(&resp);
    let notifications: Value = resp.json().context("notifications response not json")?;
    for (key, item) in notification_items(&notifications) {
        items.entry(key).or_insert(item);
    }

    for item in items.values_mut() {
        enrich(client, token, quota, &mut used_window, item)?;
    }

    quota.add_consumed(used_window.consumed());
    Ok(items.into_values().collect())
}

fn search_items(json: &Value, category: Category, query: &str) -> Vec<AttentionItem> {
    let Some(arr) = json.get("items").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter(|it| it.get("pull_request").is_some())
        .filter_map(|it| {
            let repo = it
                .get("repository_url")
                .and_then(Value::as_str)
                .and_then(repo_from_repository_url)?;
            Some(AttentionItem {
                repo,
                number: it.get("number").and_then(Value::as_u64)?,
                title: it.get("title").and_then(Value::as_str).unwrap_or_default().to_string(),
                url: it.get("html_url").and_then(Value::as_str).unwrap_or_default().to_string(),
                category,
                ci: CiState::Unknown,
                review: ReviewState::Unknown,
                approvals: 0,
                is_draft: false,
                updated_at: it.get("updated_at").and_then(Value::as_str).unwrap_or_default().to_string(),
                source_reason: format!("rest-search: {query}"),
            })
        })
        .collect()
}

fn notification_items(json: &Value) -> Vec<((String, u64), AttentionItem)> {
    let Some(arr) = json.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for thread in arr {
        if thread.pointer("/subject/type").and_then(Value::as_str) != Some("PullRequest") {
            continue;
        }
        let Some(url) = thread.pointer("/subject/url").and_then(Value::as_str) else {
            continue;
        };
        let Some((owner, repo, number)) = parse_subject_url(url) else {
            continue;
        };
        let reason = thread.get("reason").and_then(Value::as_str).unwrap_or("subscribed");
        let repo_full = format!("{owner}/{repo}");
        let item = AttentionItem {
            repo: repo_full.clone(),
            number,
            title: thread.pointer("/subject/title").and_then(Value::as_str).unwrap_or_default().to_string(),
            url: thread.pointer("/subject/url").and_then(Value::as_str).unwrap_or_default().to_string(),
            category: category_for_reason(reason),
            ci: CiState::Unknown,
            review: ReviewState::Unknown,
            approvals: 0,
            is_draft: false,
            updated_at: thread.get("updated_at").and_then(Value::as_str).unwrap_or_default().to_string(),
            source_reason: format!("notification: {reason}"),
        };
        out.push(((repo_full.to_lowercase(), number), item));
    }
    out
}

fn enrich(
    client: &Client,
    token: &str,
    quota: &mut Quota,
    used: &mut UsedWindow,
    item: &mut AttentionItem,
) -> Result<()> {
    let (owner, repo) = item.repo.split_once('/').unwrap_or((item.repo.as_str(), ""));
    let n = item.number;

    let pr = get(client, token, quota, &format!("{API}/repos/{owner}/{repo}/pulls/{n}"), &[])?;
    used.observe(&pr);
    let pr: Value = pr.json().context("pull response not json")?;
    let sha = pr.pointer("/head/sha").and_then(Value::as_str).unwrap_or_default().to_string();

    if !sha.is_empty() {
        let status = get(client, token, quota, &format!("{API}/repos/{owner}/{repo}/commits/{sha}/status"), &[])?;
        used.observe(&status);
        let status: Value = status.json().context("status response not json")?;
        item.ci = CiState::from_combined_status(status.get("state").and_then(Value::as_str));
    }

    let reviews = get(client, token, quota, &format!("{API}/repos/{owner}/{repo}/pulls/{n}/reviews"), &[("per_page", "100")])?;
    used.observe(&reviews);
    let reviews: Value = reviews.json().context("reviews response not json")?;
    let pairs: Vec<(&str, &str)> = reviews
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| {
                    Some((
                        r.pointer("/user/login").and_then(Value::as_str)?,
                        r.get("state").and_then(Value::as_str)?,
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    item.review = aggregate_reviews(&pairs);
    item.approvals = pairs.iter().filter(|(_, s)| *s == "APPROVED").count() as u32;
    Ok(())
}

fn get(
    client: &Client,
    token: &str,
    quota: &mut Quota,
    url: &str,
    query: &[(&str, &str)],
) -> Result<Response> {
    quota.record_request();
    client
        .get(url)
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .query(query)
        .send()
        .with_context(|| format!("GET {url} failed"))
}

#[derive(Default)]
struct UsedWindow {
    first: Option<u64>,
    last: Option<u64>,
}

impl UsedWindow {
    fn observe(&mut self, resp: &Response) {
        if let Some(used) = resp
            .headers()
            .get("x-ratelimit-used")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
        {
            self.first.get_or_insert(used);
            self.last = Some(used);
        }
    }

    fn consumed(&self) -> u64 {
        match (self.first, self.last) {
            (Some(f), Some(l)) => ratelimit_consumed(f, l),
            _ => 0,
        }
    }
}

fn note_conditional_headers(resp: &Response) {
    let etag = resp.headers().get("etag").and_then(|v| v.to_str().ok()).unwrap_or("none");
    let poll = resp.headers().get("x-poll-interval").and_then(|v| v.to_str().ok()).unwrap_or("?");
    eprintln!("  [probe B] notifications etag={etag} x-poll-interval={poll}s (honor on re-poll)");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pr_subject_url() {
        assert_eq!(
            parse_subject_url("https://api.github.com/repos/octo/cat/pulls/42"),
            Some(("octo".into(), "cat".into(), 42))
        );
    }

    #[test]
    fn rejects_non_pr_subjects() {
        assert_eq!(parse_subject_url("https://api.github.com/repos/octo/cat/issues/42"), None);
        assert_eq!(parse_subject_url("https://api.github.com/repos/octo/cat/releases/9"), None);
    }

    #[test]
    fn repo_from_repository_url_works() {
        assert_eq!(
            repo_from_repository_url("https://api.github.com/repos/octo/cat"),
            Some("octo/cat".into())
        );
    }

    #[test]
    fn reason_maps_to_category() {
        assert_eq!(category_for_reason("review_requested"), Category::NeedsReview);
        assert_eq!(category_for_reason("author"), Category::YourPrWithActivity);
        assert_eq!(category_for_reason("mention"), Category::MentionedYou);
        assert_eq!(category_for_reason("comment"), Category::MentionedYou);
    }

    #[test]
    fn aggregate_takes_latest_decisive_per_reviewer() {
        // alice flips approve -> changes-requested; bob approves.
        let reviews = [
            ("alice", "APPROVED"),
            ("bob", "APPROVED"),
            ("alice", "CHANGES_REQUESTED"),
            ("carol", "COMMENTED"),
        ];
        assert_eq!(aggregate_reviews(&reviews), ReviewState::ChangesRequested);

        let approved = [("alice", "APPROVED"), ("bob", "COMMENTED")];
        assert_eq!(aggregate_reviews(&approved), ReviewState::Approved);

        let only_comments = [("alice", "COMMENTED")];
        assert_eq!(aggregate_reviews(&only_comments), ReviewState::ReviewRequired);
    }

    #[test]
    fn parses_search_and_notification_fixtures() {
        let search = serde_json::json!({
            "items": [
                { "number": 7, "title": "feat", "html_url": "h", "updated_at": "t",
                  "repository_url": "https://api.github.com/repos/o/r", "pull_request": {} },
                { "number": 8, "title": "an issue", "html_url": "h", "updated_at": "t",
                  "repository_url": "https://api.github.com/repos/o/r" }
            ]
        });
        let items = search_items(&search, Category::NeedsReview, "q");
        assert_eq!(items.len(), 1, "issues without pull_request are filtered");
        assert_eq!(items[0].number, 7);
        assert_eq!(items[0].repo, "o/r");

        let notifs = serde_json::json!([
            { "reason": "mention", "updated_at": "t", "subject": {
                "type": "PullRequest", "title": "x",
                "url": "https://api.github.com/repos/o/r/pulls/9" }},
            { "reason": "subscribed", "subject": { "type": "Issue",
                "url": "https://api.github.com/repos/o/r/issues/1" }}
        ]);
        let n = notification_items(&notifs);
        assert_eq!(n.len(), 1, "non-PR notifications are filtered");
        assert_eq!(n[0].0, ("o/r".to_string(), 9));
        assert_eq!(n[0].1.category, Category::MentionedYou);
    }
}

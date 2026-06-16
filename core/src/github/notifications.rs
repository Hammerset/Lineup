//! Notifications as the *change detector* (the Phase 0 decision): a cheap
//! conditional `GET /notifications` tells us *whether* anything moved since the
//! last poll, so we only escalate to the authoritative search when it did.
//! Search stays the source of truth for queue contents and inline state.

use crate::github::quota::Quota;
use anyhow::{Context, Result};
use reqwest::blocking::Client;

const NOTIFICATIONS: &str = "https://api.github.com/notifications";

/// GitHub's default minimum spacing between notification polls. We never poll
/// faster than this even if a header is missing or smaller.
pub const MIN_POLL_INTERVAL_SECS: u64 = 60;

/// The outcome of one conditional poll: did anything change, the fresh ETag to
/// send next time, and how long GitHub wants us to wait before re-polling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationCheck {
    pub changed: bool,
    pub etag: Option<String>,
    pub poll_interval_secs: u64,
}

/// `304 Not Modified` means nothing changed; any `2xx` carries a fresh list.
pub fn changed_from_status(status: u16) -> bool {
    status != 304
}

/// Clamps GitHub's `X-Poll-Interval` to our floor; falls back to the floor when
/// the header is absent or unparseable.
pub fn poll_interval_from_header(header: Option<&str>) -> u64 {
    header
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(MIN_POLL_INTERVAL_SECS)
        .max(MIN_POLL_INTERVAL_SECS)
}

/// One conditional poll of the notifications stream. Sends `If-None-Match` with
/// the prior ETag so an unchanged stream costs a `304` (no rate-limit spend).
pub fn check(
    client: &Client,
    token: &str,
    quota: &mut Quota,
    prev_etag: Option<&str>,
) -> Result<NotificationCheck> {
    let mut req = client
        .get(NOTIFICATIONS)
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json");
    if let Some(etag) = prev_etag {
        req = req.header("If-None-Match", etag);
    }
    quota.record_request();
    let resp = req.send().context("notifications request failed")?;

    let etag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let poll_interval_secs = poll_interval_from_header(
        resp.headers()
            .get("x-poll-interval")
            .and_then(|v| v.to_str().ok()),
    );
    Ok(NotificationCheck {
        changed: changed_from_status(resp.status().as_u16()),
        // A 304 carries no fresh ETag — keep the one we sent.
        etag: etag.or_else(|| prev_etag.map(str::to_string)),
        poll_interval_secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_304_means_unchanged() {
        assert!(!changed_from_status(304));
        assert!(changed_from_status(200));
        assert!(changed_from_status(201));
    }

    #[test]
    fn poll_interval_clamps_to_floor_and_defaults() {
        assert_eq!(poll_interval_from_header(Some("90")), 90);
        assert_eq!(poll_interval_from_header(Some("30")), MIN_POLL_INTERVAL_SECS, "below floor clamps up");
        assert_eq!(poll_interval_from_header(None), MIN_POLL_INTERVAL_SECS);
        assert_eq!(poll_interval_from_header(Some("nonsense")), MIN_POLL_INTERVAL_SECS);
    }
}

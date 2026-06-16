//! The number that decides the architecture: per-probe requests, rate-limit
//! cost, and wall-clock time.

use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct QuotaReport {
    pub label: String,
    pub requests: u32,
    pub rate_limit_consumed: u64,
    pub elapsed: Duration,
}

/// Accumulator a probe fills as it runs, then `finish()`es into a report.
pub struct Quota {
    label: String,
    requests: u32,
    rate_limit_consumed: u64,
    start: Instant,
}

impl Quota {
    pub fn start(label: impl Into<String>) -> Self {
        Quota {
            label: label.into(),
            requests: 0,
            rate_limit_consumed: 0,
            start: Instant::now(),
        }
    }

    pub fn record_request(&mut self) {
        self.requests += 1;
    }

    /// Adds GraphQL `rateLimit { cost }` for a single query.
    pub fn add_consumed(&mut self, cost: u64) {
        self.rate_limit_consumed += cost;
    }

    pub fn finish(self) -> QuotaReport {
        QuotaReport {
            label: self.label,
            requests: self.requests,
            rate_limit_consumed: self.rate_limit_consumed,
            elapsed: self.start.elapsed(),
        }
    }
}

/// REST reports `x-ratelimit-used` cumulatively for the window; a probe's own
/// consumption is the delta across its run.
pub fn ratelimit_consumed(first_used: u64, last_used: u64) -> u64 {
    last_used.saturating_sub(first_used)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accumulates_requests_and_cost() {
        let mut q = Quota::start("probe");
        q.record_request();
        q.record_request();
        q.add_consumed(1);
        q.add_consumed(4);
        let r = q.finish();
        assert_eq!(r.requests, 2);
        assert_eq!(r.rate_limit_consumed, 5);
        assert_eq!(r.label, "probe");
    }

    #[test]
    fn rest_consumption_is_a_delta() {
        assert_eq!(ratelimit_consumed(100, 137), 37);
        // Window reset mid-run must not underflow.
        assert_eq!(ratelimit_consumed(4999, 3), 0);
    }
}

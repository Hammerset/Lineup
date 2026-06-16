# Phase 0 — data-source decision

Run against a real account (67 open PRs in scope), `cargo run`, 2026-06-16.

## Decision

**Adopt the GraphQL search-led spine (Probe A) as the authoritative source for the queue.**
Keep the REST notifications stream out of the queue path; reserve it for Phase 1 as an
*event signal* feeding the diff engine ("this PR changed"), never as the list itself.

## The number that made the call

| probe | requests | rate-limit consumed | wall-clock |
|-------|---------:|--------------------:|-----------:|
| A — GraphQL search | **1** | **2** (of 5000/hr GraphQL) | **1.95 s** |
| B — notifications + N+1 enrich | **205** | **133** (of 5000/hr core REST) | **216 s** |

One round trip vs. 205. Two seconds vs. three and a half minutes. At the notifications
`X-Poll-Interval` of 60 s, Probe B's 133-point core cost per poll is *above* the
sustainable REST budget (~83/min) — it cannot honor its own poll interval without
exhausting the limit. Probe A at cost 2 polls comfortably forever.

## Coverage

Joined on `owner/repo#number`: **17 in both, 0 A-only, 50 B-only.**

The 50 B-only items are almost entirely `reason: subscribed` — the repo-watching
firehose (dependabot bumps, other people's PRs across the org). They are *not* waiting
on the user. Notifications' extra reach is real but it's **noise for a personal review
queue**, and notifications can't express our category cleanly: every one of the 50
collapsed into `subscribed`, which we could only bucket as "mentioned you".

→ Search's three queries (`review-requested:@me` / `mentions:@me` / `author:@me`) map
1:1 onto our categories and surfaced everything genuinely actionable. Search found
nothing notifications missed that mattered (A-only = 0 only because notifications is a
superset of noise, not because it has better signal).

## Interpretation gaps (17 shared PRs disagreed) — two real blind spots found

1. **CI: never use the REST combined-status endpoint.** Probe B reads
   `/commits/{sha}/status`, which only covers the legacy *commit-status* API and is
   blind to **GitHub Actions check-runs**. PRs that A correctly showed as `✓` came back
   `•` (pending/empty) in B. `statusCheckRollup` (GraphQL, Probe A) is authoritative for
   CI. A REST path would have to call the check-runs API, adding yet more N+1 cost.

2. **"Review state" means two different things — pick one deliberately.** A's
   `reviewDecision` is `null` (→ "unknown") for most PRs, because GitHub only populates
   it when branch protection *requires* review. B's "review required" is really "no
   decisive review submitted yet" (our aggregation fallback). Neither is wrong; they
   answer different questions. **Phase 1 should derive review state from the actual
   approval/changes-requested counts**, not lean on `reviewDecision`, so the queue shows
   "0 approvals" rather than "unknown".

## Known limits of the chosen spine (carry into Phase 1)

- Search has eventual-consistency lag and a 1000-result ceiling (not hit here).
- Search is text-based: `mentions:@me` may miss some review-comment mentions — re-test
  if mention coverage matters.
- For **new-activity detection** (Phase 1 diff engine), search alone can't tell you
  *what* changed since last poll. That's where the notifications `updated_at` /
  `last_read_at` signal earns its place — as a cheap change detector, with search
  remaining the source of truth for the queue contents and inline CI/approval state.

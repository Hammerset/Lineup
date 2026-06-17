# Lineup — Project Brief

> A macOS menu-bar app that surfaces the GitHub pull requests and threads waiting on **you**, ranked by what actually needs attention. Open source, personal-first, with a monetization path left open.

This file is the working context for the project. Read it on launch. Keep it updated as decisions change.

-----

## What we’re building (v1)

A **macOS menu-bar (tray) app** that shows, at a glance, the GitHub activity that needs the current user’s attention:

- PRs where you’ve been **requested as a reviewer**
- Threads/PRs where you were **@-mentioned**
- **New comments** on PRs you’re involved in
- Your own PRs that have new activity

Flow: **new event → native macOS notification → click → opens the PR on GitHub.**

The panel groups items by category (*needs your review / mentioned you / your PRs with activity*) and shows **CI status and approval state inline**, so you don’t have to click through to know where things stand.

-----

## Locked decisions

|Decision    |Choice                                                                  |Rationale                                                                         |
|------------|------------------------------------------------------------------------|----------------------------------------------------------------------------------|
|Form factor |macOS menu-bar app                                                      |Always-visible, low-friction, matches how the event will reach for it             |
|Scope v1    |**Triage only** (see + notify + open)                                   |Act-in-place (approve/comment) deferred to keep v1 shippable                      |
|Backend     |**None for v1**                                                         |Desktop client talks straight to GitHub with the user’s own token                 |
|Distribution|Shareable from day one (each user logs in with their own GitHub account)|“Shareable” = distributable app, not a hosted service                             |
|Hosts       |**GitHub only**                                                         |GitLab/Bitbucket explicitly deferred                                              |
|Stack       |**Tauri (Rust core + web UI)**                                          |“Learn something new” goal; portable UI; gentle Rust on-ramp; cross-platform later|
|Project type|Open source                                                             |Free personal app = top of funnel; team features = future paid layer              |

-----

## Non-goals (v1) — do NOT build these yet

- No hosted backend / servers
- No webhooks (we poll instead)
- No GitLab / Bitbucket
- No act-in-place (approve, comment, merge from the app)
- No team dashboards, Slack, analytics, review-load balancing
- No cross-platform builds (macOS only for now)

These are deliberately deferred. Phase 3 reintroduces several as the paid layer.

-----

## Architecture principle

**Keep a clean `core` separate from the `ui` shell.** The core (auth + GitHub client + diffing + prioritization logic) must be able to run *without* the desktop UI, so it can later run server-side for a hosted team tier. The UI shell should be a thin consumer of the core.

Rough shape:

```
/core        # Rust: GitHub client, auth, polling, diff engine, ranking
/app         # Tauri shell: tray, native notifications, settings UI (web)
```

### Key technical notes

- **Auth:** start with a Personal Access Token (for the developer’s own use). Then add GitHub **device flow** for everyone else — same mechanism the `gh` CLI uses, no embedded secrets, no backend.
- **Token storage:** OS keychain (never plaintext on disk).
- **Data source:** ✅ **Decided in Phase 0 — GraphQL search-led** (`review-requested:@me` / `mentions:@me` / `author:@me`), which returns CI + approval state in one round trip. The notifications-led probe cost 205 requests / 3.6 min / a rate-limit spend above the sustainable budget vs. **1 request / 2s / cost 2** for GraphQL, and its extra coverage was subscription noise (see `PHASE0.md`). Notifications is **not** dropped — it returns in Phase 1 as a cheap *change detector* feeding the diff engine, not as the queue source. Remaining search blind spots to watch: consistency lag, 1000-result cap, text-only mentions.
- **Polling:** respect GitHub’s poll-interval header; use **ETags / conditional requests** to stay within rate limits and avoid redundant fetches.
- **Diffing:** persist last-seen state locally (SQLite) and diff against it to decide when to fire a notification.

-----

## Phased plan

### Phase 0 — Spike (a weekend) — ✅ **DONE** (2026-06-16)

**Outcome:** GraphQL search-led spine chosen on real numbers. Both probes built against one normalized model, run live (67 PRs), diff report in `PHASE0.md`. Lib + thin bin, 19 tests, clippy clean. Two blind spots found that change Phase 1 (see below). The rest of this section is preserved as the spec the spike was built to.

De-risk the whole project before any UI. Plain Rust program, developer’s own PAT (`GITHUB_TOKEN` env). **This is a comparison spike, not a single implementation:** build two probes against the same normalized model, run both, and print a diff report so the data-source architecture is chosen on real numbers — not a guess.

**Goal:** confirm we can get the data we care about — *including CI status and approval state* — cleanly and within rate limits, and learn which source is authoritative for each category.

#### Shared foundation (seeds the future `core` crate)

- `reqwest` HTTP client; PAT read from `GITHUB_TOKEN`.
- One normalized domain type both probes emit, so their output is directly comparable:
  - `AttentionItem { repo, number, title, url, category, ci: CiState, review: ReviewState, updated_at, source_reason }`
- A **quota instrument**: every probe reports requests made, rate-limit consumed (`x-ratelimit-used` for REST; `rateLimit { cost }` for GraphQL), and wall-clock time. This number decides the architecture.
- Grouped terminal printer.

#### Probe A — GraphQL search-led

- Aliased `search(...)` queries in as few round trips as possible: `is:open is:pr review-requested:@me`, `mentions:@me`, `author:@me`.
- Each PR node pulls `reviewDecision`, `commits(last:1){ commit { statusCheckRollup { state } } }`, `isDraft`, `updatedAt`, `repository { nameWithOwner }` — **CI + approval in one round trip.**
- De-risks: search consistency lag, the 1000-result ceiling, and whether `mentions:@me` catches review-comment mentions.

#### Probe B — notifications-led

- `GET /notifications` with a conditional request (ETag / `If-Modified-Since`), respecting the poll-interval header.
- Parse each thread’s `subject.url` → `owner/repo/number`; keep `reason` as `source_reason`.
- **N+1 enrich** each PR: review state + check-runs / commit status. REST search (`review-requested:@me`, `mentions:@me`) fills gaps notifications miss.
- De-risks: subscription-gated coverage, and the real rate-limit cost of per-PR enrichment.

#### Deliverable — a diff report (not two lists)

- Items found by **A-only**, **B-only**, and **both**.
- Per probe: total requests, rate-limit cost, latency.
- This report makes the “then decide” call.

#### Resolved scope decisions

- **CI + approval enrichment is in scope for Phase 0** — it’s the differentiator, so we confirm the hardest data is reachable before any UI investment.
- **“Your PRs with activity” in Phase 0** = `author:@me is:open` sorted by `updatedAt`. True *new-activity* diffing (only PRs with new comments/reviews since last poll) needs the diff engine and is deferred to Phase 1.

#### Suggested module layout (lifts into `core` later)

```
src/
  auth.rs        token source (env now → keychain later)
  model.rs       AttentionItem, CiState, ReviewState, Category
  github/
    graphql.rs   probe A
    rest.rs      probe B
    quota.rs     instrumentation
  print.rs       grouped output + diff report
  main.rs        run both, print comparison
```

### Phase 1 — Personal MVP (you = user zero)

- Tauri tray app.
- Rust background poller (poll interval + ETags).
- SQLite store; diff against last-seen → detect new events.
- Native notification → click opens the PR.
- Tray panel grouped by category, CI + approval state shown inline.
- Token in OS keychain.

**Decomposition (Phase 1 is several work units, sequenced):**

Phase 1 is too large for one unit. The architecture principle (clean `core`, thin `ui`) drives the split. Sequence:

1. **Thin tracer through Tauri — ✅ DONE (2026-06-16, branch `phase-1-tauri-tracer`).** Proved the whole pipe end-to-end. Cargo workspace (`core` lib + `app/src-tauri` Tauri v2 shell). macOS menu-bar tray → panel calls `core::inbox::fetch` → GraphQL search → `core::view::Inbox` (category-grouped, CI + approval inline) → click opens the PR. Token from `GITHUB_TOKEN` env. Fetch-on-open only — no persistence/diff/notifications yet. **Known gap carried into unit 2:** review state still reads "unknown" for most PRs because the query reuses `reviewDecision`; the real-counts fix lands next.

2. **Diff engine + persistence — ✅ DONE (2026-06-16, branch `phase-1-tauri-tracer`).** Fetch-on-open now reports "what changed since last time," all in `core`. `core::store` (SQLite via `rusqlite` `bundled`) persists a snapshot keyed by `(repo, number)` = `updated_at` + a `content_hash` over title/CI/review/approvals; in-memory DB for tests. `core::diff` is a pure fn classifying each item `New`/`Changed`/`Unchanged` (changed = timestamp advanced *or* content hash differs, so a flipped CI on a re-used timestamp still registers). `inbox::fetch(db_path)` wires fetch → load → diff → persist → `group`; the app supplies the path from its app-data dir. Review-state carry-forward landed: GraphQL fragment now pulls `latestReviews` and derives `ReviewState` from approval/changes-requested counts (dropped `reviewDecision`), surfacing "N approvals" instead of "unknown". UI badges New/Updated. 33 core tests, clippy clean. Original shape below.
   - **`core::store` (SQLite via `rusqlite`, `bundled` feature).** Persist a last-seen snapshot keyed by `PrKey` `(repo, number)`: at least `updated_at` plus a content hash over the fields we surface (title, CI, review) so a changed-CI-but-same-`updated_at` still registers. Core takes a DB path (or `:memory:`); the **app** supplies the path from Tauri's app-data dir — core never assumes a desktop dir. Tests use an in-memory DB.
   - **`core::diff` (pure fn).** `diff(previous_snapshot, current_items) -> Vec<Change>` classifying each `New` / `Changed` / `Unchanged`. Pure over two maps — TDD'd with fixtures, no I/O.
   - **Wire into `inbox::fetch`:** fetch live → load snapshot → diff → persist new snapshot → return `Inbox` with per-item `is_new` / `changed` flags so the panel can badge them. (Notifications-as-change-detector stays deferred to unit 3; unit 2 diffs the full search result against the local snapshot.)
   - **Review-state fix (Phase 0 carry-forward):** extend the GraphQL PR fragment to pull actual review data (approval / changes-requested counts via `latestReviews`/`reviews`) and derive `ReviewState` from counts; drop the `reviewDecision` lean. Surface "N approvals" over "unknown". Touches `github::graphql` + `model`.
3. **Background poller + native notifications — ✅ DONE (2026-06-16, branch `phase-1-tauri-tracer`).** A background thread polls on GitHub's own cadence and fires native notifications for PRs that moved — all the decision logic in `core`, the timer + OS notification in the shell. `core::github::notifications` does a conditional `GET /notifications` (`If-None-Match` with the stored ETag), so an unchanged stream costs a `304`/no rate-limit spend and we *skip the search entirely*; only a changed stream (or the first launch) escalates to the authoritative GraphQL search. `core::poll::poll` ties check → optional `collect` (the search+diff+persist step, now shared with `inbox::fetch`) → `notifiable_events`, persisting the ETag, `X-Poll-Interval`, and a `primed` flag in a new `store` meta table. `notifiable_events` is pure and suppresses the cold-start backlog (first populated poll surfaces the whole queue as `New` — we don't storm; only post-prime New/Changed notify). The app spawns a `std::thread` poll loop that sleeps `poll_interval_secs`, fires `app.notification()` per event, and `emit`s `inbox-updated` so an open panel refreshes live; the frontend listens. 38 core tests, clippy clean. **Known gap carried into unit 4:** clicking the notification banner activates the app but can't deep-link to the PR — the Tauri/`notify-rust` notification plugin has no macOS click-action support (mobile-only). The panel itself already opens PRs on click; true banner deep-linking needs custom Cocoa work or signing, deferred.
4. **Settings + keychain — ✅ DONE (2026-06-16, branch `phase-1-tauri-tracer`).** The GitHub token now lives in the macOS keychain, set from a settings panel in the menu-bar window. `core::auth` gained a `Keychain` wrapper over the `keyring` crate (`apple-native`) and a pure `resolve(keychain, env)` precedence fn — keychain authoritative, `GITHUB_TOKEN` a dev fallback so the spike bin and `cargo run` keep working. `token_from_env()` is gone; `inbox::fetch`, `poll::poll`, and the spike call `resolve_token()` / `resolve_with_source()` (the latter reports `TokenSource::{Keychain,Env}` to the UI without ever returning the token). The shell exposes `auth_status` / `save_token` / `clear_token` commands; the frontend has a ⚙ settings view that shows where the token resolves from, saves to the keychain (then reloads the inbox), and clears it. 42 core tests, clippy clean (`-D warnings`). **Carried forward:** `save_token` validates non-empty only — it doesn't verify the token against GitHub, so a bad token surfaces as a failed inbox load rather than a save-time error. Live verification (a `GET /user` probe on save) is deferred; device-flow login lands in Phase 2 and writes the same keychain entry.
   - **Follow-up (badge semantics):** New/Updated badges are currently *ephemeral* — each fetch/poll persists the live queue as the new diff baseline, so a badge survives exactly one cycle and clears on the next poll regardless of whether the user saw it. A background poll firing while the panel is closed already advances the baseline, so the row can show no badge when the user next opens the panel (the native notification is the real guarantee they saw the event). If we want badges to mean "unseen since you last looked," track a separate *last-acknowledged* state (cleared on panel open / item click) distinct from the diff baseline. Decide here or defer to the Phase 2 ranking work.

**Carried from Phase 0 (must-respect):**

- **CI state comes from GraphQL `statusCheckRollup` only.** The REST combined-status endpoint (`/commits/{sha}/status`) is blind to GitHub Actions check-runs and reported false `pending` — do not use it.
- **Derive review state from actual approval / changes-requested counts**, not `reviewDecision` (which is `null` unless branch protection requires review — it read "unknown" for most real PRs). Show "0 approvals" over "unknown".
- **Notifications is the change detector, search is the source of truth.** Use the notifications stream (with ETag + `X-Poll-Interval`, both confirmed working) to learn *which* PRs changed since last poll; keep search authoritative for queue contents and inline state. Notifications alone is subscription noise and can't express category.

### Phase 2 — Shareable (value-first, pre-release)

The spec (preserved as the goal this phase is built to):

- GitHub **device-flow** login (others don’t need a PAT; still no backend).
- Settings: which repos, poll frequency, notification preferences.
- **Opinionated prioritization/ranking** — this is the differentiator.

Packaging, code-signing/notarization, and the public OSS release are **deferred to the optional Phase 2.5** below — we're not ready to release yet, so we build the product worth shipping first and gate distribution separately.

**Decomposition (ordered — value-first).** Same principle as Phase 1: keep the logic in `core`, keep the shell thin, each unit a vertical slice. Sequencing is dependency- and value-driven: ship the differentiator while you're user zero (no external deps), then unblock other users (login → settings).

1. **Ranking / prioritization — the differentiator — ✅ DONE (2026-06-16, branch `phase-1-tauri-tracer`).** The queue is now ordered by what's actually waiting on you, each row carrying a short *why*. `core::rank` is a pure fn: `score(&AttentionItem) -> Scored { score, reason }` over category + CI + review + draft, plus `rank()` returning items in priority order (score desc, recency tiebreak, then number for a stable total order). Category sets a non-overlapping base band (needs-review > your-PR > mention); within a band, fresh green review-requests top, your-failing-CI and changes-requested rank high, drafts sink below every live item. `core::view::group` ranks once over all items then buckets by category (filtering a total order preserves within-category order), and `InboxItem` now carries `reason`, rendered as an italic line under each row. `isDraft` was already fetched in GraphQL but unused — now lifted into `AttentionItem` (`is_draft`, folded into `content_hash` so a draft→ready flip registers as Changed). No query or storage schema changes. 48 core tests, clippy clean (`-D warnings`). **Decision:** ranked *within* category, not across — keeps the grouped panel and category order intact, ranking sorts each section.
   - **Opinionated heuristic:** surface "what's actually waiting on you" — e.g. *needs-your-review* with green CI and no approvals yet ranks top; your-PR-with-failing-CI ranks high (you must act); *mentioned-you* with recent activity next; stale items and drafts sink. Encode as an explainable score so each row can carry a short *why* (transparency is part of the wedge).
2. **Device-flow login — ✅ DONE (2026-06-17, branch `phase-1-tauri-tracer`).** Anyone can now sign in with their own GitHub account — no shared PAT. `core::auth::device` runs the OAuth device flow: `request_code` (`POST login/device/code`) returns the `user_code` + `verification_uri`; `poll_for_token` polls `login/oauth/access_token` and the **pure `interpret` state machine** maps each response to `Authorized`/`Pending`/`SlowDown(interval)`/`Denied`/`Expired`/`Error` — honoring `slow_down` (echoed interval, else +5s), `expired_token`, and `access_denied`. The loop takes an injected `sleep` so it's testable without real time; live HTTP is a thin seam (`request_code`/`poll_once`). On success the token is written to the **same keychain entry** the rest of the app reads (`resolve` precedence unchanged). The carried-forward **save-time verification** also landed: `device::verify` does a `GET /user`, so both PAT-paste (`save_token`) and device flow confirm the token and surface the GitHub login ("Signed in as X") instead of a later failed fetch. App: a "Sign in with GitHub" view shows the code, opens the verification URL, and a background poll thread emits `device-login` on completion → store + reload; PAT paste demoted to an "Advanced" `<details>` fallback. 55 core tests (+7), clippy clean (`-D warnings`).
   - **External OAuth App — ✅ DONE (2026-06-17).** A public GitHub OAuth App is registered with Device Flow enabled (scopes `repo`, `notifications`, `read:user` requested at sign-in; no client secret, no backend). Its non-secret `client_id` is baked into `core::auth::device::CLIENT_ID`; `LINEUP_CLIENT_ID` overrides it for dev against a different app.
   - **Signed-in state in settings — ✅ DONE (2026-06-17, branch `phase-2-settings`).** The settings view used to always show "Sign in with GitHub" even when authenticated, so a signed-in user re-landed on the GitHub auth page. `auth_status` now best-effort-verifies the resolved token (`GET /user`) and returns the GitHub `login`; the view shows "Signed in as X" with a **Sign out** button when verified, and only shows the sign-in button when there's no working token. (Note: `GET /user` succeeds even while org data is gated on org approval, so a user awaiting OAuth-App approval still sees themselves signed in — the inbox is empty until the org approves the app.)
3. **Settings — repos, poll frequency, notification preferences — ✅ DONE (2026-06-17, branch `phase-2-settings`).** A ⚙ Preferences panel now scopes the search, slows the poll, and mutes notification categories — all decisions in `core`, persisted across restarts. `core::config::Config` (scope `Vec<String>`, `poll_interval_override_secs`, `muted_categories`) serializes as JSON into the existing `store` meta table (`config` key); `#[serde(default)]` so older/partial JSON loads as defaults, and `load` returns `Config::default()` when unset. Three pure helpers carry the behavior: `scope_qualifiers` maps each entry to a search qualifier (`owner/repo` → `repo:`, bare `owner` → `org:`, blanks dropped), `effective_poll_interval` = `max(github_floor, override)` so the user can only *slow* polling, and `Config::notifies(category)` gates the feed. Wiring: `graphql::build_query`/`run` take `&[String]` scope and append qualifiers to all three searches; `inbox::collect` loads config and passes scope; `poll::poll` loads config once, applies the interval override on both the cheap-304 and re-fetch paths, and `notifiable_events` filters muted categories (cold-start suppression unchanged). App: `get_config`/`save_config` commands over the app-data DB; the settings view gained a scope textarea, a poll-minutes input, and per-category notify checkboxes (UI shows *enabled*, stores *muted*). 64 core tests (+9), clippy clean (`-D warnings`). **Decision:** scope entries OR together (GitHub search semantics); the org/repo split is a `/` heuristic rather than a lookup, kept explainable.
   - **`core::config`** persisted in the existing `store` meta table (or app-data JSON): repo/org scope filter, poll-interval override, per-category notification toggles.
   - **Repo scope** feeds the `github::graphql` query builder (append `repo:`/`org:` qualifiers) — touches query construction in `core`.
   - **Poll frequency:** the app's poll loop reads the override but **respects GitHub's floor** — `max(X-Poll-Interval, user_pref)`.
   - **Notification prefs:** gate `core::poll::notifiable_events` by category — pure, testable.
   - **App:** extend the ⚙ settings view with these controls.
**Carried into Phase 2:**

- **Badge semantics (Phase 1 unit-4 follow-up) — ✅ DECIDED (2026-06-17, see `docs/adr/0001`).** New/Updated badges were ephemeral (diff baseline advances every poll). Resolved: a separate persisted **Unseen set** (own SQLite table, decoupled from the diff baseline), populated by New ∪ Changed minus muted categories (no `primed` gate, so the first fetch lights it), cleared only by deliberate [[Acknowledge]] — click a row (opens the PR + acks it) or *Clear all*; loads/polls never clear. Surfaced as a subtle menu-bar dot (icon swap, no count), a single per-row unseen dot, and a Clear-all + subtle count in the panel header. A post-ack change re-surfaces the item. Implementation pending — next build unit.
- **Save-time token verification (Phase 1 unit-4 carry-forward) — ✅ DONE in unit 2.** `save_token` now runs a `GET /user` probe (`device::verify`) before storing, surfacing a bad token immediately with the login it belongs to.

### Phase 2.5 — Release (optional, later)

**Not started — deferred until we're ready to release.** Everything here is distribution work, not product work; it adds no value to user zero and is gated on a paid Apple account, so it sits behind the value-first Phase 2 units. Pick it up only when the product is worth shipping publicly.

1. **Package + code-sign + notarize.** Gated on an Apple Developer Program membership (~$99/yr) — a money/account decision, not pure code. Tauri bundle config + signing identity + entitlements + `notarytool`; produces a Gatekeeper-passing `.app`/`.dmg`. Config/CI can be scaffolded before the account exists, but notarization can't complete without it.
2. **Public OSS release.** Depends on a signed artifact (1) and a product worth shipping (Phase 2). Public repo, README (screenshots, install, *how it works*, privacy: token never leaves the machine), LICENSE, GitHub Releases with the signed artifact, optionally a tag-triggered release workflow.

### Phase 3 — Monetization-ready (later)

- Act-in-place (approve / comment).
- Cross-platform (Windows/Linux via the same Tauri web UI).
- **Hosted team tier** = the paid layer: webhooks (real-time), team dashboards, Slack, analytics, review-load balancing.

-----

## Competitive context (why this wedge)

The space is busy but fragmented. Open source: **Octobox** (browser-tab inbox), **Gitify** (menu-bar feed) — both lean “notification list,” not “prioritized personal review queue.” Commercial (mostly team-oriented / paid): Graphite, Axolo, CatLight, GitPigeon, Neat, PR Radar, Gitmore.

**The gap:** a fast, opinionated, *personal* review queue that shows what’s waiting on **you**, ranked, with CI/approval state visible without a click — the thing GitHub’s own inbox does poorly. The ranking logic in Phase 2 is the defensible part.

-----

## First task for Claude Code

Start Phase 0. Scaffold a Rust binary that authenticates with a PAT (read from an env var), queries the GitHub Notifications API and the search endpoints for review requests and mentions, and prints a clean grouped summary to the terminal. Respect rate limits with conditional requests. Keep this code structured so it can become the `core` crate later.
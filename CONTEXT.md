# Context — Lineup

A glossary of the project's domain language. Implementation details do not belong here.

## Terms

### AttentionItem
A single piece of GitHub activity that may be waiting on the user. The normalized unit both Phase 0 probes emit, so their output is directly comparable. Carries: repo, number, title, url, category, CI state, review state, updated_at, and source_reason.

### Category
Why an item is in the inbox, from the user's perspective. Phase 0 set: *needs your review*, *mentioned you*, *your PRs with activity*.

### source_reason
The raw signal that surfaced an item, preserved verbatim from the data source (e.g. a notifications `reason`, or which search query matched). Distinct from Category, which is the interpreted/user-facing grouping.

### Probe
One of the two Phase 0 data-source experiments run against the same normalized model: **Probe A** (GraphQL search-led) and **Probe B** (REST notifications-led). Phase 0 is a comparison of probes, not a single implementation.

### Coverage gap
A PR surfaced by one probe but missed entirely by the other. The "who has better reach" signal. Probes are joined on PR identity `(owner, repo, number)`.

### Interpretation gap
A PR surfaced by *both* probes, but where they disagree on Category, CI state, or review state. The "who is more authoritative" signal — and the harder, more interesting Phase 0 finding.

### Unseen
An AttentionItem with noteworthy activity — its first appearance, or a change since — that the user has not yet acknowledged. Deliberately distinct from the last-seen diff baseline: an item stays Unseen across any number of polls until the user acts, so a background poll can never silently mark it seen. Muted categories are never Unseen. Drives the menu-bar dot and the per-row mark.

### Acknowledge
The user action that clears an item's Unseen state: opening the PR from its row (clears that one) or *Clear all* (clears every item at once). Loads, fetches, and background polls never Acknowledge — only a deliberate user action does. A subsequent change to an acknowledged item makes it Unseen again.

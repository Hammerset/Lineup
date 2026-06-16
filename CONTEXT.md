# Context — PR Inbox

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

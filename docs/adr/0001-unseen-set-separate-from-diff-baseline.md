# Unseen state is a separate persisted set, not the diff baseline

The panel's "new activity" indicator (a menu-bar dot + per-row mark) is backed by an **Unseen set** of PR keys persisted in its own SQLite table, fully decoupled from the `pr_snapshot` diff baseline. We do this because the baseline advances on **every** fetch and poll (`inbox::collect` calls `store.save`), so badges derived from the per-poll diff are ephemeral — a background poll firing while the panel is closed silently clears them before the user ever looks. The Unseen set is mutated only by deliberate user action ([[Acknowledge]]: click a row, or *Clear all*); loads and polls only *add* to it (the New ∪ Changed keys, minus muted categories) and prune keys for PRs that left the queue.

## Considered options

- **Reuse the diff baseline / `is_new`/`changed` flags** — rejected: they reset every poll, which is the exact bug this fixes.
- **Store a per-key last-acknowledged snapshot** (acked `(updated_at, content_hash)`; Unseen = current differs from acked) — more precise, but heavier state and redundant: the diff already re-flags a post-ack change as Changed, so a plain accumulating set re-surfaces it for free.
- **Accumulating Unseen set** (chosen) — minimal state, and re-surfacing acked-then-changed items falls out of the existing diff.

## Consequences

- Unseen population has **no `primed` gate** (unlike `poll::notifiable_events`): the first populated fetch marks the whole queue Unseen — a gentle dot, not a banner storm. It keeps the muted-category filter, so mute silences both banner and dot.
- Two per-PR change structures now coexist (`pr_snapshot` for the diff, the Unseen set for acknowledgement). They look similar but answer different questions — "did it move since last poll?" vs. "has the user looked since it last moved?".

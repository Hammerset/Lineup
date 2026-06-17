//! Local last-seen snapshot, persisted in SQLite. Core takes a DB path (or
//! `:memory:`); the desktop shell supplies the real path from its app-data dir —
//! core never assumes a desktop directory.

use crate::diff::{Snapshot, SnapshotEntry};
use crate::model::{AttentionItem, PrKey};
use anyhow::{Context, Result};
use rusqlite::Connection;
use std::collections::HashSet;
use std::path::Path;

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        let conn = Connection::open(path).context("open snapshot db")?;
        Self::from_conn(conn)
    }

    pub fn open_in_memory() -> Result<Store> {
        Self::from_conn(Connection::open_in_memory().context("open in-memory db")?)
    }

    fn from_conn(conn: Connection) -> Result<Store> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS pr_snapshot (
                repo         TEXT    NOT NULL,
                number       INTEGER NOT NULL,
                updated_at   TEXT    NOT NULL,
                content_hash INTEGER NOT NULL,
                PRIMARY KEY (repo, number)
            );
            CREATE TABLE IF NOT EXISTS meta (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS unseen (
                repo   TEXT    NOT NULL,
                number INTEGER NOT NULL,
                PRIMARY KEY (repo, number)
            );",
        )
        .context("create snapshot schema")?;
        Ok(Store { conn })
    }

    /// Reads a small key/value setting — used to carry the notifications ETag,
    /// poll interval, and the primed flag between polls.
    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get::<_, String>(0)
            })
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other.into()),
            })
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![key, value],
        )?;
        Ok(())
    }

    /// Loads the last-seen snapshot keyed by `(repo, number)`.
    pub fn load(&self) -> Result<Snapshot> {
        let mut stmt = self
            .conn
            .prepare("SELECT repo, number, updated_at, content_hash FROM pr_snapshot")?;
        let rows = stmt.query_map([], |row| {
            let repo: String = row.get(0)?;
            let number: u64 = row.get(1)?;
            Ok((
                (repo, number),
                SnapshotEntry {
                    updated_at: row.get(2)?,
                    content_hash: row.get(3)?,
                },
            ))
        })?;
        let mut snapshot = Snapshot::new();
        for row in rows {
            let (key, entry) = row?;
            snapshot.insert(key, entry);
        }
        Ok(snapshot)
    }

    /// Replaces the snapshot with the current queue — the live result becomes the
    /// baseline the next poll diffs against. PRs no longer surfaced are dropped.
    pub fn save(&mut self, items: &[AttentionItem]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM pr_snapshot", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO pr_snapshot (repo, number, updated_at, content_hash)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for item in items {
                let (repo, number) = item.key();
                stmt.execute(rusqlite::params![
                    repo,
                    number,
                    item.updated_at,
                    item.content_hash()
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The set of PRs the user hasn't acknowledged yet. Deliberately separate
    /// from `pr_snapshot`: the diff baseline advances every poll, this set only
    /// changes on a deliberate user action (or pruning vanished PRs).
    pub fn load_unseen(&self) -> Result<HashSet<PrKey>> {
        let mut stmt = self.conn.prepare("SELECT repo, number FROM unseen")?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?)))?;
        let mut set = HashSet::new();
        for row in rows {
            set.insert(row?);
        }
        Ok(set)
    }

    /// Adds keys to the unseen set, idempotently — re-adding an already-unseen
    /// PR is a no-op.
    pub fn add_unseen(&self, keys: &[PrKey]) -> Result<()> {
        let mut stmt = self
            .conn
            .prepare("INSERT OR IGNORE INTO unseen (repo, number) VALUES (?1, ?2)")?;
        for (repo, number) in keys {
            stmt.execute(rusqlite::params![repo, number])?;
        }
        Ok(())
    }

    /// Acknowledges one PR — the user opened it. Removes it from unseen.
    pub fn acknowledge(&self, key: &PrKey) -> Result<()> {
        self.conn.execute(
            "DELETE FROM unseen WHERE repo = ?1 AND number = ?2",
            rusqlite::params![key.0, key.1],
        )?;
        Ok(())
    }

    /// Clear all — empties the unseen set in one action.
    pub fn clear_unseen(&self) -> Result<()> {
        self.conn.execute("DELETE FROM unseen", [])?;
        Ok(())
    }

    /// Drops unseen entries for PRs no longer in the live queue, so a closed or
    /// out-of-scope PR can't keep the dot lit forever.
    pub fn retain_unseen(&self, keep: &HashSet<PrKey>) -> Result<()> {
        let stale: Vec<PrKey> = self
            .load_unseen()?
            .into_iter()
            .filter(|k| !keep.contains(k))
            .collect();
        for key in &stale {
            self.acknowledge(key)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Category, CiState, ReviewState};

    fn item(number: u64, ci: CiState, updated_at: &str) -> AttentionItem {
        AttentionItem {
            repo: "Owner/Repo".into(),
            number,
            title: "t".into(),
            url: "u".into(),
            category: Category::NeedsReview,
            ci,
            review: ReviewState::ReviewRequired,
            approvals: 0,
            is_draft: false,
            updated_at: updated_at.into(),
            source_reason: "r".into(),
        }
    }

    #[test]
    fn fresh_db_loads_empty() {
        let store = Store::open_in_memory().unwrap();
        assert!(store.load().unwrap().is_empty());
    }

    #[test]
    fn meta_round_trips_and_missing_is_none() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.get_meta("notifications_etag").unwrap(), None);
        store.set_meta("notifications_etag", "\"abc123\"").unwrap();
        assert_eq!(
            store.get_meta("notifications_etag").unwrap(),
            Some("\"abc123\"".to_string())
        );
        store.set_meta("notifications_etag", "\"def456\"").unwrap();
        assert_eq!(
            store.get_meta("notifications_etag").unwrap(),
            Some("\"def456\"".to_string()),
            "set overwrites"
        );
    }

    #[test]
    fn save_then_load_round_trips_on_normalized_key() {
        let mut store = Store::open_in_memory().unwrap();
        let it = item(7, CiState::Success, "2026-06-16T00:00:00Z");
        store.save(std::slice::from_ref(&it)).unwrap();

        let snapshot = store.load().unwrap();
        let entry = snapshot.get(&it.key()).expect("key present, repo lowercased");
        assert_eq!(entry.updated_at, "2026-06-16T00:00:00Z");
        assert_eq!(entry.content_hash, it.content_hash());
    }

    fn key(repo: &str, number: u64) -> PrKey {
        (repo.to_string(), number)
    }

    #[test]
    fn unseen_adds_loads_and_acknowledges() {
        let store = Store::open_in_memory().unwrap();
        assert!(store.load_unseen().unwrap().is_empty());

        store
            .add_unseen(&[key("o/r", 1), key("o/r", 2)])
            .unwrap();
        store.add_unseen(&[key("o/r", 1)]).unwrap(); // idempotent
        let set = store.load_unseen().unwrap();
        assert_eq!(set.len(), 2);
        assert!(set.contains(&key("o/r", 1)));

        store.acknowledge(&key("o/r", 1)).unwrap();
        let set = store.load_unseen().unwrap();
        assert!(!set.contains(&key("o/r", 1)), "acked PR is gone");
        assert!(set.contains(&key("o/r", 2)), "the other stays");
    }

    #[test]
    fn unseen_retain_prunes_and_clear_empties() {
        let store = Store::open_in_memory().unwrap();
        store
            .add_unseen(&[key("o/r", 1), key("o/r", 2), key("o/r", 3)])
            .unwrap();

        let keep: HashSet<PrKey> = [key("o/r", 2)].into_iter().collect();
        store.retain_unseen(&keep).unwrap();
        assert_eq!(store.load_unseen().unwrap(), keep, "only kept survives");

        store.clear_unseen().unwrap();
        assert!(store.load_unseen().unwrap().is_empty());
    }

    #[test]
    fn unseen_survives_reopen() {
        let dir = std::env::temp_dir().join("lineup_unseen_test.sqlite3");
        let _ = std::fs::remove_file(&dir);
        {
            let store = Store::open(&dir).unwrap();
            store.add_unseen(&[key("o/r", 9)]).unwrap();
        }
        let store = Store::open(&dir).unwrap();
        assert!(store.load_unseen().unwrap().contains(&key("o/r", 9)));
        let _ = std::fs::remove_file(&dir);
    }

    #[test]
    fn save_replaces_prior_snapshot() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .save(&[
                item(1, CiState::Success, "2026-06-16T00:00:00Z"),
                item(2, CiState::Pending, "2026-06-16T00:00:00Z"),
            ])
            .unwrap();
        store
            .save(&[item(1, CiState::Failure, "2026-06-16T09:00:00Z")])
            .unwrap();

        let snapshot = store.load().unwrap();
        assert_eq!(snapshot.len(), 1, "PR 2 no longer surfaced, dropped");
        let entry = &snapshot[&("owner/repo".to_string(), 1)];
        assert_eq!(entry.updated_at, "2026-06-16T09:00:00Z");
    }
}

//! Counted homophone choices in the encrypted archive.
//!
//! One row is one option of one pair, either for one context (the hash of
//! the pair and previous word, kept in `context_hash`) or overall (an empty
//! `context_hash`). No sentence text is kept here: the next word is not part
//! of the key in this version, and the previous word survives only as its
//! hash. The table is capped at 512 context rows and is forgotten whole
//! when the autocorrect opt-in is turned off.

use rusqlite::params;

use super::{Archive, Batch, Result};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS homophone_stats (
    pair TEXT NOT NULL,
    context_hash TEXT NOT NULL,
    option TEXT NOT NULL,
    chosen INTEGER NOT NULL,
    dismissed INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (pair, context_hash, option)
);
";

/// Most context rows kept; global rows are never evicted.
const MAX_CONTEXT_ROWS: i64 = 512;

impl Archive {
    /// Every counted homophone choice, context rows and global rows alike.
    pub fn homophone_stats(&self) -> Result<Vec<crate::homophones::Stat>> {
        let mut statement = self.connection.prepare(
            "SELECT pair, context_hash, option, chosen, dismissed, updated_at
             FROM homophone_stats ORDER BY pair, context_hash, option",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(crate::homophones::Stat {
                pair: row.get(0)?,
                context_hash: row.get(1)?,
                option: row.get(2)?,
                chosen: row.get(3)?,
                dismissed: row.get(4)?,
                updated_at: row.get(5)?,
            })
        })?;
        rows.collect()
    }

    /// Counts one choice in its context row and its global row together,
    /// then evicts the weakest context rows past the cap. Counts saturate
    /// instead of overflowing.
    pub fn record_homophone(
        &self,
        pair: &str,
        context_hash: &str,
        option: &str,
        dismissed: bool,
        at: i64,
    ) -> Result<()> {
        let transaction = Batch::begin(&self.connection)?;
        let chosen = i64::from(!dismissed);
        let dismissed_count = i64::from(dismissed);
        for hash in [context_hash, ""] {
            self.connection.execute(
                "INSERT INTO homophone_stats (pair, context_hash, option, chosen, dismissed, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(pair, context_hash, option) DO UPDATE SET
                     chosen = MIN(chosen + excluded.chosen, 9223372036854775807),
                     dismissed = MIN(dismissed + excluded.dismissed, 9223372036854775807),
                     updated_at = excluded.updated_at",
                params![pair, hash, option, chosen, dismissed_count, at],
            )?;
            if hash.is_empty() {
                break;
            }
            if context_hash.is_empty() {
                break;
            }
        }
        let contexts: i64 = self.connection.query_row(
            "SELECT COUNT(*) FROM homophone_stats WHERE context_hash != ''",
            [],
            |row| row.get(0),
        )?;
        let excess = contexts - MAX_CONTEXT_ROWS;
        if excess > 0 {
            self.connection.execute(
                "DELETE FROM homophone_stats WHERE context_hash != '' AND rowid IN (
                     SELECT rowid FROM homophone_stats WHERE context_hash != ''
                     ORDER BY chosen + dismissed ASC, updated_at ASC, pair ASC,
                              context_hash ASC, option ASC
                     LIMIT ?1
                 )",
                params![excess],
            )?;
        }
        transaction.commit()
    }

    /// Forgets every counted homophone choice, global rows included.
    pub fn forget_homophone_stats(&self) -> Result<()> {
        self.connection.execute("DELETE FROM homophone_stats", [])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::homophones::Stat;

    fn stat(pair: &str, hash: &str, option: &str, chosen: i64, dismissed: i64) -> Stat {
        Stat {
            pair: pair.into(),
            context_hash: hash.into(),
            option: option.into(),
            chosen,
            dismissed,
            updated_at: 0,
        }
    }

    #[test]
    fn counts_round_trip_and_write_both_rows() {
        let archive = Archive::in_memory().unwrap();
        archive
            .record_homophone("e", "ctx1", "é", false, 100)
            .unwrap();
        archive
            .record_homophone("e", "ctx1", "é", false, 110)
            .unwrap();
        archive
            .record_homophone("e", "ctx1", "é", true, 120)
            .unwrap();
        archive
            .record_homophone("e", "ctx1", "e", false, 130)
            .unwrap();
        let stats = archive.homophone_stats().unwrap();
        // Order is pair, context_hash, option; globals (empty hash) sort first.
        assert_eq!(
            stats[0],
            Stat {
                updated_at: 130,
                ..stat("e", "", "e", 1, 0)
            }
        );
        assert_eq!(
            stats[1],
            Stat {
                updated_at: 120,
                ..stat("e", "", "é", 2, 1)
            }
        );
        assert_eq!(
            stats[2],
            Stat {
                updated_at: 130,
                ..stat("e", "ctx1", "e", 1, 0)
            }
        );
        assert_eq!(
            stats[3],
            Stat {
                updated_at: 120,
                ..stat("e", "ctx1", "é", 2, 1)
            }
        );
    }

    #[test]
    fn counts_survive_a_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("archive.db");
        let key = [9; 32];
        {
            let archive = Archive::open_with_key(&path, &key).unwrap();
            archive
                .record_homophone("por", "ctx", "por quê", false, 500)
                .unwrap();
        }
        let archive = Archive::open_with_key(&path, &key).unwrap();
        let stats = archive.homophone_stats().unwrap();
        assert_eq!(stats.len(), 2);
        assert!(
            stats
                .iter()
                .all(|row| row.chosen == 1 && row.option == "por quê")
        );
    }

    #[test]
    fn an_older_archive_gains_the_table() {
        use rusqlite::Connection;
        let connection = Connection::open_in_memory().expect("opens");
        connection
            .execute_batch(super::super::SCHEMA)
            .expect("the older schema");
        let has_table = |connection: &Connection| {
            connection
                .prepare(
                    "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'homophone_stats'",
                )
                .expect("schema query")
                .query_map([], |row| row.get::<_, String>(0))
                .expect("table names")
                .any(|name| name.as_deref() == Ok("homophone_stats"))
        };
        assert!(!has_table(&connection), "the table predates the change");
        let archive = Archive::prepare(connection).expect("the migration adds the table");
        assert!(has_table(&archive.connection), "the table arrived");
        archive
            .record_homophone("e", "ctx", "é", false, 100)
            .unwrap();
        assert_eq!(archive.homophone_stats().unwrap().len(), 2);
    }

    #[test]
    fn eviction_keeps_the_cap_and_never_the_globals() {
        let archive = Archive::in_memory().unwrap();
        for index in 0..(MAX_CONTEXT_ROWS + 1) {
            archive
                .record_homophone("e", &format!("ctx{index:04}"), "é", false, 100 + index)
                .unwrap();
        }
        let stats = archive.homophone_stats().unwrap();
        let contexts: Vec<_> = stats
            .iter()
            .filter(|row| !row.context_hash.is_empty())
            .collect();
        assert_eq!(contexts.len() as i64, MAX_CONTEXT_ROWS);
        assert!(
            contexts.iter().all(|row| row.context_hash != "ctx0000"),
            "the oldest, weakest context row went first"
        );
        let global = stats
            .iter()
            .find(|row| row.context_hash.is_empty())
            .expect("the global row survives eviction");
        assert_eq!(global.chosen, MAX_CONTEXT_ROWS + 1);
    }

    #[test]
    fn forgetting_empties_the_table() {
        let archive = Archive::in_memory().unwrap();
        archive
            .record_homophone("e", "ctx", "é", false, 100)
            .unwrap();
        archive
            .record_homophone("a", "ctx", "à", true, 100)
            .unwrap();
        assert_eq!(archive.homophone_stats().unwrap().len(), 4);
        archive.forget_homophone_stats().unwrap();
        assert!(archive.homophone_stats().unwrap().is_empty());
    }
}

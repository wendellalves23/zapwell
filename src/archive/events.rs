//! Durable event creators and secrets.
//!
//! A later slice will open an event's RSVPs with the secret its creator sent.
//! Until then this table keeps that secret across restarts, exactly as the
//! polls table does, and the card never sees it.

use super::{Archive, Result};
use rusqlite::{OptionalExtension, params};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (
    chat TEXT NOT NULL, id TEXT NOT NULL, creator TEXT NOT NULL, secret BLOB NOT NULL,
    at INTEGER NOT NULL, PRIMARY KEY (chat, id)
);
CREATE TRIGGER IF NOT EXISTS delete_events AFTER DELETE ON messages BEGIN
    DELETE FROM events WHERE chat = OLD.chat AND id = OLD.id;
END;
";

impl Archive {
    /// Keeps the first creator and secret known for an event. A replay, or an
    /// edit that carries the same secret, never replaces them.
    pub fn save_event(
        &self,
        chat: &str,
        id: &str,
        creator: &str,
        secret: &[u8],
        at: i64,
    ) -> Result<()> {
        self.connection.execute(
            "INSERT INTO events (chat, id, creator, secret, at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(chat, id) DO NOTHING",
            params![chat, id, creator, secret, at],
        )?;
        Ok(())
    }

    /// The creator and secret kept for an event, when its creation carried
    /// one. Never sent to the interface.
    pub fn event_key(&self, chat: &str, id: &str) -> Result<Option<(String, Vec<u8>)>> {
        self.connection
            .query_row(
                "SELECT creator, secret FROM events WHERE chat = ?1 AND id = ?2",
                params![chat, id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
    }

    /// The creation time kept with an event's key, as Unix seconds.
    pub fn event_at(&self, chat: &str, id: &str) -> Result<Option<i64>> {
        self.connection
            .query_row(
                "SELECT at FROM events WHERE chat = ?1 AND id = ?2",
                params![chat, id],
                |row| row.get(0),
            )
            .optional()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::tests::message;

    #[test]
    fn an_event_key_survives_a_restart_and_keeps_its_first_secret() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("archive.db");
        let archive = Archive::open_with_key(&path, &[42; 32]).unwrap();
        let row = message("chat", "event", 100, false);
        archive.insert_message(&row, None).unwrap();
        archive
            .save_event("chat", "event", "creator", &[7; 32], 100)
            .unwrap();
        // A replay or a later edit must not replace the first key.
        archive
            .save_event("chat", "event", "other", &[8; 32], 200)
            .unwrap();
        assert_eq!(
            archive.event_key("chat", "event").unwrap(),
            Some(("creator".into(), vec![7; 32]))
        );
        assert_eq!(archive.event_at("chat", "event").unwrap(), Some(100));
        drop(archive);
        let archive = Archive::open_with_key(&path, &[42; 32]).unwrap();
        assert_eq!(
            archive.event_key("chat", "event").unwrap(),
            Some(("creator".into(), vec![7; 32]))
        );
    }

    #[test]
    fn deleting_a_message_or_clearing_the_archive_drops_its_event_key() {
        let archive = Archive::in_memory().unwrap();
        let row = message("chat", "event", 100, false);
        archive.insert_message(&row, None).unwrap();
        archive
            .save_event("chat", "event", "creator", &[7; 32], 100)
            .unwrap();
        archive.delete_message("chat", "event").unwrap();
        assert!(archive.event_key("chat", "event").unwrap().is_none());
        // Clearing drops every message and, through the trigger, its key.
        let row = message("chat", "event", 100, false);
        archive.insert_message(&row, None).unwrap();
        archive
            .save_event("chat", "event", "creator", &[7; 32], 100)
            .unwrap();
        archive.clear().unwrap();
        assert!(archive.event_key("chat", "event").unwrap().is_none());
    }

    #[test]
    fn an_archive_from_before_events_gains_the_table() {
        use rusqlite::Connection;
        let connection = Connection::open_in_memory().expect("opens");
        connection
            .execute_batch(super::super::SCHEMA)
            .expect("the older schema");
        let has_events = |connection: &Connection| {
            connection
                .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'events'")
                .expect("schema query")
                .query_map([], |row| row.get::<_, String>(0))
                .expect("table names")
                .any(|name| name.as_deref() == Ok("events"))
        };
        assert!(!has_events(&connection), "the table predates the change");
        let archive = Archive::prepare(connection).expect("the migration adds the table");
        assert!(has_events(&archive.connection), "the table arrived");
        let row = message("chat", "event", 100, false);
        archive.insert_message(&row, None).unwrap();
        archive
            .save_event("chat", "event", "creator", &[7; 32], 100)
            .unwrap();
        assert!(archive.event_key("chat", "event").unwrap().is_some());
    }
}

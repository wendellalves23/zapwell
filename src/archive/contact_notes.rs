//! Per-contact local notes, keyed by contact rather than chat.
//!
//! A note follows the contact: clearing or deleting a chat keeps it, and
//! only an empty note or unlinking the account (which clears the whole
//! archive) removes it. Notes live only in the encrypted archive and are
//! never sent to or synced with WhatsApp.

use super::{Archive, Result, params};
use rusqlite::OptionalExtension as _;

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS contact_notes (
    contact TEXT PRIMARY KEY,
    text TEXT NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT 0
);
";

impl Archive {
    /// Every stored contact note, so the account can restore them at startup.
    pub fn contact_notes(&self) -> Result<Vec<(String, String)>> {
        let mut statement = self
            .connection
            .prepare("SELECT contact, text FROM contact_notes ORDER BY contact")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect()
    }

    /// One contact's note, when it has one.
    pub fn contact_note(&self, contact: &str) -> Result<Option<String>> {
        self.connection
            .query_row(
                "SELECT text FROM contact_notes WHERE contact = ?1",
                params![contact],
                |row| row.get(0),
            )
            .optional()
    }

    /// Stores a contact's note. Blank text deletes the row, because an empty
    /// note is no note. An older write does not undo a newer one.
    pub fn set_contact_note(&self, contact: &str, text: &str, at: i64) -> Result<()> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            self.connection.execute(
                "DELETE FROM contact_notes WHERE contact = ?1",
                params![contact],
            )?;
            return Ok(());
        }
        self.connection.execute(
            "INSERT INTO contact_notes (contact, text, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(contact) DO UPDATE SET
                text = excluded.text,
                updated_at = MAX(contact_notes.updated_at, excluded.updated_at)
             WHERE excluded.updated_at >= contact_notes.updated_at",
            params![contact, trimmed, at],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Contact;

    #[test]
    fn contact_notes_round_trip_survive_a_restart_and_blank_deletes() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("fixture.db");
        let key = [29; 32];
        let ada = "1@s.whatsapp.net";
        let bob = "2@s.whatsapp.net";
        {
            let archive = Archive::open_with_key(&path, &key).unwrap();
            archive
                .set_contact_note(ada, "  prefers morning calls  ", 10)
                .unwrap();
            archive
                .set_contact_note(bob, "met at the workshop", 11)
                .unwrap();
            // The same contact keeps one row, trimmed.
            archive
                .set_contact_note(ada, "prefers morning calls; no voicemail", 12)
                .unwrap();
            // An older write does not undo a newer one.
            archive.set_contact_note(ada, "stale", 9).unwrap();
        }
        let archive = Archive::open_with_key(&path, &key).unwrap();
        assert_eq!(
            archive.contact_notes().unwrap(),
            vec![
                (
                    ada.to_owned(),
                    "prefers morning calls; no voicemail".to_owned()
                ),
                (bob.to_owned(), "met at the workshop".to_owned()),
            ]
        );
        assert_eq!(
            archive.contact_note(ada).unwrap().as_deref(),
            Some("prefers morning calls; no voicemail")
        );
        assert_eq!(archive.contact_note("3@s.whatsapp.net").unwrap(), None);

        // A blank note deletes the row.
        archive.set_contact_note(ada, "   ", 13).unwrap();
        assert_eq!(archive.contact_note(ada).unwrap(), None);
        assert_eq!(
            archive.contact_notes().unwrap(),
            vec![(bob.to_owned(), "met at the workshop".to_owned())]
        );
    }

    #[test]
    fn upsert_contact_cannot_erase_a_note() {
        let archive = Archive::in_memory().unwrap();
        let id = "491700000001@s.whatsapp.net";
        archive.set_contact_note(id, "keep me", 10).unwrap();
        archive
            .upsert_contact(&Contact {
                id: id.into(),
                full_name: Some("Renamed".into()),
                first_name: None,
                push_name: Some("~push".into()),
            })
            .unwrap();
        assert_eq!(
            archive.contact_note(id).unwrap().as_deref(),
            Some("keep me")
        );
    }

    #[test]
    fn an_older_archive_gains_the_table_on_open() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(super::super::SCHEMA).unwrap();
        let archive = Archive::prepare(connection).unwrap();
        assert!(archive.contact_notes().unwrap().is_empty());
        archive
            .set_contact_note("1@s.whatsapp.net", "hello", 10)
            .unwrap();
        assert_eq!(
            archive.contact_note("1@s.whatsapp.net").unwrap().as_deref(),
            Some("hello")
        );
    }

    #[test]
    fn a_lid_merge_keeps_the_newest_note_and_drops_the_lid_row() {
        let archive = Archive::in_memory().unwrap();
        let phone = "1@s.whatsapp.net";
        let lid = "9@lid";
        archive.set_contact_note(phone, "phone note", 10).unwrap();
        archive.set_contact_note(lid, "lid note", 20).unwrap();
        archive.put_lid("9", "1").expect("merge");
        assert_eq!(
            archive.contact_note(phone).unwrap().as_deref(),
            Some("lid note")
        );
        assert_eq!(archive.contact_note(lid).unwrap(), None);

        // The other way round: a newer phone note wins.
        archive
            .set_contact_note(phone, "newer phone note", 30)
            .unwrap();
        archive.set_contact_note(lid, "older lid note", 25).unwrap();
        archive.put_lid("9", "1").expect("merge again");
        assert_eq!(
            archive.contact_note(phone).unwrap().as_deref(),
            Some("newer phone note")
        );
        assert_eq!(archive.contact_note(lid).unwrap(), None);
    }

    #[test]
    fn notes_survive_clear_and_delete_but_die_on_unlink_clear() {
        let archive = Archive::in_memory().unwrap();
        let chat = "2@s.whatsapp.net";
        archive.ensure_chat(chat, "Bob").unwrap();
        archive.set_contact_note(chat, "keep me", 10).unwrap();

        archive.clear_chat(chat).expect("clear chat");
        assert_eq!(
            archive.contact_note(chat).unwrap().as_deref(),
            Some("keep me")
        );

        archive.ensure_chat(chat, "Bob").unwrap();
        archive.delete_chat(chat).expect("delete chat");
        assert_eq!(
            archive.contact_note(chat).unwrap().as_deref(),
            Some("keep me")
        );

        archive.clear().expect("unlink");
        assert!(archive.contact_notes().unwrap().is_empty());
    }
}

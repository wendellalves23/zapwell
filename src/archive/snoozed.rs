//! Chats snoozed in this client only.
//!
//! One row is one chat set aside until a time. The row holds no message
//! content; it lives in the encrypted archive like the rest of the account's
//! local state, is dropped with its chat, and never leaves this computer.

use rusqlite::OptionalExtension;

use super::{Archive, Batch, Result, params};
use crate::model::{SnoozeReturn, SnoozedChat};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS snoozed_chats (
    chat TEXT PRIMARY KEY,
    snoozed_until INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS snoozed_until_idx ON snoozed_chats (snoozed_until);
";

impl Archive {
    /// Snoozes `chat` until `until`, replacing any snooze it already had.
    /// True when the stored row changed.
    pub fn set_snoozed(&self, chat: &str, until: i64, now: i64) -> Result<bool> {
        Ok(self.connection.execute(
            "INSERT INTO snoozed_chats (chat, snoozed_until, created_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(chat) DO UPDATE SET
                 snoozed_until = excluded.snoozed_until,
                 created_at = excluded.created_at",
            params![chat, until, now],
        )? > 0)
    }

    /// Clears a chat's snooze. True when a row was there to clear.
    pub fn clear_snoozed(&self, chat: &str) -> Result<bool> {
        Ok(self
            .connection
            .execute("DELETE FROM snoozed_chats WHERE chat = ?1", params![chat])?
            > 0)
    }

    /// One chat's snooze row, when it has one.
    pub fn snoozed_row(&self, chat: &str) -> Result<Option<SnoozedChat>> {
        self.connection
            .query_row(
                "SELECT chat, snoozed_until, created_at FROM snoozed_chats WHERE chat = ?1",
                params![chat],
                snoozed_row,
            )
            .optional()
    }

    /// Every snoozed chat, the soonest to return first.
    pub fn snoozed_chats(&self) -> Result<Vec<SnoozedChat>> {
        let mut statement = self.connection.prepare(
            "SELECT chat, snoozed_until, created_at FROM snoozed_chats
             ORDER BY snoozed_until, chat",
        )?;
        let rows = statement.query_map([], snoozed_row)?;
        rows.collect()
    }

    /// The snoozes that have come due at `now`, in return order.
    pub fn snoozed_due(&self, now: i64) -> Result<Vec<SnoozedChat>> {
        let mut statement = self.connection.prepare(
            "SELECT chat, snoozed_until, created_at FROM snoozed_chats
             WHERE snoozed_until <= ?1 ORDER BY snoozed_until, chat",
        )?;
        let rows = statement.query_map(params![now], snoozed_row)?;
        rows.collect()
    }

    /// Takes every snooze due at `now` out of the archive in one batch and
    /// reports the chats coming back, each with its newest message id (when
    /// the chat ever held one) read before its row went.
    pub fn expire_snoozed(&self, now: i64) -> Result<Vec<SnoozeReturn>> {
        let transaction = Batch::begin(&self.connection)?;
        let chats: Vec<String> = {
            let mut statement = self.connection.prepare(
                "SELECT chat FROM snoozed_chats WHERE snoozed_until <= ?1
                 ORDER BY snoozed_until, chat",
            )?;
            let rows = statement.query_map(params![now], |row| row.get(0))?;
            rows.collect::<Result<Vec<String>>>()?
        };
        let mut returned = Vec::with_capacity(chats.len());
        for chat in &chats {
            returned.push(SnoozeReturn {
                chat: chat.clone(),
                last_message: self.last_message_id(chat)?,
            });
        }
        self.connection.execute(
            "DELETE FROM snoozed_chats WHERE snoozed_until <= ?1",
            params![now],
        )?;
        transaction.commit()?;
        Ok(returned)
    }

    /// The newest message id of a chat, in the chat list's order, when the
    /// chat holds any message at all.
    pub fn last_message_id(&self, chat: &str) -> Result<Option<String>> {
        self.connection
            .query_row(
                "SELECT id FROM messages WHERE chat = ?1
                 ORDER BY timestamp DESC,
                          COALESCE(history_order, 9223372036854775807) DESC, rowid DESC
                 LIMIT 1",
                params![chat],
                |row| row.get(0),
            )
            .optional()
    }
}

fn snoozed_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SnoozedChat> {
    Ok(SnoozedChat {
        chat: row.get(0)?,
        snoozed_until: row.get(1)?,
        created_at: row.get(2)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Chat, Content, Delivery, Message};

    fn message(id: &str, chat: &str, timestamp: i64) -> Message {
        Message {
            id: id.into(),
            chat: chat.into(),
            sender: chat.into(),
            sender_name: None,
            from_me: false,
            timestamp,
            content: Content::text("hello"),
            status: Delivery::Sent,
            delivered_at: None,
            read_at: None,
            quoted: None,
            reactions: Vec::new(),
            channel_reactions: None,
            history_order: None,
            edited: false,
            mentions: Vec::new(),
            forwarded: false,
            thumbnail: None,
        }
    }

    #[test]
    fn a_snooze_round_trips_through_a_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fixture.db");
        let key = [7; 32];
        let chat = "1@s.whatsapp.net";
        {
            let archive = Archive::open_with_key(&path, &key).unwrap();
            archive.ensure_chat(chat, "Fixture").unwrap();
            assert!(archive.set_snoozed(chat, 500, 100).unwrap());
        }
        let archive = Archive::open_with_key(&path, &key).unwrap();
        assert_eq!(
            archive.snoozed_row(chat).unwrap(),
            Some(SnoozedChat {
                chat: chat.into(),
                snoozed_until: 500,
                created_at: 100,
            })
        );
        assert_eq!(archive.snoozed_chats().unwrap().len(), 1);
    }

    #[test]
    fn resnoozing_replaces_a_later_and_an_earlier_time() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive.set_snoozed(chat, 500, 100).unwrap();
        archive.set_snoozed(chat, 900, 110).unwrap();
        archive.set_snoozed(chat, 300, 120).unwrap();
        assert_eq!(
            archive.snoozed_row(chat).unwrap(),
            Some(SnoozedChat {
                chat: chat.into(),
                snoozed_until: 300,
                created_at: 120,
            })
        );
        assert_eq!(archive.snoozed_chats().unwrap().len(), 1);
    }

    #[test]
    fn a_snooze_comes_due_at_its_time_not_before() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive.set_snoozed(chat, 500, 100).unwrap();
        assert!(archive.snoozed_due(499).unwrap().is_empty());
        assert_eq!(archive.snoozed_due(500).unwrap().len(), 1);
        assert!(archive.expire_snoozed(499).unwrap().is_empty());
        assert_eq!(
            archive.expire_snoozed(500).unwrap(),
            [SnoozeReturn {
                chat: chat.into(),
                last_message: None,
            }]
        );
        assert!(archive.expire_snoozed(600).unwrap().is_empty(), "once only");
        assert!(archive.snoozed_row(chat).unwrap().is_none());
    }

    #[test]
    fn clearing_a_missing_snooze_changes_nothing() {
        let archive = Archive::in_memory().unwrap();
        assert!(!archive.clear_snoozed("1@s.whatsapp.net").unwrap());
        archive.ensure_chat("1@s.whatsapp.net", "Fixture").unwrap();
        archive.set_snoozed("1@s.whatsapp.net", 500, 100).unwrap();
        assert!(archive.clear_snoozed("1@s.whatsapp.net").unwrap());
        assert!(!archive.clear_snoozed("1@s.whatsapp.net").unwrap());
    }

    #[test]
    fn expiry_reports_the_newest_message() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive
            .insert_message(&message("older", chat, 100), None)
            .unwrap();
        archive
            .insert_message(&message("newer", chat, 200), None)
            .unwrap();
        archive.set_snoozed(chat, 500, 100).unwrap();
        assert_eq!(
            archive.expire_snoozed(500).unwrap(),
            [SnoozeReturn {
                chat: chat.into(),
                last_message: Some("newer".into()),
            }]
        );
    }

    #[test]
    fn snoozed_chats_come_back_in_return_order() {
        let archive = Archive::in_memory().unwrap();
        for chat in ["2@s.whatsapp.net", "1@s.whatsapp.net", "3@s.whatsapp.net"] {
            archive.ensure_chat(chat, "Fixture").unwrap();
        }
        archive.set_snoozed("2@s.whatsapp.net", 500, 100).unwrap();
        archive.set_snoozed("1@s.whatsapp.net", 400, 100).unwrap();
        archive.set_snoozed("3@s.whatsapp.net", 400, 100).unwrap();
        let order: Vec<_> = archive
            .snoozed_chats()
            .unwrap()
            .into_iter()
            .map(|row| row.chat)
            .collect();
        assert_eq!(
            order,
            ["1@s.whatsapp.net", "3@s.whatsapp.net", "2@s.whatsapp.net"]
        );
    }

    #[test]
    fn a_snooze_takes_no_unread_with_it() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive
            .insert_message(&message("one", chat, 100), None)
            .unwrap();
        archive.bump_unread(chat).unwrap();
        let before = archive.chat(chat).unwrap().unwrap();
        assert_eq!(before.unread, 1);
        archive.set_snoozed(chat, 500, 100).unwrap();
        let stored = archive.chat(chat).unwrap().unwrap();
        assert_eq!(stored.snoozed_until, Some(500));
        assert_eq!(stored.unread, before.unread, "unread untouched");
        assert_eq!(stored.marked_unread, before.marked_unread);
        archive.clear_snoozed(chat).unwrap();
        assert_eq!(archive.chat(chat).unwrap().unwrap().snoozed_until, None);
    }

    #[test]
    fn clearing_and_deleting_a_chat_drop_its_snooze() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive.set_snoozed(chat, 500, 100).unwrap();
        archive.clear_chat(chat).unwrap();
        assert!(archive.snoozed_row(chat).unwrap().is_none());
        archive.set_snoozed(chat, 500, 100).unwrap();
        archive.delete_chat(chat).unwrap();
        assert!(archive.snoozed_row(chat).unwrap().is_none());
    }

    #[test]
    fn a_privacy_id_merge_moves_the_later_snooze() {
        let archive = Archive::in_memory().unwrap();
        let lid = "9@lid";
        let phone = "1@s.whatsapp.net";
        archive.ensure_chat(lid, "Ada").unwrap();
        archive.ensure_chat(phone, "Ada").unwrap();
        archive.set_snoozed(lid, 900, 100).unwrap();
        archive.set_snoozed(phone, 500, 90).unwrap();
        assert!(archive.put_lid("9", "1").unwrap());
        assert_eq!(
            archive.snoozed_row(phone).unwrap(),
            Some(SnoozedChat {
                chat: phone.into(),
                snoozed_until: 900,
                created_at: 100,
            })
        );
        assert!(archive.snoozed_row(lid).unwrap().is_none());
    }

    #[test]
    fn clearing_everything_removes_the_snoozes() {
        let archive = Archive::in_memory().unwrap();
        archive.ensure_chat("1@s.whatsapp.net", "Fixture").unwrap();
        archive.set_snoozed("1@s.whatsapp.net", 500, 100).unwrap();
        archive.clear().unwrap();
        assert!(archive.snoozed_chats().unwrap().is_empty());
    }

    #[test]
    fn locking_a_chat_drops_its_snooze() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive.set_snoozed(chat, 500, 100).unwrap();
        archive.set_locked_at(chat, true, 200).unwrap();
        assert!(archive.snoozed_row(chat).unwrap().is_none(), "locked");
        // A stale lock replay that does not apply leaves a new snooze alone.
        archive.set_snoozed(chat, 500, 100).unwrap();
        archive.set_locked_at(chat, true, 100).unwrap();
        assert!(archive.snoozed_row(chat).unwrap().is_some());
        // A snapshot lock that applies drops it too. Fresh chat: the first
        // chat already has a lock timestamp, so no snapshot applies there.
        let other = "2@s.whatsapp.net";
        archive.ensure_chat(other, "Fixture").unwrap();
        archive.set_snoozed(other, 500, 100).unwrap();
        archive.set_locked_snapshot(other, true).unwrap();
        assert!(archive.snoozed_row(other).unwrap().is_none());
    }

    #[test]
    fn an_older_archive_gains_the_snooze_table() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(super::super::SCHEMA)
            .expect("core schema");
        connection
            .execute(
                "INSERT INTO chats (id, name, kind) VALUES ('1@s.whatsapp.net', 'Fixture', 'direct')",
                [],
            )
            .unwrap();
        let archive = Archive::prepare(connection).expect("migrates");
        assert!(archive.snoozed_chats().unwrap().is_empty());
        archive.set_snoozed("1@s.whatsapp.net", 500, 100).unwrap();
        assert_eq!(
            archive
                .chat("1@s.whatsapp.net")
                .unwrap()
                .unwrap()
                .snoozed_until,
            Some(500)
        );
    }

    #[test]
    fn a_chat_row_carries_its_snooze_from_the_archive() {
        let archive = Archive::in_memory().unwrap();
        let mut chat = Chat::new("1@s.whatsapp.net".into(), "Fixture".into());
        chat.snoozed_until = Some(500);
        archive.upsert_chat(&chat).unwrap();
        // upsert_chat writes only the chats table, so this asserts the read
        // path joins a row the snooze table holds.
        archive.set_snoozed(&chat.id, 500, 100).unwrap();
        assert_eq!(
            archive.chat(&chat.id).unwrap().unwrap().snoozed_until,
            Some(500)
        );
    }
}

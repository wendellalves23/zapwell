//! Locally queued scheduled sends.
//!
//! One row is one outgoing send part: text, or a contiguous run of files with
//! one documents flag. A composer submission becomes a batch of such parts.
//! The rows hold message text, so they live in the encrypted archive and are
//! dropped with their chat.

use super::{Archive, Batch, Result, params};
use crate::model::{
    NewScheduled, ReplyTarget, ScheduledAttachment, ScheduledError, ScheduledMessage,
    ScheduledStatus,
};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS scheduled_messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    batch TEXT NOT NULL,
    position INTEGER NOT NULL,
    chat TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    due_at INTEGER NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('queued', 'sending', 'failed')),
    body TEXT,
    display TEXT,
    mentions TEXT NOT NULL DEFAULT '[]',
    quoting_id TEXT,
    quoting_chat TEXT,
    view_once INTEGER NOT NULL DEFAULT 0,
    attachments TEXT NOT NULL DEFAULT '[]',
    error TEXT,
    attempts INTEGER NOT NULL DEFAULT 0,
    next_attempt_at INTEGER NOT NULL DEFAULT 0,
    claimed_at INTEGER,
    dir TEXT
);
CREATE INDEX IF NOT EXISTS scheduled_due
    ON scheduled_messages (status, due_at, next_attempt_at);
CREATE INDEX IF NOT EXISTS scheduled_chat
    ON scheduled_messages (chat, due_at, batch, position);
CREATE INDEX IF NOT EXISTS scheduled_batch ON scheduled_messages (batch);
CREATE UNIQUE INDEX IF NOT EXISTS scheduled_dir
    ON scheduled_messages (dir) WHERE dir IS NOT NULL;
";

impl Archive {
    /// Stores every part of one submission together.
    pub fn insert_scheduled(&self, rows: &[NewScheduled], now: i64) -> Result<()> {
        let transaction = Batch::begin(&self.connection)?;
        let mut statement = self.connection.prepare(
            "INSERT INTO scheduled_messages
                (batch, position, chat, created_at, due_at, status, body, display,
                 mentions, quoting_id, quoting_chat, view_once, attachments,
                 error, attempts, next_attempt_at, claimed_at, dir)
             VALUES (?1, ?2, ?3, ?4, ?5, 'queued', ?6, ?7, ?8, ?9, ?10, ?11, ?12,
                 NULL, 0, ?5, NULL, ?13)",
        )?;
        for row in rows {
            let created_at = if row.created_at == 0 {
                now
            } else {
                row.created_at
            };
            let mentions = serde_json::to_string(&row.mentions).unwrap_or_else(|_| "[]".into());
            let attachments =
                serde_json::to_string(&row.attachments).unwrap_or_else(|_| "[]".into());
            let (quoting_id, quoting_chat) = match &row.quoting {
                Some(target) => (Some(target.id.as_str()), target.chat.as_deref()),
                None => (None, None),
            };
            statement.execute(params![
                row.batch,
                row.position,
                row.chat,
                created_at,
                row.due_at,
                row.body,
                row.display,
                mentions,
                quoting_id,
                quoting_chat,
                row.view_once,
                attachments,
                row.dir,
            ])?;
        }
        drop(statement);
        transaction.commit()
    }

    /// Every stored part, the soonest first.
    pub fn scheduled_messages(&self) -> Result<Vec<ScheduledMessage>> {
        let mut statement = self.connection.prepare(
            "SELECT id, batch, position, chat, created_at, due_at, status, body,
                    display, mentions, quoting_id, quoting_chat, view_once,
                    attachments, error, attempts, next_attempt_at, dir
             FROM scheduled_messages
             ORDER BY due_at, batch, position, id",
        )?;
        let rows = statement.query_map([], scheduled_row)?;
        rows.collect()
    }

    /// The queued parts that are due, in send order, at most `limit`.
    pub fn scheduled_due(&self, now: i64, limit: usize) -> Result<Vec<ScheduledMessage>> {
        let mut statement = self.connection.prepare(
            "SELECT id, batch, position, chat, created_at, due_at, status, body,
                    display, mentions, quoting_id, quoting_chat, view_once,
                    attachments, error, attempts, next_attempt_at, dir
             FROM scheduled_messages
             WHERE status = 'queued' AND due_at <= ?1 AND next_attempt_at <= ?1
             ORDER BY due_at, batch, position, id
             LIMIT ?2",
        )?;
        let rows = statement.query_map(params![now, limit as i64], scheduled_row)?;
        rows.collect()
    }

    /// Takes one due part for sending. False means another caller already took
    /// it, or it is no longer due.
    pub fn claim_scheduled(&self, id: i64, now: i64) -> Result<bool> {
        Ok(self.connection.execute(
            "UPDATE scheduled_messages
             SET status = 'sending', claimed_at = ?2, attempts = attempts + 1
             WHERE id = ?1 AND status = 'queued'
               AND due_at <= ?2 AND next_attempt_at <= ?2",
            params![id, now],
        )? == 1)
    }

    /// Forgets a part that went out.
    pub fn finish_scheduled(&self, id: i64) -> Result<()> {
        self.connection
            .execute("DELETE FROM scheduled_messages WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Records a part that will not be retried.
    pub fn fail_scheduled(&self, id: i64, error: ScheduledError, now: i64) -> Result<()> {
        self.connection.execute(
            "UPDATE scheduled_messages
             SET status = 'failed', error = ?2, claimed_at = NULL, next_attempt_at = ?3
             WHERE id = ?1",
            params![id, error.as_str(), now],
        )?;
        Ok(())
    }

    /// Puts a claimed part back in the queue for a later attempt.
    pub fn requeue_scheduled(&self, id: i64, next_attempt_at: i64) -> Result<()> {
        self.connection.execute(
            "UPDATE scheduled_messages
             SET status = 'queued', claimed_at = NULL, next_attempt_at = ?2
             WHERE id = ?1",
            params![id, next_attempt_at],
        )?;
        Ok(())
    }

    /// Marks every part left mid-send by an earlier run as interrupted, and
    /// returns their ids. Called before the queue is read at startup.
    pub fn recover_sending_scheduled(&self, now: i64) -> Result<Vec<i64>> {
        let transaction = Batch::begin(&self.connection)?;
        let ids = {
            let mut statement = self
                .connection
                .prepare("SELECT id FROM scheduled_messages WHERE status = 'sending'")?;
            let rows = statement.query_map([], |row| row.get(0))?;
            rows.collect::<Result<Vec<i64>>>()?
        };
        self.connection.execute(
            "UPDATE scheduled_messages
             SET status = 'failed', error = 'interrupted', claimed_at = NULL,
                 next_attempt_at = ?1
             WHERE status = 'sending'",
            params![now],
        )?;
        transaction.commit()?;
        Ok(ids)
    }

    /// Stops every part still queued from ever sending. A restored archive
    /// carries a queue from another installation, whose copy of the
    /// attachments is not restored, so its parts wait as interrupted failures
    /// for the reader to read or delete. Returns how many were suspended.
    pub fn suspend_queued(&self, now: i64) -> Result<usize> {
        self.connection.execute(
            "UPDATE scheduled_messages
             SET status = 'failed', error = 'interrupted', claimed_at = NULL,
                 next_attempt_at = ?1
             WHERE status = 'queued'",
            params![now],
        )
    }

    /// Deletes every part of a submitted batch unless one is being sent right
    /// now. Returns the item folders to remove. `Ok(None)` leaves everything
    /// as it is.
    pub fn cancel_scheduled_batch(&self, batch: &str) -> Result<Option<Vec<String>>> {
        let transaction = Batch::begin(&self.connection)?;
        let sending: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM scheduled_messages WHERE batch = ?1 AND status = 'sending')",
            params![batch],
            |row| row.get(0),
        )?;
        if sending {
            return Ok(None);
        }
        let dirs = {
            let mut statement = self.connection.prepare(
                "SELECT dir FROM scheduled_messages
                 WHERE batch = ?1 AND dir IS NOT NULL ORDER BY id",
            )?;
            let rows = statement.query_map(params![batch], |row| row.get(0))?;
            rows.collect::<Result<Vec<String>>>()?
        };
        self.connection.execute(
            "DELETE FROM scheduled_messages WHERE batch = ?1",
            params![batch],
        )?;
        transaction.commit()?;
        Ok(Some(dirs))
    }

    /// Every item folder the archive still expects to find.
    pub fn scheduled_dirs(&self) -> Result<Vec<String>> {
        let mut statement = self
            .connection
            .prepare("SELECT dir FROM scheduled_messages WHERE dir IS NOT NULL ORDER BY dir")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        rows.collect()
    }

    /// The item folders belonging to one chat.
    pub fn scheduled_dirs_for_chat(&self, chat: &str) -> Result<Vec<String>> {
        let mut statement = self.connection.prepare(
            "SELECT dir FROM scheduled_messages
             WHERE chat = ?1 AND dir IS NOT NULL ORDER BY dir",
        )?;
        let rows = statement.query_map(params![chat], |row| row.get(0))?;
        rows.collect()
    }
}

fn scheduled_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ScheduledMessage> {
    let quoting_id: Option<String> = row.get(10)?;
    let quoting_chat: Option<String> = row.get(11)?;
    let mentions: String = row.get(9)?;
    let attachments: String = row.get(13)?;
    Ok(ScheduledMessage {
        id: row.get(0)?,
        batch: row.get(1)?,
        position: row.get(2)?,
        chat: row.get(3)?,
        created_at: row.get(4)?,
        due_at: row.get(5)?,
        status: ScheduledStatus::parse(&row.get::<_, String>(6)?),
        body: row.get(7)?,
        display: row.get(8)?,
        mentions: serde_json::from_str(&mentions).unwrap_or_default(),
        quoting: quoting_id.map(|id| ReplyTarget {
            id,
            chat: quoting_chat,
        }),
        view_once: row.get(12)?,
        attachments: serde_json::from_str::<Vec<ScheduledAttachment>>(&attachments)
            .unwrap_or_default(),
        error: row
            .get::<_, Option<String>>(14)?
            .map(|error| ScheduledError::parse(&error)),
        attempts: row.get(15)?,
        next_attempt_at: row.get(16)?,
        dir: row.get(17)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(batch: &str, position: u32, chat: &str, due_at: i64) -> NewScheduled {
        NewScheduled {
            batch: batch.into(),
            position,
            chat: chat.into(),
            created_at: 100,
            due_at,
            body: Some("later".into()),
            display: Some("later".into()),
            mentions: vec!["1@s.whatsapp.net".into()],
            quoting: Some(ReplyTarget {
                id: "quote".into(),
                chat: Some("quote@s.whatsapp.net".into()),
            }),
            view_once: false,
            attachments: vec![ScheduledAttachment {
                slot: 0,
                file: "photo.jpg".into(),
                name: "photo.jpg".into(),
                documents: false,
                width: Some(2),
                height: Some(2),
            }],
            dir: Some(format!("{batch}-{position}")),
        }
    }

    fn text_row(batch: &str, position: u32, chat: &str, due_at: i64) -> NewScheduled {
        NewScheduled {
            body: Some("text".into()),
            display: Some("text".into()),
            mentions: Vec::new(),
            quoting: None,
            view_once: false,
            attachments: Vec::new(),
            dir: None,
            ..row(batch, position, chat, due_at)
        }
    }

    #[test]
    fn upload_failure_keeps_its_stable_name() {
        assert_eq!(ScheduledError::UploadFailed.as_str(), "upload_failed");
        assert_eq!(
            ScheduledError::parse("upload_failed"),
            ScheduledError::UploadFailed
        );
        assert_eq!(
            ScheduledError::parse("a_later_failure"),
            ScheduledError::Unavailable
        );
    }

    #[test]
    fn scheduled_rows_round_trip_through_a_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fixture.db");
        let key = [7; 32];
        let chat = "1@s.whatsapp.net";
        {
            let archive = Archive::open_with_key(&path, &key).unwrap();
            archive.ensure_chat(chat, "Fixture").unwrap();
            archive
                .insert_scheduled(&[row("0123456789abcdef", 0, chat, 500)], 100)
                .unwrap();
        }
        let archive = Archive::open_with_key(&path, &key).unwrap();
        let stored = archive.scheduled_messages().unwrap();
        assert_eq!(stored.len(), 1);
        let stored = &stored[0];
        assert_eq!(stored.batch, "0123456789abcdef");
        assert_eq!(stored.position, 0);
        assert_eq!(stored.status, ScheduledStatus::Queued);
        assert_eq!(stored.body.as_deref(), Some("later"));
        assert_eq!(stored.display.as_deref(), Some("later"));
        assert_eq!(stored.mentions, ["1@s.whatsapp.net"]);
        assert_eq!(
            stored.quoting,
            Some(ReplyTarget {
                id: "quote".into(),
                chat: Some("quote@s.whatsapp.net".into()),
            })
        );
        assert_eq!(
            stored.attachments,
            [ScheduledAttachment {
                slot: 0,
                file: "photo.jpg".into(),
                name: "photo.jpg".into(),
                documents: false,
                width: Some(2),
                height: Some(2),
            }]
        );
        assert_eq!(stored.next_attempt_at, 500);
        assert_eq!(stored.dir.as_deref(), Some("0123456789abcdef-0"));
    }

    #[test]
    fn scheduled_rows_come_back_in_send_order() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive
            .insert_scheduled(
                &[
                    text_row("bbbbbbbbbbbbbbbb", 0, chat, 500),
                    text_row("aaaaaaaaaaaaaaaa", 1, chat, 400),
                    text_row("aaaaaaaaaaaaaaaa", 0, chat, 400),
                    text_row("aaaaaaaaaaaaaaaa", 2, chat, 400),
                ],
                100,
            )
            .unwrap();
        let order: Vec<_> = archive
            .scheduled_messages()
            .unwrap()
            .into_iter()
            .map(|row| (row.batch, row.position))
            .collect();
        assert_eq!(
            order,
            [
                ("aaaaaaaaaaaaaaaa".to_owned(), 0),
                ("aaaaaaaaaaaaaaaa".to_owned(), 1),
                ("aaaaaaaaaaaaaaaa".to_owned(), 2),
                ("bbbbbbbbbbbbbbbb".to_owned(), 0),
            ]
        );
    }

    #[test]
    fn a_part_is_claimed_once_and_only_when_due() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive
            .insert_scheduled(&[text_row("aaaaaaaaaaaaaaaa", 0, chat, 500)], 100)
            .unwrap();
        let id = archive.scheduled_messages().unwrap()[0].id;
        assert!(!archive.claim_scheduled(id, 499).unwrap());
        assert!(archive.claim_scheduled(id, 500).unwrap());
        assert!(
            !archive.claim_scheduled(id, 600).unwrap(),
            "one claimant only"
        );
        let stored = &archive.scheduled_messages().unwrap()[0];
        assert_eq!(stored.status, ScheduledStatus::Sending);
        assert_eq!(stored.attempts, 1);
    }

    #[test]
    fn a_requeued_part_waits_for_its_next_attempt() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive
            .insert_scheduled(&[text_row("aaaaaaaaaaaaaaaa", 0, chat, 500)], 100)
            .unwrap();
        let id = archive.scheduled_messages().unwrap()[0].id;
        assert!(archive.claim_scheduled(id, 500).unwrap());
        archive.requeue_scheduled(id, 530).unwrap();
        assert!(archive.scheduled_due(500, 10).unwrap().is_empty());
        assert_eq!(archive.scheduled_due(530, 10).unwrap().len(), 1);
        assert!(archive.claim_scheduled(id, 530).unwrap());
        assert_eq!(archive.scheduled_messages().unwrap()[0].attempts, 2);
    }

    #[test]
    fn recovery_marks_leftover_sending_parts_interrupted() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive
            .insert_scheduled(
                &[
                    text_row("aaaaaaaaaaaaaaaa", 0, chat, 500),
                    text_row("aaaaaaaaaaaaaaaa", 1, chat, 501),
                ],
                100,
            )
            .unwrap();
        let ids: Vec<i64> = archive
            .scheduled_messages()
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .collect();
        for id in &ids {
            assert!(archive.claim_scheduled(*id, 600).unwrap());
        }
        let mut recovered = archive.recover_sending_scheduled(600).unwrap();
        recovered.sort();
        assert_eq!(recovered, ids);
        let stored = archive.scheduled_messages().unwrap();
        assert_eq!(stored.len(), 2);
        for row in stored {
            assert_eq!(row.status, ScheduledStatus::Failed);
            assert_eq!(row.error, Some(ScheduledError::Interrupted));
        }
        assert!(archive.scheduled_due(600, 10).unwrap().is_empty());
    }

    #[test]
    fn suspending_the_queue_fails_every_queued_part() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive
            .insert_scheduled(
                &[
                    text_row("aaaaaaaaaaaaaaaa", 0, chat, 500),
                    text_row("aaaaaaaaaaaaaaaa", 1, chat, 5_000),
                ],
                100,
            )
            .unwrap();
        assert_eq!(archive.suspend_queued(600).unwrap(), 2);
        assert!(archive.scheduled_due(600, 10).unwrap().is_empty());
        for row in archive.scheduled_messages().unwrap() {
            assert_eq!(row.status, ScheduledStatus::Failed);
            assert_eq!(row.error, Some(ScheduledError::Interrupted));
            assert_eq!(row.next_attempt_at, 600);
        }
    }

    #[test]
    fn cancelling_a_batch_waits_for_its_sending_part_and_otherwise_takes_its_dirs() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive
            .insert_scheduled(
                &[
                    row("aaaaaaaaaaaaaaaa", 0, chat, 500),
                    row("aaaaaaaaaaaaaaaa", 1, chat, 501),
                ],
                100,
            )
            .unwrap();
        let ids: Vec<i64> = archive
            .scheduled_messages()
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert!(archive.claim_scheduled(ids[0], 600).unwrap());
        assert_eq!(
            archive.cancel_scheduled_batch("aaaaaaaaaaaaaaaa").unwrap(),
            None
        );
        assert_eq!(archive.scheduled_messages().unwrap().len(), 2);
        archive.requeue_scheduled(ids[0], 600).unwrap();
        let cancelled = archive
            .cancel_scheduled_batch("aaaaaaaaaaaaaaaa")
            .unwrap()
            .unwrap();
        assert_eq!(
            cancelled,
            [
                "aaaaaaaaaaaaaaaa-0".to_owned(),
                "aaaaaaaaaaaaaaaa-1".to_owned()
            ]
        );
        assert!(archive.scheduled_messages().unwrap().is_empty());
    }

    #[test]
    fn clearing_and_deleting_a_chat_take_its_future_sends_and_report_their_dirs() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive
            .insert_scheduled(&[row("aaaaaaaaaaaaaaaa", 0, chat, 500)], 100)
            .unwrap();
        let removed = archive.clear_chat(chat).unwrap();
        assert_eq!(removed.scheduled, ["aaaaaaaaaaaaaaaa-0"]);
        assert!(archive.scheduled_messages().unwrap().is_empty());

        archive.ensure_chat(chat, "Fixture").unwrap();
        archive
            .insert_scheduled(&[row("bbbbbbbbbbbbbbbb", 0, chat, 500)], 100)
            .unwrap();
        let removed = archive.delete_chat(chat).unwrap();
        assert_eq!(removed.scheduled, ["bbbbbbbbbbbbbbbb-0"]);
        assert!(archive.scheduled_messages().unwrap().is_empty());
    }

    #[test]
    fn a_phone_side_cut_before_newer_messages_keeps_future_sends() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        let mut message = crate::model::Message {
            id: "newer".into(),
            chat: chat.into(),
            sender: chat.into(),
            sender_name: None,
            from_me: false,
            timestamp: 900,
            content: crate::model::Content::text("newer"),
            status: crate::model::Delivery::Sent,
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
        };
        archive.insert_message(&message, None).unwrap();
        archive
            .insert_scheduled(&[row("aaaaaaaaaaaaaaaa", 0, chat, 500)], 100)
            .unwrap();
        message.id = "older".into();
        message.timestamp = 100;
        archive.insert_message(&message, None).unwrap();
        let removed = archive.remove_chat_through(chat, 200, true).unwrap();
        assert!(removed.scheduled.is_empty());
        assert_eq!(archive.scheduled_messages().unwrap().len(), 1);
    }

    #[test]
    fn a_failed_insert_stores_none_of_its_parts() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive
            .connection
            .execute_batch(
                "CREATE TRIGGER reject_second BEFORE INSERT ON scheduled_messages
                 WHEN NEW.position = 1 BEGIN SELECT RAISE(ABORT, 'fixture failure'); END;",
            )
            .unwrap();
        let result = archive.insert_scheduled(
            &[
                text_row("aaaaaaaaaaaaaaaa", 0, chat, 500),
                text_row("aaaaaaaaaaaaaaaa", 1, chat, 500),
            ],
            100,
        );
        assert!(result.is_err());
        assert!(
            archive.scheduled_messages().unwrap().is_empty(),
            "the first part did not commit on its own"
        );
    }

    #[test]
    fn a_privacy_id_merge_moves_scheduled_chats_and_quotes() {
        let archive = Archive::in_memory().unwrap();
        let lid = "9@lid";
        let phone = "1@s.whatsapp.net";
        archive.ensure_chat(lid, "Ada").unwrap();
        let mut scheduled = row("aaaaaaaaaaaaaaaa", 0, lid, 500);
        scheduled.quoting = Some(ReplyTarget {
            id: "quote".into(),
            chat: Some(lid.into()),
        });
        archive.insert_scheduled(&[scheduled], 100).unwrap();
        assert!(archive.put_lid("9", "1").unwrap());
        let stored = archive.scheduled_messages().unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].chat, phone);
        assert_eq!(
            stored[0].quoting,
            Some(ReplyTarget {
                id: "quote".into(),
                chat: Some(phone.into()),
            })
        );
    }

    #[test]
    fn clearing_everything_removes_the_scheduled_queue() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture").unwrap();
        archive
            .insert_scheduled(&[row("aaaaaaaaaaaaaaaa", 0, chat, 500)], 100)
            .unwrap();
        archive.clear().unwrap();
        assert!(archive.scheduled_messages().unwrap().is_empty());
    }
}

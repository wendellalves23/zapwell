//! Received status updates, kept apart from chats and messages.
//!
//! A status is private ephemeral content: it lives only in this encrypted
//! archive, for the 24 hours WhatsApp allows, and never enters the messages
//! table, the chat list, search, or a receipt.

use std::path::PathBuf;

use rusqlite::{OptionalExtension, params};

use super::{Archive, Batch, Result};
use crate::model::Status;

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS statuses (
    sender TEXT NOT NULL,
    id TEXT NOT NULL,
    sender_name TEXT,
    timestamp INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    content TEXT NOT NULL,
    raw BLOB,
    thumbnail BLOB,
    seen INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (sender, id)
);
CREATE INDEX IF NOT EXISTS statuses_by_expiry ON statuses (expires_at);
CREATE INDEX IF NOT EXISTS statuses_by_sender ON statuses (sender, timestamp);
";

fn row_to_status(row: &rusqlite::Row<'_>) -> rusqlite::Result<Status> {
    let content: String = row.get(5)?;
    let content = serde_json::from_str(&content).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            content.len(),
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })?;
    Ok(Status {
        sender: row.get(0)?,
        id: row.get(1)?,
        sender_name: row.get(2)?,
        timestamp: row.get(3)?,
        expires_at: row.get(4)?,
        content,
        thumbnail: row.get(6)?,
        seen: row.get::<_, i64>(7)? != 0,
    })
}

/// The downloaded file a stored status content points at, if any.
fn media_path_of(stored: &str) -> Option<PathBuf> {
    serde_json::from_str::<serde_json::Value>(stored)
        .ok()?
        .pointer("/media/path")?
        .as_str()
        .map(PathBuf::from)
}

fn media_path_of_value(content: &crate::model::Content) -> Option<&PathBuf> {
    match content {
        crate::model::Content::Image { media, .. } | crate::model::Content::Video { media, .. } => {
            media.path.as_ref()
        }
        _ => None,
    }
}

fn set_media_path(content: &mut crate::model::Content, path: PathBuf) {
    match content {
        crate::model::Content::Image { media, .. } | crate::model::Content::Video { media, .. } => {
            media.path = Some(path)
        }
        _ => {}
    }
}

impl Archive {
    /// Files one received status. A replay of the same id keeps the local seen
    /// mark; a truly identical row reports false, so the window is not
    /// repainted and no event is sent for it.
    pub fn insert_status(&self, status: &Status, raw: Option<&[u8]>) -> Result<bool> {
        let mut content_value = status.content.clone();
        let existing = self
            .connection
            .query_row(
                "SELECT sender_name, timestamp, expires_at, content, raw, thumbnail, seen
                 FROM statuses WHERE sender = ?1 AND id = ?2",
                params![status.sender, status.id],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<Vec<u8>>>(4)?,
                        row.get::<_, Option<Vec<u8>>>(5)?,
                        row.get::<_, i64>(6)? != 0,
                    ))
                },
            )
            .optional()?;
        // A replay does not carry the file this device downloaded, so keep the
        // stored path rather than clearing it and drawing the photo as missing.
        if let Some((_, _, _, stored, _, _, _)) = &existing
            && let Some(path) = media_path_of(stored)
            && media_path_of_value(&content_value).is_none()
        {
            set_media_path(&mut content_value, path);
        }
        let content = serde_json::to_string(&content_value)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        if let Some((name, timestamp, expires_at, stored, stored_raw, thumbnail, seen)) = existing {
            let same = name == status.sender_name
                && timestamp == status.timestamp
                && expires_at == status.expires_at
                && stored == content
                && stored_raw.as_deref() == raw
                && thumbnail == status.thumbnail;
            if same {
                return Ok(false);
            }
            self.connection.execute(
                "UPDATE statuses SET sender_name = ?3, timestamp = ?4, expires_at = ?5,
                    content = ?6, raw = ?7, thumbnail = ?8, seen = ?9
                 WHERE sender = ?1 AND id = ?2",
                params![
                    status.sender,
                    status.id,
                    status.sender_name,
                    status.timestamp,
                    status.expires_at,
                    content,
                    raw,
                    status.thumbnail,
                    i64::from(seen || status.seen),
                ],
            )?;
            return Ok(true);
        }
        self.connection.execute(
            "INSERT INTO statuses
                (sender, id, sender_name, timestamp, expires_at, content, raw, thumbnail, seen)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                status.sender,
                status.id,
                status.sender_name,
                status.timestamp,
                status.expires_at,
                content,
                raw,
                status.thumbnail,
                i64::from(status.seen),
            ],
        )?;
        Ok(true)
    }

    /// Every status still live at `now`, oldest first.
    pub fn statuses(&self, now: i64) -> Result<Vec<Status>> {
        let mut statement = self.connection.prepare(
            "SELECT sender, id, sender_name, timestamp, expires_at, content, thumbnail, seen
             FROM statuses WHERE expires_at > ?1 ORDER BY timestamp ASC, id ASC",
        )?;
        let rows = statement.query_map(params![now], row_to_status)?;
        rows.collect()
    }

    /// One status, whether or not its time is over.
    pub fn status(&self, sender: &str, id: &str) -> Result<Option<Status>> {
        self.connection
            .query_row(
                "SELECT sender, id, sender_name, timestamp, expires_at, content, thumbnail, seen
                 FROM statuses WHERE sender = ?1 AND id = ?2",
                params![sender, id],
                row_to_status,
            )
            .optional()
    }

    /// The raw protobuf a media status was filed with, for its download keys.
    pub fn status_raw(&self, sender: &str, id: &str) -> Result<Option<Vec<u8>>> {
        self.connection
            .query_row(
                "SELECT raw FROM statuses WHERE sender = ?1 AND id = ?2",
                params![sender, id],
                |row| row.get(0),
            )
            .optional()
            .map(Option::flatten)
    }

    /// Points a media status at its downloaded file, inside its content.
    pub fn set_status_media_path(
        &self,
        sender: &str,
        id: &str,
        path: Option<&std::path::Path>,
    ) -> Result<Option<Status>> {
        let path = path.map(|path| path.to_string_lossy().into_owned());
        self.connection.execute(
            "UPDATE statuses SET content = json_set(content, '$.media.path', ?3)
             WHERE sender = ?1 AND id = ?2 AND json_valid(content)",
            params![sender, id, path],
        )?;
        self.status(sender, id)
    }

    /// Marks one status shown on this device. Returns whether the row changed.
    pub fn mark_status_seen(&self, sender: &str, id: &str) -> Result<bool> {
        Ok(self.connection.execute(
            "UPDATE statuses SET seen = 1 WHERE sender = ?1 AND id = ?2 AND seen = 0",
            params![sender, id],
        )? > 0)
    }

    /// Deletes every status whose 24 hours are over and returns the cached
    /// files they pointed at, so the caller can remove them.
    pub fn purge_expired_statuses(&self, now: i64) -> Result<Vec<PathBuf>> {
        let mut statement = self.connection.prepare(
            "SELECT json_extract(content, '$.media.path') FROM statuses
             WHERE expires_at <= ?1 AND json_valid(content)
               AND json_extract(content, '$.media.path') IS NOT NULL",
        )?;
        let paths = statement
            .query_map(params![now], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .map(PathBuf::from)
            .collect();
        drop(statement);
        self.connection
            .execute("DELETE FROM statuses WHERE expires_at <= ?1", params![now])?;
        Ok(paths)
    }

    /// Moves statuses filed under a privacy id onto the phone number once the
    /// mapping is known, keeping the seen mark of either copy.
    pub fn rekey_status_sender(&self, from: &str, to: &str) -> Result<bool> {
        if from == to || from.is_empty() || to.is_empty() {
            return Ok(false);
        }
        let batch = Batch::begin(&self.connection)?;
        let moving: Vec<(String, i64)> = {
            let mut statement = batch.prepare("SELECT id, seen FROM statuses WHERE sender = ?1")?;
            statement
                .query_map(params![from], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<Result<Vec<_>>>()?
        };
        if moving.is_empty() {
            return Ok(false);
        }
        for (id, seen) in moving {
            let existing: Option<i64> = batch
                .query_row(
                    "SELECT seen FROM statuses WHERE sender = ?1 AND id = ?2",
                    params![to, id],
                    |row| row.get(0),
                )
                .optional()?;
            match existing {
                Some(known) => {
                    batch.execute(
                        "UPDATE statuses SET seen = ?3 WHERE sender = ?1 AND id = ?2",
                        params![to, id, known.max(seen)],
                    )?;
                    batch.execute(
                        "DELETE FROM statuses WHERE sender = ?1 AND id = ?2",
                        params![from, id],
                    )?;
                }
                None => {
                    batch.execute(
                        "UPDATE statuses SET sender = ?2 WHERE sender = ?1 AND id = ?3",
                        params![from, to, id],
                    )?;
                }
            }
        }
        batch.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Content;

    fn status(sender: &str, id: &str, at: i64, seen: bool) -> Status {
        Status {
            id: id.to_owned(),
            sender: sender.to_owned(),
            sender_name: Some("Ada".into()),
            timestamp: at,
            expires_at: at + crate::model::STATUS_TTL_SECS,
            content: Content::text("hello"),
            thumbnail: None,
            seen,
        }
    }

    #[test]
    fn a_status_survives_a_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("archive.db");
        {
            let archive = Archive::open_with_key(&path, &[9; 32]).unwrap();
            archive
                .insert_status(&status("a@s.whatsapp.net", "one", 100, false), None)
                .unwrap();
        }
        let archive = Archive::open_with_key(&path, &[9; 32]).unwrap();
        let rows = archive.statuses(200).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "one");
        assert_eq!(rows[0].sender_name.as_deref(), Some("Ada"));
    }

    #[test]
    fn the_expiry_boundary_keeps_live_rows_only() {
        let archive = Archive::in_memory().unwrap();
        let row = status("a@s.whatsapp.net", "one", 100, false);
        let expires = row.expires_at;
        archive.insert_status(&row, None).unwrap();
        assert_eq!(archive.statuses(expires - 1).unwrap().len(), 1);
        assert!(archive.statuses(expires).unwrap().is_empty());
    }

    #[test]
    fn purge_returns_the_cached_file_and_deletes_the_row() {
        let archive = Archive::in_memory().unwrap();
        let mut row = status("a@s.whatsapp.net", "photo", 100, false);
        let path = PathBuf::from("/cache/status-photo.jpg");
        row.content = Content::Image {
            caption: None,
            media: crate::model::Media {
                mime: "image/jpeg".into(),
                size: 10,
                width: None,
                height: None,
                album: None,
                path: Some(path.clone()),
                state: crate::model::MediaState::Idle,
            },
            motion: None,
        };
        archive.insert_status(&row, Some(b"raw")).unwrap();
        let removed = archive.purge_expired_statuses(row.expires_at).unwrap();
        assert_eq!(removed, vec![path]);
        assert!(archive.status(&row.sender, &row.id).unwrap().is_none());
    }

    #[test]
    fn seen_and_a_media_path_survive_another_insert() {
        let archive = Archive::in_memory().unwrap();
        let mut row = status("a@s.whatsapp.net", "photo", 100, false);
        row.content = crate::model::Content::Image {
            caption: None,
            media: crate::model::Media {
                mime: "image/jpeg".into(),
                size: 10,
                width: None,
                height: None,
                album: None,
                path: None,
                state: crate::model::MediaState::Idle,
            },
            motion: None,
        };
        archive.insert_status(&row, Some(b"raw")).unwrap();
        let path = PathBuf::from("/cache/status-photo.jpg");
        archive
            .set_status_media_path(&row.sender, &row.id, Some(&path))
            .unwrap();
        assert!(archive.mark_status_seen(&row.sender, &row.id).unwrap());

        // A replay with the same content must not clear either.
        assert!(!archive.insert_status(&row, Some(b"raw")).unwrap());
        let stored = archive.status(&row.sender, &row.id).unwrap().unwrap();
        assert!(stored.seen);
        assert_eq!(
            stored.media().unwrap().path.as_deref(),
            Some(path.as_path())
        );
    }

    #[test]
    fn rekey_merges_two_status_rows_and_keeps_the_seen_mark() {
        let archive = Archive::in_memory().unwrap();
        let lid = "1@lid";
        let phone = "2@s.whatsapp.net";
        archive
            .insert_status(&status(lid, "same", 100, true), None)
            .unwrap();
        archive
            .insert_status(&status(phone, "same", 100, false), None)
            .unwrap();
        archive
            .insert_status(&status(lid, "only", 200, false), None)
            .unwrap();
        assert!(archive.rekey_status_sender(lid, phone).unwrap());
        let rows = archive.statuses(1_000).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.sender == phone));
        let same = rows.iter().find(|row| row.id == "same").unwrap();
        assert!(same.seen);
    }

    #[test]
    fn filing_a_status_leaves_the_chats_and_messages_untouched() {
        let archive = Archive::in_memory().unwrap();
        archive
            .insert_status(&status("a@s.whatsapp.net", "one", 100, false), None)
            .unwrap();
        assert!(archive.chats().unwrap().is_empty());
        assert!(
            archive
                .messages("a@s.whatsapp.net", None, 10)
                .unwrap()
                .is_empty()
        );
    }
}

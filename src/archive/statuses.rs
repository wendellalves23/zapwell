//! Status updates, kept apart from chats and messages.
//!
//! A status is private ephemeral content: it lives only in this encrypted
//! archive, for the 24 hours WhatsApp allows, and never enters the messages
//! table, the chat list, search, or a receipt. Our own posts are filed here
//! too, with the people they were sent to and the people who saw them.

use std::path::PathBuf;

use rusqlite::{OptionalExtension, params};

use super::{Archive, Batch, Result};
use crate::model::{MyStatus, Status, StatusViewer};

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
    background_argb INTEGER,
    font INTEGER,
    PRIMARY KEY (sender, id)
);
CREATE INDEX IF NOT EXISTS statuses_by_expiry ON statuses (expires_at);
CREATE INDEX IF NOT EXISTS statuses_by_sender ON statuses (sender, timestamp);
CREATE TABLE IF NOT EXISTS status_recipients (
    status_id TEXT NOT NULL,
    recipient TEXT NOT NULL,
    PRIMARY KEY (status_id, recipient)
);
CREATE TABLE IF NOT EXISTS status_viewers (
    status_id TEXT NOT NULL,
    viewer TEXT NOT NULL,
    viewed_at INTEGER NOT NULL,
    PRIMARY KEY (status_id, viewer)
);
";

/// The status columns every status read selects, in `row_to_status` order.
const STATUS_COLUMNS: &str = "sender, id, sender_name, timestamp, expires_at, content, thumbnail, seen, background_argb, font";

fn background_value(background_argb: Option<u32>) -> Option<i64> {
    background_argb.map(i64::from)
}

fn font_value(font: Option<i32>) -> Option<i64> {
    font.map(i64::from)
}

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
        background_argb: row.get::<_, Option<i64>>(8)?.map(|value| value as u32),
        font: row
            .get::<_, Option<i64>>(9)?
            .and_then(|value| i32::try_from(value).ok()),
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
                "SELECT sender_name, timestamp, expires_at, content, raw, thumbnail, seen,
                        background_argb, font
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
                        row.get::<_, Option<i64>>(7)?,
                        row.get::<_, Option<i64>>(8)?,
                    ))
                },
            )
            .optional()?;
        // A replay does not carry the file this device downloaded, so keep the
        // stored path rather than clearing it and drawing the photo as missing.
        if let Some((_, _, _, stored, _, _, _, _, _)) = &existing
            && let Some(path) = media_path_of(stored)
            && media_path_of_value(&content_value).is_none()
        {
            set_media_path(&mut content_value, path);
        }
        let content = serde_json::to_string(&content_value)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        if let Some((
            name,
            timestamp,
            expires_at,
            stored,
            stored_raw,
            thumbnail,
            seen,
            stored_background,
            stored_font,
        )) = existing
        {
            let same = name == status.sender_name
                && timestamp == status.timestamp
                && expires_at == status.expires_at
                && stored == content
                && stored_raw.as_deref() == raw
                && thumbnail == status.thumbnail
                && stored_background == background_value(status.background_argb)
                && stored_font == font_value(status.font);
            if same {
                return Ok(false);
            }
            self.connection.execute(
                "UPDATE statuses SET sender_name = ?3, timestamp = ?4, expires_at = ?5,
                    content = ?6, raw = ?7, thumbnail = ?8, seen = ?9,
                    background_argb = ?10, font = ?11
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
                    background_value(status.background_argb),
                    font_value(status.font),
                ],
            )?;
            return Ok(true);
        }
        self.connection.execute(
            "INSERT INTO statuses
                (sender, id, sender_name, timestamp, expires_at, content, raw, thumbnail, seen,
                 background_argb, font)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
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
                background_value(status.background_argb),
                font_value(status.font),
            ],
        )?;
        Ok(true)
    }

    /// Files one of our own statuses that WhatsApp accepted, with the people
    /// it was sent to, in one batch. `raw` is the prepared message for a
    /// photo or video (its download keys), and `None` for text.
    pub fn insert_published_status(
        &self,
        status: &Status,
        raw: Option<&[u8]>,
        recipients: &[String],
    ) -> Result<()> {
        let batch = Batch::begin(&self.connection)?;
        let content = serde_json::to_string(&status.content)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        batch.execute(
            "INSERT INTO statuses
                (sender, id, sender_name, timestamp, expires_at, content, raw, thumbnail, seen,
                 background_argb, font)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(sender, id) DO UPDATE SET
                sender_name = excluded.sender_name,
                timestamp = excluded.timestamp,
                expires_at = excluded.expires_at,
                content = excluded.content,
                raw = excluded.raw,
                thumbnail = excluded.thumbnail,
                seen = excluded.seen,
                background_argb = excluded.background_argb,
                font = excluded.font",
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
                background_value(status.background_argb),
                font_value(status.font),
            ],
        )?;
        batch.execute(
            "DELETE FROM status_recipients WHERE status_id = ?1",
            params![status.id],
        )?;
        for recipient in recipients {
            batch.execute(
                "INSERT OR IGNORE INTO status_recipients (status_id, recipient)
                 VALUES (?1, ?2)",
                params![status.id, recipient],
            )?;
        }
        batch.commit()
    }

    /// Our own statuses still live at `now`, oldest first, each with its
    /// sorted recipients and its viewers oldest view first.
    pub fn my_statuses(&self, me: &str, now: i64) -> Result<Vec<MyStatus>> {
        let rows: Vec<Status> = {
            let mut statement = self.connection.prepare(&format!(
                "SELECT {STATUS_COLUMNS} FROM statuses
                 WHERE sender = ?1 AND expires_at > ?2 ORDER BY timestamp ASC, id ASC"
            ))?;
            let rows = statement.query_map(params![me, now], row_to_status)?;
            rows.collect::<Result<Vec<_>>>()?
        };
        let mut mine = Vec::with_capacity(rows.len());
        for status in rows {
            let recipients = self.status_recipients(&status.id)?;
            let viewers = {
                let mut statement = self.connection.prepare(
                    "SELECT viewer, viewed_at FROM status_viewers
                     WHERE status_id = ?1 ORDER BY viewed_at ASC, viewer ASC",
                )?;
                let rows = statement.query_map(params![status.id], |row| {
                    Ok(StatusViewer {
                        id: row.get(0)?,
                        viewed_at: row.get(1)?,
                    })
                })?;
                rows.collect::<Result<Vec<_>>>()?
            };
            mine.push(MyStatus {
                status,
                recipients,
                viewers,
            });
        }
        Ok(mine)
    }

    /// The people one of our statuses was sent to, sorted.
    pub fn status_recipients(&self, status_id: &str) -> Result<Vec<String>> {
        let mut statement = self.connection.prepare(
            "SELECT recipient FROM status_recipients WHERE status_id = ?1 ORDER BY recipient ASC",
        )?;
        let rows = statement.query_map(params![status_id], |row| row.get(0))?;
        rows.collect()
    }

    /// Deletes one of our own statuses with its recipients and viewers, and
    /// returns the cached file it pointed at, if any.
    pub fn delete_my_status(&self, me: &str, id: &str) -> Result<Option<PathBuf>> {
        let batch = Batch::begin(&self.connection)?;
        let stored: Option<String> = batch
            .query_row(
                "SELECT content FROM statuses WHERE sender = ?1 AND id = ?2",
                params![me, id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(stored) = stored else {
            return Ok(None);
        };
        let path = media_path_of(&stored);
        batch.execute(
            "DELETE FROM status_recipients WHERE status_id = ?1",
            params![id],
        )?;
        batch.execute(
            "DELETE FROM status_viewers WHERE status_id = ?1",
            params![id],
        )?;
        batch.execute(
            "DELETE FROM statuses WHERE sender = ?1 AND id = ?2",
            params![me, id],
        )?;
        batch.commit()?;
        Ok(path)
    }

    /// Records that `viewer` saw our status `id` at `at`, keeping the newest
    /// time. Only a live row of ours counts; anything else reports false.
    pub fn record_status_viewer(
        &self,
        me: &str,
        id: &str,
        viewer: &str,
        at: i64,
        now: i64,
    ) -> Result<bool> {
        Ok(self.connection.execute(
            "INSERT INTO status_viewers (status_id, viewer, viewed_at)
             SELECT ?2, ?3, ?4
             WHERE EXISTS (SELECT 1 FROM statuses
                           WHERE sender = ?1 AND id = ?2 AND expires_at > ?5)
             ON CONFLICT(status_id, viewer) DO UPDATE SET
                viewed_at = MAX(status_viewers.viewed_at, excluded.viewed_at)
             WHERE excluded.viewed_at > status_viewers.viewed_at",
            params![me, id, viewer, at, now],
        )? > 0)
    }

    /// Every status still live at `now`, oldest first.
    pub fn statuses(&self, now: i64) -> Result<Vec<Status>> {
        let mut statement = self.connection.prepare(&format!(
            "SELECT {STATUS_COLUMNS} FROM statuses
             WHERE expires_at > ?1 ORDER BY timestamp ASC, id ASC"
        ))?;
        let rows = statement.query_map(params![now], row_to_status)?;
        rows.collect()
    }

    /// One status, whether or not its time is over.
    pub fn status(&self, sender: &str, id: &str) -> Result<Option<Status>> {
        self.connection
            .query_row(
                &format!("SELECT {STATUS_COLUMNS} FROM statuses WHERE sender = ?1 AND id = ?2"),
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
        let batch = Batch::begin(&self.connection)?;
        let paths = {
            let mut statement = batch.prepare(
                "SELECT json_extract(content, '$.media.path') FROM statuses
                 WHERE expires_at <= ?1 AND json_valid(content)
                   AND json_extract(content, '$.media.path') IS NOT NULL",
            )?;
            statement
                .query_map(params![now], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .map(PathBuf::from)
                .collect::<Vec<_>>()
        };
        batch.execute(
            "DELETE FROM status_recipients WHERE status_id IN
                 (SELECT id FROM statuses WHERE expires_at <= ?1)",
            params![now],
        )?;
        batch.execute(
            "DELETE FROM status_viewers WHERE status_id IN
                 (SELECT id FROM statuses WHERE expires_at <= ?1)",
            params![now],
        )?;
        batch.execute("DELETE FROM statuses WHERE expires_at <= ?1", params![now])?;
        batch.commit()?;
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

/// Moves one person's recipient and viewer rows from their privacy id to
/// their phone number, inside the caller's transaction: recipients dedupe
/// on the primary key, and a viewer seen under both forms keeps the newest
/// view. Returns whether anything moved.
pub(super) fn move_lid(transaction: &Batch<'_>, from: &str, to: &str) -> Result<bool> {
    let recipients = transaction.execute(
        "INSERT OR IGNORE INTO status_recipients (status_id, recipient)
         SELECT status_id, ?2 FROM status_recipients WHERE recipient = ?1",
        params![from, to],
    )?;
    transaction.execute(
        "DELETE FROM status_recipients WHERE recipient = ?1",
        params![from],
    )?;
    let viewers = transaction.execute(
        "INSERT INTO status_viewers (status_id, viewer, viewed_at)
         SELECT status_id, ?2, viewed_at FROM status_viewers WHERE viewer = ?1
         ON CONFLICT(status_id, viewer) DO UPDATE SET
            viewed_at = MAX(status_viewers.viewed_at, excluded.viewed_at)
         WHERE excluded.viewed_at > status_viewers.viewed_at",
        params![from, to],
    )?;
    transaction.execute(
        "DELETE FROM status_viewers WHERE viewer = ?1",
        params![from],
    )?;
    Ok(recipients > 0 || viewers > 0)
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
            background_argb: None,
            font: None,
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

    const ME: &str = "15550001111@s.whatsapp.net";

    fn own_status(id: &str, at: i64) -> Status {
        let mut row = status(ME, id, at, true);
        row.background_argb = Some(0xff1e6e4f);
        row.font = Some(6);
        row
    }

    #[test]
    fn a_published_status_and_its_audience_survive_a_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("archive.db");
        {
            let archive = Archive::open_with_key(&path, &[9; 32]).unwrap();
            archive
                .insert_published_status(
                    &own_status("mine", 100),
                    None,
                    &["b@s.whatsapp.net".into(), "a@lid".into()],
                )
                .unwrap();
            assert!(
                archive
                    .record_status_viewer(ME, "mine", "b@s.whatsapp.net", 300, 400)
                    .unwrap()
            );
            assert!(
                archive
                    .record_status_viewer(ME, "mine", "a@lid", 200, 400)
                    .unwrap()
            );
        }
        let archive = Archive::open_with_key(&path, &[9; 32]).unwrap();
        let mine = archive.my_statuses(ME, 400).unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].status.background_argb, Some(0xff1e6e4f));
        assert_eq!(mine[0].status.font, Some(6));
        assert_eq!(mine[0].recipients, ["a@lid", "b@s.whatsapp.net"]);
        assert_eq!(
            mine[0].viewers,
            [
                crate::model::StatusViewer {
                    id: "a@lid".into(),
                    viewed_at: 200,
                },
                crate::model::StatusViewer {
                    id: "b@s.whatsapp.net".into(),
                    viewed_at: 300,
                },
            ]
        );
        // Received rows are still read the same way, without the styling.
        archive
            .insert_status(&status("a@s.whatsapp.net", "theirs", 100, false), None)
            .unwrap();
        let theirs = archive
            .status("a@s.whatsapp.net", "theirs")
            .unwrap()
            .unwrap();
        assert_eq!(theirs.background_argb, None);
    }

    #[test]
    fn a_viewer_time_only_moves_forward_and_only_for_live_own_rows() {
        let archive = Archive::in_memory().unwrap();
        let row = own_status("mine", 100);
        archive
            .insert_published_status(&row, None, &["a@s.whatsapp.net".into()])
            .unwrap();
        assert!(
            archive
                .record_status_viewer(ME, "mine", "a@s.whatsapp.net", 500, 600)
                .unwrap()
        );
        assert!(
            !archive
                .record_status_viewer(ME, "mine", "a@s.whatsapp.net", 400, 600)
                .unwrap(),
            "an older retry changes no row"
        );
        assert!(
            !archive
                .record_status_viewer(ME, "mine", "a@s.whatsapp.net", 500, 600)
                .unwrap(),
            "nor does an equal one"
        );
        let mine = archive.my_statuses(ME, 600).unwrap();
        assert_eq!(mine[0].viewers[0].viewed_at, 500, "the newest time stands");
        // Another sender's row and an expired own row take no viewer.
        assert!(
            !archive
                .record_status_viewer("other@s.whatsapp.net", "mine", "a@s.whatsapp.net", 700, 600)
                .unwrap()
        );
        assert!(
            !archive
                .record_status_viewer(ME, "mine", "a@s.whatsapp.net", 700, row.expires_at)
                .unwrap()
        );
        assert!(
            !archive
                .record_status_viewer(ME, "gone", "a@s.whatsapp.net", 700, 600)
                .unwrap()
        );
    }

    #[test]
    fn deleting_an_own_status_removes_its_side_rows_and_returns_the_file() {
        let archive = Archive::in_memory().unwrap();
        let mut row = own_status("photo", 100);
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
        archive
            .insert_published_status(&row, Some(b"raw"), &["a@s.whatsapp.net".into()])
            .unwrap();
        archive
            .record_status_viewer(ME, "photo", "a@s.whatsapp.net", 200, 300)
            .unwrap();
        assert_eq!(
            archive.delete_my_status(ME, "photo").unwrap(),
            Some(path.clone())
        );
        assert!(archive.my_statuses(ME, 300).unwrap().is_empty());
        assert!(archive.status_recipients("photo").unwrap().is_empty());
        let viewers: i64 = archive
            .connection
            .query_row("SELECT COUNT(*) FROM status_viewers", [], |row| row.get(0))
            .unwrap();
        assert_eq!(viewers, 0);
        assert_eq!(archive.delete_my_status(ME, "photo").unwrap(), None);
        assert_eq!(
            archive
                .delete_my_status("other@s.whatsapp.net", "photo")
                .unwrap(),
            None
        );
    }

    #[test]
    fn purging_expired_statuses_removes_their_recipients_and_viewers() {
        let archive = Archive::in_memory().unwrap();
        let row = own_status("mine", 100);
        archive
            .insert_published_status(&row, None, &["a@s.whatsapp.net".into()])
            .unwrap();
        archive
            .record_status_viewer(ME, "mine", "a@s.whatsapp.net", 200, 300)
            .unwrap();
        let removed = archive.purge_expired_statuses(row.expires_at).unwrap();
        assert!(removed.is_empty(), "text has no cached file");
        assert!(archive.my_statuses(ME, 300).unwrap().is_empty());
        assert!(archive.status_recipients("mine").unwrap().is_empty());
        let viewers: i64 = archive
            .connection
            .query_row("SELECT COUNT(*) FROM status_viewers", [], |row| row.get(0))
            .unwrap();
        assert_eq!(viewers, 0);
    }

    #[test]
    fn an_older_statuses_table_gains_the_styling_columns() {
        use rusqlite::Connection;
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE statuses (
                     sender TEXT NOT NULL, id TEXT NOT NULL, sender_name TEXT,
                     timestamp INTEGER NOT NULL, expires_at INTEGER NOT NULL,
                     content TEXT NOT NULL, raw BLOB, thumbnail BLOB,
                     seen INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (sender, id));
                 CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
            )
            .unwrap();
        let archive = Archive::prepare(connection).unwrap();
        let mut row = status("a@s.whatsapp.net", "styled", 100, false);
        row.background_argb = Some(0xff000000);
        row.font = Some(2);
        archive.insert_status(&row, Some(b"raw")).unwrap();
        let stored = archive
            .status("a@s.whatsapp.net", "styled")
            .unwrap()
            .unwrap();
        assert_eq!(stored.background_argb, Some(0xff000000));
        assert_eq!(stored.font, Some(2));
    }

    #[test]
    fn a_lid_mapping_rewrites_status_audiences_viewers_and_privacy_pairs() {
        let archive = Archive::in_memory().unwrap();
        let lid = "167650256810092@lid";
        let phone = "4917663430455@s.whatsapp.net";
        let other = "15550009999@s.whatsapp.net";
        archive
            .insert_published_status(
                &own_status("mine", 100),
                None,
                &[lid.into(), phone.into(), other.into()],
            )
            .unwrap();
        archive
            .record_status_viewer(ME, "mine", lid, 350, 400)
            .unwrap();
        archive
            .record_status_viewer(ME, "mine", phone, 300, 400)
            .unwrap();
        archive
            .apply_phone_status_privacy(
                Some((
                    0,
                    vec![
                        (lid.into(), lid.into()),
                        (phone.into(), phone.into()),
                        (other.into(), other.into()),
                    ],
                )),
                1_000,
            )
            .unwrap();
        archive
            .queue_status_privacy(1, &[(lid.into(), lid.into())], 2_000)
            .unwrap();
        assert!(archive.put_lid("167650256810092", "4917663430455").unwrap());
        let mine = archive.my_statuses(ME, 400).unwrap();
        assert_eq!(mine[0].recipients, [other, phone], "recipients deduped");
        assert_eq!(mine[0].viewers.len(), 1, "one viewer under both forms");
        assert_eq!(mine[0].viewers[0].id, phone);
        assert_eq!(mine[0].viewers[0].viewed_at, 350, "the newest view stands");
        assert_eq!(
            archive.status_privacy_observed().unwrap(),
            Some((
                0,
                vec![(phone.into(), lid.into()), (other.into(), other.into())]
            )),
            "canonical rewritten, the phone's own JID string kept, deduped"
        );
        assert_eq!(
            archive.pending_status_privacy().unwrap(),
            Some((1, vec![(phone.into(), lid.into())], 2_000))
        );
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

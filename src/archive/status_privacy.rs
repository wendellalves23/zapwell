//! The account's status audience setting, kept in step with the phone.
//!
//! WhatsApp stores one `status_privacy` app-state value (RegularHigh). A
//! value from the phone replaces the observed one, with a change queued here
//! replayed on top until the phone accepts it, exactly as favorites do. A
//! user id is kept twice: the canonical archive id the interface uses, and
//! the JID form the phone named, which goes back to it unchanged.

use std::collections::HashSet;

use rusqlite::OptionalExtension;

use super::{Archive, Batch, Result, params};
use crate::model::{StatusPrivacy, StatusPrivacyMode};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS status_privacy_observed (
    mode INTEGER NOT NULL,
    users TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS status_privacy_pending (
    mode INTEGER NOT NULL,
    users TEXT NOT NULL,
    queued_at INTEGER NOT NULL
);
";

const SYNCED_AT: &str = "status_privacy_synced_at";

type StoredUsers = Vec<(String, String)>;

fn encode_users(users: &[(String, String)]) -> Result<String> {
    let mut deduped: Vec<(String, String)> = Vec::new();
    let mut seen = HashSet::new();
    for (canonical, jid) in users {
        if seen.insert(canonical.as_str()) {
            deduped.push((canonical.clone(), jid.clone()));
        }
    }
    serde_json::to_string(&deduped)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
}

fn decode_users(stored: &str) -> Result<StoredUsers> {
    serde_json::from_str(stored).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            stored.len(),
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn to_privacy(mode: i64, users: &[(String, String)]) -> StatusPrivacy {
    let mut canonical: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for (id, _) in users {
        if seen.insert(id.as_str()) {
            canonical.push(id.clone());
        }
    }
    StatusPrivacy {
        mode: StatusPrivacyMode::from_wire_value(mode),
        users: canonical,
    }
}

/// Rewrites one person's canonical id in the observed and pending user
/// pairs from `from` to `to`, keeping the phone's own JID string for them
/// and collapsing anyone named both ways to a single pair. Returns whether
/// anything moved.
pub(super) fn move_lid(transaction: &Batch<'_>, from: &str, to: &str) -> Result<bool> {
    let mut moved = false;
    let rewrite = |stored: &str| -> Result<Option<String>> {
        let pairs = decode_users(stored)?;
        let rewritten: StoredUsers = pairs
            .iter()
            .map(|(canonical, jid)| {
                if canonical == from {
                    (to.to_owned(), jid.clone())
                } else {
                    (canonical.clone(), jid.clone())
                }
            })
            .collect();
        if rewritten == pairs {
            return Ok(None);
        }
        Ok(Some(encode_users(&rewritten)?))
    };
    let observed: Option<(i64, String)> = transaction
        .query_row(
            "SELECT mode, users FROM status_privacy_observed LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((mode, users)) = observed
        && let Some(rewritten) = rewrite(&users)?
    {
        transaction.execute(
            "UPDATE status_privacy_observed SET users = ?1 WHERE mode = ?2",
            params![rewritten, mode],
        )?;
        moved = true;
    }
    let pending: Option<(i64, String, i64)> = transaction
        .query_row(
            "SELECT mode, users, queued_at FROM status_privacy_pending LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    if let Some((mode, users, queued_at)) = pending
        && let Some(rewritten) = rewrite(&users)?
    {
        transaction.execute(
            "UPDATE status_privacy_pending SET users = ?1 WHERE mode = ?2 AND queued_at = ?3",
            params![rewritten, mode, queued_at],
        )?;
        moved = true;
    }
    Ok(moved)
}

impl Archive {
    /// When the newest status privacy applied here was made (milliseconds),
    /// or `None` while the phone's setting is still unknown. A synced-empty
    /// phone value is recorded as 0.
    pub fn status_privacy_synced_at(&self) -> Result<Option<i64>> {
        Ok(self.meta(SYNCED_AT)?.and_then(|value| value.parse().ok()))
    }

    /// The phone's last known setting as stored: its protocol mode and the
    /// `(canonical, phone JID)` pairs it names.
    pub fn status_privacy_observed(&self) -> Result<Option<(i32, StoredUsers)>> {
        let row = self
            .connection
            .query_row(
                "SELECT mode, users FROM status_privacy_observed LIMIT 1",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        match row {
            Some((mode, users)) => Ok(Some((
                i32::try_from(mode).unwrap_or(i32::MAX),
                decode_users(&users)?,
            ))),
            None => Ok(None),
        }
    }

    /// The change made here still waiting for the phone: its protocol mode,
    /// its users and when it was queued (milliseconds).
    pub fn pending_status_privacy(&self) -> Result<Option<(i32, StoredUsers, i64)>> {
        let row = self
            .connection
            .query_row(
                "SELECT mode, users, queued_at FROM status_privacy_pending LIMIT 1",
                [],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()?;
        match row {
            Some((mode, users, queued_at)) => Ok(Some((
                i32::try_from(mode).unwrap_or(i32::MAX),
                decode_users(&users)?,
                queued_at,
            ))),
            None => Ok(None),
        }
    }

    /// The setting in force here: a queued change of ours on top of the
    /// phone's observed one.
    pub fn effective_status_privacy(&self) -> Result<Option<StatusPrivacy>> {
        if let Some((mode, users, _)) = self.pending_status_privacy()? {
            return Ok(Some(to_privacy(i64::from(mode), &users)));
        }
        Ok(self
            .status_privacy_observed()?
            .map(|(mode, users)| to_privacy(i64::from(mode), &users)))
    }

    /// Takes the phone's setting made at `at` (milliseconds), then returns
    /// the effective one with any queued change of ours replayed on top.
    /// An older update than the newest applied returns `None` and changes
    /// nothing. A `None` value records that the phone sent no setting.
    pub fn apply_phone_status_privacy(
        &self,
        value: Option<(i32, StoredUsers)>,
        at: i64,
    ) -> Result<Option<StatusPrivacy>> {
        if self
            .status_privacy_synced_at()?
            .is_some_and(|synced| at < synced)
        {
            return Ok(None);
        }
        let batch = Batch::begin(&self.connection)?;
        if let Some((mode, users)) = &value {
            batch.execute("DELETE FROM status_privacy_observed", [])?;
            batch.execute(
                "INSERT INTO status_privacy_observed (mode, users) VALUES (?1, ?2)",
                params![i64::from(*mode), encode_users(users)?],
            )?;
        }
        self.set_meta(SYNCED_AT, &at.to_string())?;
        let effective = self.effective_status_privacy()?;
        batch.commit()?;
        Ok(effective)
    }

    /// Queues a setting made here at `at` (milliseconds), replacing any
    /// earlier queued one: the value is whole, so only the newest waits.
    pub fn queue_status_privacy(
        &self,
        mode: i32,
        users: &[(String, String)],
        at: i64,
    ) -> Result<()> {
        let batch = Batch::begin(&self.connection)?;
        batch.execute("DELETE FROM status_privacy_pending", [])?;
        batch.execute(
            "INSERT INTO status_privacy_pending (mode, users, queued_at)
             VALUES (?1, ?2, ?3)",
            params![i64::from(mode), encode_users(users)?, at],
        )?;
        batch.commit()
    }

    /// The phone accepted the queued change made through `through`, recorded
    /// at `at` (milliseconds). The accepted value becomes the observed one,
    /// so it stands on its own once it stops being pending. A change queued
    /// later stays pending.
    pub fn status_privacy_sent(&self, through: i64, at: i64) -> Result<()> {
        let batch = Batch::begin(&self.connection)?;
        if let Some((mode, users, queued_at)) = self.pending_status_privacy()?
            && queued_at <= through
        {
            batch.execute("DELETE FROM status_privacy_observed", [])?;
            batch.execute(
                "INSERT INTO status_privacy_observed (mode, users) VALUES (?1, ?2)",
                params![i64::from(mode), encode_users(&users)?],
            )?;
        }
        batch.execute(
            "DELETE FROM status_privacy_pending WHERE queued_at <= ?1",
            params![through],
        )?;
        let at = self
            .status_privacy_synced_at()?
            .map_or(at, |synced| synced.max(at));
        self.set_meta(SYNCED_AT, &at.to_string())?;
        batch.commit()
    }

    /// Records that the phone has no status privacy setting, so a queued
    /// change of ours may go out. An already known setting is left alone.
    pub fn mark_status_privacy_synced_empty(&self) -> Result<()> {
        if self.status_privacy_synced_at()?.is_some() {
            return Ok(());
        }
        self.set_meta(SYNCED_AT, "0")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::StatusPrivacyMode;

    fn pair(canonical: &str, jid: &str) -> (String, String) {
        (canonical.into(), jid.into())
    }

    #[test]
    fn the_phone_setting_is_observed_and_an_older_one_ignored() {
        let archive = Archive::in_memory().unwrap();
        let users = vec![pair("2@s.whatsapp.net", "2@s.whatsapp.net")];
        let effective = archive
            .apply_phone_status_privacy(Some((1, users.clone())), 20)
            .unwrap()
            .expect("newer");
        assert_eq!(effective.mode, StatusPrivacyMode::DenyList);
        assert_eq!(effective.users, ["2@s.whatsapp.net"]);
        assert_eq!(archive.status_privacy_synced_at().unwrap(), Some(20));
        assert_eq!(archive.status_privacy_observed().unwrap(), Some((1, users)));
        assert!(
            archive
                .apply_phone_status_privacy(Some((2, vec![])), 10)
                .unwrap()
                .is_none(),
            "older than the newest applied"
        );
        assert_eq!(archive.status_privacy_observed().unwrap().unwrap().0, 1);
        // An unknown protocol mode is kept, never read as a known audience.
        let effective = archive
            .apply_phone_status_privacy(Some((99, vec![])), 30)
            .unwrap()
            .expect("newer");
        assert_eq!(effective.mode, StatusPrivacyMode::Unsupported);
    }

    #[test]
    fn a_queued_change_replays_on_top_of_the_phone_setting() {
        let archive = Archive::in_memory().unwrap();
        let mine = vec![pair("1@s.whatsapp.net", "123@lid")];
        archive.queue_status_privacy(0, &mine, 5).unwrap();
        assert_eq!(archive.status_privacy_synced_at().unwrap(), None);
        let effective = archive
            .apply_phone_status_privacy(Some((2, vec![])), 10)
            .unwrap()
            .expect("the phone value applies");
        assert_eq!(effective.mode, StatusPrivacyMode::AllowList);
        assert_eq!(effective.users, ["1@s.whatsapp.net"]);
        assert_eq!(
            archive.pending_status_privacy().unwrap(),
            Some((0, mine.clone(), 5))
        );
        // A later queued change is not cleared by sending through the first.
        archive.queue_status_privacy(2, &[], 50).unwrap();
        archive.status_privacy_sent(5, 60).unwrap();
        assert_eq!(
            archive.pending_status_privacy().unwrap(),
            Some((2, vec![], 50)),
            "queued after the send it replaces"
        );
        archive.status_privacy_sent(50, 70).unwrap();
        assert!(archive.pending_status_privacy().unwrap().is_none());
        let effective = archive
            .effective_status_privacy()
            .unwrap()
            .expect("observed");
        assert_eq!(effective.mode, StatusPrivacyMode::Contacts);
    }

    #[test]
    fn a_phone_without_a_setting_lets_a_queued_change_stand() {
        let archive = Archive::in_memory().unwrap();
        archive.mark_status_privacy_synced_empty().unwrap();
        assert_eq!(archive.status_privacy_synced_at().unwrap(), Some(0));
        assert!(archive.effective_status_privacy().unwrap().is_none());
        archive
            .queue_status_privacy(0, &[pair("1@s.whatsapp.net", "1@s.whatsapp.net")], 3)
            .unwrap();
        let effective = archive.effective_status_privacy().unwrap().expect("queued");
        assert_eq!(effective.users, ["1@s.whatsapp.net"]);
        archive.mark_status_privacy_synced_empty().unwrap();
        assert_eq!(archive.status_privacy_synced_at().unwrap(), Some(0));
    }

    #[test]
    fn an_accepted_change_becomes_the_observed_setting() {
        let archive = Archive::in_memory().unwrap();
        archive
            .apply_phone_status_privacy(Some((2, vec![])), 10)
            .unwrap();
        let mine = vec![pair("1@s.whatsapp.net", "1@s.whatsapp.net")];
        archive.queue_status_privacy(0, &mine, 42).unwrap();
        // Before the send completes the pending value differs from Contacts.
        assert_eq!(
            archive.effective_status_privacy().unwrap().unwrap().mode,
            StatusPrivacyMode::AllowList
        );
        archive.status_privacy_sent(42, 50).unwrap();
        assert!(archive.pending_status_privacy().unwrap().is_none());
        assert_eq!(
            archive.status_privacy_observed().unwrap(),
            Some((0, mine.clone())),
            "the accepted value folds into observed"
        );
        let effective = archive
            .effective_status_privacy()
            .unwrap()
            .expect("observed");
        assert_eq!(effective.mode, StatusPrivacyMode::AllowList);
        assert_eq!(effective.users, ["1@s.whatsapp.net"]);
        assert_eq!(archive.status_privacy_synced_at().unwrap(), Some(50));
    }

    #[test]
    fn duplicate_users_are_kept_once() {
        let archive = Archive::in_memory().unwrap();
        let users = vec![
            pair("1@s.whatsapp.net", "1@s.whatsapp.net"),
            pair("1@s.whatsapp.net", "123@lid"),
        ];
        archive
            .apply_phone_status_privacy(Some((0, users)), 1)
            .unwrap();
        assert_eq!(
            archive.status_privacy_observed().unwrap().unwrap().1,
            [pair("1@s.whatsapp.net", "1@s.whatsapp.net")]
        );
    }
}

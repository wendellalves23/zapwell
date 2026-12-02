//! Aggregate counters and own add-ons for channel posts.
//!
//! A channel post is addressed on the wire by a server id. Live counter
//! updates and own add-on readback carry that id before, or without, the
//! archived message body, so counters live outside `messages`, keyed by
//! `(chat, server_id)`. `newsletter_messages` maps them to the message id once
//! the body is known, and a trigger drops both when the body is deleted.
//!
//! Only aggregate reaction counts are kept: channel posts never name the
//! people who reacted here. Poll tallies and our own vote are kept by option
//! hash, the SHA-256 of the option string exactly as the post carries it.
//!
//! The two JSON columns are plain serde JSON. Reactions are
//! `[{"code":"👍","count":3}]`; vote tallies are `[["<64 lowercase hex>",3]]`;
//! our own selection is `["<64 lowercase hex>"]`, with `[]` meaning a vote
//! that was removed and SQL NULL meaning no vote is known. Hex keeps the
//! encoding readable and needs no dependency beyond the JSON crate the
//! archive already uses.

use std::collections::HashSet;

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde::{Deserialize, Serialize};

use super::{Archive, Batch, Result};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS newsletter_messages (
    chat TEXT NOT NULL,
    id TEXT NOT NULL,
    server_id INTEGER NOT NULL,
    PRIMARY KEY (chat, id)
);
CREATE UNIQUE INDEX IF NOT EXISTS newsletter_messages_by_server
    ON newsletter_messages (chat, server_id);
CREATE TABLE IF NOT EXISTS newsletter_updates (
    chat TEXT NOT NULL,
    server_id INTEGER NOT NULL,
    reactions TEXT NOT NULL DEFAULT '[]',
    votes TEXT NOT NULL DEFAULT '[]',
    own_reaction TEXT,
    own_reaction_at INTEGER,
    own_votes TEXT,
    own_votes_at INTEGER,
    updated INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (chat, server_id)
);
CREATE INDEX IF NOT EXISTS newsletter_updates_by_time
    ON newsletter_updates (chat, updated);
CREATE TRIGGER IF NOT EXISTS delete_newsletter_counters AFTER DELETE ON messages BEGIN
    DELETE FROM newsletter_updates
     WHERE chat = OLD.chat
       AND server_id IN (SELECT server_id FROM newsletter_messages
                         WHERE chat = OLD.chat AND id = OLD.id);
    DELETE FROM newsletter_messages WHERE chat = OLD.chat AND id = OLD.id;
END;
";

/// One reaction code's aggregate count on a channel post.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelReactionCount {
    pub code: String,
    pub count: u64,
}

/// Everything the archive knows about one channel post, by server id.
///
/// `reactions` and `votes` may be empty because the post genuinely has none,
/// or because no live update or backfill has reached it yet. `own_reaction`
/// and `own_votes` are this account's own readback: `own_votes` is `Some([])`
/// for a vote the server says was removed, and `None` when there is no vote.
#[derive(Clone, PartialEq, Eq)]
pub struct ChannelPostState {
    pub server_id: u64,
    pub reactions: Vec<ChannelReactionCount>,
    pub votes: Vec<([u8; 32], u64)>,
    pub own_reaction: Option<String>,
    pub own_votes: Option<Vec<[u8; 32]>>,
}

/// Redacted on purpose: a channel post's reaction codes, vote hashes and own
/// selections are content, so diagnostics see the server id and the counter
/// values alone.
impl std::fmt::Debug for ChannelPostState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let reaction_counts: Vec<u64> = self
            .reactions
            .iter()
            .map(|reaction| reaction.count)
            .collect();
        let vote_counts: Vec<u64> = self.votes.iter().map(|(_, count)| *count).collect();
        f.debug_struct("ChannelPostState")
            .field("server_id", &self.server_id)
            .field("reaction_counts", &reaction_counts)
            .field("vote_counts", &vote_counts)
            .finish()
    }
}

/// Where a counter write came from, which decides whether it may replace a
/// row already stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CountsSource {
    /// A live update. It is the newest word and replaces the stored counters
    /// even when they were read from history.
    Live,
    /// A history page or backfill. It only fills a counter row whose counters
    /// are still unknown, so a live update is never undone.
    History,
}

/// How far a channel's server-id backfill has gone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Backfill {
    /// Every archived message has been offered to the backfill.
    Complete,
    /// The next phone page ends before this server id.
    Before { server_id: u64 },
}

impl Archive {
    /// Maps an archived message to its channel server id.
    ///
    /// The message must be present: a mapping whose body is already gone
    /// would outlive the trigger that normally removes it. A server id already
    /// mapped to another message in this chat moves to `id`, so the unique
    /// `(chat, server_id)` index never fails. Returns false for a missing
    /// message or a server id the archive cannot hold.
    pub fn set_newsletter_id(&self, chat: &str, id: &str, server_id: u64) -> Result<bool> {
        let Some(server_id) = stored_server_id(server_id) else {
            return Ok(false);
        };
        let changed = self.connection.execute(
            "INSERT OR REPLACE INTO newsletter_messages (chat, id, server_id)
             SELECT ?1, ?2, ?3 FROM messages WHERE chat = ?1 AND id = ?2",
            params![chat, id, server_id],
        )?;
        Ok(changed > 0)
    }

    /// The server id of an archived channel message, when it is known.
    pub fn newsletter_id(&self, chat: &str, id: &str) -> Result<Option<u64>> {
        self.connection
            .query_row(
                "SELECT server_id FROM newsletter_messages WHERE chat = ?1 AND id = ?2",
                params![chat, id],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map(|server_id| server_id.and_then(|server_id| u64::try_from(server_id).ok()))
    }

    /// The archived message a server id is mapped to, when it is known.
    pub fn newsletter_id_for_server(&self, chat: &str, server_id: u64) -> Result<Option<String>> {
        let Some(server_id) = stored_server_id(server_id) else {
            return Ok(None);
        };
        self.connection
            .query_row(
                "SELECT id FROM newsletter_messages WHERE chat = ?1 AND server_id = ?2",
                params![chat, server_id],
                |row| row.get(0),
            )
            .optional()
    }

    /// Counters and own add-ons of one channel post, by server id. A post
    /// whose counters have not arrived yet has no row.
    pub fn newsletter_state(&self, chat: &str, server_id: u64) -> Result<Option<ChannelPostState>> {
        let Some(server_id) = stored_server_id(server_id) else {
            return Ok(None);
        };
        self.connection
            .query_row(
                "SELECT reactions, votes, own_reaction, own_votes
                 FROM newsletter_updates WHERE chat = ?1 AND server_id = ?2",
                params![chat, server_id],
                |row| {
                    let reactions: String = row.get(0)?;
                    let votes: String = row.get(1)?;
                    let own_reaction: Option<String> = row.get(2)?;
                    let own_votes: Option<String> = row.get(3)?;
                    Ok(ChannelPostState {
                        server_id: server_id as u64,
                        reactions: decode_reactions(&reactions),
                        votes: decode_votes(&votes),
                        own_reaction,
                        own_votes: own_votes.map(|votes| decode_hashes(&votes)),
                    })
                },
            )
            .optional()
    }

    /// Stores the aggregate counters of one channel post.
    ///
    /// A live update replaces what is stored and reports true only when the
    /// counters changed, so one notification yields one message update. A
    /// history write only fills a row whose counters were still unknown (an
    /// own add-on row waiting for its body, or no row at all), and never
    /// replaces live counters. `at` is Unix seconds, used only to age out
    /// counters that never found a message.
    pub fn save_newsletter_counts(
        &self,
        chat: &str,
        server_id: u64,
        source: CountsSource,
        reactions: &[ChannelReactionCount],
        votes: &[([u8; 32], u64)],
        at: i64,
    ) -> Result<bool> {
        let Some(server_id) = stored_server_id(server_id) else {
            return Ok(false);
        };
        let reactions = encode_reactions(reactions);
        let votes = encode_votes(votes);
        match source {
            CountsSource::Live => {
                let changed = self.connection.execute(
                    "INSERT INTO newsletter_updates (chat, server_id, reactions, votes, updated)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(chat, server_id) DO UPDATE SET
                        reactions = excluded.reactions,
                        votes = excluded.votes,
                        updated = excluded.updated
                     WHERE newsletter_updates.reactions <> excluded.reactions
                        OR newsletter_updates.votes <> excluded.votes
                        OR newsletter_updates.updated = 0",
                    params![chat, server_id, reactions, votes, at],
                )?;
                Ok(changed > 0)
            }
            CountsSource::History => {
                let inserted = self.connection.execute(
                    "INSERT OR IGNORE INTO newsletter_updates
                        (chat, server_id, reactions, votes, updated)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![chat, server_id, reactions, votes, at],
                )?;
                // A row made only by own add-on readback has no counters yet
                // and is marked with updated = 0. History may fill it, while
                // a live row (updated > 0) stays as it is.
                let filled = self.connection.execute(
                    "UPDATE newsletter_updates SET reactions = ?3, votes = ?4, updated = ?5
                     WHERE chat = ?1 AND server_id = ?2 AND updated = 0",
                    params![chat, server_id, reactions, votes, at],
                )?;
                Ok(inserted > 0 || filled > 0)
            }
        }
    }

    /// Records this account's own reaction on a channel post, `None` for no
    /// reaction. Nothing is written before the server confirms the change.
    pub fn save_own_reaction(
        &self,
        chat: &str,
        server_id: u64,
        reaction: Option<&str>,
        at: i64,
    ) -> Result<bool> {
        let Some(server_id) = stored_server_id(server_id) else {
            return Ok(false);
        };
        let reaction = reaction.filter(|reaction| !reaction.is_empty());
        let changed = self.connection.execute(
            "INSERT INTO newsletter_updates (chat, server_id, own_reaction, own_reaction_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(chat, server_id) DO UPDATE SET
                own_reaction = excluded.own_reaction,
                own_reaction_at = excluded.own_reaction_at",
            params![chat, server_id, reaction, reaction.map(|_| at)],
        )?;
        Ok(changed > 0)
    }

    /// Records this account's own poll selection on a channel post.
    ///
    /// `None` means no selection is known, stored as SQL NULL. `Some([])`
    /// means WhatsApp recorded the vote as removed and is stored as `[]`, not
    /// as absent. Any other slice is the selected option hashes.
    pub fn save_own_votes(
        &self,
        chat: &str,
        server_id: u64,
        votes: Option<&[[u8; 32]]>,
        at: i64,
    ) -> Result<bool> {
        let Some(server_id) = stored_server_id(server_id) else {
            return Ok(false);
        };
        let votes = votes.map(encode_hashes);
        let changed = self.connection.execute(
            "INSERT INTO newsletter_updates (chat, server_id, own_votes, own_votes_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(chat, server_id) DO UPDATE SET
                own_votes = excluded.own_votes,
                own_votes_at = excluded.own_votes_at",
            params![chat, server_id, votes, votes.as_ref().map(|_| at)],
        )?;
        Ok(changed > 0)
    }

    /// Forgets this account's own add-ons on mapped posts newer than the last
    /// one an add-on readback returned.
    ///
    /// Only call this for a non-empty response, with the highest server id it
    /// carried. Rows with no message mapping are left for the body's ingest.
    /// Returns the archived message ids whose add-ons were cleared, in
    /// server-id order, so the caller can announce each changed post once.
    pub fn clear_own_addons_after(&self, chat: &str, server_id: u64) -> Result<Vec<String>> {
        let Some(server_id) = stored_server_id(server_id) else {
            return Ok(Vec::new());
        };
        let batch = Batch::begin(&self.connection)?;
        let ids: Vec<String> = {
            let mut statement = batch.prepare(
                "SELECT m.id FROM newsletter_messages m
                 JOIN newsletter_updates u
                   ON u.chat = m.chat AND u.server_id = m.server_id
                 WHERE u.chat = ?1 AND u.server_id > ?2
                   AND (u.own_reaction IS NOT NULL OR u.own_votes IS NOT NULL)
                 ORDER BY u.server_id, m.id",
            )?;
            let rows = statement.query_map(params![chat, server_id], |row| row.get(0))?;
            rows.collect::<Result<_>>()?
        };
        batch.execute(
            "UPDATE newsletter_updates
             SET own_reaction = NULL, own_reaction_at = NULL,
                 own_votes = NULL, own_votes_at = NULL
             WHERE chat = ?1 AND server_id > ?2
               AND (own_reaction IS NOT NULL OR own_votes IS NOT NULL)
               AND EXISTS (SELECT 1 FROM newsletter_messages m
                           WHERE m.chat = newsletter_updates.chat
                             AND m.server_id = newsletter_updates.server_id)",
            params![chat, server_id],
        )?;
        batch.commit()?;
        Ok(ids)
    }

    /// Forgets this account's own add-ons on mapped posts whose server id is
    /// not in `keep`, for an empty or complete add-on readback.
    ///
    /// `keep` is the whole set of server ids a complete response carried; an
    /// empty slice clears every mapped own add-on for the chat. Non-positive
    /// and over-wide ids are ignored, so they protect nothing. Rows with no
    /// message mapping are left for the body's ingest. Returns the archived
    /// message ids whose add-ons were cleared, in server-id order.
    pub fn clear_own_addons_not_in(&self, chat: &str, keep: &[u64]) -> Result<Vec<String>> {
        let keep: HashSet<i64> = keep
            .iter()
            .filter_map(|server_id| stored_server_id(*server_id))
            .collect();
        let batch = Batch::begin(&self.connection)?;
        let rows: Vec<(String, i64)> = {
            let mut statement = batch.prepare(
                "SELECT m.id, u.server_id FROM newsletter_messages m
                 JOIN newsletter_updates u
                   ON u.chat = m.chat AND u.server_id = m.server_id
                 WHERE u.chat = ?1
                   AND (u.own_reaction IS NOT NULL OR u.own_votes IS NOT NULL)
                 ORDER BY u.server_id, m.id",
            )?;
            let rows = statement.query_map(params![chat], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<Result<_>>()?
        };
        let ids: Vec<String> = rows
            .iter()
            .filter(|(_, server_id)| !keep.contains(server_id))
            .map(|(id, _)| id.clone())
            .collect();
        if ids.is_empty() {
            batch.commit()?;
            return Ok(ids);
        }
        let mut keep: Vec<i64> = keep.into_iter().collect();
        keep.sort_unstable();
        let mut sql = String::from(
            "UPDATE newsletter_updates
             SET own_reaction = NULL, own_reaction_at = NULL,
                 own_votes = NULL, own_votes_at = NULL
             WHERE chat = ?1
               AND (own_reaction IS NOT NULL OR own_votes IS NOT NULL)
               AND EXISTS (SELECT 1 FROM newsletter_messages m
                           WHERE m.chat = newsletter_updates.chat
                             AND m.server_id = newsletter_updates.server_id)",
        );
        if !keep.is_empty() {
            let placeholders = vec!["?"; keep.len()].join(", ");
            sql.push_str(&format!(" AND server_id NOT IN ({placeholders})"));
        }
        let mut values = vec![Value::Text(chat.to_owned())];
        values.extend(keep.into_iter().map(Value::Integer));
        batch.execute(&sql, params_from_iter(values))?;
        batch.commit()?;
        Ok(ids)
    }

    /// Drops counters that never found an archived message and whose newest
    /// counter or add-on is older than `before` (Unix seconds).
    pub fn prune_newsletter_updates(&self, before: i64) -> Result<usize> {
        self.connection.execute(
            "DELETE FROM newsletter_updates
             WHERE NOT EXISTS (SELECT 1 FROM newsletter_messages m
                               WHERE m.chat = newsletter_updates.chat
                                 AND m.server_id = newsletter_updates.server_id)
               AND MAX(updated, COALESCE(own_reaction_at, 0),
                       COALESCE(own_votes_at, 0)) < ?1",
            params![before],
        )
    }

    /// How far this channel's server-id backfill has gone, `None` before it
    /// starts.
    pub fn newsletter_backfill(&self, chat: &str) -> Result<Option<Backfill>> {
        let stored: Option<String> = self
            .connection
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                params![backfill_key(chat)],
                |row| row.get(0),
            )
            .optional()?;
        Ok(stored.and_then(|stored| serde_json::from_str(&stored).ok()))
    }

    /// Remembers how far this channel's server-id backfill has gone, so a
    /// reconnect continues where the last page stopped instead of starting
    /// over.
    pub fn set_newsletter_backfill(&self, chat: &str, backfill: &Backfill) -> Result<()> {
        self.set_meta(
            &backfill_key(chat),
            &serde_json::to_string(backfill).unwrap_or_default(),
        )
    }
}

/// Forgets a chat's backfill cursor, for a chat that was cleared or removed.
pub(super) fn forget_chat(connection: &Connection, chat: &str) -> Result<()> {
    connection.execute(
        "DELETE FROM meta WHERE key = ?1",
        params![backfill_key(chat)],
    )?;
    Ok(())
}

fn backfill_key(chat: &str) -> String {
    format!("newsletter_ids:{chat}")
}

/// The server id as the archive stores it, or `None` for zero and for values
/// wider than SQLite's signed integer. Nothing about the post is logged.
fn stored_server_id(server_id: u64) -> Option<i64> {
    match i64::try_from(server_id) {
        Ok(server_id) if server_id > 0 => Some(server_id),
        _ => {
            log::debug!("ignoring a channel server id outside the archive's range");
            None
        }
    }
}

fn encode_reactions(reactions: &[ChannelReactionCount]) -> String {
    serde_json::to_string(reactions).unwrap_or_else(|_| "[]".into())
}

fn decode_reactions(raw: &str) -> Vec<ChannelReactionCount> {
    serde_json::from_str(raw).unwrap_or_default()
}

fn encode_votes(votes: &[([u8; 32], u64)]) -> String {
    let pairs: Vec<(String, u64)> = votes
        .iter()
        .map(|(hash, count)| (hex_hash(hash), *count))
        .collect();
    serde_json::to_string(&pairs).unwrap_or_else(|_| "[]".into())
}

fn decode_votes(raw: &str) -> Vec<([u8; 32], u64)> {
    let Ok(pairs) = serde_json::from_str::<Vec<(String, u64)>>(raw) else {
        return Vec::new();
    };
    pairs
        .into_iter()
        .filter_map(|(hash, count)| Some((unhex_hash(&hash)?, count)))
        .collect()
}

fn encode_hashes(hashes: &[[u8; 32]]) -> String {
    let values: Vec<String> = hashes.iter().map(hex_hash).collect();
    serde_json::to_string(&values).unwrap_or_else(|_| "[]".into())
}

fn decode_hashes(raw: &str) -> Vec<[u8; 32]> {
    serde_json::from_str::<Vec<String>>(raw)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|hash| unhex_hash(&hash))
        .collect()
}

fn hex_hash(hash: &[u8; 32]) -> String {
    use std::fmt::Write as _;

    let mut text = String::with_capacity(64);
    for byte in hash {
        write!(&mut text, "{byte:02x}").expect("writing to a String");
    }
    text
}

fn unhex_hash(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 {
        return None;
    }
    let mut hash = [0; 32];
    for (index, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(hash)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::tests::message;

    fn archive() -> Archive {
        Archive::in_memory().expect("opens")
    }

    fn channel() -> &'static str {
        "120363000000000001@newsletter"
    }

    fn reactions(count: u64) -> Vec<ChannelReactionCount> {
        vec![ChannelReactionCount {
            code: "👍".into(),
            count,
        }]
    }

    #[test]
    fn mappings_upsert_and_keep_one_message_per_server_id() {
        let archive = archive();
        let chat = channel();
        for id in ["m1", "m2"] {
            archive
                .insert_message(&message(chat, id, 100, false), None)
                .expect("insert");
        }

        assert!(archive.set_newsletter_id(chat, "m1", 7001).expect("map"));
        assert_eq!(
            archive.newsletter_id(chat, "m1").expect("mapping"),
            Some(7001)
        );
        assert_eq!(
            archive
                .newsletter_id_for_server(chat, 7001)
                .expect("reverse mapping")
                .as_deref(),
            Some("m1")
        );

        // Storing the same pair again is harmless.
        assert!(archive.set_newsletter_id(chat, "m1", 7001).expect("map"));

        // A duplicate server id moves to the message that named it last.
        assert!(archive.set_newsletter_id(chat, "m2", 7001).expect("map"));
        assert_eq!(archive.newsletter_id(chat, "m1").expect("mapping"), None);
        assert_eq!(
            archive.newsletter_id(chat, "m2").expect("mapping"),
            Some(7001)
        );
        assert_eq!(
            archive
                .newsletter_id_for_server(chat, 7001)
                .expect("reverse mapping")
                .as_deref(),
            Some("m2")
        );

        // A mapping whose message is gone would have no trigger to remove it.
        assert!(
            !archive
                .set_newsletter_id(chat, "absent", 7002)
                .expect("map")
        );
        assert_eq!(
            archive
                .newsletter_id_for_server(chat, 7002)
                .expect("reverse mapping"),
            None
        );
    }

    #[test]
    fn live_counters_replace_history_and_history_only_fills_unknown_rows() {
        let archive = archive();
        let chat = channel();
        let history = reactions(2);
        let live = reactions(5);
        let history_votes = vec![([1; 32], 2)];
        let live_votes = vec![([1; 32], 4), ([2; 32], 1)];

        assert!(
            archive
                .save_newsletter_counts(
                    chat,
                    7001,
                    CountsSource::History,
                    &history,
                    &history_votes,
                    100
                )
                .expect("history")
        );
        let state = archive
            .newsletter_state(chat, 7001)
            .expect("state")
            .expect("stored");
        assert_eq!(state.reactions, history);
        assert_eq!(state.votes, history_votes);

        assert!(
            archive
                .save_newsletter_counts(chat, 7001, CountsSource::Live, &live, &live_votes, 200)
                .expect("live")
        );
        let state = archive
            .newsletter_state(chat, 7001)
            .expect("state")
            .expect("stored");
        assert_eq!(state.reactions, live);
        assert_eq!(state.votes, live_votes);

        // History arriving after a live update must not undo it.
        assert!(
            !archive
                .save_newsletter_counts(
                    chat,
                    7001,
                    CountsSource::History,
                    &history,
                    &history_votes,
                    300
                )
                .expect("history")
        );
        let state = archive
            .newsletter_state(chat, 7001)
            .expect("state")
            .expect("stored");
        assert_eq!(state.reactions, live);

        // The same live counters again report no change.
        assert!(
            !archive
                .save_newsletter_counts(chat, 7001, CountsSource::Live, &live, &live_votes, 400)
                .expect("live")
        );

        // An own add-on row made before its body has no counters yet; history
        // fills it without erasing the add-on.
        archive
            .save_own_reaction(chat, 7002, Some("❤️"), 150)
            .expect("own reaction");
        assert!(
            archive
                .save_newsletter_counts(
                    chat,
                    7002,
                    CountsSource::History,
                    &history,
                    &history_votes,
                    250
                )
                .expect("history")
        );
        let state = archive
            .newsletter_state(chat, 7002)
            .expect("state")
            .expect("stored");
        assert_eq!(state.reactions, history);
        assert_eq!(state.own_reaction.as_deref(), Some("❤️"));
    }

    #[test]
    fn own_addons_keep_null_empty_and_selected_votes_apart() {
        let archive = archive();
        let chat = channel();
        let selected = [[7; 32], [8; 32]];
        let raw = |archive: &Archive| {
            archive
                .connection
                .query_row(
                    "SELECT own_reaction, own_votes FROM newsletter_updates
                     WHERE chat = ?1 AND server_id = 7001",
                    params![chat],
                    |row| {
                        Ok((
                            row.get::<_, Option<String>>(0)?,
                            row.get::<_, Option<String>>(1)?,
                        ))
                    },
                )
                .expect("row")
        };

        assert!(
            archive
                .save_own_reaction(chat, 7001, Some("👍"), 100)
                .expect("reaction")
        );
        assert_eq!(raw(&archive).0.as_deref(), Some("👍"));
        assert_eq!(
            archive
                .newsletter_state(chat, 7001)
                .expect("state")
                .expect("stored")
                .own_reaction
                .as_deref(),
            Some("👍")
        );

        assert!(
            archive
                .save_own_votes(chat, 7001, Some(&selected), 110)
                .expect("votes")
        );
        assert_eq!(
            archive
                .newsletter_state(chat, 7001)
                .expect("state")
                .expect("stored")
                .own_votes,
            Some(selected.to_vec())
        );

        // A removed vote is dated and stored as [], not as unknown.
        assert!(
            archive
                .save_own_votes(chat, 7001, Some(&[]), 120)
                .expect("votes")
        );
        assert_eq!(raw(&archive).1.as_deref(), Some("[]"));
        assert_eq!(
            archive
                .newsletter_state(chat, 7001)
                .expect("state")
                .expect("stored")
                .own_votes,
            Some(Vec::new())
        );

        // No known selection returns to SQL NULL.
        assert!(
            archive
                .save_own_votes(chat, 7001, None, 130)
                .expect("votes")
        );
        assert_eq!(raw(&archive).1, None);
        assert_eq!(
            archive
                .newsletter_state(chat, 7001)
                .expect("state")
                .expect("stored")
                .own_votes,
            None
        );

        // A removal clears the reaction rather than storing an empty code.
        assert!(
            archive
                .save_own_reaction(chat, 7001, Some(""), 140)
                .expect("reaction")
        );
        assert_eq!(raw(&archive).0, None);
        assert_eq!(
            archive
                .newsletter_state(chat, 7001)
                .expect("state")
                .expect("stored")
                .own_reaction,
            None
        );
    }

    #[test]
    fn deleting_a_message_drops_only_its_mapping_and_counters() {
        let archive = archive();
        let chat = channel();
        for id in ["m1", "m2"] {
            archive
                .insert_message(&message(chat, id, 100, false), None)
                .expect("insert");
        }
        for (id, server_id) in [("m1", 7001), ("m2", 7002)] {
            archive.set_newsletter_id(chat, id, server_id).expect("map");
            archive
                .save_newsletter_counts(
                    chat,
                    server_id,
                    CountsSource::Live,
                    &reactions(1),
                    &[],
                    100,
                )
                .expect("counters");
        }

        assert!(archive.delete_message(chat, "m1").expect("delete"));

        assert_eq!(archive.newsletter_id(chat, "m1").expect("mapping"), None);
        assert_eq!(
            archive
                .newsletter_id_for_server(chat, 7001)
                .expect("reverse mapping"),
            None
        );
        assert_eq!(
            archive.newsletter_state(chat, 7001).expect("state"),
            None,
            "the counters went with the mapping"
        );
        assert_eq!(
            archive.newsletter_id(chat, "m2").expect("mapping"),
            Some(7002)
        );
        assert!(
            archive
                .newsletter_state(chat, 7002)
                .expect("state")
                .is_some(),
            "the other post is untouched"
        );
    }

    #[test]
    fn clearing_own_addons_above_a_readback_window_keeps_lower_and_unmapped_rows() {
        let archive = archive();
        let chat = channel();
        for (id, server_id) in [("m1", 7001), ("m2", 7002), ("m3", 7003)] {
            archive
                .insert_message(&message(chat, id, 100, false), None)
                .expect("insert");
            archive.set_newsletter_id(chat, id, server_id).expect("map");
        }
        archive
            .save_own_reaction(chat, 7001, Some("👍"), 100)
            .expect("reaction");
        archive
            .save_own_reaction(chat, 7002, Some("👍"), 100)
            .expect("reaction");
        archive
            .save_newsletter_counts(chat, 7002, CountsSource::Live, &reactions(1), &[], 120)
            .expect("counters");
        archive
            .save_own_reaction(chat, 7003, Some("👍"), 100)
            .expect("reaction");
        // No message mapping yet: this row waits for its body.
        archive
            .save_own_reaction(chat, 7004, Some("👍"), 100)
            .expect("reaction");

        assert_eq!(
            archive
                .clear_own_addons_after(chat, 7001)
                .expect("clear window"),
            vec!["m2".to_owned(), "m3".to_owned()],
            "only the mapped rows above the window are announced"
        );
        assert_eq!(
            archive
                .clear_own_addons_after(chat, 7001)
                .expect("clear window"),
            Vec::<String>::new(),
            "a second readback finds nothing left to clear"
        );
        assert_eq!(
            archive
                .newsletter_state(chat, 7001)
                .expect("state")
                .expect("stored")
                .own_reaction
                .as_deref(),
            Some("👍")
        );
        let cleared = archive
            .newsletter_state(chat, 7002)
            .expect("state")
            .expect("stored");
        assert_eq!(cleared.own_reaction, None);
        assert_eq!(cleared.reactions, reactions(1), "counters stay");
        assert_eq!(
            archive
                .newsletter_state(chat, 7003)
                .expect("state")
                .expect("stored")
                .own_reaction,
            None
        );
        assert_eq!(
            archive
                .newsletter_state(chat, 7004)
                .expect("state")
                .expect("stored")
                .own_reaction
                .as_deref(),
            Some("👍"),
            "an unmapped row waits for the body's ingest"
        );
    }

    #[test]
    fn an_empty_addon_response_clears_every_mapped_own_addon() {
        let archive = archive();
        let chat = channel();
        for (id, server_id) in [("m1", 7001), ("m2", 7002)] {
            archive
                .insert_message(&message(chat, id, 100, false), None)
                .expect("insert");
            archive.set_newsletter_id(chat, id, server_id).expect("map");
        }
        archive
            .save_own_reaction(chat, 7001, Some("👍"), 100)
            .expect("reaction");
        archive
            .save_own_votes(chat, 7001, Some(&[[1; 32]]), 100)
            .expect("votes");
        archive
            .save_own_reaction(chat, 7002, Some("❤️"), 100)
            .expect("reaction");
        // No message mapping yet: this row waits for its body.
        archive
            .save_own_votes(chat, 7003, Some(&[[2; 32]]), 100)
            .expect("votes");

        assert_eq!(
            archive
                .clear_own_addons_not_in(chat, &[])
                .expect("clear missing add-ons"),
            vec!["m1".to_owned(), "m2".to_owned()],
            "an empty response clears every mapped own add-on"
        );
        let first = archive
            .newsletter_state(chat, 7001)
            .expect("state")
            .expect("stored");
        assert_eq!(first.own_reaction, None);
        assert_eq!(first.own_votes, None);
        assert_eq!(
            archive
                .newsletter_state(chat, 7002)
                .expect("state")
                .expect("stored")
                .own_reaction,
            None
        );
        assert_eq!(
            archive
                .newsletter_state(chat, 7003)
                .expect("state")
                .expect("stored")
                .own_votes,
            Some(vec![[2; 32]]),
            "an unmapped row is neither cleared nor returned"
        );
        assert_eq!(
            archive
                .clear_own_addons_not_in(chat, &[])
                .expect("clear missing add-ons"),
            Vec::<String>::new(),
            "a second response finds nothing left to clear"
        );
    }

    #[test]
    fn a_keep_list_preserves_its_rows_and_clears_the_rest() {
        let archive = archive();
        let chat = channel();
        for (id, server_id) in [("m1", 7001), ("m2", 7002), ("m3", 7003)] {
            archive
                .insert_message(&message(chat, id, 100, false), None)
                .expect("insert");
            archive.set_newsletter_id(chat, id, server_id).expect("map");
            archive
                .save_own_reaction(chat, server_id, Some("👍"), 100)
                .expect("reaction");
        }

        assert_eq!(
            archive
                .clear_own_addons_not_in(chat, &[7002])
                .expect("clear missing add-ons"),
            vec!["m1".to_owned(), "m3".to_owned()]
        );
        assert_eq!(
            archive
                .newsletter_state(chat, 7001)
                .expect("state")
                .expect("stored")
                .own_reaction,
            None
        );
        assert_eq!(
            archive
                .newsletter_state(chat, 7002)
                .expect("state")
                .expect("stored")
                .own_reaction
                .as_deref(),
            Some("👍"),
            "the kept row is untouched"
        );
        assert_eq!(
            archive
                .newsletter_state(chat, 7003)
                .expect("state")
                .expect("stored")
                .own_reaction,
            None
        );
    }

    #[test]
    fn invalid_keep_ids_protect_nothing() {
        let archive = archive();
        let chat = channel();
        for (id, server_id) in [("m1", 7001), ("m2", 7002)] {
            archive
                .insert_message(&message(chat, id, 100, false), None)
                .expect("insert");
            archive.set_newsletter_id(chat, id, server_id).expect("map");
            archive
                .save_own_reaction(chat, server_id, Some("👍"), 100)
                .expect("reaction");
        }

        assert_eq!(
            archive
                .clear_own_addons_not_in(chat, &[0, 7002, i64::MAX as u64 + 1])
                .expect("clear missing add-ons"),
            vec!["m1".to_owned()],
            "only the valid kept id protects its row"
        );
        assert_eq!(
            archive
                .newsletter_state(chat, 7002)
                .expect("state")
                .expect("stored")
                .own_reaction
                .as_deref(),
            Some("👍")
        );
        assert_eq!(
            archive
                .clear_own_addons_not_in(chat, &[0, u64::MAX])
                .expect("clear missing add-ons"),
            vec!["m2".to_owned()],
            "invalid ids protect nothing"
        );
    }

    #[test]
    fn channel_post_state_debug_redacts_content() {
        let state = ChannelPostState {
            server_id: 7001,
            reactions: vec![ChannelReactionCount {
                code: "👍".into(),
                count: 3,
            }],
            votes: vec![([0xab; 32], 2)],
            own_reaction: Some("❤️".into()),
            own_votes: Some(vec![[0xcd; 32]]),
        };

        let debug = format!("{state:?}");
        assert!(debug.contains("7001"), "{debug}");
        assert!(debug.contains("reaction_counts"), "{debug}");
        assert!(debug.contains("vote_counts"), "{debug}");
        assert!(!debug.contains("👍"), "{debug}");
        assert!(!debug.contains("❤️"), "{debug}");
        assert!(!debug.contains(&"ab".repeat(32)), "{debug}");
        assert!(!debug.contains(&"cd".repeat(32)), "{debug}");
        assert!(!debug.contains("own_reaction"), "{debug}");
        assert!(!debug.contains("own_votes"), "{debug}");
    }

    #[test]
    fn pruning_drops_only_old_unmapped_rows() {
        let archive = archive();
        let chat = channel();
        archive
            .insert_message(&message(chat, "m1", 100, false), None)
            .expect("insert");
        archive.set_newsletter_id(chat, "m1", 7001).expect("map");
        // Mapped and old: its post is still archived.
        archive
            .save_newsletter_counts(chat, 7001, CountsSource::Live, &reactions(1), &[], 100)
            .expect("counters");
        // Unmapped and old: no body ever arrived.
        archive
            .save_newsletter_counts(chat, 7002, CountsSource::Live, &reactions(1), &[], 100)
            .expect("counters");
        // Unmapped but recent.
        archive
            .save_newsletter_counts(chat, 7003, CountsSource::Live, &reactions(1), &[], 900)
            .expect("counters");
        // An own add-on awaiting its body, recent and old.
        archive
            .save_own_reaction(chat, 7004, Some("👍"), 900)
            .expect("reaction");
        archive
            .save_own_reaction(chat, 7005, Some("👍"), 100)
            .expect("reaction");

        assert_eq!(
            archive.prune_newsletter_updates(500).expect("prune"),
            2,
            "the old unmapped counter and the old unmapped add-on"
        );
        assert!(
            archive
                .newsletter_state(chat, 7001)
                .expect("state")
                .is_some()
        );
        assert!(
            archive
                .newsletter_state(chat, 7002)
                .expect("state")
                .is_none()
        );
        assert!(
            archive
                .newsletter_state(chat, 7003)
                .expect("state")
                .is_some()
        );
        assert!(
            archive
                .newsletter_state(chat, 7004)
                .expect("state")
                .is_some()
        );
        assert!(
            archive
                .newsletter_state(chat, 7005)
                .expect("state")
                .is_none()
        );
    }

    #[test]
    fn clearing_the_archive_removes_channel_rows() {
        let archive = archive();
        let chat = channel();
        archive
            .insert_message(&message(chat, "m1", 100, false), None)
            .expect("insert");
        archive.set_newsletter_id(chat, "m1", 7001).expect("map");
        archive
            .save_newsletter_counts(chat, 7001, CountsSource::Live, &reactions(1), &[], 100)
            .expect("counters");
        archive
            .save_own_votes(chat, 7001, Some(&[[3; 32]]), 100)
            .expect("votes");
        // An unmapped counter is not reachable from the message trigger.
        archive
            .save_newsletter_counts(chat, 7002, CountsSource::Live, &reactions(1), &[], 100)
            .expect("counters");

        archive.clear().expect("clear");

        let (mappings, updates): (i64, i64) = archive
            .connection
            .query_row(
                "SELECT (SELECT COUNT(*) FROM newsletter_messages),
                        (SELECT COUNT(*) FROM newsletter_updates)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("counts");
        assert_eq!(mappings, 0);
        assert_eq!(updates, 0);
    }

    #[test]
    fn clearing_a_chat_drops_its_channel_rows_and_backfill_cursor() {
        let archive = archive();
        let chat = channel();
        archive.ensure_chat(chat, "Channel").expect("chat");
        archive
            .insert_message(&message(chat, "m1", 100, false), None)
            .expect("insert");
        archive.set_newsletter_id(chat, "m1", 7001).expect("map");
        archive
            .save_newsletter_counts(chat, 7001, CountsSource::Live, &reactions(1), &[], 100)
            .expect("counters");
        archive
            .set_newsletter_backfill(chat, &Backfill::Before { server_id: 7001 })
            .expect("cursor");

        archive.clear_chat(chat).expect("clear");

        assert_eq!(archive.newsletter_id(chat, "m1").expect("mapping"), None);
        assert_eq!(archive.newsletter_state(chat, 7001).expect("state"), None);
        assert_eq!(
            archive.newsletter_backfill(chat).expect("cursor"),
            None,
            "a cleared chat starts its backfill over"
        );
    }

    #[test]
    fn backfill_cursor_survives_reopening() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("archive.db");
        let chat = channel();
        {
            let archive = Archive::open_encrypted_for_test(&path, &[11; 32]).expect("open");
            assert_eq!(archive.newsletter_backfill(chat).expect("cursor"), None);
            archive
                .set_newsletter_backfill(chat, &Backfill::Before { server_id: 777 })
                .expect("cursor");
        }
        {
            let archive = Archive::open_encrypted_for_test(&path, &[11; 32]).expect("reopen");
            assert_eq!(
                archive.newsletter_backfill(chat).expect("cursor"),
                Some(Backfill::Before { server_id: 777 })
            );
            archive
                .set_newsletter_backfill(chat, &Backfill::Complete)
                .expect("cursor");
            // An unreadable cursor restarts the backfill rather than failing
            // the archive.
            archive
                .set_meta(&format!("newsletter_ids:{chat}"), "not json")
                .expect("corrupt cursor");
        }
        let archive = Archive::open_encrypted_for_test(&path, &[11; 32]).expect("reopen");
        assert_eq!(archive.newsletter_backfill(chat).expect("cursor"), None);
    }

    #[test]
    fn an_older_archive_gains_the_channel_tables_without_losing_messages() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("archive.db");
        let chat = channel();
        {
            let connection = Connection::open(&path).expect("plaintext archive");
            connection
                .execute_batch(super::super::SCHEMA)
                .expect("old schema");
            connection
                .execute(
                    "INSERT INTO chats (id, name, kind) VALUES (?1, 'Channel', 'broadcast')",
                    params![chat],
                )
                .expect("chat");
            connection
                .execute(
                    "INSERT INTO messages
                        (chat, id, sender, from_me, timestamp, content, status)
                     VALUES (?1, 'old', ?1, 0, 100, '{\"kind\":\"text\",\"text\":\"kept\"}', 0)",
                    params![chat],
                )
                .expect("message");
        }

        let archive = Archive::open_encrypted_for_test(&path, &[9; 32]).expect("open");

        let stored = archive
            .message(chat, "old")
            .expect("message")
            .expect("kept");
        assert_eq!(stored.content, crate::model::Content::text("kept"));
        assert_eq!(archive.count_messages_for_test().expect("count"), 1);
        let tables: i64 = archive
            .connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'
                   AND name IN ('newsletter_messages', 'newsletter_updates')",
                [],
                |row| row.get(0),
            )
            .expect("tables");
        assert_eq!(tables, 2, "the new tables were added");
        assert_eq!(archive.newsletter_id(chat, "old").expect("mapping"), None);
        assert!(
            archive.newsletter_backfill(chat).expect("cursor").is_none(),
            "an old archive has no channel backfill cursor"
        );
    }

    #[test]
    fn server_ids_outside_the_archive_range_are_refused() {
        let archive = archive();
        let chat = channel();
        archive
            .insert_message(&message(chat, "m1", 100, false), None)
            .expect("insert");

        for invalid in [0, i64::MAX as u64 + 1, u64::MAX] {
            assert!(!archive.set_newsletter_id(chat, "m1", invalid).expect("map"));
            assert_eq!(
                archive
                    .newsletter_id_for_server(chat, invalid)
                    .expect("reverse mapping"),
                None
            );
            assert_eq!(
                archive.newsletter_state(chat, invalid).expect("state"),
                None
            );
            assert!(
                !archive
                    .save_newsletter_counts(
                        chat,
                        invalid,
                        CountsSource::Live,
                        &reactions(1),
                        &[],
                        100
                    )
                    .expect("counters")
            );
            assert!(
                !archive
                    .save_own_reaction(chat, invalid, Some("👍"), 100)
                    .expect("reaction")
            );
            assert!(
                !archive
                    .save_own_votes(chat, invalid, Some(&[[1; 32]]), 100)
                    .expect("votes")
            );
            assert_eq!(
                archive
                    .clear_own_addons_after(chat, invalid)
                    .expect("clear window"),
                Vec::<String>::new()
            );
        }
        assert_eq!(
            archive.newsletter_id(chat, "m1").expect("mapping"),
            None,
            "no invalid id was stored"
        );
    }

    #[test]
    fn vote_hashes_round_trip_as_hex() {
        let archive = archive();
        let chat = channel();
        let hashes = [[0xab; 32], [0x01; 32]];

        archive
            .save_newsletter_counts(
                chat,
                7001,
                CountsSource::Live,
                &[],
                &[(hashes[0], 3), (hashes[1], 1)],
                100,
            )
            .expect("counters");
        archive
            .save_own_votes(chat, 7001, Some(&hashes), 100)
            .expect("votes");

        let state = archive
            .newsletter_state(chat, 7001)
            .expect("state")
            .expect("stored");
        assert_eq!(state.votes, vec![(hashes[0], 3), (hashes[1], 1)]);
        assert_eq!(state.own_votes, Some(hashes.to_vec()));
        let (votes, own_votes): (String, String) = archive
            .connection
            .query_row(
                "SELECT votes, own_votes FROM newsletter_updates
                 WHERE chat = ?1 AND server_id = 7001",
                params![chat],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("row");
        assert!(
            votes.contains(&format!("\"{}\"", "ab".repeat(32))),
            "{votes}"
        );
        assert!(
            own_votes.contains(&format!("\"{}\"", "01".repeat(32))),
            "{own_votes}"
        );
    }
}

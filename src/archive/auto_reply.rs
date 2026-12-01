//! Per-chat auto-reply rules: whether the assistant stays out of a chat,
//! drafts an answer, or sends one, and how long it waits between answers.
//!
//! A rule names a chat, so it lives in the encrypted archive next to the
//! messages it belongs to, never in `settings.json`, and is dropped with the
//! chat.

use super::{Archive, Result, params};
use crate::settings::{ChatAutoReplyMode, ChatAutoReplyRule};
use rusqlite::OptionalExtension as _;

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS ai_auto_reply (
    chat TEXT PRIMARY KEY,
    mode TEXT NOT NULL,
    allow_group INTEGER NOT NULL DEFAULT 0,
    cooldown_secs INTEGER,
    updated_at INTEGER NOT NULL DEFAULT 0
);
";

impl Archive {
    /// Every stored rule, ordered by chat, so the account can restore them at
    /// startup.
    pub fn auto_reply_rules(&self) -> Result<Vec<(String, ChatAutoReplyRule)>> {
        let mut statement = self.connection.prepare(
            "SELECT chat, mode, allow_group, cooldown_secs FROM ai_auto_reply ORDER BY chat",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get(0)?,
                ChatAutoReplyRule {
                    mode: stored_mode(row.get::<_, String>(1)?),
                    allow_group: row.get::<_, i64>(2)? != 0,
                    cooldown_secs: stored_cooldown(row.get(3)?),
                },
            ))
        })?;
        rows.collect()
    }

    /// One chat's rule, when it has one.
    pub fn auto_reply_rule(&self, chat: &str) -> Result<Option<ChatAutoReplyRule>> {
        self.connection
            .query_row(
                "SELECT mode, allow_group, cooldown_secs FROM ai_auto_reply WHERE chat = ?1",
                params![chat],
                |row| {
                    Ok(ChatAutoReplyRule {
                        mode: stored_mode(row.get::<_, String>(0)?),
                        allow_group: row.get::<_, i64>(1)? != 0,
                        cooldown_secs: stored_cooldown(row.get(2)?),
                    })
                },
            )
            .optional()
    }

    /// Stores a chat's rule. `Off` is kept too, so an explicit "never here"
    /// still overrides the panel's own default for that chat.
    pub fn set_auto_reply_rule(&self, chat: &str, rule: &ChatAutoReplyRule, at: i64) -> Result<()> {
        self.connection.execute(
            "INSERT INTO ai_auto_reply (chat, mode, allow_group, cooldown_secs, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(chat) DO UPDATE SET
                mode = excluded.mode,
                allow_group = excluded.allow_group,
                cooldown_secs = excluded.cooldown_secs,
                updated_at = MAX(ai_auto_reply.updated_at, excluded.updated_at)
             WHERE excluded.updated_at >= ai_auto_reply.updated_at",
            params![
                chat,
                rule.mode.id(),
                rule.allow_group,
                rule.cooldown_secs.map(i64::from),
                at
            ],
        )?;
        Ok(())
    }

    /// Drops a chat's rule, so it falls back to the account's own default.
    pub fn clear_auto_reply_rule(&self, chat: &str) -> Result<()> {
        self.connection
            .execute("DELETE FROM ai_auto_reply WHERE chat = ?1", params![chat])?;
        Ok(())
    }
}

/// A stored mode name; an unknown one is read as Off, never as a mode that
/// answers by itself.
fn stored_mode(name: String) -> ChatAutoReplyMode {
    ChatAutoReplyMode::from_id(&name).unwrap_or_default()
}

/// A stored wait, dropping values no rule may carry.
fn stored_cooldown(value: Option<i64>) -> Option<u32> {
    value.and_then(|secs| u32::try_from(secs).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(
        mode: ChatAutoReplyMode,
        allow_group: bool,
        cooldown_secs: Option<u32>,
    ) -> ChatAutoReplyRule {
        ChatAutoReplyRule {
            mode,
            allow_group,
            cooldown_secs,
        }
    }

    #[test]
    fn auto_reply_rules_round_trip_survive_a_restart_and_clear() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("fixture.db");
        let key = [23; 32];
        let first = "1@s.whatsapp.net";
        let second = "2@g.us";
        {
            let archive = Archive::open_with_key(&path, &key).unwrap();
            archive.ensure_chat(first, "A").unwrap();
            archive.ensure_chat(second, "B").unwrap();
            archive
                .set_auto_reply_rule(first, &rule(ChatAutoReplyMode::Draft, false, None), 10)
                .unwrap();
            archive
                .set_auto_reply_rule(
                    second,
                    &rule(ChatAutoReplyMode::AutoSend, true, Some(120)),
                    11,
                )
                .unwrap();
            // The same chat keeps one row, whatever the rule.
            archive
                .set_auto_reply_rule(
                    first,
                    &rule(ChatAutoReplyMode::AutoSend, false, Some(30)),
                    12,
                )
                .unwrap();
        }
        let archive = Archive::open_with_key(&path, &key).unwrap();
        assert_eq!(
            archive.auto_reply_rules().unwrap(),
            vec![
                (
                    first.to_owned(),
                    rule(ChatAutoReplyMode::AutoSend, false, Some(30))
                ),
                (
                    second.to_owned(),
                    rule(ChatAutoReplyMode::AutoSend, true, Some(120))
                ),
            ]
        );
        assert_eq!(
            archive.auto_reply_rule(first).unwrap(),
            Some(rule(ChatAutoReplyMode::AutoSend, false, Some(30)))
        );
        assert_eq!(archive.auto_reply_rule("3@s.whatsapp.net").unwrap(), None);

        // Off is a rule of its own: an explicit "never here" is kept.
        archive
            .set_auto_reply_rule(first, &rule(ChatAutoReplyMode::Off, false, None), 13)
            .unwrap();
        assert_eq!(
            archive.auto_reply_rule(first).unwrap(),
            Some(rule(ChatAutoReplyMode::Off, false, None))
        );
        // An older write, as a replayed sync may send, does not undo it.
        archive
            .set_auto_reply_rule(first, &rule(ChatAutoReplyMode::AutoSend, false, None), 9)
            .unwrap();
        assert_eq!(
            archive.auto_reply_rule(first).unwrap(),
            Some(rule(ChatAutoReplyMode::Off, false, None))
        );

        // Clearing removes only that chat's rule.
        archive.clear_auto_reply_rule(first).unwrap();
        assert_eq!(archive.auto_reply_rule(first).unwrap(), None);
        assert_eq!(
            archive.auto_reply_rule(second).unwrap(),
            Some(rule(ChatAutoReplyMode::AutoSend, true, Some(120)))
        );
    }

    #[test]
    fn clearing_deleting_and_merging_a_chat_carry_its_auto_reply_rule() {
        let archive = Archive::in_memory().unwrap();
        let phone = "1@s.whatsapp.net";
        let lid = "9@lid";
        let other = "2@s.whatsapp.net";
        archive.ensure_chat(phone, "Ada").unwrap();
        archive.ensure_chat(lid, "Ada").unwrap();
        archive.ensure_chat(other, "Bob").unwrap();

        // A phone-number merge keeps the newest of the two copies.
        archive
            .set_auto_reply_rule(phone, &rule(ChatAutoReplyMode::Draft, false, None), 10)
            .unwrap();
        archive
            .set_auto_reply_rule(lid, &rule(ChatAutoReplyMode::AutoSend, true, Some(90)), 20)
            .unwrap();
        archive.put_lid("9", "1").expect("merge");
        assert_eq!(
            archive.auto_reply_rule(phone).unwrap(),
            Some(rule(ChatAutoReplyMode::AutoSend, true, Some(90)))
        );
        assert_eq!(archive.auto_reply_rule(lid).unwrap(), None);

        // Clearing a chat drops its rule with the rest of its rows.
        archive
            .set_auto_reply_rule(other, &rule(ChatAutoReplyMode::Draft, false, None), 30)
            .unwrap();
        archive.clear_chat(other).expect("clear");
        assert_eq!(archive.auto_reply_rule(other).unwrap(), None);

        // Deleting a chat drops it too.
        archive
            .set_auto_reply_rule(other, &rule(ChatAutoReplyMode::Draft, false, None), 31)
            .unwrap();
        archive.delete_chat(other).expect("delete");
        assert_eq!(archive.auto_reply_rule(other).unwrap(), None);

        // Unlinking clears every rule.
        archive
            .set_auto_reply_rule(phone, &rule(ChatAutoReplyMode::AutoSend, false, None), 40)
            .unwrap();
        archive.clear().expect("unlink");
        assert!(archive.auto_reply_rules().unwrap().is_empty());
    }

    #[test]
    fn a_stored_mode_or_wait_that_makes_no_sense_reads_as_harmless() {
        let archive = Archive::in_memory().unwrap();
        let chat = "1@s.whatsapp.net";
        archive.ensure_chat(chat, "Ada").unwrap();
        archive
            .connection
            .execute(
                "INSERT INTO ai_auto_reply (chat, mode, allow_group, cooldown_secs, updated_at)
                 VALUES (?1, 'surpresa', 1, -5, 1)",
                params![chat],
            )
            .unwrap();
        assert_eq!(
            archive.auto_reply_rule(chat).unwrap(),
            Some(ChatAutoReplyRule {
                mode: ChatAutoReplyMode::Off,
                allow_group: true,
                cooldown_secs: None,
            })
        );
    }

    /// The rule the archive hands back is the one the account's guard reads:
    /// a group keeps needing its own opt-in, and a stored cooldown is what
    /// spaces the answers out.
    #[test]
    fn a_stored_rule_drives_the_guard_the_app_uses() {
        use crate::ai::auto_reply::{
            AutoReplyDecision, AutoReplyGuard, AutoReplyInput, SkipReason,
        };
        use std::time::Instant;

        let archive = Archive::in_memory().unwrap();
        let group = "120363000000000000@g.us";
        archive.ensure_chat(group, "Grupo").unwrap();
        archive
            .set_auto_reply_rule(
                group,
                &rule(ChatAutoReplyMode::AutoSend, false, Some(45)),
                10,
            )
            .unwrap();
        let stored = archive.auto_reply_rule(group).unwrap().unwrap();
        assert_eq!(stored.effective_cooldown_secs(), 45);

        let input = |message_id: &'static str, rule: ChatAutoReplyRule| AutoReplyInput {
            chat: group,
            message_id,
            rule,
            account_cooldown_secs: 60,
            paused: false,
            app_locked: false,
            from_me: false,
            age_secs: 1,
            is_syncing: false,
            chat_locked: false,
            chat_archived: false,
            chat_muted: false,
            can_send: true,
            is_group: true,
            max_per_hour: 12,
            mcp_handles_autosend: false,
        };

        let now = Instant::now();
        let mut guard = AutoReplyGuard::new();
        assert_eq!(
            guard.decide(&input("g1", stored), now),
            AutoReplyDecision::Skip(SkipReason::GroupNotAllowed)
        );

        // The opt-in stored later is what lets the guard answer.
        archive
            .set_auto_reply_rule(
                group,
                &rule(ChatAutoReplyMode::AutoSend, true, Some(45)),
                11,
            )
            .unwrap();
        let allowed = archive.auto_reply_rule(group).unwrap().unwrap();
        assert_eq!(
            guard.decide(&input("g2", allowed), now),
            AutoReplyDecision::Send
        );
        // The same message is never answered twice.
        assert_eq!(
            guard.decide(&input("g2", allowed), now),
            AutoReplyDecision::Skip(SkipReason::Duplicate)
        );
    }
}

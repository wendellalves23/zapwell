//! Cached translations of messages, and each chat's translation target.
//!
//! A row is derived content: it is keyed by the message, the target
//! language, and the provider and model that made it, and it is valid only
//! while `source_hash` matches the message's current text. The hash is
//! checked by the caller (the worker recomputes it from the archived
//! message); this store only keeps the rows, drops them with their message
//! (trigger), with their chat (purge), and on unlink (clear). Nothing here
//! leaves the encrypted archive.

use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};

use super::{Archive, Batch, Result, params};
use crate::model::{ChatTranslatePrefs, StoredTranslation};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS message_translations (
    chat TEXT NOT NULL,
    id TEXT NOT NULL,
    target_lang TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    source_lang TEXT NOT NULL,
    source_hash TEXT NOT NULL,
    text TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (chat, id, target_lang, provider, model)
);
CREATE INDEX IF NOT EXISTS message_translations_by_message
    ON message_translations (chat, id);
CREATE TABLE IF NOT EXISTS chat_translation_prefs (
    chat TEXT PRIMARY KEY,
    target_lang TEXT,
    auto_translate INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL DEFAULT 0
);
DROP TRIGGER IF EXISTS message_translations_ad;
CREATE TRIGGER message_translations_ad AFTER DELETE ON messages BEGIN
    DELETE FROM message_translations WHERE chat = OLD.chat AND id = OLD.id;
END;
";

/// The lowercase hex SHA-256 of a message's exact translatable text. A
/// stored translation is valid only while its `source_hash` equals this for
/// the message as it stands now, edited or not.
pub(crate) fn source_hash(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

impl Archive {
    /// One cached translation, by its full key.
    pub fn translation(
        &self,
        chat: &str,
        id: &str,
        target_lang: &str,
        provider: &str,
        model: &str,
    ) -> Result<Option<StoredTranslation>> {
        self.connection
            .query_row(
                "SELECT chat, id, target_lang, provider, model, source_lang, source_hash, text, created_at
                 FROM message_translations
                 WHERE chat = ?1 AND id = ?2 AND target_lang = ?3 AND provider = ?4 AND model = ?5",
                params![chat, id, target_lang, provider, model],
                stored_row,
            )
            .optional()
    }

    /// Every cached translation of `ids` in `chat` made by one provider and
    /// model, for the batch load when a conversation opens. The caller
    /// keeps only the rows whose `source_hash` still matches each message.
    pub fn translations_for(
        &self,
        chat: &str,
        ids: &[String],
        provider: &str,
        model: &str,
    ) -> Result<Vec<StoredTranslation>> {
        let mut stored = Vec::new();
        // One query per id keeps the parameter count bounded however long
        // the page is; a page is a handful of rows.
        for id in ids {
            let mut statement = self.connection.prepare(
                "SELECT chat, id, target_lang, provider, model, source_lang, source_hash, text, created_at
                 FROM message_translations
                 WHERE chat = ?1 AND id = ?2 AND provider = ?3 AND model = ?4
                 ORDER BY target_lang",
            )?;
            let rows = statement.query_map(params![chat, id, provider, model], stored_row)?;
            stored.extend(rows.collect::<Result<Vec<StoredTranslation>>>()?);
        }
        Ok(stored)
    }

    /// Stores one translation, replacing the copy under its key and dropping
    /// every row another provider or model made for the same message, so a
    /// provider switch leaves exactly one generation per target.
    pub fn store_translation(&self, row: &StoredTranslation) -> Result<()> {
        let batch = Batch::begin(&self.connection)?;
        batch.execute(
            "DELETE FROM message_translations
             WHERE chat = ?1 AND id = ?2 AND (provider <> ?3 OR model <> ?4)",
            params![row.chat, row.message, row.provider, row.model],
        )?;
        batch.execute(
            "INSERT INTO message_translations
                 (chat, id, target_lang, provider, model, source_lang, source_hash, text, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(chat, id, target_lang, provider, model) DO UPDATE SET
                 source_lang = excluded.source_lang,
                 source_hash = excluded.source_hash,
                 text = excluded.text,
                 created_at = excluded.created_at",
            params![
                row.chat,
                row.message,
                row.target_lang,
                row.provider,
                row.model,
                row.source_lang,
                row.source_hash,
                row.text,
                row.created_at,
            ],
        )?;
        batch.commit()
    }

    /// Every chat's translation preferences, for the account at startup.
    pub fn chat_translate_prefs_all(&self) -> Result<Vec<ChatTranslatePrefs>> {
        let mut statement = self.connection.prepare(
            "SELECT chat, target_lang, auto_translate, updated_at
             FROM chat_translation_prefs ORDER BY chat",
        )?;
        let rows = statement.query_map([], prefs_row)?;
        rows.collect()
    }

    /// One chat's translation preferences, when it has a row.
    pub fn chat_translate_prefs(&self, chat: &str) -> Result<Option<ChatTranslatePrefs>> {
        self.connection
            .query_row(
                "SELECT chat, target_lang, auto_translate, updated_at
                 FROM chat_translation_prefs WHERE chat = ?1",
                params![chat],
                prefs_row,
            )
            .optional()
    }

    /// Remembers `chat`'s last translation target, leaving its
    /// auto-translate flag untouched. An older write never undoes a newer
    /// one.
    pub fn set_chat_translate_target(
        &self,
        chat: &str,
        target_lang: Option<&str>,
        at: i64,
    ) -> Result<()> {
        self.connection.execute(
            "INSERT INTO chat_translation_prefs (chat, target_lang, auto_translate, updated_at)
             VALUES (?1, ?2, 0, ?3)
             ON CONFLICT(chat) DO UPDATE SET
                 target_lang = excluded.target_lang,
                 updated_at = MAX(chat_translation_prefs.updated_at, excluded.updated_at)
             WHERE excluded.updated_at >= chat_translation_prefs.updated_at",
            params![chat, target_lang, at],
        )?;
        Ok(())
    }
}

fn stored_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredTranslation> {
    Ok(StoredTranslation {
        chat: row.get(0)?,
        message: row.get(1)?,
        target_lang: row.get(2)?,
        provider: row.get(3)?,
        model: row.get(4)?,
        source_lang: row.get(5)?,
        source_hash: row.get(6)?,
        text: row.get(7)?,
        created_at: row.get(8)?,
    })
}

fn prefs_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChatTranslatePrefs> {
    Ok(ChatTranslatePrefs {
        chat: row.get(0)?,
        target_lang: row.get(1)?,
        auto_translate: row.get::<_, i64>(2)? != 0,
        updated_at: row.get(3)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Content, Delivery, Message};

    const CHAT: &str = "1@s.whatsapp.net";

    fn text_message(id: &str, chat: &str, body: &str) -> Message {
        Message {
            id: id.into(),
            chat: chat.into(),
            sender: chat.into(),
            sender_name: None,
            from_me: false,
            timestamp: 100,
            content: Content::text(body),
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

    fn stored(
        chat: &str,
        id: &str,
        source: &str,
        provider: &str,
        model: &str,
    ) -> StoredTranslation {
        StoredTranslation {
            chat: chat.into(),
            message: id.into(),
            target_lang: "en".into(),
            provider: provider.into(),
            model: model.into(),
            source_lang: "es".into(),
            source_hash: source_hash(source),
            text: "translated".into(),
            created_at: 42,
        }
    }

    /// The worker's load rule, as the archive sees it: a row counts only
    /// while its hash matches the message's current translatable text.
    fn valid(archive: &Archive, row: &StoredTranslation) -> bool {
        archive
            .message(&row.chat, &row.message)
            .unwrap()
            .and_then(|message| message.content.translatable_text().map(str::to_owned))
            .is_some_and(|text| source_hash(&text) == row.source_hash)
    }

    #[test]
    fn an_older_archive_gains_the_translation_tables() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(super::super::SCHEMA).unwrap();
        connection
            .execute(
                "INSERT INTO chats (id, name, kind) VALUES ('1@s.whatsapp.net', 'Fixture', 'direct')",
                [],
            )
            .unwrap();
        let archive = Archive::prepare(connection).expect("migrates");
        assert!(archive.chat_translate_prefs_all().unwrap().is_empty());
        archive
            .set_chat_translate_target(CHAT, Some("en"), 10)
            .unwrap();
        assert_eq!(
            archive
                .chat_translate_prefs(CHAT)
                .unwrap()
                .unwrap()
                .target_lang,
            Some("en".to_owned())
        );
    }

    #[test]
    fn a_translation_round_trips_through_a_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fixture.db");
        let key = [7; 32];
        {
            let archive = Archive::open_with_key(&path, &key).unwrap();
            archive.ensure_chat(CHAT, "Fixture").unwrap();
            archive
                .insert_message(&text_message("one", CHAT, "Hola"), None)
                .unwrap();
            let row = stored(CHAT, "one", "Hola", "ollama", "qwen3");
            archive.store_translation(&row).unwrap();
            assert_eq!(
                archive
                    .translation(CHAT, "one", "en", "ollama", "qwen3")
                    .unwrap(),
                Some(row)
            );
        }
        let archive = Archive::open_with_key(&path, &key).unwrap();
        let loaded = archive
            .translations_for(CHAT, &["one".to_owned()], "ollama", "qwen3")
            .unwrap();
        assert_eq!(loaded.len(), 1);
        assert!(valid(&archive, &loaded[0]));
    }

    #[test]
    fn an_edit_or_a_rederived_body_invalidates_the_cached_translation() {
        let archive = Archive::in_memory().unwrap();
        archive.ensure_chat(CHAT, "Fixture").unwrap();
        archive
            .insert_message(&text_message("edited", CHAT, "Hola"), None)
            .unwrap();
        archive
            .insert_message(&text_message("derived", CHAT, "Hola"), None)
            .unwrap();
        for id in ["edited", "derived"] {
            archive
                .store_translation(&stored(CHAT, id, "Hola", "ollama", "qwen3"))
                .unwrap();
        }
        archive
            .set_edited_content(CHAT, "edited", &Content::text("Adiós"), &[])
            .unwrap();
        archive
            .set_derived(CHAT, "derived", &Content::text("Buenas"), &[], None, false)
            .unwrap();
        for id in ["edited", "derived"] {
            let rows = archive
                .translations_for(CHAT, &[id.to_owned()], "ollama", "qwen3")
                .unwrap();
            assert_eq!(rows.len(), 1, "{id}");
            assert!(!valid(&archive, &rows[0]), "{id} reads stale");
        }
    }

    #[test]
    fn deleting_a_message_drops_its_translations() {
        let archive = Archive::in_memory().unwrap();
        archive.ensure_chat(CHAT, "Fixture").unwrap();
        archive
            .insert_message(&text_message("one", CHAT, "Hola"), None)
            .unwrap();
        archive
            .store_translation(&stored(CHAT, "one", "Hola", "ollama", "qwen3"))
            .unwrap();
        archive.delete_message(CHAT, "one").unwrap();
        assert!(
            archive
                .translation(CHAT, "one", "en", "ollama", "qwen3")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn clearing_a_chat_and_the_archive_drop_translations_and_prefs() {
        let archive = Archive::in_memory().unwrap();
        archive.ensure_chat(CHAT, "Fixture").unwrap();
        archive
            .insert_message(&text_message("one", CHAT, "Hola"), None)
            .unwrap();
        archive
            .store_translation(&stored(CHAT, "one", "Hola", "ollama", "qwen3"))
            .unwrap();
        archive
            .set_chat_translate_target(CHAT, Some("en"), 10)
            .unwrap();
        archive.clear_chat(CHAT).unwrap();
        assert!(
            archive
                .translation(CHAT, "one", "en", "ollama", "qwen3")
                .unwrap()
                .is_none()
        );
        assert!(archive.chat_translate_prefs(CHAT).unwrap().is_none());

        archive
            .store_translation(&stored(CHAT, "one", "Hola", "ollama", "qwen3"))
            .unwrap();
        archive
            .set_chat_translate_target(CHAT, Some("de"), 11)
            .unwrap();
        archive.clear().unwrap();
        assert!(
            archive
                .translations_for(CHAT, &["one".to_owned()], "ollama", "qwen3")
                .unwrap()
                .is_empty()
        );
        assert!(archive.chat_translate_prefs_all().unwrap().is_empty());
    }

    #[test]
    fn a_privacy_id_merge_moves_translations_and_the_later_prefs() {
        let archive = Archive::in_memory().unwrap();
        let lid = "9@lid";
        let phone = CHAT;
        archive.ensure_chat(lid, "Ada").unwrap();
        archive.ensure_chat(phone, "Ada").unwrap();
        archive
            .insert_message(&text_message("one", lid, "Hola"), None)
            .unwrap();
        archive
            .store_translation(&stored(lid, "one", "Hola", "ollama", "qwen3"))
            .unwrap();
        // The phone chat's prefs are older, so the later LID choice wins;
        // the translation row moves under the phone chat.
        archive
            .set_chat_translate_target(phone, Some("es"), 10)
            .unwrap();
        archive
            .set_chat_translate_target(lid, Some("en"), 20)
            .unwrap();
        assert!(archive.put_lid("9", "1").unwrap());
        assert!(
            archive
                .translation(phone, "one", "en", "ollama", "qwen3")
                .unwrap()
                .is_some()
        );
        assert!(
            archive
                .translation(lid, "one", "en", "ollama", "qwen3")
                .unwrap()
                .is_none()
        );
        let prefs = archive.chat_translate_prefs(phone).unwrap().unwrap();
        assert_eq!(prefs.target_lang.as_deref(), Some("en"));
        assert_eq!(prefs.updated_at, 20);
        assert!(archive.chat_translate_prefs(lid).unwrap().is_none());
    }

    #[test]
    fn a_tied_prefs_merge_keeps_the_phone_number_choice() {
        let archive = Archive::in_memory().unwrap();
        let lid = "9@lid";
        archive.ensure_chat(lid, "Ada").unwrap();
        archive.ensure_chat(CHAT, "Ada").unwrap();
        archive
            .set_chat_translate_target(CHAT, Some("es"), 20)
            .unwrap();
        archive
            .set_chat_translate_target(lid, Some("en"), 20)
            .unwrap();
        assert!(archive.put_lid("9", "1").unwrap());
        let prefs = archive.chat_translate_prefs(CHAT).unwrap().unwrap();
        assert_eq!(prefs.target_lang.as_deref(), Some("es"), "phone wins ties");
    }

    #[test]
    fn a_provider_switch_prunes_the_older_generation() {
        let archive = Archive::in_memory().unwrap();
        archive.ensure_chat(CHAT, "Fixture").unwrap();
        archive
            .insert_message(&text_message("one", CHAT, "Hola"), None)
            .unwrap();
        archive
            .store_translation(&stored(CHAT, "one", "Hola", "ollama", "qwen3"))
            .unwrap();
        archive
            .store_translation(&stored(CHAT, "one", "Hola", "groq", "llama"))
            .unwrap();
        assert!(
            archive
                .translation(CHAT, "one", "en", "ollama", "qwen3")
                .unwrap()
                .is_none(),
            "the older provider's row is gone"
        );
        let loaded = archive
            .translations_for(CHAT, &["one".to_owned()], "groq", "llama")
            .unwrap();
        assert_eq!(loaded.len(), 1);
        // Re-storing under the same key updates in place.
        let mut again = stored(CHAT, "one", "Hola", "groq", "llama");
        again.text = "retranslated".into();
        archive.store_translation(&again).unwrap();
        let loaded = archive
            .translations_for(CHAT, &["one".to_owned()], "groq", "llama")
            .unwrap();
        assert_eq!(loaded, [again]);
    }
}

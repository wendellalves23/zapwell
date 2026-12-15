//! On-demand message translation: the worker reads the archived message,
//! answers from the encrypted cache when its text is unchanged since the
//! translation was made, and otherwise asks the reader's configured
//! provider for only that text. A locked chat is refused before anything is
//! read or sent, and a second lock and hash check runs when the answer
//! comes back, so a chat locked or a message edited while the provider
//! answered stores nothing. Message text never reaches a log here.

use super::*;

use crate::archive::source_hash;
use crate::backend::requested_model_label;
use crate::model::{ChatTranslatePrefs, StoredTranslation};

/// How many message ids one cache load may carry.
const MAX_LOADED_TRANSLATIONS: usize = 200;

/// One finished message translation, as its back-command carries it.
pub(super) struct TranslationOutcome {
    pub(super) request_id: u64,
    pub(super) chat: String,
    pub(super) message: String,
    pub(super) target_lang: String,
    pub(super) provider: String,
    pub(super) model: String,
    pub(super) source_hash: String,
    pub(super) result: Result<crate::ai::Translation, AiError>,
}

impl Worker {
    /// Runs one message translation beside the link, kept in `ai_tasks` so
    /// `Command::AiCancel` aborts it like other AI jobs. The answer comes
    /// back as `Command::TranslationReady`, because only the worker's own
    /// loop may write the archive.
    fn spawn_translation(
        &mut self,
        request_id: u64,
        answer: impl std::future::Future<Output = ()> + Send + 'static,
    ) {
        self.ai_tasks.retain(|_, handle| !handle.is_finished());
        let handle = tokio::spawn(answer);
        self.ai_tasks.insert(request_id, handle.abort_handle());
    }

    /// Answers `Command::TranslateMessage`: a cache hit needs no provider,
    /// a locked chat is refused before the message is read at all.
    pub(super) fn translate_message(
        &mut self,
        request_id: u64,
        chat: &str,
        message: &str,
        target_lang: &str,
        config: crate::ai::DirectAiConfig,
    ) {
        log::debug!("ai translate request {request_id}");
        let refuse = |worker: &Worker, error: AiError| {
            worker.emit(Event::TranslationDone {
                request_id,
                chat: chat.to_owned(),
                message: Some(message.to_owned()),
                result: Err(error),
            });
        };
        if self.chat_locked(chat) {
            refuse(self, AiError::ChatLocked);
            return;
        }
        let row = match self.archive.message(chat, message) {
            Ok(Some(row)) => row,
            Ok(None) => {
                refuse(self, AiError::MissingChat);
                return;
            }
            Err(_) => {
                log::warn!("could not read a message for translation");
                refuse(self, AiError::MissingChat);
                return;
            }
        };
        let Some(source) = row.content.translatable_text().map(str::to_owned) else {
            refuse(self, AiError::Validation);
            return;
        };
        if source.chars().count() > crate::ai::MAX_TRANSLATE_CHARS {
            refuse(self, AiError::Validation);
            return;
        }
        let hash = source_hash(&source);
        let provider = config.provider.id().to_owned();
        let model = requested_model_label(config.provider, config.model.as_deref());
        if let Ok(Some(cached)) =
            self.archive
                .translation(chat, message, target_lang, &provider, &model)
            && cached.source_hash == hash
        {
            self.emit(Event::TranslationDone {
                request_id,
                chat: chat.to_owned(),
                message: Some(message.to_owned()),
                result: Ok(stored_to_translation(&cached)),
            });
            return;
        }
        let commands = self.commands.clone();
        let waker = self.waker.clone();
        let chat_owned = chat.to_owned();
        let message_owned = message.to_owned();
        let target_owned = target_lang.to_owned();
        self.spawn_translation(request_id, async move {
            let result = match crate::ai::direct::DirectClient::new(config) {
                Ok(client) => client.translate(&source, &target_owned).await,
                Err(error) => Err(error),
            };
            let _ = commands.send(Command::TranslationReady {
                request_id,
                chat: chat_owned,
                message: message_owned,
                target_lang: target_owned,
                provider,
                model,
                source_hash: hash,
                result,
            });
            let _ = commands.send(Command::AiFinished { request_id });
            waker.wake();
        });
    }

    /// Answers `Command::TranslateText`: only the reader's own text goes to
    /// the provider, and nothing is stored.
    pub(super) fn translate_text(
        &mut self,
        request_id: u64,
        chat: &str,
        text: &str,
        target_lang: &str,
        config: crate::ai::DirectAiConfig,
    ) {
        log::debug!("ai translate text request {request_id}");
        let refuse = |worker: &Worker, error: AiError| {
            worker.emit(Event::TranslationDone {
                request_id,
                chat: chat.to_owned(),
                message: None,
                result: Err(error),
            });
        };
        if self.chat_locked(chat) {
            refuse(self, AiError::ChatLocked);
            return;
        }
        if text.trim().is_empty() || text.chars().count() > crate::ai::MAX_TRANSLATE_CHARS {
            refuse(self, AiError::Validation);
            return;
        }
        let chat_owned = chat.to_owned();
        let text_owned = text.to_owned();
        let target_owned = target_lang.to_owned();
        self.spawn_ai(request_id, async move {
            let result = match crate::ai::direct::DirectClient::new(config) {
                Ok(client) => client.translate(&text_owned, &target_owned).await,
                Err(error) => Err(error),
            };
            Event::TranslationDone {
                request_id,
                chat: chat_owned,
                message: None,
                result,
            }
        });
    }

    /// Stores a finished message translation after rechecking the chat's
    /// lock, the message's presence and hash, and that every link and
    /// mention token survived, then answers it.
    pub(super) fn finish_translation(&mut self, done: TranslationOutcome) {
        let request_id = done.request_id;
        let chat = done.chat.as_str();
        let message = done.message.as_str();
        let target_lang = done.target_lang.as_str();
        let provider = done.provider.as_str();
        let model = done.model.as_str();
        let hash = done.source_hash.as_str();
        let result = done.result.clone();
        let done = |worker: &Worker, result: Result<crate::ai::Translation, AiError>| {
            worker.emit(Event::TranslationDone {
                request_id,
                chat: chat.to_owned(),
                message: Some(message.to_owned()),
                result,
            });
        };
        // Locked since the request left: nothing is stored and the bubble
        // in the locked chat never shows a failure.
        if self.chat_locked(chat) {
            done(self, Err(AiError::ChatLocked));
            return;
        }
        let mut translation = match result {
            Ok(translation) => translation,
            Err(error) => {
                done(self, Err(error));
                return;
            }
        };
        let row = match self.archive.message(chat, message) {
            Ok(Some(row)) => row,
            _ => {
                done(self, Err(AiError::MissingChat));
                return;
            }
        };
        let Some(source) = row.content.translatable_text() else {
            done(self, Err(AiError::Validation));
            return;
        };
        if source_hash(source) != hash
            || !translation_preserves_tokens(source, &row, &translation.text)
        {
            done(self, Err(AiError::InvalidResponse));
            return;
        }
        translation.provider = provider.to_owned();
        translation.model = model.to_owned();
        translation.source_hash = hash.to_owned();
        if translation.target_lang.trim().is_empty() {
            translation.target_lang = target_lang.to_owned();
        }
        let stored = StoredTranslation {
            chat: chat.to_owned(),
            message: message.to_owned(),
            target_lang: translation.target_lang.clone(),
            provider: provider.to_owned(),
            model: model.to_owned(),
            source_lang: translation.source_lang.clone(),
            source_hash: hash.to_owned(),
            text: translation.text.clone(),
            created_at: crate::util::now(),
        };
        if self.archive.store_translation(&stored).is_err() {
            // One fixed line, no text and no ids: the reader still gets
            // the translation this once.
            log::warn!("could not store a translation");
        }
        done(self, Ok(translation));
    }

    /// Answers `Command::LoadTranslations` from the archive, keeping only
    /// rows whose hash still matches each message's current text.
    pub(super) fn load_translations(
        &mut self,
        chat: &str,
        message_ids: Vec<String>,
        provider: &str,
        model: &str,
    ) {
        // A locked chat's cache is not read at all.
        if self.chat_locked(chat) {
            self.emit(Event::TranslationsLoaded {
                chat: chat.to_owned(),
                entries: Vec::new(),
            });
            return;
        }
        let mut ids: Vec<String> = Vec::new();
        for id in message_ids {
            if !ids.contains(&id) {
                ids.push(id);
            }
            if ids.len() >= MAX_LOADED_TRANSLATIONS {
                break;
            }
        }
        let rows = match self.archive.translations_for(chat, &ids, provider, model) {
            Ok(rows) => rows,
            Err(_) => {
                log::warn!("could not read cached translations");
                Vec::new()
            }
        };
        let mut entries: Vec<(String, crate::ai::Translation)> = Vec::new();
        for row in &rows {
            let valid = match self.archive.message(chat, &row.message) {
                Ok(Some(message)) => message
                    .content
                    .translatable_text()
                    .is_some_and(|text| source_hash(text) == row.source_hash),
                _ => false,
            };
            if valid {
                entries.push((row.message.clone(), stored_to_translation(row)));
            }
        }
        self.emit(Event::TranslationsLoaded {
            chat: chat.to_owned(),
            entries,
        });
    }

    /// Answers `Command::SetChatTranslateTarget`, remembering only the last
    /// target; the auto-translate flag is untouched (phase 2).
    pub(super) fn set_chat_translate_target(&mut self, chat: &str, target_lang: Option<String>) {
        let stored = self
            .archive
            .set_chat_translate_target(chat, target_lang.as_deref(), crate::util::now())
            .is_ok();
        if !stored {
            log::warn!("could not store a chat's translation target");
        }
        let prefs = self
            .archive
            .chat_translate_prefs(chat)
            .ok()
            .flatten()
            .unwrap_or(ChatTranslatePrefs {
                chat: chat.to_owned(),
                target_lang,
                auto_translate: false,
                updated_at: 0,
            });
        self.emit(Event::ChatTranslatePrefsSaved {
            chat: chat.to_owned(),
            prefs,
            stored,
        });
    }
}

/// A cached row as the interface reads it. The latency of the request that
/// made it was not kept, so it reads as zero.
fn stored_to_translation(row: &StoredTranslation) -> crate::ai::Translation {
    crate::ai::Translation {
        text: row.text.clone(),
        source_lang: row.source_lang.clone(),
        target_lang: row.target_lang.clone(),
        provider: row.provider.clone(),
        model: row.model.clone(),
        latency_ms: 0,
        source_hash: row.source_hash.clone(),
    }
}

/// Whether every web address and every `@user` mention token in the source
/// survived into the translation verbatim. A translation that rewrote one
/// is refused rather than stored.
fn translation_preserves_tokens(source: &str, message: &Message, translated: &str) -> bool {
    crate::markup::links(source)
        .iter()
        .all(|url| translated.contains(url.as_str()))
        && message
            .mentions
            .iter()
            .all(|mention| translated.contains(&format!("@{}", mention.user)))
}

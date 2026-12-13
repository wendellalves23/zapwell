//! Received status updates: the one place a `<status>` stanza is filed.
//!
//! The pinned library hands over status payloads like any other message; this
//! module keeps only text, photos and videos that are still within WhatsApp's
//! 24 hours, in their own encrypted table. A status never becomes a chat or a
//! message, never counts as unread, never triggers history prefetch, a
//! notification, or a receipt.

use std::path::PathBuf;
use std::time::Instant;

use super::*;

/// How often expired statuses are swept from the archive. The window also
/// drops them from its own list at their expiry.
pub(super) const STATUS_PURGE_INTERVAL: Duration = Duration::from_secs(3_600);

const STATUS_UNAVAILABLE: &str = "This status is no longer available";

impl Worker {
    /// Files one received status stanza, called from `ingest` before the chat
    /// branches. Returns without a trace when it cannot be kept.
    pub(super) fn ingest_status(
        &mut self,
        message: &Arc<wa::Message>,
        info: &MessageInfo,
        exact: Option<Vec<u8>>,
    ) {
        if info.source.is_from_me {
            return;
        }
        let poster = &info.source.sender;
        if poster.user_base().is_empty() || poster.is_status_broadcast() {
            log::debug!("a status without a poster was not filed");
            return;
        }
        let sender = self.canonical(poster);
        if sender == self.me() {
            return;
        }
        let Some(content) = classify(message) else {
            return;
        };
        let media = matches!(&content, Content::Image { .. } | Content::Video { .. });
        if !media && !matches!(content, Content::Text { .. }) {
            log::debug!("a status of an unsupported kind was dropped");
            return;
        }
        let timestamp = info.timestamp.as_secs();
        let expires_at = timestamp.saturating_add(crate::model::STATUS_TTL_SECS);
        if expires_at <= crate::util::now() {
            return;
        }
        let status = crate::model::Status {
            id: info.id.to_string(),
            sender,
            sender_name: (!info.push_name.is_empty()).then(|| info.push_name.to_string()),
            timestamp,
            expires_at,
            thumbnail: media.then(|| thumbnail_of(base_message(message))).flatten(),
            content,
            seen: false,
        };
        let raw = media.then(|| exact.unwrap_or_else(|| message.encode_to_vec()));
        match self.archive.insert_status(&status, raw.as_deref()) {
            Ok(true) => {
                self.purge_expired_statuses();
                self.emit(Event::StatusPosted(Box::new(status)));
            }
            Ok(false) => {}
            Err(error) => log::warn!("could not file a status: {error}"),
        }
    }

    /// Publishes every live status, after startup or a privacy-id merge.
    pub(super) fn emit_statuses(&mut self) {
        match self.archive.statuses(crate::util::now()) {
            Ok(statuses) => self.emit(Event::StatusesLoaded(statuses)),
            Err(error) => log::warn!("could not read statuses: {error}"),
        }
    }

    /// Marks one status seen here. It is a local mark; WhatsApp has no
    /// receipt for statuses.
    pub(super) fn set_status_seen(&mut self, sender: &str, id: &str) {
        match self.archive.mark_status_seen(sender, id) {
            Ok(true) => {}
            Ok(false) => {}
            Err(error) => log::warn!("could not mark a status seen: {error}"),
        }
    }

    /// Removes every status whose 24 hours are over, and the files they
    /// pointed into the cache. Called on a status arrival and hourly.
    pub(super) fn purge_expired_statuses(&mut self) {
        let now = crate::util::now();
        match self.archive.purge_expired_statuses(now) {
            Ok(paths) => {
                if !paths.is_empty() {
                    self.drop_cached_media(&paths);
                }
            }
            Err(error) => log::warn!("could not purge expired statuses: {error}"),
        }
    }

    /// The hourly status sweep, driven by the worker's own tick.
    pub(super) fn pump_status_purge(&mut self) {
        if self.status_purge_due.elapsed() < STATUS_PURGE_INTERVAL {
            return;
        }
        self.status_purge_due = Instant::now();
        let before = self
            .archive
            .statuses(crate::util::now())
            .map(|statuses| statuses.len())
            .unwrap_or(0);
        self.purge_expired_statuses();
        let after = self
            .archive
            .statuses(crate::util::now())
            .map(|statuses| statuses.len())
            .unwrap_or(before);
        if after != before {
            self.emit_statuses();
        }
    }

    /// Downloads a status's photo or video into the cache, without a size
    /// limit and never asking the phone to re-upload it: a status that is
    /// over is simply gone.
    pub(super) fn download_status(&mut self, sender: String, id: String) {
        let now = crate::util::now();
        let unavailable = || Event::StatusMedia {
            sender: sender.clone(),
            id: id.clone(),
            result: Err(STATUS_UNAVAILABLE.to_owned()),
        };
        let status = match self.archive.status(&sender, &id) {
            Ok(Some(status)) if !status.is_expired(now) => status,
            _ => {
                self.emit(unavailable());
                return;
            }
        };
        let Some(client) = self.client.clone() else {
            self.emit(Event::StatusMedia {
                sender,
                id,
                result: Err("Not connected to WhatsApp".to_owned()),
            });
            return;
        };
        let base = self
            .archive
            .status_raw(&sender, &id)
            .ok()
            .flatten()
            .and_then(|raw| wa::Message::decode_from_slice(&raw).ok())
            .map(|message| base_message(&message).clone());
        let (downloadable, mime): (Box<dyn Downloadable>, String) = match base {
            Some(base) => {
                if let Some(image) = base.image_message.as_option() {
                    (
                        Box::new(image.clone()),
                        image.mimetype.clone().unwrap_or_default(),
                    )
                } else if let Some(video) = base
                    .video_message
                    .as_option()
                    .or(base.ptv_message.as_option())
                {
                    (
                        Box::new(video.clone()),
                        video.mimetype.clone().unwrap_or_default(),
                    )
                } else {
                    self.emit(unavailable());
                    return;
                }
            }
            None => {
                self.emit(unavailable());
                return;
            }
        };
        // Only photos and videos were filed with raw bytes; anything else
        // could not have reached this point.
        debug_assert!(matches!(
            status.content,
            Content::Image { .. } | Content::Video { .. }
        ));
        let dir = self.dirs.media_cache_dir();
        let commands = self.commands.clone();
        let cache_id = format!("{sender}-{id}");
        let progress = {
            let (sender, id) = (sender.clone(), id.clone());
            Progress::new(
                self.events.clone(),
                self.waker.clone(),
                move |percent, _| Event::StatusMediaProgress {
                    sender: sender.clone(),
                    id: id.clone(),
                    percent,
                },
            )
        };
        let deadline = attachment_deadline(downloadable.file_length());
        tokio::spawn(async move {
            let path = media_path(&dir, "status", &cache_id, &mime, None);
            let result = with_attachment_deadline(deadline, async {
                fetch_attachment(
                    &client,
                    &*downloadable,
                    &dir,
                    &path,
                    u64::MAX,
                    false,
                    None,
                    Some(progress),
                )
                .await
            })
            .await;
            let _ = commands.send(Command::StatusDownloaded { sender, id, result });
        });
    }

    /// Files a finished status download into the status's own content.
    pub(super) fn status_downloaded(
        &mut self,
        sender: String,
        id: String,
        result: std::result::Result<PathBuf, String>,
    ) {
        let result = result.and_then(|path| {
            let saved = self
                .archive
                .set_status_media_path(&sender, &id, Some(&path))
                .map(|status| status.is_some());
            self.record_download(path, saved)
        });
        self.emit(Event::StatusMedia { sender, id, result });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POSTER: &str = "4917663430455@s.whatsapp.net";

    fn status_message(id: &str, text: &str, at: i64) -> (Arc<wa::Message>, MessageInfo) {
        let mut message = wa::Message::default();
        message.conversation = Some(text.into());
        let info = MessageInfo {
            id: id.into(),
            source: MessageSource {
                chat: "status@broadcast".parse().unwrap(),
                sender: POSTER.parse().unwrap(),
                ..Default::default()
            },
            timestamp: whatsapp_rust::wacore::time::from_secs(at).unwrap(),
            push_name: "Ada".into(),
            is_status_stanza: true,
            ..Default::default()
        };
        (Arc::new(message), info)
    }

    #[test]
    fn a_text_status_is_filed_without_a_chat_message_or_command() {
        let (mut worker, events, mut inbox, _wa) = super::super::receipt_tests::worker();
        let now = crate::util::now();
        let (message, info) = status_message("one", "hello", now);
        worker.ingest_status(&message, &info, None);
        let rows = worker.archive.statuses(now).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].sender, POSTER);
        assert_eq!(rows[0].summary(), "hello");
        assert!(worker.archive.chats().unwrap().is_empty());
        assert!(
            worker
                .archive
                .messages(POSTER, None, 10)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(events.try_recv().unwrap(), Event::StatusPosted(_)));
        assert!(inbox.try_recv().is_err(), "filing a status sends nothing");
    }

    #[test]
    fn an_expired_status_is_not_filed() {
        let (mut worker, events, _inbox, _wa) = super::super::receipt_tests::worker();
        let at = crate::util::now() - crate::model::STATUS_TTL_SECS - 1;
        let (message, info) = status_message("old", "gone", at);
        worker.ingest_status(&message, &info, None);
        assert!(
            worker
                .archive
                .statuses(crate::util::now())
                .unwrap()
                .is_empty()
        );
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn an_undecryptable_status_leaves_no_trace() {
        let (mut worker, events, _inbox, _wa) = super::super::receipt_tests::worker();
        let (_message, info) = status_message("hidden", "", crate::util::now());
        worker.ingest_undecryptable(
            &info,
            wa_events::UnavailableType::Unknown,
            wa_events::DecryptFailMode::Show,
        );
        assert!(
            worker
                .archive
                .statuses(crate::util::now())
                .unwrap()
                .is_empty()
        );
        assert!(worker.archive.chats().unwrap().is_empty());
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn a_status_is_withheld_during_privacy_recovery_then_published() {
        let (mut worker, events, _inbox, _wa) = super::super::receipt_tests::worker();
        worker.privacy_ready = false;
        let now = crate::util::now();
        let (message, info) = status_message("one", "hello", now);
        worker.ingest_status(&message, &info, None);
        assert!(events.try_recv().is_err(), "private content stays off");

        worker.privacy_ready = true;
        worker.load_state();
        let mut loaded = false;
        while let Ok(event) = events.try_recv() {
            if matches!(event, Event::StatusesLoaded(_)) {
                loaded = true;
            }
        }
        assert!(loaded, "the list is republished once content is shown");
    }

    #[test]
    fn a_missing_status_download_reports_a_generic_failure() {
        let (mut worker, events, _inbox, _wa) = super::super::receipt_tests::worker();
        worker.download_status("a@s.whatsapp.net".into(), "gone".into());
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::StatusMedia { result: Err(_), .. }
        ));
    }

    #[test]
    fn a_finished_status_download_is_stored_in_its_media() {
        let (mut worker, events, _inbox, _wa) = super::super::receipt_tests::worker();
        let at = crate::util::now();
        let status = crate::model::Status {
            id: "photo".into(),
            sender: POSTER.into(),
            sender_name: None,
            timestamp: at,
            expires_at: at + crate::model::STATUS_TTL_SECS,
            thumbnail: None,
            seen: false,
            content: crate::model::Content::Image {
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
            },
        };
        worker.archive.insert_status(&status, Some(b"raw")).unwrap();
        let path = worker.dirs.media_cache_dir().join("status-photo.jpg");
        worker.status_downloaded(POSTER.into(), "photo".into(), Ok(path.clone()));
        let stored = worker.archive.status(POSTER, "photo").unwrap().unwrap();
        assert_eq!(
            stored.media().unwrap().path.as_deref(),
            Some(path.as_path())
        );
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::StatusMedia { result: Ok(_), .. }
        ));
    }
}

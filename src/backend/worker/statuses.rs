//! Status updates: the one place a `<status>` stanza is filed, and where
//! our own statuses are posted, deleted and watched for viewers.
//!
//! The pinned library hands over status payloads like any other message; this
//! module keeps only text, photos and videos that are still within WhatsApp's
//! 24 hours, in their own encrypted table. A received status never becomes a
//! chat or a message, never counts as unread, never triggers history
//! prefetch, a notification, or a receipt. Our own posts are filed beside
//! theirs once WhatsApp accepts them, with their recipients and viewers;
//! their receipts are read for viewers only and never reach a chat.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use whatsapp_rust::schemas;
use whatsapp_rust::{StatusPrivacySetting, StatusSendOptions};

use super::*;
use crate::model::{StatusPrivacyMode, StatusPublishKind};

/// How often expired statuses are swept from the archive. The window also
/// drops them from its own list at their expiry.
pub(super) const STATUS_PURGE_INTERVAL: Duration = Duration::from_secs(3_600);

const STATUS_UNAVAILABLE: &str = "This status is no longer available";
const STATUS_NO_ONE: &str = "No one can see this status. Choose at least one contact.";
const STATUS_PREPARING: &str = "WhatsApp is still preparing your archive. Try again in a moment.";
const STATUS_POST_FAILED: &str = "Could not post this status. Try again.";
const STATUS_DELETE_FAILED: &str = "Could not delete this status. Try again.";
const STATUS_NOT_CONNECTED: &str = "Not connected to WhatsApp";

/// One status privacy write at a time, and one snapshot read: the setting
/// is a single value, and a failure blocks every later change as well.
#[derive(Default)]
pub(super) struct StatusPrivacySync {
    /// The snapshot that learns the phone's setting is running.
    reading: bool,
    /// A setting is on its way to the phone.
    sending: bool,
    /// The phone's setting arrived while ours was being sent, so ours may
    /// lack its change: the queued setting goes out again on top of it.
    overtaken: bool,
    retry_at: Option<Instant>,
    failures: u32,
}

impl StatusPrivacySync {
    fn ready(&self, now: Instant) -> bool {
        !self.reading && !self.sending && self.retry_at.is_none_or(|retry| now >= retry)
    }

    fn settle(&mut self, success: bool, now: Instant) {
        if success {
            self.failures = 0;
            self.retry_at = None;
        } else {
            self.failures = self.failures.saturating_add(1);
            let seconds = (30 * (1_u64 << (self.failures - 1).min(5))).min(15 * 60);
            self.retry_at = Some(now + Duration::from_secs(seconds));
            log::warn!("status privacy sync paused; retrying in {seconds} seconds");
        }
    }
}

/// The status font a draft value names; an unknown value posts as the
/// system font rather than failing the post.
fn status_font_of(font: i32) -> wa::message::extended_text_message::FontType {
    use wa::message::extended_text_message::FontType;
    match font {
        1 => FontType::SYSTEM_TEXT,
        2 => FontType::FB_SCRIPT,
        6 => FontType::SYSTEM_BOLD,
        7 => FontType::MORNINGBREEZE_REGULAR,
        8 => FontType::CALISTOGA_REGULAR,
        9 => FontType::EXO2_EXTRABOLD,
        10 => FontType::COURIERPRIME_BOLD,
        _ => FontType::SYSTEM,
    }
}

/// The library privacy setting a post's stanza carries for our mode.
fn privacy_setting(mode: StatusPrivacyMode) -> StatusPrivacySetting {
    match mode {
        StatusPrivacyMode::AllowList => StatusPrivacySetting::AllowList,
        StatusPrivacyMode::DenyList => StatusPrivacySetting::DenyList,
        StatusPrivacyMode::Contacts | StatusPrivacyMode::Unsupported => {
            StatusPrivacySetting::Contacts
        }
    }
}

/// The app-state value for a status privacy setting at `at` (ms), made over
/// the phone's known complete action when there is one, so its custom
/// lists, modes and cross-posting flags survive. Without a base there is
/// nothing safe to send over, and the caller sends nothing.
fn status_privacy_value(
    base: Option<wa::sync_action_value::StatusPrivacyAction>,
    mode: i32,
    users: &[(String, String)],
    at: i64,
) -> Option<wa::SyncActionValue> {
    let mut action = base?;
    action.mode = Some(mode.into());
    action.user_jid = users.iter().map(|(_, jid)| jid.clone()).collect();
    let mut value = wa::SyncActionValue::default();
    value.status_privacy = MessageField::some(action);
    value.timestamp = Some(at);
    Some(value)
}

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
        // A text post's styling rides on its extended text. Only the font
        // values WhatsApp defines are kept; anything else reads as none,
        // like an absent font.
        let (background_argb, font) = match base_message(message).extended_text_message.as_option()
        {
            Some(extended) => (
                extended.background_argb,
                extended
                    .font
                    .map(|font| font as i32)
                    .filter(|value| matches!(value, 0 | 1 | 2 | 6 | 7 | 8 | 9 | 10)),
            ),
            None => (None, None),
        };
        let status = crate::model::Status {
            id: info.id.to_string(),
            sender,
            sender_name: (!info.push_name.is_empty()).then(|| info.push_name.to_string()),
            timestamp,
            expires_at,
            thumbnail: media.then(|| thumbnail_of(base_message(message))).flatten(),
            content,
            seen: false,
            background_argb,
            font,
        };
        // Every filed status keeps its protobuf: a photo or video needs its
        // download keys, and a later slice may quote any of them.
        let raw = Some(exact.unwrap_or_else(|| message.encode_to_vec()));
        match self.archive.insert_status(&status, raw.as_deref()) {
            Ok(true) => {
                self.purge_expired_statuses();
                self.emit(Event::StatusPosted(Box::new(status)));
            }
            Ok(false) => {}
            Err(error) => log::warn!("could not file a status: {error}"),
        }
    }

    /// Publishes every live received status, after startup or a privacy-id
    /// merge. Our own posts travel separately, as `MyStatusesLoaded`.
    pub(super) fn emit_statuses(&mut self) {
        // Our own posts are filed under whichever identity form was known
        // when they went out; none of those forms is a received status.
        let mine: HashSet<String> = [Some(self.me()), self.me_pn.clone(), self.me_lid.clone()]
            .into_iter()
            .flatten()
            .collect();
        match self.archive.statuses(crate::util::now()) {
            Ok(statuses) => {
                let received: Vec<_> = statuses
                    .into_iter()
                    .filter(|status| !mine.contains(&status.sender))
                    .collect();
                self.emit(Event::StatusesLoaded(received));
            }
            Err(error) => log::warn!("could not read statuses: {error}"),
        }
    }

    /// Publishes our own live statuses with their recipients and viewers.
    pub(super) fn emit_my_statuses(&mut self) {
        let me = self.me();
        match self.archive.my_statuses(&me, crate::util::now()) {
            Ok(mine) => self.emit(Event::MyStatusesLoaded(mine)),
            Err(error) => log::warn!("could not read our statuses: {error}"),
        }
    }

    /// Publishes the status audience setting in force here.
    pub(super) fn emit_status_privacy(&mut self) {
        match self.archive.effective_status_privacy() {
            Ok(privacy) => self.emit(Event::StatusPrivacy(privacy)),
            Err(error) => log::warn!("could not read the status privacy: {error}"),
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
    /// When one of our own posts went with them, the window's own list is
    /// republished, as the hourly sweep does for the received list.
    pub(super) fn purge_expired_statuses(&mut self) {
        let now = crate::util::now();
        let me = self.me();
        let before = self
            .archive
            .my_statuses(&me, now)
            .map(|mine| mine.len())
            .unwrap_or(0);
        match self.archive.purge_expired_statuses(now) {
            Ok(paths) => {
                if !paths.is_empty() {
                    self.drop_cached_media(&paths);
                }
            }
            Err(error) => log::warn!("could not purge expired statuses: {error}"),
        }
        let after = self
            .archive
            .my_statuses(&me, crate::util::now())
            .map(|mine| mine.len())
            .unwrap_or(before);
        if after != before {
            self.emit_my_statuses();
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

    /// Posts one of our own statuses. Refusals and failures file nothing
    /// and change no audience, so the composer keeps its draft.
    pub(super) fn publish_status(
        &mut self,
        kind: StatusPublishKind,
        mode: StatusPrivacyMode,
        users: Vec<String>,
        save_default: bool,
    ) {
        // Local refusals come first, so a post is never offered on an
        // audience this account cannot yet name: the library sends a
        // status only for an identity known under both its forms, the
        // archive must be readable, and an unknown blocklist (its fetch
        // still in flight or failed) must never read as "nobody blocked".
        if self.me_pn.is_none() || self.me_lid.is_none() {
            self.emit(Event::StatusPublishFailed(STATUS_PREPARING.to_owned()));
            return;
        }
        if !self.privacy_ready {
            self.emit(Event::StatusPublishFailed(STATUS_PREPARING.to_owned()));
            return;
        }
        let Some(blocked_ids) = &self.blocklist.ids else {
            self.emit(Event::StatusPublishFailed(STATUS_PREPARING.to_owned()));
            return;
        };
        if !mode.supported() {
            self.emit(Event::StatusPublishFailed(STATUS_NO_ONE.to_owned()));
            return;
        }
        let mut me_ids: Vec<String> = [self.me_pn.clone(), self.me_lid.clone()]
            .into_iter()
            .flatten()
            .collect();
        let me = self.me();
        if !me_ids.contains(&me) {
            me_ids.push(me.clone());
        }
        let contacts: Vec<String> = self
            .archive
            .contacts()
            .unwrap_or_default()
            .iter()
            .map(|contact| self.canonical_str(&contact.id))
            .collect();
        let blocked: HashSet<String> = blocked_ids
            .iter()
            .map(|id| self.canonical_str(id))
            .collect();
        let picks: Vec<String> = users.iter().map(|user| self.canonical_str(user)).collect();
        let recipients =
            crate::status::resolve_audience(mode, &picks, &contacts, &blocked, &me_ids);
        let recipient_jids: Vec<Jid> = recipients
            .iter()
            .filter_map(|recipient| Self::jid_of(recipient))
            .collect();
        if recipient_jids.is_empty() {
            self.emit(Event::StatusPublishFailed(STATUS_NO_ONE.to_owned()));
            return;
        }
        // A picked file is measured before it is read whole into the post:
        // past the chat attachment limit it refuses as any failed post, so
        // the draft is kept and nothing is read.
        if let StatusPublishKind::Media { path, .. } = &kind
            && std::fs::metadata(path).is_ok_and(|meta| meta.len() > ATTACHMENT_DOWNLOAD_LIMIT)
        {
            self.emit(Event::StatusPublishFailed(STATUS_POST_FAILED.to_owned()));
            return;
        }
        let Some(client) = self.connected_client() else {
            self.emit(Event::StatusPublishFailed(STATUS_NOT_CONNECTED.to_owned()));
            return;
        };
        let message_id = client.generate_message_id();
        let id = message_id.clone().into_string();
        let options = StatusSendOptions::default()
            .with_privacy(privacy_setting(mode))
            .with_message_id(message_id);
        let now = crate::util::now();
        let commands = self.commands.clone();
        match kind {
            StatusPublishKind::Text {
                text,
                background_argb,
                font,
            } => {
                let row = crate::model::Status {
                    id: id.clone(),
                    sender: me.clone(),
                    sender_name: None,
                    timestamp: now,
                    expires_at: now.saturating_add(crate::model::STATUS_TTL_SECS),
                    content: Content::text(text.clone()),
                    thumbnail: None,
                    seen: true,
                    background_argb: Some(background_argb),
                    font: Some(font),
                };
                tokio::spawn(async move {
                    let result = client
                        .status()
                        .send_text(
                            &text,
                            background_argb,
                            status_font_of(font),
                            &recipient_jids,
                            options,
                        )
                        .await;
                    let result = match result {
                        Ok(_) => Ok((Box::new(row), recipients, None)),
                        Err(_) => {
                            log::warn!("a status post failed");
                            Err(STATUS_POST_FAILED.to_owned())
                        }
                    };
                    let _ = commands.send(Command::StatusSendFinished {
                        result,
                        mode,
                        users,
                        save_default,
                    });
                });
            }
            StatusPublishKind::Media { path, caption } => {
                let dir = self.dirs.media_cache_dir();
                tokio::spawn(async move {
                    let outcome: crate::backend::StatusSendOutcome = async {
                        let bytes = tokio::fs::read(&path)
                            .await
                            .map_err(|_| STATUS_POST_FAILED.to_owned())?;
                        let mime = mime_guess2::from_path(&path)
                            .first_or_octet_stream()
                            .to_string();
                        let file_name = path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned());
                        let mut prepared =
                            prepare_media(&client, bytes, &mime, file_name.as_deref(), false, None)
                                .await?;
                        if let Some(caption) = caption.filter(|caption| !caption.trim().is_empty())
                        {
                            match &mut prepared.content {
                                Content::Image { caption: slot, .. }
                                | Content::Video { caption: slot, .. } => {
                                    *slot = Some(caption.clone())
                                }
                                _ => {}
                            }
                            if let Some(image) = prepared.message.image_message.as_option_mut() {
                                image.caption = Some(caption.clone());
                            }
                            if let Some(video) = prepared.message.video_message.as_option_mut() {
                                video.caption = Some(caption);
                            }
                        }
                        if !matches!(
                            prepared.content,
                            Content::Image { .. } | Content::Video { .. }
                        ) {
                            return Err(STATUS_POST_FAILED.to_owned());
                        }
                        // Send first: a failed post leaves no cached copy
                        // behind, and the pregenerated id names the cache
                        // file just as well after the send.
                        let raw = prepared.message.encode_to_vec();
                        let mut content = prepared.content.clone();
                        let thumbnail = prepared.thumbnail.clone();
                        client
                            .status()
                            .send_raw(prepared.message, &recipient_jids, options)
                            .await
                            .map_err(|_| {
                                log::warn!("a status post failed");
                                STATUS_POST_FAILED.to_owned()
                            })?;
                        let cache_path =
                            media_path(&dir, "status", &format!("{me}-{id}"), &prepared.mime, None);
                        let cached = async {
                            tokio::fs::create_dir_all(&dir).await?;
                            tokio::fs::write(&cache_path, &prepared.bytes).await
                        }
                        .await;
                        match cached {
                            Ok(()) => {
                                if let Content::Image { media, .. } | Content::Video { media, .. } =
                                    &mut content
                                {
                                    media.path = Some(cache_path);
                                }
                            }
                            // The post is out and its raw bytes are kept, so
                            // the file can be fetched again; only the local
                            // copy is missing.
                            Err(_) => log::warn!("a status media copy could not be cached"),
                        }
                        let row = crate::model::Status {
                            id: id.clone(),
                            sender: me.clone(),
                            sender_name: None,
                            timestamp: now,
                            expires_at: now.saturating_add(crate::model::STATUS_TTL_SECS),
                            content,
                            thumbnail,
                            seen: true,
                            background_argb: None,
                            font: None,
                        };
                        Ok((Box::new(row), recipients, Some(raw)))
                    }
                    .await;
                    let _ = commands.send(Command::StatusSendFinished {
                        result: outcome,
                        mode,
                        users,
                        save_default,
                    });
                });
            }
        }
    }

    /// Files an accepted status post, republishes our list, and queues the
    /// composer's audience as the privacy default only on success.
    pub(super) fn status_send_finished(
        &mut self,
        result: crate::backend::StatusSendOutcome,
        mode: StatusPrivacyMode,
        users: Vec<String>,
        save_default: bool,
    ) {
        let (status, recipients, raw) = match result {
            Ok(finished) => finished,
            Err(error) => {
                self.emit(Event::StatusPublishFailed(error));
                return;
            }
        };
        // WhatsApp has accepted this post, so there is no failure to hand
        // back: keeping the draft would invite a duplicate post on retry.
        // A filing failure is logged without ids and the in-memory status
        // is still published; only in that rare disk-failure window is the
        // row lost when the app next starts.
        let filed = self
            .archive
            .insert_published_status(&status, raw.as_deref(), &recipients);
        if filed.is_err() {
            log::warn!("could not file an accepted status");
        }
        let mine = match filed {
            Ok(()) => self
                .archive
                .my_statuses(&self.me(), crate::util::now())
                .ok()
                .and_then(|mine| mine.into_iter().find(|mine| mine.status.id == status.id))
                .unwrap_or_else(|| crate::model::MyStatus {
                    status: (*status).clone(),
                    recipients: recipients.clone(),
                    viewers: Vec::new(),
                }),
            Err(_) => crate::model::MyStatus {
                status: (*status).clone(),
                recipients: recipients.clone(),
                viewers: Vec::new(),
            },
        };
        self.emit_my_statuses();
        self.emit(Event::StatusPublished(Box::new(mine)));
        if save_default {
            self.set_status_privacy_default(mode, users);
        }
    }

    /// Deletes one of our own statuses on WhatsApp. The local row, its
    /// audience and viewers, and its cached file go only once WhatsApp
    /// accepts; a failure keeps everything.
    pub(super) fn revoke_status(&mut self, id: String) {
        let unavailable = |id: &str| Event::StatusDeleteFailed {
            id: id.to_owned(),
            error: STATUS_UNAVAILABLE.to_owned(),
        };
        let me = self.me();
        let now = crate::util::now();
        match self.archive.status(&me, &id) {
            Ok(Some(status)) if !status.is_expired(now) => {}
            _ => {
                self.emit(unavailable(&id));
                return;
            }
        }
        let Some(client) = self.connected_client() else {
            self.emit(Event::StatusDeleteFailed {
                id,
                error: STATUS_NOT_CONNECTED.to_owned(),
            });
            return;
        };
        let Ok(message_id) = whatsapp_rust::MessageId::new(&id) else {
            self.emit(unavailable(&id));
            return;
        };
        let recipient_jids: Vec<Jid> = self
            .archive
            .status_recipients(&id)
            .unwrap_or_default()
            .iter()
            .filter_map(|recipient| Self::jid_of(recipient))
            .collect();
        if recipient_jids.is_empty() {
            self.emit(unavailable(&id));
            return;
        }
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let result = client
                .status()
                .revoke(message_id, &recipient_jids, StatusSendOptions::default())
                .await;
            let result = result.map(|_| ()).map_err(|_| {
                log::warn!("a status delete failed");
                STATUS_DELETE_FAILED.to_owned()
            });
            let _ = commands.send(Command::StatusRevokeFinished { id, result });
        });
    }

    pub(super) fn status_revoke_finished(&mut self, id: String, result: Result<(), String>) {
        match result {
            Ok(()) => match self.archive.delete_my_status(&self.me(), &id) {
                Ok(Some(path)) => {
                    self.drop_cached_media(&[path]);
                    self.emit_my_statuses();
                    self.emit(Event::StatusRevoked(id));
                }
                Ok(None) => {
                    self.emit_my_statuses();
                    self.emit(Event::StatusRevoked(id));
                }
                // WhatsApp accepted the delete, but the local row could not
                // go: say so instead of claiming it is gone here. The row
                // reappears on the next load, which is at least truthful.
                Err(_) => {
                    log::warn!("could not delete our status locally");
                    self.emit(Event::StatusDeleteFailed {
                        id,
                        error: STATUS_DELETE_FAILED.to_owned(),
                    });
                }
            },
            Err(error) => self.emit(Event::StatusDeleteFailed { id, error }),
        }
    }

    /// A status receipt: somebody read or played our status. Delivered,
    /// self receipts and a receipt naming no viewer record nothing, and a
    /// status receipt never reaches the chat receipt paths below.
    pub(super) fn status_viewer_receipt(&mut self, receipt: &wa_events::Receipt) {
        if !matches!(receipt.r#type, ReceiptType::Read | ReceiptType::Played) {
            return;
        }
        let viewer_jid = &receipt.source.sender;
        // The library keeps the broadcast itself as the sender when a
        // receipt named no usable participant.
        if viewer_jid.is_status_broadcast() || viewer_jid.user_base().is_empty() {
            return;
        }
        let viewer = self.canonical(viewer_jid);
        if self.is_me(&viewer) {
            return;
        }
        let me = self.me();
        let now = crate::util::now();
        let at = receipt.timestamp.as_secs();
        let mut changed = false;
        for id in &receipt.message_ids {
            match self
                .archive
                .record_status_viewer(&me, id.as_str(), &viewer, at, now)
            {
                Ok(true) => changed = true,
                Ok(false) => {}
                Err(error) => log::warn!("could not record a status viewer: {error}"),
            }
        }
        if changed {
            self.emit_my_statuses();
        }
    }

    /// Asks for a photo or video file for a status post, off the worker.
    pub(super) fn pick_status_media(&mut self) {
        let commands = self.commands.clone();
        tokio::task::spawn_blocking(move || {
            let path = rfd::FileDialog::new()
                .set_title("Post a status")
                .add_filter(
                    "Photos and videos",
                    &["jpg", "jpeg", "png", "webp", "bmp", "tif", "tiff", "mp4"],
                )
                .pick_file();
            let _ = commands.send(Command::StatusMediaPicked { path });
        });
    }

    /// Queues an audience made here as the status privacy default. Like a
    /// favorite made before the phone's list is known, it stands at once
    /// and replays on top of the phone's setting, but nothing is sent
    /// until that setting has been read.
    pub(super) fn set_status_privacy_default(
        &mut self,
        mode: StatusPrivacyMode,
        users: Vec<String>,
    ) {
        let Some(wire) = mode.wire_value() else {
            log::debug!("an unsupported status privacy was not queued");
            return;
        };
        let pairs: Vec<(String, String)> = users
            .iter()
            .map(|user| {
                let canonical = self.canonical_str(user);
                let jid = user
                    .parse::<Jid>()
                    .map(|jid| jid.to_non_ad_string())
                    .unwrap_or_else(|_| canonical.clone());
                (canonical, jid)
            })
            .collect();
        let at = jiff::Timestamp::now().as_millisecond();
        if let Err(error) = self.archive.queue_status_privacy(wire, &pairs, at) {
            log::warn!("could not queue the status privacy: {error}");
            return;
        }
        self.emit_status_privacy();
        self.pump_status_privacy();
    }

    /// The phone's status audience setting, which replaces ours.
    pub(super) fn status_privacy_update(&mut self, update: &wa_events::StatusPrivacyUpdate) {
        let Some(mode) = update.action.mode else {
            log::debug!("a status privacy update without a mode was ignored");
            return;
        };
        let mode = mode.to_i32();
        let mut users = Vec::new();
        for raw in &update.action.user_jid {
            let Ok(jid) = raw.parse::<Jid>() else {
                continue;
            };
            if jid.user_base().is_empty() || jid.is_status_broadcast() {
                continue;
            }
            users.push((self.canonical(&jid), jid.to_non_ad_string()));
        }
        let at = update
            .action_timestamp
            .unwrap_or(update.timestamp)
            .as_millis();
        let ignored = self
            .archive
            .status_privacy_synced_at()
            .ok()
            .flatten()
            .is_some_and(|synced| at < synced);
        match self
            .archive
            .apply_phone_status_privacy(Some((mode, users)), at)
        {
            Ok(_) => {
                if ignored {
                    log::debug!("ignored an older status privacy");
                    return;
                }
                if self.status_privacy.sending {
                    self.status_privacy.overtaken = true;
                }
                self.emit_status_privacy();
                self.pump_status_privacy();
            }
            Err(error) => log::warn!("could not apply the phone's status privacy: {error}"),
        }
    }

    /// Learns the phone's status privacy once, then sends queued changes.
    pub(super) fn pump_status_privacy(&mut self) {
        let now = Instant::now();
        if !matches!(self.status, LinkStatus::Connected) || !self.status_privacy.ready(now) {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let synced = self.archive.status_privacy_synced_at().ok().flatten();
        if synced.is_none() {
            self.status_privacy.reading = true;
            let sender = self.wa_sender.clone();
            let generation = self.privacy_generation;
            tokio::spawn(async move {
                use whatsapp_rust::WAPatchName;
                let complete = match client
                    .resync_app_state(
                        [WAPatchName::RegularHigh],
                        whatsapp_rust::AppStateResyncMode::Snapshot,
                    )
                    .await
                {
                    Ok(report) => report.synced.contains(&WAPatchName::RegularHigh),
                    Err(error) => {
                        log::warn!("could not read status privacy from the phone: {error}");
                        false
                    }
                };
                let _ = sender.send(RuntimeEvent::StatusPrivacyRead {
                    generation,
                    complete,
                });
            });
            return;
        }
        let Some((mode, users, through)) = self.archive.pending_status_privacy().ok().flatten()
        else {
            return;
        };
        let base = client
            .status()
            .audience()
            .map(|audience| (*audience).clone())
            .or_else(|| {
                (synced == Some(0)).then(wa::sync_action_value::StatusPrivacyAction::default)
            });
        let at = jiff::Timestamp::now().as_millisecond();
        let Some(value) = status_privacy_value(base, mode, &users, at) else {
            return;
        };
        self.status_privacy.sending = true;
        self.status_privacy.overtaken = false;
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let result = client
                .send_app_state_action(&schemas::STATUS_PRIVACY, &[], &value)
                .await;
            if let Err(error) = &result {
                log::debug!("status privacy not synced: {error}");
            }
            let _ = commands.send(Command::StatusPrivacyWriteFinished {
                through,
                at,
                success: result.is_ok(),
            });
        });
    }

    /// The snapshot finished. Every setting the phone had is applied by
    /// now, so one still unknown means the phone has none.
    pub(super) fn status_privacy_read(&mut self, generation: u64, complete: bool) {
        if generation != self.privacy_generation {
            return;
        }
        self.status_privacy.reading = false;
        self.status_privacy.settle(complete, Instant::now());
        if !complete {
            return;
        }
        if self
            .archive
            .status_privacy_synced_at()
            .ok()
            .flatten()
            .is_none()
        {
            match self.archive.mark_status_privacy_synced_empty() {
                Ok(()) => self.emit_status_privacy(),
                Err(error) => log::warn!("could not record the status privacy sync: {error}"),
            }
        }
        self.pump_status_privacy();
    }

    pub(super) fn status_privacy_write_done(&mut self, through: i64, at: i64, success: bool) {
        if !self.status_privacy.sending {
            return;
        }
        self.status_privacy.sending = false;
        self.status_privacy.settle(success, Instant::now());
        if !success {
            return;
        }
        if std::mem::take(&mut self.status_privacy.overtaken) {
            // The phone's newer setting stands under ours; send ours again.
            self.pump_status_privacy();
            return;
        }
        if let Err(error) = self.archive.status_privacy_sent(through, at) {
            log::warn!("could not record the status privacy sync: {error}");
        }
        self.pump_status_privacy();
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
            background_argb: None,
            font: None,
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

    const OWN_ME: &str = "15550001111@s.whatsapp.net";

    fn own_row(id: &str, at: i64) -> crate::model::Status {
        crate::model::Status {
            id: id.into(),
            sender: OWN_ME.into(),
            sender_name: None,
            timestamp: at,
            expires_at: at + crate::model::STATUS_TTL_SECS,
            content: Content::text("mine"),
            thumbnail: None,
            seen: true,
            background_argb: Some(0xff1e6e4f),
            font: Some(6),
        }
    }

    fn drain(events: &std::sync::mpsc::Receiver<Event>) -> Vec<Event> {
        let mut drained = Vec::new();
        while let Ok(event) = events.try_recv() {
            drained.push(event);
        }
        drained
    }

    #[test]
    fn a_styled_text_status_keeps_its_styling_and_its_bytes() {
        let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
        let now = crate::util::now();
        let mut message = wa::Message::default();
        message.extended_text_message = MessageField::some({
            let mut proto = wa::message::ExtendedTextMessage::default();
            proto.text = Some("styled".into());
            proto.background_argb = Some(0xff224455);
            proto.font = Some(wa::message::extended_text_message::FontType::FB_SCRIPT);
            proto
        });
        let (_message, info) = status_message("styled", "", now);
        worker.ingest_status(&Arc::new(message), &info, None);
        let stored = worker
            .archive
            .status(POSTER, "styled")
            .unwrap()
            .expect("filed");
        assert_eq!(stored.background_argb, Some(0xff224455));
        assert_eq!(stored.font, Some(2));
        assert!(
            worker
                .archive
                .status_raw(POSTER, "styled")
                .unwrap()
                .is_some(),
            "every filed status keeps its protobuf"
        );
    }

    #[test]
    fn received_and_own_status_lists_are_published_separately() {
        let (mut worker, events, _inbox, _wa) = super::super::receipt_tests::worker();
        let now = crate::util::now();
        worker
            .archive
            .insert_status(&status_message_row(now), None)
            .unwrap();
        worker
            .archive
            .insert_published_status(&own_row("mine", now), None, &[POSTER.into()])
            .unwrap();
        // Filed under our privacy id before the mapping was known, it is
        // still ours and still not a received status.
        worker.me_lid = Some("15550001112@lid".into());
        let mut by_lid = status_message_row(now);
        by_lid.id = "mine-by-lid".into();
        by_lid.sender = "15550001112@lid".into();
        worker.archive.insert_status(&by_lid, None).unwrap();
        worker.emit_statuses();
        worker.emit_my_statuses();
        let events = drain(&events);
        let received = events.iter().find_map(|event| match event {
            Event::StatusesLoaded(rows) => Some(rows.clone()),
            _ => None,
        });
        let mine = events.iter().find_map(|event| match event {
            Event::MyStatusesLoaded(rows) => Some(rows.clone()),
            _ => None,
        });
        let received = received.expect("received list");
        assert_eq!(
            received.len(),
            1,
            "neither identity form of ours is received"
        );
        assert_eq!(
            received[0].id, "theirs",
            "our own post is not a received status"
        );
        let mine = mine.expect("own list");
        assert_eq!(mine[0].status.id, "mine");
        assert_eq!(mine[0].recipients, [POSTER]);
    }

    fn status_message_row(at: i64) -> crate::model::Status {
        crate::model::Status {
            id: "theirs".into(),
            sender: POSTER.into(),
            sender_name: None,
            timestamp: at,
            expires_at: at + crate::model::STATUS_TTL_SECS,
            content: Content::text("theirs"),
            thumbnail: None,
            seen: false,
            background_argb: None,
            font: None,
        }
    }

    /// A worker ready to post in every local way: both identity forms
    /// known, privacy readable, blocklist known (empty) and one contact to
    /// resolve to. Only the socket is missing, as no fake client connects.
    fn ready_to_post(worker: &mut Worker) {
        worker.me_lid = Some("15550001112@lid".into());
        worker.blocklist.ids = Some(HashSet::new());
        worker
            .archive
            .upsert_contact(&crate::model::Contact {
                id: POSTER.into(),
                full_name: Some("Ada".into()),
                first_name: None,
                push_name: None,
            })
            .unwrap();
    }

    fn refused_post(
        worker: &mut Worker,
        events: &std::sync::mpsc::Receiver<Event>,
        inbox: &mut tokio::sync::mpsc::UnboundedReceiver<Command>,
        kind: StatusPublishKind,
        mode: StatusPrivacyMode,
        users: Vec<String>,
    ) {
        worker.publish_status(kind, mode, users, false);
        let drained = drain(events);
        assert_eq!(
            drained.len(),
            1,
            "one refusal and nothing else: {drained:?}"
        );
        assert!(
            matches!(&drained[0], Event::StatusPublishFailed(_)),
            "no post was published: {drained:?}"
        );
        assert!(inbox.try_recv().is_err(), "nothing was sent");
        assert!(
            worker
                .archive
                .my_statuses(&worker.me(), crate::util::now())
                .unwrap()
                .is_empty(),
            "nothing was filed"
        );
    }

    #[test]
    fn an_offline_post_is_refused_and_files_nothing() {
        let (mut worker, events, mut inbox, _wa) = super::super::receipt_tests::worker();
        ready_to_post(&mut worker);
        worker.publish_status(
            StatusPublishKind::Text {
                text: "hello".into(),
                background_argb: 0xff1e6e4f,
                font: 0,
            },
            StatusPrivacyMode::Contacts,
            vec![],
            false,
        );
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::StatusPublishFailed(ref error) if error == STATUS_NOT_CONNECTED
        ));
        assert!(
            worker
                .archive
                .my_statuses(OWN_ME, crate::util::now())
                .unwrap()
                .is_empty()
        );
        assert!(inbox.try_recv().is_err(), "nothing was sent");
    }

    /// A picked file past the attachment limit refuses before it is read,
    /// with the generic failure, even before any connection is offered.
    #[test]
    fn an_oversized_picked_file_is_refused_before_it_is_read() {
        let (mut worker, events, mut inbox, _wa) = super::super::receipt_tests::worker();
        ready_to_post(&mut worker);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("huge.jpg");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(crate::model::ATTACHMENT_DOWNLOAD_LIMIT + 1)
            .unwrap();
        drop(file);
        worker.publish_status(
            StatusPublishKind::Media {
                path,
                caption: None,
            },
            StatusPrivacyMode::Contacts,
            vec![],
            false,
        );
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::StatusPublishFailed(ref error) if error == STATUS_POST_FAILED
        ));
        assert!(inbox.try_recv().is_err(), "nothing was sent");
        assert!(
            worker
                .archive
                .my_statuses(OWN_ME, crate::util::now())
                .unwrap()
                .is_empty(),
            "nothing was filed"
        );
    }

    fn text_kind() -> StatusPublishKind {
        StatusPublishKind::Text {
            text: "hello".into(),
            background_argb: 0xff1e6e4f,
            font: 0,
        }
    }

    #[test]
    fn a_post_with_an_unknown_blocklist_is_refused_before_resolving() {
        let (mut worker, events, mut inbox, _wa) = super::super::receipt_tests::worker();
        ready_to_post(&mut worker);
        worker.blocklist.ids = None;
        worker.publish_status(text_kind(), StatusPrivacyMode::Contacts, vec![], false);
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::StatusPublishFailed(ref error) if error == STATUS_PREPARING
        ));
        assert!(
            worker
                .archive
                .my_statuses(OWN_ME, crate::util::now())
                .unwrap()
                .is_empty()
        );
        assert!(inbox.try_recv().is_err(), "nothing was sent");
    }

    #[test]
    fn a_post_without_both_identity_forms_is_refused_as_preparing() {
        for (pn, lid) in [
            (Some(OWN_ME.to_owned()), None),
            (None, Some("15550001112@lid".to_owned())),
            (None, None),
        ] {
            let (mut worker, events, mut inbox, _wa) = super::super::receipt_tests::worker();
            ready_to_post(&mut worker);
            worker.me_pn = pn;
            worker.me_lid = lid;
            refused_post(
                &mut worker,
                &events,
                &mut inbox,
                text_kind(),
                StatusPrivacyMode::Contacts,
                vec![],
            );
        }
    }

    #[test]
    fn a_post_while_privacy_recovers_is_refused_as_preparing() {
        let (mut worker, events, mut inbox, _wa) = super::super::receipt_tests::worker();
        ready_to_post(&mut worker);
        worker.privacy_ready = false;
        worker.publish_status(text_kind(), StatusPrivacyMode::Contacts, vec![], false);
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::StatusPublishFailed(ref error) if error == STATUS_PREPARING
        ));
        assert!(
            worker
                .archive
                .my_statuses(OWN_ME, crate::util::now())
                .unwrap()
                .is_empty()
        );
        assert!(inbox.try_recv().is_err(), "nothing was sent");
    }

    #[test]
    fn a_post_with_an_unsupported_mode_reaches_nobody() {
        let (mut worker, events, mut inbox, _wa) = super::super::receipt_tests::worker();
        ready_to_post(&mut worker);
        worker.publish_status(
            text_kind(),
            StatusPrivacyMode::Unsupported,
            vec![POSTER.into()],
            false,
        );
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::StatusPublishFailed(ref error) if error == STATUS_NO_ONE
        ));
        assert!(
            worker
                .archive
                .my_statuses(OWN_ME, crate::util::now())
                .unwrap()
                .is_empty()
        );
        assert!(inbox.try_recv().is_err(), "nothing was sent");
    }

    #[test]
    fn a_post_resolving_to_nobody_is_refused() {
        for (mode, users) in [
            (StatusPrivacyMode::AllowList, Vec::new()),
            (StatusPrivacyMode::DenyList, vec![POSTER.to_owned()]),
        ] {
            let (mut worker, events, mut inbox, _wa) = super::super::receipt_tests::worker();
            ready_to_post(&mut worker);
            worker.publish_status(text_kind(), mode, users, false);
            assert!(matches!(
                events.try_recv().unwrap(),
                Event::StatusPublishFailed(ref error) if error == STATUS_NO_ONE
            ));
            assert!(
                worker
                    .archive
                    .my_statuses(OWN_ME, crate::util::now())
                    .unwrap()
                    .is_empty()
            );
            assert!(inbox.try_recv().is_err(), "nothing was sent");
        }
    }

    #[test]
    fn a_finished_post_files_its_row_recipients_and_saved_default() {
        let (mut worker, events, _inbox, _wa) = super::super::receipt_tests::worker();
        let now = crate::util::now();
        worker.status_send_finished(
            Ok((Box::new(own_row("mine", now)), vec![POSTER.into()], None)),
            StatusPrivacyMode::DenyList,
            vec![POSTER.into()],
            true,
        );
        let events = drain(&events);
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::MyStatusesLoaded(_)))
        );
        assert!(events
            .iter()
            .any(|event| matches!(event, Event::StatusPublished(mine) if mine.status.id == "mine" && mine.recipients == [POSTER])));
        let mine = worker.archive.my_statuses(OWN_ME, now).unwrap();
        assert_eq!(mine[0].status.background_argb, Some(0xff1e6e4f));
        let pending = worker
            .archive
            .pending_status_privacy()
            .unwrap()
            .expect("the saved default is queued on success");
        assert_eq!(pending.0, 1);
        assert_eq!(pending.1, [(POSTER.to_owned(), POSTER.to_owned())]);
    }

    #[test]
    fn a_failed_post_files_nothing_and_queues_no_default() {
        let (mut worker, events, _inbox, _wa) = super::super::receipt_tests::worker();
        worker.status_send_finished(
            Err(STATUS_POST_FAILED.to_owned()),
            StatusPrivacyMode::Contacts,
            vec![],
            true,
        );
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::StatusPublishFailed(ref error) if error == STATUS_POST_FAILED
        ));
        assert!(
            worker
                .archive
                .my_statuses(OWN_ME, crate::util::now())
                .unwrap()
                .is_empty()
        );
        assert!(worker.archive.pending_status_privacy().unwrap().is_none());
    }

    #[test]
    fn revoking_a_missing_status_fails_and_an_offline_one_keeps_its_row() {
        let (mut worker, events, _inbox, _wa) = super::super::receipt_tests::worker();
        let now = crate::util::now();
        worker
            .archive
            .insert_published_status(&own_row("mine", now), None, &[POSTER.into()])
            .unwrap();
        worker.revoke_status("gone".into());
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::StatusDeleteFailed { ref id, ref error }
                if id == "gone" && error == STATUS_UNAVAILABLE
        ));
        worker.revoke_status("mine".into());
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::StatusDeleteFailed { ref id, ref error }
                if id == "mine" && error == STATUS_NOT_CONNECTED
        ));
        assert_eq!(worker.archive.my_statuses(OWN_ME, now).unwrap().len(), 1);
        // A library failure driven straight to its completion keeps the row.
        worker.status_revoke_finished("mine".into(), Err(STATUS_DELETE_FAILED.to_owned()));
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::StatusDeleteFailed { ref id, ref error }
                if id == "mine" && error == STATUS_DELETE_FAILED
        ));
        assert_eq!(
            worker.archive.my_statuses(OWN_ME, now).unwrap().len(),
            1,
            "a failed delete keeps the row"
        );
        worker.status_revoke_finished("mine".into(), Ok(()));
        let events = drain(&events);
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::StatusRevoked(id) if id == "mine"))
        );
        assert!(worker.archive.my_statuses(OWN_ME, now).unwrap().is_empty());
        assert!(worker.archive.status_recipients("mine").unwrap().is_empty());
    }

    fn viewer_receipt(
        sender: &str,
        ids: &[&str],
        kind: ReceiptType,
        at: i64,
    ) -> wa_events::Receipt {
        wa_events::Receipt::builder()
            .message_ids(ids.iter().map(|id| (*id).into()).collect())
            .source(MessageSource {
                chat: "status@broadcast".parse().unwrap(),
                sender: sender.parse().unwrap(),
                ..Default::default()
            })
            .timestamp(whatsapp_rust::wacore::time::from_secs(at).unwrap())
            .r#type(kind)
            .offline(false)
            .build()
    }

    #[test]
    fn status_reads_and_plays_record_viewers_without_touching_chats() {
        let (mut worker, events, _inbox, _wa) = super::super::receipt_tests::worker();
        let now = crate::util::now();
        worker
            .archive
            .insert_published_status(&own_row("mine", now), None, &[POSTER.into()])
            .unwrap();
        let other = "15550002222@s.whatsapp.net";
        let viewers = |worker: &Worker| {
            worker.archive.my_statuses(OWN_ME, now + 100).unwrap()[0]
                .viewers
                .clone()
        };
        worker.on_receipt(&viewer_receipt(
            POSTER,
            &["mine"],
            ReceiptType::Read,
            now + 10,
        ));
        assert_eq!(viewers(&worker).len(), 1);
        assert_eq!(viewers(&worker)[0].viewed_at, now + 10);
        assert!(
            drain(&events)
                .iter()
                .any(|event| matches!(event, Event::MyStatusesLoaded(_)))
        );
        // A play at an earlier time does not move the newest view back,
        // and changes no row, so nothing is republished for it.
        worker.on_receipt(&viewer_receipt(
            POSTER,
            &["mine"],
            ReceiptType::Played,
            now + 5,
        ));
        assert_eq!(viewers(&worker)[0].viewed_at, now + 10);
        assert!(drain(&events).is_empty(), "an older play emits nothing");
        // The library fans an aggregated receipt out per viewer.
        worker.on_receipt(&viewer_receipt(
            other,
            &["mine"],
            ReceiptType::Played,
            now + 20,
        ));
        assert_eq!(viewers(&worker).len(), 2);
        assert_eq!(viewers(&worker)[1].id, other);
        drain(&events);
        for (sender, kind) in [
            (POSTER, ReceiptType::Delivered),
            (POSTER, ReceiptType::ReadSelf),
            (POSTER, ReceiptType::PlayedSelf),
            ("status@broadcast", ReceiptType::Read),
        ] {
            worker.on_receipt(&viewer_receipt(sender, &["mine"], kind.clone(), now + 30));
            assert!(drain(&events).is_empty(), "{kind:?} records no viewer");
        }
        worker.on_receipt(&viewer_receipt(
            POSTER,
            &["theirs"],
            ReceiptType::Read,
            now + 30,
        ));
        assert!(drain(&events).is_empty(), "not our status");
        assert_eq!(viewers(&worker).len(), 2);
        assert!(worker.archive.chats().unwrap().is_empty());
        assert!(
            worker
                .archive
                .messages(POSTER, None, 10)
                .unwrap()
                .is_empty()
        );
        assert!(worker.archive.messages(other, None, 10).unwrap().is_empty());
    }

    #[test]
    fn an_expired_own_status_takes_no_viewer() {
        let (mut worker, events, _inbox, _wa) = super::super::receipt_tests::worker();
        let now = crate::util::now();
        let at = now - crate::model::STATUS_TTL_SECS - 10;
        worker
            .archive
            .insert_published_status(&own_row("old", at), None, &[POSTER.into()])
            .unwrap();
        worker.on_receipt(&viewer_receipt(POSTER, &["old"], ReceiptType::Read, now));
        assert!(drain(&events).is_empty());
        let mine = worker.archive.my_statuses(OWN_ME, at + 100).unwrap();
        assert!(mine[0].viewers.is_empty());
    }

    fn privacy_update(mode: i32, users: &[&str], at_ms: i64) -> wa_events::StatusPrivacyUpdate {
        let mut action = wa::sync_action_value::StatusPrivacyAction::default();
        action.mode = Some(mode.into());
        action.user_jid = users.iter().map(|user| (*user).to_owned()).collect();
        wa_events::StatusPrivacyUpdate::builder()
            .timestamp(whatsapp_rust::wacore::time::from_millis_or_now(at_ms))
            .action(Box::new(action))
            .from_full_sync(false)
            .build()
    }

    #[test]
    fn the_phone_privacy_applies_under_phone_numbers_and_older_is_ignored() {
        let (mut worker, events, _inbox, _wa) = super::super::receipt_tests::worker();
        worker.learn_lid("167650256810092", "4917663430455");
        worker.status_privacy_update(&privacy_update(1, &["167650256810092@lid"], 2_000));
        let drained = drain(&events);
        assert!(drained.iter().any(|event| matches!(
            event,
            Event::StatusPrivacy(Some(privacy))
                if privacy.mode == StatusPrivacyMode::DenyList && privacy.users == [POSTER]
        )));
        assert_eq!(
            worker.archive.status_privacy_observed().unwrap(),
            Some((
                1,
                vec![(POSTER.to_owned(), "167650256810092@lid".to_owned())]
            )),
            "the phone's own name goes back to it"
        );
        worker.status_privacy_update(&privacy_update(2, &[], 1_000));
        assert!(
            drain(&events).is_empty(),
            "an older setting changes nothing"
        );
        assert_eq!(
            worker.archive.status_privacy_observed().unwrap().unwrap().0,
            1
        );
        worker.status_privacy_update(&privacy_update(99, &[], 3_000));
        assert!(drain(&events).iter().any(|event| matches!(
            event,
            Event::StatusPrivacy(Some(privacy)) if privacy.mode == StatusPrivacyMode::Unsupported
        )));
    }

    #[test]
    fn privacy_made_before_the_snapshot_queues_and_waits() {
        let (mut worker, events, _inbox, _wa) = super::super::receipt_tests::worker();
        worker.set_status_privacy_default(StatusPrivacyMode::AllowList, vec![POSTER.into()]);
        let pending = worker
            .archive
            .pending_status_privacy()
            .unwrap()
            .expect("queued");
        assert_eq!(pending.0, 0);
        assert_eq!(
            worker.archive.status_privacy_synced_at().unwrap(),
            None,
            "nothing may be sent before the phone's setting is read"
        );
        assert!(drain(&events).iter().any(|event| matches!(
            event,
            Event::StatusPrivacy(Some(privacy)) if privacy.mode == StatusPrivacyMode::AllowList
        )));
        worker.status_privacy.reading = true;
        worker.status_privacy_read(worker.privacy_generation, true);
        assert_eq!(worker.archive.status_privacy_synced_at().unwrap(), Some(0));
        assert!(
            worker.archive.pending_status_privacy().unwrap().is_some(),
            "queued before the snapshot, replayed on top"
        );
        worker.status_privacy.sending = true;
        worker.status_privacy_write_done(pending.2, 5_000, true);
        assert!(worker.archive.pending_status_privacy().unwrap().is_none());
        assert_eq!(
            worker.archive.status_privacy_synced_at().unwrap(),
            Some(5_000)
        );
    }

    #[test]
    fn a_phone_setting_that_overtakes_ours_keeps_ours_queued() {
        let (mut worker, _events, _inbox, _wa) = super::super::receipt_tests::worker();
        worker.set_status_privacy_default(StatusPrivacyMode::Contacts, vec![]);
        worker.status_privacy.sending = true;
        worker.status_privacy_update(&privacy_update(1, &[], 2_000));
        assert!(worker.status_privacy.overtaken);
        worker.status_privacy_write_done(i64::MAX, 3_000, true);
        assert!(
            worker.archive.pending_status_privacy().unwrap().is_some(),
            "the merged setting goes out again"
        );
        assert!(!worker.status_privacy.overtaken);
    }

    #[test]
    fn a_privacy_value_keeps_the_phone_action_around_our_change() {
        let mut base = wa::sync_action_value::StatusPrivacyAction::default();
        base.mode = Some(2.into());
        base.share_to_fb = Some(true);
        base.custom_lists = vec![{
            let mut list = wa::sync_action_value::status_privacy_action::CustomList::default();
            list.list_id = Some("friends".into());
            list
        }];
        let value = status_privacy_value(Some(base), 0, &[(POSTER.into(), POSTER.into())], 1_234)
            .expect("a value over a known base");
        assert_eq!(value.timestamp, Some(1_234));
        let action = value.status_privacy.as_option().expect("the action");
        assert_eq!(action.mode.map(|mode| mode.to_i32()), Some(0));
        assert_eq!(action.user_jid, [POSTER]);
        assert_eq!(action.share_to_fb, Some(true));
        assert_eq!(action.custom_lists.len(), 1);
        assert!(
            status_privacy_value(None, 0, &[], 1).is_none(),
            "no known base and no synced-empty phone value: nothing safe to send"
        );
    }
}

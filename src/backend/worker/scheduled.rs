//! Locally queued scheduled sends.
//!
//! A composer submission is stored as one or more parts in the encrypted
//! archive, with its attachments copied into the account's `state/scheduled`
//! folder. When a part is due it goes out through the same send path as a
//! message typed now, then its row and copied files go. Nothing here retries a
//! permanent refusal, and a part left mid-send is marked interrupted at the
//! next start rather than sent twice.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::backend::{ScheduleAttachmentSource, ScheduleFailure, SchedulePart};
use crate::model::{NewScheduled, ScheduledAttachment, ScheduledError, ScheduledMessage};

/// A scheduled send may not be sooner than this.
const SCHEDULE_EARLIEST: i64 = 10 * 60;
/// Nor later than this.
const SCHEDULE_LATEST: i64 = 14 * 24 * 60 * 60;
/// Parts dispatched by one pump.
const SCHEDULED_BATCH: usize = 10;
/// A send that found the link down waits this long before trying again.
const OFFLINE_RETRY: i64 = 30;

/// Tracks one scheduled part's file tasks: it removes the copied item folder
/// once every file has been read, and settles the archive row once every
/// upload has finished, with exactly one `ScheduledDone`.
#[derive(Clone)]
pub(super) struct ScheduledSend {
    inner: Arc<ScheduledSendInner>,
}

struct ScheduledSendInner {
    dir: PathBuf,
    /// Files whose contents have not been read yet.
    unread: AtomicUsize,
    /// Files whose upload result has not been reported yet.
    outcomes: AtomicUsize,
    failed: std::sync::atomic::AtomicBool,
    commands: mpsc::UnboundedSender<Command>,
    id: i64,
    session: u64,
}

impl ScheduledSend {
    pub(super) fn new(
        dir: PathBuf,
        files: usize,
        commands: mpsc::UnboundedSender<Command>,
        id: i64,
        session: u64,
    ) -> Self {
        Self {
            inner: Arc::new(ScheduledSendInner {
                dir,
                unread: AtomicUsize::new(files),
                outcomes: AtomicUsize::new(files),
                failed: std::sync::atomic::AtomicBool::new(false),
                commands,
                id,
                session,
            }),
        }
    }

    /// One file task has read its file. The copies only go once every reader
    /// has the whole file in memory.
    pub(super) fn file_read(&self) {
        if self.decrement(&self.inner.unread) == Some(1) {
            self.remove();
        }
    }

    /// One file's upload finished. The last result settles the scheduled row;
    /// a failed one anywhere marks the whole part failed.
    pub(super) fn file_sent(&self, ok: bool) {
        if !ok {
            self.inner.failed.store(true, Ordering::Release);
        }
        if self.decrement(&self.inner.outcomes) != Some(1) {
            return;
        }
        let error = self
            .inner
            .failed
            .load(Ordering::Acquire)
            .then_some(ScheduledError::UploadFailed);
        let _ = self.inner.commands.send(Command::ScheduledDone {
            session: self.inner.session,
            id: self.inner.id,
            error,
        });
    }

    /// The send was refused before any task started: remove the copies and
    /// never report completion.
    pub(super) fn discard(&self) {
        self.inner.unread.store(0, Ordering::Release);
        self.inner.outcomes.store(0, Ordering::Release);
        self.remove();
    }

    fn decrement(&self, counter: &AtomicUsize) -> Option<usize> {
        let mut left = counter.load(Ordering::Acquire);
        loop {
            if left == 0 {
                return None;
            }
            match counter.compare_exchange_weak(left, left - 1, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return Some(left),
                Err(current) => left = current,
            }
        }
    }

    fn remove(&self) {
        match std::fs::remove_dir_all(&self.inner.dir) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                log::warn!("could not remove a scheduled message's files");
            }
            _ => {}
        }
    }
}

/// One dispatch's outcome, applied to the archive by its caller.
enum Dispatch {
    /// The chat row exists and carries its own failure UI.
    Sent,
    /// The files are uploading; `ScheduledDone` will settle the row.
    Pending,
    Retry,
    Failed(ScheduledError),
}

impl Worker {
    /// Validates and stages a composer submission, then hands it back through
    /// the command channel so only the worker loop writes the archive.
    pub(super) fn schedule_messages(
        &mut self,
        request: u64,
        chat: ChatId,
        due_at: i64,
        parts: Vec<SchedulePart>,
    ) {
        // File the submission under the chat the rest of the archive uses, so
        // a privacy id learned later never leaves a second copy behind.
        let chat = self.canonical_str(&chat);
        let now = crate::util::now();
        if let Some(error) = self.schedule_failure(&chat, due_at, &parts, now) {
            self.emit(Event::ScheduleFailed {
                request,
                chat,
                parts,
                error,
            });
            return;
        }
        let batch = format!("{:016x}", rand::random::<u64>());
        let session = self.account_session;
        let dirs = self.dirs.clone();
        let commands = self.commands.clone();
        let original = parts;
        let task_chat = chat.clone();
        tokio::task::spawn_blocking(move || {
            match prepare_batch(&dirs, &batch, &task_chat, due_at, now, &original) {
                Ok(prepared) => {
                    let _ = commands.send(Command::ScheduledReady {
                        session,
                        request,
                        chat: task_chat,
                        due_at,
                        batch,
                        prepared,
                        original,
                    });
                }
                Err(error) => {
                    let _ = commands.send(Command::ScheduledFailed {
                        session,
                        request,
                        chat: task_chat,
                        parts: original,
                        error,
                    });
                }
            }
        });
    }

    /// A submission this account may store right now.
    fn schedule_failure(
        &self,
        chat: &str,
        due_at: i64,
        parts: &[SchedulePart],
        now: i64,
    ) -> Option<ScheduleFailure> {
        if parts.is_empty() || parts.len() > 1000 {
            return Some(ScheduleFailure::Unavailable);
        }
        if !(now + SCHEDULE_EARLIEST..=now + SCHEDULE_LATEST).contains(&due_at) {
            return Some(ScheduleFailure::InvalidTime);
        }
        // A locked chat's text must not be read before its lock state is
        // known, and an unconfirmed account has no permission answers yet.
        if !self.privacy_ready {
            return Some(ScheduleFailure::Unavailable);
        }
        if self.blocklist.contains(&self.canonical_str(chat)) {
            return Some(ScheduleFailure::Blocked);
        }
        match self.archive.chat(chat) {
            Ok(Some(row)) => {
                if row.left {
                    return Some(ScheduleFailure::Left);
                }
                if row.read_only || row.kind == ChatKind::Broadcast || !row.can_send() {
                    return Some(ScheduleFailure::ReadOnly);
                }
            }
            Ok(None) => return Some(ScheduleFailure::Unavailable),
            Err(_) => return Some(ScheduleFailure::Unavailable),
        }
        for part in parts {
            if part.attachments.is_empty() {
                if part
                    .body
                    .as_deref()
                    .is_none_or(|body| body.trim().is_empty())
                {
                    return Some(ScheduleFailure::Unavailable);
                }
                if part.view_once {
                    return Some(ScheduleFailure::UnsupportedViewOnce);
                }
                continue;
            }
            if part.view_once {
                if part.attachments.len() != 1 {
                    return Some(ScheduleFailure::UnsupportedViewOnce);
                }
                match &part.attachments[0] {
                    ScheduleAttachmentSource::Picture { .. } => {}
                    ScheduleAttachmentSource::File {
                        documents: true, ..
                    } => {
                        return Some(ScheduleFailure::UnsupportedViewOnce);
                    }
                    ScheduleAttachmentSource::File { path, .. } => {
                        if !crate::app::Pending::is_view_once_photo_file(path)
                            && !crate::app::Pending::is_view_once_video_file(path)
                        {
                            return Some(ScheduleFailure::UnsupportedViewOnce);
                        }
                    }
                }
            }
            let documents = match &part.attachments[0] {
                ScheduleAttachmentSource::Picture { .. } => false,
                ScheduleAttachmentSource::File { documents, .. } => *documents,
            };
            for source in &part.attachments {
                match source {
                    ScheduleAttachmentSource::Picture {
                        width,
                        height,
                        rgba,
                    } => {
                        if documents || !picture_fits(*width, *height, rgba) {
                            return Some(if documents {
                                ScheduleFailure::Unavailable
                            } else {
                                ScheduleFailure::MissingFile
                            });
                        }
                    }
                    ScheduleAttachmentSource::File {
                        path,
                        documents: flag,
                    } => {
                        if *flag != documents {
                            return Some(ScheduleFailure::Unavailable);
                        }
                        if !std::fs::metadata(path).is_ok_and(|meta| meta.is_file()) {
                            return Some(ScheduleFailure::MissingFile);
                        }
                    }
                }
            }
        }
        None
    }

    /// Stores the parts staged by `schedule_messages`, or drops their copies
    /// and hands the submission back when the archive refuses them.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn scheduled_ready(
        &mut self,
        session: u64,
        request: u64,
        chat: ChatId,
        due_at: i64,
        batch: String,
        prepared: Vec<NewScheduled>,
        original: Vec<SchedulePart>,
    ) {
        if session != self.account_session {
            // The account these copies were staged for has gone; the next one
            // must not inherit its scheduled text.
            self.remove_scheduled_rows(&prepared);
            return;
        }
        match self.archive.insert_scheduled(&prepared, crate::util::now()) {
            Ok(()) => {
                self.emit_scheduled();
                self.emit(Event::ScheduleStored {
                    request,
                    chat,
                    due_at,
                    batch,
                });
            }
            Err(error) => {
                log::warn!("could not store a scheduled message: {error}");
                self.remove_scheduled_rows(&prepared);
                self.emit(Event::ScheduleFailed {
                    request,
                    chat,
                    parts: original,
                    error: ScheduleFailure::Store,
                });
            }
        }
    }

    pub(super) fn scheduled_failed(
        &self,
        session: u64,
        request: u64,
        chat: ChatId,
        parts: Vec<SchedulePart>,
        error: ScheduleFailure,
    ) {
        if session != self.account_session {
            return;
        }
        self.emit(Event::ScheduleFailed {
            request,
            chat,
            parts,
            error,
        });
    }

    /// Settles a scheduled file part after all its uploads have finished. A
    /// completion from an account that has left, or for a row that is already
    /// gone (cancelled, or cleared with its chat), changes nothing.
    pub(super) fn scheduled_done(&mut self, session: u64, id: i64, error: Option<ScheduledError>) {
        if session != self.account_session {
            return;
        }
        let now = crate::util::now();
        let result = match error {
            Some(error) => self.archive.fail_scheduled(id, error, now),
            None => self.archive.finish_scheduled(id),
        };
        if let Err(failure) = result {
            log::warn!("could not settle a scheduled message: {failure}");
        }
        self.emit_scheduled();
    }

    /// Sends every stored part to the interface, soonest first. Nothing is
    /// shown while private content is withheld: a scheduled message carries
    /// the text of a chat that may turn out to be locked.
    pub(super) fn emit_scheduled(&self) {
        if !self.privacy_ready {
            return;
        }
        match self.archive.scheduled_messages() {
            Ok(rows) => self.emit(Event::Scheduled(rows)),
            Err(error) => log::warn!("could not read scheduled messages: {error}"),
        }
    }

    /// Marks parts a previous run left mid-send, removes item folders no row
    /// claims, and publishes the queue.
    pub(super) fn recover_scheduled(&mut self) {
        match self.archive.recover_sending_scheduled(crate::util::now()) {
            Ok(ids) if !ids.is_empty() => {
                log::info!("marked {} interrupted scheduled sends", ids.len());
            }
            Ok(_) => {}
            Err(error) => log::warn!("could not recover scheduled sends: {error}"),
        }
        self.sweep_scheduled_orphans();
        self.emit_scheduled();
    }

    /// Sends the parts that are due, at most [`SCHEDULED_BATCH`] in one pass.
    /// Only a part that found the link down is requeued; every other refusal
    /// is final.
    pub(super) fn pump_scheduled(&mut self) {
        if !self.status.is_connected() || !self.privacy_ready {
            return;
        }
        let now = crate::util::now();
        let due = match self.archive.scheduled_due(now, SCHEDULED_BATCH) {
            Ok(due) => due,
            Err(error) => {
                log::warn!("could not read scheduled messages: {error}");
                return;
            }
        };
        if due.is_empty() {
            return;
        }
        let mut changed = false;
        for item in due {
            match self.archive.claim_scheduled(item.id, now) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    log::warn!("could not claim a scheduled message: {error}");
                    continue;
                }
            }
            match self.dispatch_scheduled(&item) {
                Dispatch::Sent => {
                    if let Err(error) = self.archive.finish_scheduled(item.id) {
                        log::warn!("could not clear a sent scheduled message: {error}");
                    }
                    changed = true;
                }
                Dispatch::Pending => {
                    // The row stays `sending` until every file task reports;
                    // republish the list so the queue shows that state.
                    changed = true;
                }
                Dispatch::Retry => {
                    if let Err(error) = self.archive.requeue_scheduled(item.id, now + OFFLINE_RETRY)
                    {
                        log::warn!("could not requeue a scheduled message: {error}");
                    }
                }
                Dispatch::Failed(error) => {
                    if let Err(failure) = self.archive.fail_scheduled(item.id, error, now) {
                        log::warn!("could not record a failed scheduled message: {failure}");
                    }
                    changed = true;
                }
            }
        }
        if changed {
            self.emit_scheduled();
        }
    }

    fn dispatch_scheduled(&mut self, item: &ScheduledMessage) -> Dispatch {
        if !self.privacy_ready {
            return Dispatch::Failed(ScheduledError::Unavailable);
        }
        let chat = item.chat.clone();
        if self.blocklist.contains(&self.canonical_str(&chat)) {
            return Dispatch::Failed(ScheduledError::Blocked);
        }
        match self.archive.chat(&chat) {
            Ok(Some(row)) => {
                if row.left {
                    return Dispatch::Failed(ScheduledError::Left);
                }
                if row.read_only || row.kind == ChatKind::Broadcast || !row.can_send() {
                    return Dispatch::Failed(ScheduledError::ReadOnly);
                }
            }
            Ok(None) => return Dispatch::Failed(ScheduledError::Unavailable),
            Err(_) => return Dispatch::Retry,
        }
        if item.attachments.is_empty() {
            let Some(body) = item.body.clone() else {
                return Dispatch::Failed(ScheduledError::Unavailable);
            };
            return match self.send_text(
                chat,
                body,
                item.quoting.clone(),
                item.mentions.clone(),
                None,
            ) {
                Ok(()) => Dispatch::Sent,
                Err(refused) => scheduled_refusal(refused.reason),
            };
        }
        let Some(dir) = item.dir.as_deref() else {
            return Dispatch::Failed(ScheduledError::MissingFile);
        };
        let Some(item_dir) = self.dirs.scheduled_item_dir(dir) else {
            return Dispatch::Failed(ScheduledError::MissingFile);
        };
        let mut paths = Vec::with_capacity(item.attachments.len());
        for attachment in &item.attachments {
            if !safe_file_component(&attachment.file) {
                return Dispatch::Failed(ScheduledError::MissingFile);
            }
            let path = item_dir
                .join(attachment.slot.to_string())
                .join(&attachment.file);
            if !path.is_file() {
                return Dispatch::Failed(ScheduledError::MissingFile);
            }
            paths.push(path);
        }
        let documents = item.attachments[0].documents;
        if paths.is_empty() {
            return Dispatch::Failed(ScheduledError::MissingFile);
        }
        let scheduled = ScheduledSend::new(
            item_dir,
            paths.len(),
            self.commands.clone(),
            item.id,
            self.account_session,
        );
        match self.send_files(
            chat,
            paths,
            FileSendOptions {
                documents,
                view_once: item.view_once,
            },
            item.body.clone(),
            item.mentions.clone(),
            item.quoting.clone(),
            Some(scheduled.clone()),
        ) {
            Ok(()) => Dispatch::Pending,
            Err(refused) => {
                scheduled.discard();
                scheduled_refusal(refused.reason)
            }
        }
    }

    /// Drops a whole submission unless one of its parts is being sent now.
    pub(super) fn cancel_scheduled(&mut self, batch: String) {
        match self.archive.cancel_scheduled_batch(&batch) {
            Ok(Some(dirs)) => {
                self.drop_scheduled_dirs(&dirs);
                self.emit(Event::ScheduledCancelled {
                    batch,
                    cancelled: true,
                });
                self.emit_scheduled();
            }
            Ok(None) => self.emit(Event::ScheduledCancelled {
                batch,
                cancelled: false,
            }),
            Err(error) => {
                log::warn!("could not cancel scheduled messages: {error}");
                self.emit(Event::ScheduledCancelled {
                    batch,
                    cancelled: false,
                });
            }
        }
    }

    /// Removes the item folders a just-cleared chat reported.
    pub(super) fn drop_scheduled_dirs(&self, names: &[String]) {
        for name in names {
            let Some(dir) = self.dirs.scheduled_item_dir(name) else {
                continue;
            };
            if let Err(error) = std::fs::remove_dir_all(&dir)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("could not remove a scheduled message's files");
            }
        }
    }

    fn remove_scheduled_rows(&self, rows: &[NewScheduled]) {
        let dirs: Vec<String> = rows.iter().filter_map(|row| row.dir.clone()).collect();
        self.drop_scheduled_dirs(&dirs);
    }

    /// Item folders no archive row expects any more, as a run that crashed
    /// between writing files and storing its rows leaves.
    fn sweep_scheduled_orphans(&self) {
        let root = self.dirs.scheduled_dir();
        let live: std::collections::HashSet<String> = match self.archive.scheduled_dirs() {
            Ok(dirs) => dirs.into_iter().collect(),
            Err(error) => {
                log::warn!("could not read scheduled message folders: {error}");
                return;
            }
        };
        let entries = match std::fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) => {
                log::warn!("could not read the scheduled message folder");
                return;
            }
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if live.contains(&name) || self.dirs.scheduled_item_dir(&name).is_none() {
                continue;
            }
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            if std::fs::remove_dir_all(entry.path()).is_ok() {
                removed += 1;
            }
        }
        if removed > 0 {
            log::info!("removed {removed} unused scheduled message folders");
        }
    }
}

fn scheduled_refusal(reason: Refusal) -> Dispatch {
    match reason {
        Refusal::Offline => Dispatch::Retry,
        Refusal::Blocked => Dispatch::Failed(ScheduledError::Blocked),
        Refusal::QuoteUnavailable => Dispatch::Failed(ScheduledError::QuoteUnavailable),
        Refusal::UnsupportedViewOnce => Dispatch::Failed(ScheduledError::UnsupportedViewOnce),
    }
}

/// Stages every part's attachments under `state/scheduled`, returning the
/// rows ready to store. On failure every folder made here is removed.
fn prepare_batch(
    dirs: &AccountDirs,
    batch: &str,
    chat: &str,
    due_at: i64,
    now: i64,
    parts: &[SchedulePart],
) -> std::result::Result<Vec<NewScheduled>, ScheduleFailure> {
    if parts.is_empty() || parts.len() > 1000 {
        return Err(ScheduleFailure::Unavailable);
    }
    if batch.len() != 16
        || !batch
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(ScheduleFailure::Store);
    }
    let mut created = Vec::new();
    let result = (|| {
        let mut rows = Vec::with_capacity(parts.len());
        for (index, part) in parts.iter().enumerate() {
            let position = index as u32;
            let body = part
                .body
                .clone()
                .filter(|body| !body.trim().is_empty() || part.attachments.is_empty());
            let display = part.display.clone().or_else(|| body.clone());
            let mut attachments = Vec::with_capacity(part.attachments.len());
            let dir = if part.attachments.is_empty() {
                None
            } else {
                let name = item_name(batch, position).ok_or(ScheduleFailure::Store)?;
                let item_dir = dirs
                    .scheduled_item_dir(&name)
                    .ok_or(ScheduleFailure::Store)?;
                created.push(item_dir.clone());
                create_dir_private(&item_dir).map_err(|_| ScheduleFailure::Store)?;
                for (slot, source) in part.attachments.iter().enumerate() {
                    let slot_dir = item_dir.join(slot.to_string());
                    create_dir_private(&slot_dir).map_err(|_| ScheduleFailure::Store)?;
                    let attachment = stage_attachment(source, slot as u32, &slot_dir)?;
                    attachments.push(attachment);
                }
                Some(name)
            };
            rows.push(NewScheduled {
                batch: batch.to_owned(),
                position,
                chat: chat.to_owned(),
                created_at: now,
                due_at,
                body,
                display,
                mentions: part.mentions.clone(),
                quoting: part.quoting.clone(),
                view_once: part.view_once,
                attachments,
                dir,
            });
        }
        Ok(rows)
    })();
    match result {
        Ok(rows) => Ok(rows),
        Err(error) => {
            for dir in created.iter().rev() {
                let _ = std::fs::remove_dir_all(dir);
            }
            Err(error)
        }
    }
}

fn stage_attachment(
    source: &ScheduleAttachmentSource,
    slot: u32,
    slot_dir: &Path,
) -> std::result::Result<ScheduledAttachment, ScheduleFailure> {
    match source {
        ScheduleAttachmentSource::Picture {
            width,
            height,
            rgba,
        } => {
            if !picture_fits(*width, *height, rgba) {
                return Err(ScheduleFailure::MissingFile);
            }
            let image = image::RgbaImage::from_raw(*width, *height, rgba.as_ref().clone())
                .ok_or(ScheduleFailure::MissingFile)?;
            let bytes = encode_jpeg(&image::DynamicImage::ImageRgba8(image), 88)
                .map_err(|_| ScheduleFailure::MissingFile)?;
            let file = "photo.jpg".to_owned();
            write_atomic(&slot_dir.join(&file), &bytes)?;
            Ok(ScheduledAttachment {
                slot,
                file,
                name: String::new(),
                documents: false,
                width: Some(*width),
                height: Some(*height),
            })
        }
        ScheduleAttachmentSource::File { path, documents } => {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let file = sanitized_file_name(&name, "file");
            let target = slot_dir.join(&file);
            copy_file_atomic(path, &target)?;
            Ok(ScheduledAttachment {
                slot,
                file,
                name,
                documents: *documents,
                width: None,
                height: None,
            })
        }
    }
}

fn picture_fits(width: u32, height: u32, rgba: &[u8]) -> bool {
    width > 0
        && height > 0
        && (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .is_some_and(|expected| expected == rgba.len())
}

/// A file name with no directory part and only characters every filesystem
/// keeps. Empty names fall back to `fallback`.
fn sanitized_file_name(name: &str, fallback: &str) -> String {
    let name = Path::new(name)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(fallback);
    let sanitized: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    let sanitized = sanitized.trim_matches('.').to_owned();
    if sanitized.is_empty() {
        fallback.to_owned()
    } else {
        sanitized
    }
}

fn safe_file_component(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_')
        })
}

fn item_name(batch: &str, position: u32) -> Option<String> {
    (position <= 999).then(|| format!("{batch}-{position}"))
}

fn create_dir_private(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

fn create_file_private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Writes `bytes` beside their destination and renames them into place, so a
/// half-written file is never read as an attachment.
fn write_atomic(target: &Path, bytes: &[u8]) -> std::result::Result<(), ScheduleFailure> {
    let staging = staging_path(target).ok_or(ScheduleFailure::Store)?;
    let mut file = create_file_private(&staging).map_err(|_| ScheduleFailure::Store)?;
    if file.write_all(bytes).is_err() {
        let _ = std::fs::remove_file(&staging);
        return Err(ScheduleFailure::Store);
    }
    if file.flush().is_err() {
        let _ = std::fs::remove_file(&staging);
        return Err(ScheduleFailure::Store);
    }
    drop(file);
    std::fs::rename(&staging, target).map_err(|_| {
        let _ = std::fs::remove_file(&staging);
        ScheduleFailure::Store
    })
}

/// Copies a source file beside its destination and renames it into place.
fn copy_file_atomic(source: &Path, target: &Path) -> std::result::Result<(), ScheduleFailure> {
    let mut input = std::fs::File::open(source).map_err(|_| ScheduleFailure::MissingFile)?;
    let staging = staging_path(target).ok_or(ScheduleFailure::Store)?;
    let mut output = create_file_private(&staging).map_err(|_| ScheduleFailure::Store)?;
    let copied = std::io::copy(&mut input, &mut output);
    let flushed = copied.and_then(|_| output.flush());
    drop(output);
    if flushed.is_err() {
        let _ = std::fs::remove_file(&staging);
        return Err(ScheduleFailure::Store);
    }
    std::fs::rename(&staging, target).map_err(|_| {
        let _ = std::fs::remove_file(&staging);
        ScheduleFailure::Store
    })
}

fn staging_path(target: &Path) -> Option<PathBuf> {
    let parent = target.parent()?;
    let name = target.file_name()?.to_string_lossy();
    Some(parent.join(format!(".{name}.{:016x}.part", rand::random::<u64>())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ScheduledStatus;

    const PEER: &str = "15550002222@s.whatsapp.net";

    fn roots() -> (tempfile::TempDir, AccountDirs) {
        let root = tempfile::tempdir().unwrap();
        let dirs = crate::paths::AppDirs::under(root.path()).as_account();
        dirs.ensure().unwrap();
        (root, dirs)
    }

    fn text_part(body: &str) -> SchedulePart {
        SchedulePart {
            body: Some(body.into()),
            display: Some(body.into()),
            mentions: Vec::new(),
            quoting: None,
            view_once: false,
            attachments: Vec::new(),
        }
    }

    #[test]
    fn a_text_part_is_stored_without_a_folder() {
        let (_root, dirs) = roots();
        let rows = prepare_batch(
            &dirs,
            "0123456789abcdef",
            PEER,
            5_000,
            1_000,
            &[text_part("later")],
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].position, 0);
        assert_eq!(rows[0].body.as_deref(), Some("later"));
        assert_eq!(rows[0].display.as_deref(), Some("later"));
        assert!(rows[0].attachments.is_empty());
        assert_eq!(rows[0].dir, None);
        assert!(!dirs.scheduled_dir().exists());
    }

    #[test]
    fn a_file_is_copied_into_its_slot_and_keeps_its_display_name() {
        let (root, dirs) = roots();
        let source = root.path().join("Quarterly report.pdf");
        std::fs::write(&source, b"fixture bytes").unwrap();
        let part = SchedulePart {
            body: Some("caption".into()),
            display: Some("caption".into()),
            mentions: Vec::new(),
            quoting: None,
            view_once: false,
            attachments: vec![ScheduleAttachmentSource::File {
                path: source,
                documents: true,
            }],
        };
        let rows = prepare_batch(&dirs, "0123456789abcdef", PEER, 5_000, 1_000, &[part]).unwrap();
        let attachment = &rows[0].attachments[0];
        assert_eq!(attachment.slot, 0);
        assert_eq!(attachment.name, "Quarterly report.pdf");
        assert_eq!(attachment.file, "Quarterly_report.pdf");
        assert!(attachment.documents);
        assert!(attachment.width.is_none());
        let stored = dirs
            .scheduled_item_dir("0123456789abcdef-0")
            .unwrap()
            .join("0")
            .join(&attachment.file);
        assert_eq!(std::fs::read(stored).unwrap(), b"fixture bytes");
    }

    #[test]
    fn a_picture_is_encoded_as_jpeg_at_its_original_size() {
        let (_root, dirs) = roots();
        let rgba = Arc::new(vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
        ]);
        let part = SchedulePart {
            body: None,
            display: None,
            mentions: Vec::new(),
            quoting: None,
            view_once: true,
            attachments: vec![ScheduleAttachmentSource::Picture {
                width: 2,
                height: 2,
                rgba,
            }],
        };
        let rows = prepare_batch(&dirs, "0123456789abcdef", PEER, 5_000, 1_000, &[part]).unwrap();
        let attachment = &rows[0].attachments[0];
        assert_eq!(attachment.file, "photo.jpg");
        assert_eq!(attachment.width, Some(2));
        assert_eq!(attachment.height, Some(2));
        assert!(!attachment.documents);
        let stored = dirs
            .scheduled_item_dir("0123456789abcdef-0")
            .unwrap()
            .join("0")
            .join(&attachment.file);
        let image = image::open(stored).expect("JPEG");
        assert_eq!((image.width(), image.height()), (2, 2));
    }

    #[test]
    fn a_failed_prepare_leaves_no_item_folder() {
        let (root, dirs) = roots();
        let good = root.path().join("good.txt");
        std::fs::write(&good, b"good").unwrap();
        let part = SchedulePart {
            body: None,
            display: None,
            mentions: Vec::new(),
            quoting: None,
            view_once: false,
            attachments: vec![
                ScheduleAttachmentSource::File {
                    path: good,
                    documents: true,
                },
                ScheduleAttachmentSource::File {
                    path: root.path().join("gone.txt"),
                    documents: true,
                },
            ],
        };
        assert_eq!(
            prepare_batch(&dirs, "0123456789abcdef", PEER, 5_000, 1_000, &[part]).unwrap_err(),
            ScheduleFailure::MissingFile
        );
        assert!(
            !dirs
                .scheduled_item_dir("0123456789abcdef-0")
                .unwrap()
                .exists(),
            "the partial copy went with the failure"
        );
    }

    #[test]
    fn an_invalid_picture_is_missing_its_pixels() {
        let (_root, dirs) = roots();
        let part = SchedulePart {
            body: None,
            display: None,
            mentions: Vec::new(),
            quoting: None,
            view_once: false,
            attachments: vec![ScheduleAttachmentSource::Picture {
                width: 2,
                height: 2,
                rgba: Arc::new(vec![0; 4]),
            }],
        };
        assert_eq!(
            prepare_batch(&dirs, "0123456789abcdef", PEER, 5_000, 1_000, &[part]).unwrap_err(),
            ScheduleFailure::MissingFile
        );
    }

    fn scheduled_send(
        files: usize,
    ) -> (
        tempfile::TempDir,
        PathBuf,
        mpsc::UnboundedReceiver<Command>,
        ScheduledSend,
    ) {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("item");
        std::fs::create_dir_all(dir.join("0")).unwrap();
        for index in 0..files {
            std::fs::write(dir.join("0").join(format!("file-{index}")), b"x").unwrap();
        }
        let (commands, inbox) = mpsc::unbounded_channel();
        let send = ScheduledSend::new(dir.clone(), files, commands, 7, 3);
        (root, dir, inbox, send)
    }

    #[test]
    fn two_successful_files_report_one_done_without_an_error() {
        let (_root, dir, mut inbox, send) = scheduled_send(2);
        send.file_read();
        assert!(dir.exists(), "one file is still to be read");
        send.file_read();
        assert!(!dir.exists(), "the copies went after the last read");

        send.file_sent(true);
        assert!(inbox.try_recv().is_err(), "one file is still uploading");
        send.file_sent(true);
        assert!(matches!(
            inbox.try_recv().unwrap(),
            Command::ScheduledDone {
                session: 3,
                id: 7,
                error: None
            }
        ));
        assert!(inbox.try_recv().is_err(), "exactly one completion");
        // A repeated report after the last is harmless.
        send.file_sent(true);
        assert!(inbox.try_recv().is_err());
    }

    #[test]
    fn one_failed_file_reports_upload_failed() {
        let (_root, _dir, mut inbox, send) = scheduled_send(2);
        send.file_sent(true);
        send.file_sent(false);
        assert!(matches!(
            inbox.try_recv().unwrap(),
            Command::ScheduledDone {
                session: 3,
                id: 7,
                error: Some(ScheduledError::UploadFailed)
            }
        ));
        assert!(inbox.try_recv().is_err());
    }

    #[test]
    fn a_refused_send_discards_the_copies_without_reporting_completion() {
        let (_root, dir, mut inbox, send) = scheduled_send(2);
        send.discard();
        assert!(!dir.exists());
        assert!(inbox.try_recv().is_err(), "a refusal never settles the row");
        // A task that was cancelled mid-flight cannot report either.
        send.file_sent(false);
        assert!(inbox.try_recv().is_err());
    }

    /// The worker's archive and command channels, with its directories made.
    fn worker_with_dirs() -> (
        Worker,
        std::sync::mpsc::Receiver<Event>,
        mpsc::UnboundedReceiver<Command>,
    ) {
        let (worker, events, inbox, _wa) = super::super::tests::worker();
        worker.dirs.ensure().unwrap();
        (worker, events, inbox)
    }

    fn store_chat(worker: &Worker, chat: &str, left: bool, read_only: bool) {
        worker.archive.ensure_chat(chat, "Fixture").unwrap();
        worker
            .archive
            .set_group_info(chat, None, &[], read_only)
            .unwrap();
        worker.archive.set_left(chat, left).unwrap();
    }

    fn scheduled_row(chat: &str, due_at: i64, batch: &str) -> NewScheduled {
        NewScheduled {
            batch: batch.into(),
            position: 0,
            chat: chat.into(),
            created_at: 100,
            due_at,
            body: Some("later".into()),
            display: Some("later".into()),
            mentions: Vec::new(),
            quoting: None,
            view_once: false,
            attachments: Vec::new(),
            dir: None,
        }
    }

    #[tokio::test]
    async fn scheduling_refuses_times_outside_the_window() {
        let (mut worker, events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        for due_at in [now + 60, now + SCHEDULE_LATEST + 60] {
            worker
                .handle_command(Command::ScheduleMessages {
                    request: 1,
                    chat: PEER.into(),
                    due_at,
                    parts: vec![text_part("later")],
                })
                .await;
            assert!(matches!(
                events.try_recv().unwrap(),
                Event::ScheduleFailed {
                    error: ScheduleFailure::InvalidTime,
                    ..
                }
            ));
        }
    }

    #[tokio::test]
    async fn scheduling_refuses_a_read_only_chat() {
        let (mut worker, events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, true);
        worker
            .handle_command(Command::ScheduleMessages {
                request: 1,
                chat: PEER.into(),
                due_at: crate::util::now() + SCHEDULE_EARLIEST + 1,
                parts: vec![text_part("later")],
            })
            .await;
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::ScheduleFailed {
                error: ScheduleFailure::ReadOnly,
                ..
            }
        ));
    }

    #[test]
    fn scheduling_view_once_allows_one_mp4_only() {
        let (worker, _events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let root = tempfile::tempdir().unwrap();
        let now = crate::util::now();
        let due_at = now + SCHEDULE_EARLIEST + 1;
        let file = |name: &str| {
            let path = root.path().join(name);
            std::fs::write(&path, b"fixture").unwrap();
            path
        };
        let part = |paths: Vec<PathBuf>, documents: bool| SchedulePart {
            body: Some("caption".into()),
            display: Some("caption".into()),
            mentions: Vec::new(),
            quoting: None,
            view_once: true,
            attachments: paths
                .into_iter()
                .map(|path| ScheduleAttachmentSource::File { path, documents })
                .collect(),
        };
        let mp4 = file("clip.mp4");
        assert_eq!(
            worker.schedule_failure(PEER, due_at, &[part(vec![mp4.clone()], false)], now),
            None,
            "one MP4 can be scheduled view-once"
        );
        assert_eq!(
            worker.schedule_failure(PEER, due_at, &[part(vec![file("clip.mov")], false)], now),
            Some(ScheduleFailure::UnsupportedViewOnce)
        );
        assert_eq!(
            worker.schedule_failure(
                PEER,
                due_at,
                &[part(vec![mp4.clone(), file("second.mp4")], false)],
                now
            ),
            Some(ScheduleFailure::UnsupportedViewOnce)
        );
        assert_eq!(
            worker.schedule_failure(PEER, due_at, &[part(vec![mp4], true)], now),
            Some(ScheduleFailure::UnsupportedViewOnce)
        );
    }

    #[tokio::test]
    async fn scheduling_stores_text_and_announces_it() {
        let (mut worker, events, mut inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        worker
            .handle_command(Command::ScheduleMessages {
                request: 7,
                chat: PEER.into(),
                due_at: crate::util::now() + SCHEDULE_EARLIEST + 1,
                parts: vec![text_part("later")],
            })
            .await;
        let ready = tokio::time::timeout(std::time::Duration::from_secs(5), inbox.recv())
            .await
            .expect("scheduling stalled")
            .expect("worker stopped");
        assert!(matches!(ready, Command::ScheduledReady { .. }));
        worker.handle_command(ready).await;
        let stored = worker.archive.scheduled_messages().unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].status, ScheduledStatus::Queued);
        assert_eq!(stored[0].body.as_deref(), Some("later"));
        assert_eq!(stored[0].chat, PEER);
        let mut stored_event = false;
        let mut list_event = false;
        for event in events.try_iter() {
            match event {
                Event::ScheduleStored {
                    request: 7, chat, ..
                } if chat == PEER => stored_event = true,
                Event::Scheduled(rows) if rows.len() == 1 => list_event = true,
                _ => {}
            }
        }
        assert!(stored_event, "the toast-driving event");
        assert!(list_event, "the queue snapshot");
    }

    #[test]
    fn a_store_failure_returns_the_parts_and_removes_their_copies() {
        let (mut worker, events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        let mut prepared = scheduled_row(PEER, now + SCHEDULE_EARLIEST, "0123456789abcdef");
        prepared.dir = Some("0123456789abcdef-0".into());
        prepared.attachments = vec![ScheduledAttachment {
            slot: 0,
            file: "later.jpg".into(),
            name: "later.jpg".into(),
            documents: false,
            width: None,
            height: None,
        }];
        let dir = worker
            .dirs
            .scheduled_item_dir("0123456789abcdef-0")
            .unwrap();
        std::fs::create_dir_all(dir.join("0")).unwrap();
        std::fs::write(dir.join("0/later.jpg"), b"x").unwrap();
        crate::archive::tests::reject_scheduled(&worker.archive);
        worker.scheduled_ready(
            worker.account_session,
            4,
            PEER.into(),
            prepared.due_at,
            "0123456789abcdef".into(),
            vec![prepared],
            vec![text_part("later")],
        );
        assert!(!dir.exists(), "the copies go with the refused insert");
        assert!(worker.archive.scheduled_messages().unwrap().is_empty());
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::ScheduleFailed {
                request: 4,
                error: ScheduleFailure::Store,
                ..
            }
        )));
    }

    #[test]
    fn a_completion_from_a_previous_account_is_dropped() {
        let (mut worker, events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        let mut prepared = scheduled_row(PEER, now + SCHEDULE_EARLIEST, "0123456789abcdef");
        prepared.dir = Some("0123456789abcdef-0".into());
        let dir = worker
            .dirs
            .scheduled_item_dir("0123456789abcdef-0")
            .unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("file"), b"x").unwrap();
        let stale_session = worker.account_session;
        worker.account_session = worker.account_session.wrapping_add(1);
        worker.scheduled_ready(
            stale_session,
            4,
            PEER.into(),
            prepared.due_at,
            "0123456789abcdef".into(),
            vec![prepared],
            vec![text_part("later")],
        );
        assert!(
            worker.archive.scheduled_messages().unwrap().is_empty(),
            "the next account inherited a scheduled row"
        );
        assert!(!dir.exists(), "the previous account's copies went");
        assert!(
            events
                .try_iter()
                .all(|event| !matches!(event, Event::ScheduleStored { .. } | Event::Scheduled(_)))
        );
    }

    #[tokio::test]
    async fn due_parts_are_claimed_in_order_up_to_the_batch_limit() {
        let (mut worker, _events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        for index in 0..12 {
            worker
                .archive
                .insert_scheduled(
                    &[scheduled_row(
                        PEER,
                        now - 100 + index,
                        &format!("{index:016x}"),
                    )],
                    now,
                )
                .unwrap();
        }
        worker.pump_scheduled();
        let rows = worker.archive.scheduled_messages().unwrap();
        assert_eq!(rows.len(), 12);
        let requeued: Vec<_> = rows
            .iter()
            .filter(|row| row.attempts == 1)
            .map(|row| row.due_at)
            .collect();
        assert_eq!(requeued.len(), SCHEDULED_BATCH);
        // The earliest ten were tried; the two latest are untouched.
        assert_eq!(
            requeued,
            (0..SCHEDULED_BATCH as i64)
                .map(|i| now - 100 + i)
                .collect::<Vec<_>>()
        );
        let untouched: Vec<_> = rows
            .iter()
            .filter(|row| row.attempts == 0)
            .map(|row| row.due_at)
            .collect();
        assert_eq!(untouched, [now - 100 + 10, now - 100 + 11]);
    }

    #[tokio::test]
    async fn an_offline_send_is_requeued_without_changing_the_list() {
        let (mut worker, events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        worker
            .archive
            .insert_scheduled(&[scheduled_row(PEER, now - 1, "0123456789abcdef")], now)
            .unwrap();
        worker.pump_scheduled();
        let stored = &worker.archive.scheduled_messages().unwrap()[0];
        assert_eq!(stored.status, ScheduledStatus::Queued);
        assert_eq!(stored.attempts, 1);
        assert!(stored.next_attempt_at >= now + OFFLINE_RETRY);
        assert!(
            events
                .try_iter()
                .all(|event| !matches!(event, Event::Scheduled(_))),
            "a retry does not move the queue"
        );
    }

    #[tokio::test]
    async fn a_missing_attachment_fails_permanently() {
        let (mut worker, events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        let mut row = scheduled_row(PEER, now - 1, "0123456789abcdef");
        row.dir = Some("0123456789abcdef-0".into());
        row.attachments = vec![ScheduledAttachment {
            slot: 0,
            file: "gone.jpg".into(),
            name: "gone.jpg".into(),
            documents: false,
            width: Some(1),
            height: Some(1),
        }];
        // The row exists but its folder was swept.
        worker.archive.insert_scheduled(&[row], now).unwrap();
        worker.pump_scheduled();
        let stored = &worker.archive.scheduled_messages().unwrap()[0];
        assert_eq!(stored.status, ScheduledStatus::Failed);
        assert_eq!(stored.error, Some(ScheduledError::MissingFile));
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::Scheduled(rows)
                if rows.len() == 1 && rows[0].status == ScheduledStatus::Failed
        )));
    }

    #[tokio::test]
    async fn a_quote_that_vanished_fails_with_its_own_reason() {
        let (mut worker, _events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        let mut row = scheduled_row(PEER, now - 1, "0123456789abcdef");
        row.quoting = Some(crate::model::ReplyTarget {
            id: "missing".into(),
            chat: None,
        });
        worker.archive.insert_scheduled(&[row], now).unwrap();
        worker.pump_scheduled();
        let stored = &worker.archive.scheduled_messages().unwrap()[0];
        assert_eq!(stored.status, ScheduledStatus::Failed);
        assert_eq!(stored.error, Some(ScheduledError::QuoteUnavailable));
    }

    #[tokio::test]
    async fn a_removed_chat_fails_rather_than_retrying_forever() {
        let (mut worker, _events, _inbox) = worker_with_dirs();
        let now = crate::util::now();
        worker
            .archive
            .insert_scheduled(&[scheduled_row(PEER, now - 1, "0123456789abcdef")], now)
            .unwrap();
        worker.pump_scheduled();
        let stored = &worker.archive.scheduled_messages().unwrap()[0];
        assert_eq!(stored.status, ScheduledStatus::Failed);
        assert_eq!(stored.error, Some(ScheduledError::Unavailable));
    }

    #[tokio::test]
    async fn a_group_that_stopped_accepting_sends_fails_with_its_own_reason() {
        for (left, read_only, expected) in [
            (false, true, ScheduledError::ReadOnly),
            (true, false, ScheduledError::Left),
        ] {
            let (mut worker, _events, _inbox) = worker_with_dirs();
            store_chat(&worker, PEER, left, read_only);
            let now = crate::util::now();
            worker
                .archive
                .insert_scheduled(&[scheduled_row(PEER, now - 1, "0123456789abcdef")], now)
                .unwrap();
            worker.pump_scheduled();
            let stored = &worker.archive.scheduled_messages().unwrap()[0];
            assert_eq!(stored.status, ScheduledStatus::Failed);
            assert_eq!(stored.error, Some(expected));
        }
    }

    /// A scheduled body is a chat's text: it waits with the rest of the
    /// private content when the phone's lock state is still unknown.
    #[test]
    fn the_scheduled_list_waits_for_privacy() {
        let (mut worker, events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        worker
            .archive
            .insert_scheduled(&[scheduled_row(PEER, now - 1, "0123456789abcdef")], now)
            .unwrap();
        worker.privacy_ready = false;
        worker.emit_scheduled();
        assert!(
            events
                .try_iter()
                .all(|event| !matches!(event, Event::Scheduled(_))),
            "private text was sent before the locks were known"
        );
        worker.reveal_private_content();
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::Scheduled(rows) if rows.len() == 1
        )));
    }

    #[test]
    fn a_completion_from_an_old_session_leaves_the_current_row_alone() {
        let (mut worker, events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        let mut row = scheduled_row(PEER, now - 1, "0123456789abcdef");
        row.dir = Some("0123456789abcdef-0".into());
        row.attachments = vec![ScheduledAttachment {
            slot: 0,
            file: "later.jpg".into(),
            name: "later.jpg".into(),
            documents: false,
            width: None,
            height: None,
        }];
        worker.archive.insert_scheduled(&[row], now).unwrap();
        let id = worker.archive.scheduled_messages().unwrap()[0].id;
        assert!(worker.archive.claim_scheduled(id, now).unwrap());
        let old_session = worker.account_session;
        worker.account_session = worker.account_session.wrapping_add(1);
        worker.scheduled_done(old_session, id, None);
        worker.scheduled_done(old_session, id, Some(ScheduledError::UploadFailed));
        let stored = worker.archive.scheduled_messages().unwrap();
        assert_eq!(stored.len(), 1, "the new account's row was deleted");
        assert_eq!(stored[0].status, ScheduledStatus::Sending);
        assert_eq!(stored[0].error, None);
        assert!(
            events
                .try_iter()
                .all(|event| !matches!(event, Event::Scheduled(_))),
            "a departed session published the new queue"
        );

        let session = worker.account_session;
        worker.scheduled_done(session, id, None);
        assert!(worker.archive.scheduled_messages().unwrap().is_empty());
    }

    #[test]
    fn an_accepted_file_send_stays_sending_until_completion() {
        let (mut worker, events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        let mut row = scheduled_row(PEER, now - 1, "0123456789abcdef");
        row.dir = Some("0123456789abcdef-0".into());
        row.attachments = vec![ScheduledAttachment {
            slot: 0,
            file: "later.jpg".into(),
            name: "later.jpg".into(),
            documents: false,
            width: None,
            height: None,
        }];
        worker.archive.insert_scheduled(&[row], now).unwrap();
        let id = worker.archive.scheduled_messages().unwrap()[0].id;
        let dir = worker
            .dirs
            .scheduled_item_dir("0123456789abcdef-0")
            .unwrap();
        std::fs::create_dir_all(dir.join("0")).unwrap();
        std::fs::write(dir.join("0/later.jpg"), b"x").unwrap();
        assert!(worker.archive.claim_scheduled(id, now).unwrap());
        // The pump does not touch a row another task is uploading.
        worker.pump_scheduled();
        assert_eq!(
            worker.archive.scheduled_messages().unwrap()[0].status,
            ScheduledStatus::Sending
        );
        let session = worker.account_session;
        worker.scheduled_done(session, id, None);
        assert!(worker.archive.scheduled_messages().unwrap().is_empty());
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::Scheduled(rows) if rows.is_empty()
        )));
    }

    #[test]
    fn a_failed_file_completion_marks_upload_failed() {
        let (mut worker, events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        let mut row = scheduled_row(PEER, now - 1, "0123456789abcdef");
        row.dir = Some("0123456789abcdef-0".into());
        row.attachments = vec![ScheduledAttachment {
            slot: 0,
            file: "later.jpg".into(),
            name: "later.jpg".into(),
            documents: false,
            width: None,
            height: None,
        }];
        worker.archive.insert_scheduled(&[row], now).unwrap();
        let id = worker.archive.scheduled_messages().unwrap()[0].id;
        assert!(worker.archive.claim_scheduled(id, now).unwrap());
        let session = worker.account_session;
        worker.scheduled_done(session, id, Some(ScheduledError::UploadFailed));
        let stored = worker.archive.scheduled_messages().unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].status, ScheduledStatus::Failed);
        assert_eq!(stored[0].error, Some(ScheduledError::UploadFailed));
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::Scheduled(rows)
                if rows.len() == 1 && rows[0].status == ScheduledStatus::Failed
        )));
    }

    #[test]
    fn startup_recovery_removes_item_folders_no_row_claims() {
        let (mut worker, _events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        let mut row = scheduled_row(PEER, now + SCHEDULE_EARLIEST, "0123456789abcdef");
        row.dir = Some("0123456789abcdef-0".into());
        worker.archive.insert_scheduled(&[row], now).unwrap();
        let live = worker
            .dirs
            .scheduled_item_dir("0123456789abcdef-0")
            .unwrap();
        let orphan = worker
            .dirs
            .scheduled_item_dir("fedcba9876543210-0")
            .unwrap();
        std::fs::create_dir_all(&live).unwrap();
        std::fs::create_dir_all(&orphan).unwrap();
        let unrelated = worker.dirs.scheduled_dir().join("not-an-item");
        std::fs::create_dir_all(&unrelated).unwrap();
        worker.recover_scheduled();
        assert!(live.exists(), "the archive still expects this one");
        assert!(!orphan.exists(), "a crashed preparation left it");
        assert!(unrelated.exists(), "only item folders are swept");
    }

    #[test]
    fn startup_recovery_marks_an_interrupted_send_failed() {
        let (mut worker, _events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        worker
            .archive
            .insert_scheduled(&[scheduled_row(PEER, now - 1, "0123456789abcdef")], now)
            .unwrap();
        let id = worker.archive.scheduled_messages().unwrap()[0].id;
        assert!(worker.archive.claim_scheduled(id, now).unwrap());
        worker.recover_scheduled();
        let stored = &worker.archive.scheduled_messages().unwrap()[0];
        assert_eq!(stored.status, ScheduledStatus::Failed);
        assert_eq!(stored.error, Some(ScheduledError::Interrupted));
    }

    #[test]
    fn cancelling_removes_queued_parts_and_their_files_but_not_a_sending_one() {
        let (mut worker, events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        let mut first = scheduled_row(PEER, now - 1, "0123456789abcdef");
        first.dir = Some("0123456789abcdef-0".into());
        let mut second = scheduled_row(PEER, now, "0123456789abcdef");
        second.position = 1;
        second.dir = Some("0123456789abcdef-1".into());
        worker
            .archive
            .insert_scheduled(&[first, second], now)
            .unwrap();
        for name in ["0123456789abcdef-0", "0123456789abcdef-1"] {
            let dir = worker.dirs.scheduled_item_dir(name).unwrap();
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("file"), b"x").unwrap();
        }
        let ids: Vec<i64> = worker
            .archive
            .scheduled_messages()
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert!(worker.archive.claim_scheduled(ids[0], now).unwrap());
        worker.cancel_scheduled("0123456789abcdef".into());
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::ScheduledCancelled {
                cancelled: false,
                ..
            }
        )));
        assert_eq!(worker.archive.scheduled_messages().unwrap().len(), 2);

        worker.archive.requeue_scheduled(ids[0], now).unwrap();
        worker.cancel_scheduled("0123456789abcdef".into());
        assert!(worker.archive.scheduled_messages().unwrap().is_empty());
        for name in ["0123456789abcdef-0", "0123456789abcdef-1"] {
            assert!(!worker.dirs.scheduled_item_dir(name).unwrap().exists());
        }
    }

    #[tokio::test]
    async fn clearing_a_chat_removes_its_scheduled_files() {
        let (mut worker, events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        let mut row = scheduled_row(PEER, now + SCHEDULE_EARLIEST, "0123456789abcdef");
        row.dir = Some("0123456789abcdef-0".into());
        row.attachments = vec![ScheduledAttachment {
            slot: 0,
            file: "later.jpg".into(),
            name: "later.jpg".into(),
            documents: false,
            width: None,
            height: None,
        }];
        worker.archive.insert_scheduled(&[row], now).unwrap();
        let dir = worker
            .dirs
            .scheduled_item_dir("0123456789abcdef-0")
            .unwrap();
        std::fs::create_dir_all(dir.join("0")).unwrap();
        std::fs::write(dir.join("0/later.jpg"), b"x").unwrap();
        worker.empty_chat(PEER, now, true);
        assert!(!dir.exists());
        assert!(worker.archive.scheduled_messages().unwrap().is_empty());
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::Scheduled(rows) if rows.is_empty()
        )));
    }

    #[test]
    fn deleting_a_chat_removes_its_scheduled_files() {
        let (mut worker, events, _inbox) = worker_with_dirs();
        store_chat(&worker, PEER, false, false);
        let now = crate::util::now();
        let mut row = scheduled_row(PEER, now + SCHEDULE_EARLIEST, "0123456789abcdef");
        row.dir = Some("0123456789abcdef-0".into());
        row.attachments = vec![ScheduledAttachment {
            slot: 0,
            file: "later.jpg".into(),
            name: "later.jpg".into(),
            documents: false,
            width: None,
            height: None,
        }];
        worker.archive.insert_scheduled(&[row], now).unwrap();
        let dir = worker
            .dirs
            .scheduled_item_dir("0123456789abcdef-0")
            .unwrap();
        std::fs::create_dir_all(dir.join("0")).unwrap();
        std::fs::write(dir.join("0/later.jpg"), b"x").unwrap();
        worker.remove_chat(PEER, now, true);
        assert!(!dir.exists());
        assert!(worker.archive.scheduled_messages().unwrap().is_empty());
        assert!(events.try_iter().any(|event| matches!(
            event,
            Event::Scheduled(rows) if rows.is_empty()
        )));
    }
}

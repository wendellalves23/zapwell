//! Circular avatars for the tray menu, decoded away from the interface thread.
//!
//! The menu shows an unread chat's picture as a small icon. The interface
//! hands [`TrayAvatars::icon`] the path of the account's cached avatar each
//! frame: a decoded icon comes back at once, and the first request starts one
//! background thread that reads, crops, resizes, and masks the picture. That
//! thread wakes the window when it finishes, and [`TrayAvatars::poll`] files
//! the result. Failures are remembered as "no icon" so a broken file is not
//! decoded again on every frame.
//!
//! A chat's file state is trusted for `CHECK_EVERY`, so the tray does not
//! stat the same picture on every frame; an [`TrayAvatars::invalidate`] when
//! the phone sends a new picture makes the replacement decode at once, even
//! when it lands on the same path.
//!
//! Nothing here logs a path or a chat's identity.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};

use fastframe_tray::MenuIcon;

use crate::backend::Waker;

/// The icon's side, in pixels.
const ICON_SIDE: u32 = 32;

/// How long a chat's path, modification time, and length are trusted before
/// they are read from disk again. Two seconds keeps the tray responsive to a
/// picture rewritten without an [`TrayAvatars::invalidate`] while sparing the
/// filesystem a stat per unread chat per frame.
const CHECK_EVERY: Duration = Duration::from_secs(2);

/// The largest source picture decoded. Any side above this is refused before
/// a pixel buffer is reserved.
const MAX_SOURCE_SIDE: u32 = 4096;

/// The most a decoder may allocate for one source picture.
const MAX_SOURCE_ALLOC: u64 = 64 * 1024 * 1024;

/// How many finished icons are kept. The tray shows one chat at a time, so
/// this leaves room for moving back and forth without decoding again while
/// keeping the cache to a few dozen entries.
const CACHE_LIMIT: usize = 48;

/// How many decodes may run at once. A file that is being rewritten on every
/// frame would otherwise start a thread each time; past this limit the cache
/// waits for the running decodes to finish. A handful also keeps the worst
/// case of several large source pictures bounded.
const PENDING_LIMIT: usize = 8;

/// One finished decode, sent from its thread to the interface. The counter is
/// the decode's place in the request order, so a result that was invalidated
/// while it ran can be dropped instead of overwriting the current picture.
type Finished = (AvatarKey, u64, Option<Arc<MenuIcon>>);

/// The account and chat a current request belongs to.
type ChatKey = (String, String);

/// What a cached decode is known by.
///
/// The key names the chat and the exact file state the icon was decoded from.
/// Rewriting the same path gives it a new modification time or length, so the
/// replacement is decoded instead of the old cached icon being shown.
#[derive(Clone, Hash, PartialEq, Eq)]
pub struct AvatarKey {
    /// The account the chat belongs to.
    account: String,
    /// The chat whose picture this is.
    chat: String,
    /// The cached avatar file.
    path: PathBuf,
    /// The file's modification time.
    modified: SystemTime,
    /// The file's length.
    len: u64,
}

impl std::fmt::Debug for AvatarKey {
    /// Shows the file state without the chat or the path, so a stray debug
    /// print cannot expose which conversation the icon belongs to.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AvatarKey")
            .field("modified", &self.modified)
            .field("len", &self.len)
            .finish_non_exhaustive()
    }
}

impl AvatarKey {
    /// The current identity of `path`, or `None` when it is missing or empty.
    fn read(account: &str, chat: &str, path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        let len = metadata.len();
        if len == 0 {
            return None;
        }
        Some(Self {
            account: account.to_owned(),
            chat: chat.to_owned(),
            path: path.to_path_buf(),
            modified: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            len,
        })
    }
}

/// A decoded icon and when it was last asked for.
struct Entry {
    /// `None` records a file that failed to decode, so it is tried once and
    /// not once per frame.
    icon: Option<Arc<MenuIcon>>,
    /// The lookup counter of the last request for this key.
    seen: u64,
}

/// What a chat was last shown, and when its file was last checked.
///
/// `key` is `None` for a missing or empty file, so a chat without a picture
/// also avoids a stat on every frame. `icon` mirrors the cache entry for
/// `key`, including a running decode's `None` until [`TrayAvatars::poll`]
/// files it.
struct Current {
    path: PathBuf,
    key: Option<AvatarKey>,
    icon: Option<Arc<MenuIcon>>,
    checked: Instant,
}

/// Small tray icons built from cached chat avatars.
///
/// It owns only the caches, the keys being decoded, and a channel, so it is
/// cheap to keep in the app. A decode never runs on the calling thread.
pub struct TrayAvatars {
    cache: HashMap<AvatarKey, Entry>,
    /// The last answer per chat, so the same path is not stat'ed every frame.
    current: HashMap<ChatKey, Current>,
    pending: HashMap<AvatarKey, (ChatKey, u64)>,
    finished: Receiver<Finished>,
    sender: Sender<Finished>,
    /// Counts lookups, ordering the cache for its least-recently-used prune
    /// and telling an invalidated decode from its replacement.
    clock: u64,
}

impl Default for TrayAvatars {
    fn default() -> Self {
        let (sender, finished) = mpsc::channel();
        Self {
            cache: HashMap::new(),
            current: HashMap::new(),
            pending: HashMap::new(),
            finished,
            sender,
            clock: 0,
        }
    }
}

impl TrayAvatars {
    /// The tray icon for `chat`'s picture at `path`, or `None` while there is
    /// none.
    ///
    /// The same path as the last answer, checked less than `CHECK_EVERY`
    /// ago, comes back without touching the disk. Otherwise a cached icon,
    /// including a remembered decode failure, comes back after one stat; a
    /// missing or empty file, a request already running, or the pending-decode
    /// limit all return `None` without starting a thread. Otherwise one thread
    /// decodes the picture and [`poll`] later files the result.
    ///
    /// [`poll`]: Self::poll
    pub fn icon(
        &mut self,
        account: &str,
        chat: &str,
        path: &Path,
        waker: &Waker,
    ) -> Option<Arc<MenuIcon>> {
        let chat_key: ChatKey = (account.to_owned(), chat.to_owned());
        if let Some(current) = self.current.get(&chat_key)
            && current.path == path
            && current.checked.elapsed() < CHECK_EVERY
        {
            return current.icon.clone();
        }
        let key = AvatarKey::read(account, chat, path);
        let icon = match &key {
            Some(key) => {
                self.clock = self.clock.wrapping_add(1);
                let seen = self.clock;
                if let Some(entry) = self.cache.get_mut(key) {
                    entry.seen = seen;
                    entry.icon.clone()
                } else {
                    if !self.pending.contains_key(key) && self.pending.len() < PENDING_LIMIT {
                        self.spawn(key.clone(), waker.clone());
                    }
                    None
                }
            }
            None => None,
        };
        self.current.insert(
            chat_key,
            Current {
                path: path.to_path_buf(),
                key,
                icon: icon.clone(),
                checked: Instant::now(),
            },
        );
        self.prune_current();
        icon
    }

    /// Forgets what `chat` showed and everything cached or running for it, so
    /// a picture rewritten in place is read and decoded again.
    ///
    /// A decode already running cannot be stopped; its result is dropped when
    /// it arrives because its place in the request order no longer matches.
    pub fn invalidate(&mut self, account: &str, chat: &str) {
        let chat_key: ChatKey = (account.to_owned(), chat.to_owned());
        self.current.remove(&chat_key);
        self.cache
            .retain(|key, _| key.account != account || key.chat != chat);
        self.pending
            .retain(|key, _| key.account != account || key.chat != chat);
    }

    /// Starts the one background decode for `key`.
    fn spawn(&mut self, key: AvatarKey, waker: Waker) {
        self.clock = self.clock.wrapping_add(1);
        let started = self.clock;
        let chat: ChatKey = (key.account.clone(), key.chat.clone());
        let sender = self.sender.clone();
        let thread_key = key.clone();
        let spawned = std::thread::Builder::new()
            .name("tray-avatar".into())
            .spawn(move || {
                let icon = decode(&thread_key.path).map(Arc::new);
                // The receiver only goes away when the app is shutting down;
                // waking then is harmless.
                let _ = sender.send((thread_key, started, icon));
                waker.wake();
            });
        match spawned {
            // The key stays pending until `poll` drains the result, even if
            // the tiny decode has already finished by now.
            Ok(_) => {
                self.pending.insert(key, (chat, started));
            }
            Err(error) => {
                log::debug!("could not start a tray avatar decode: {error}");
            }
        }
    }

    /// Files every decode that has finished, returning whether any arrived.
    ///
    /// The app calls this once per frame. The decoding thread wakes the
    /// window when it is done, so the result is rarely waiting long. A result
    /// whose chat was invalidated meanwhile is dropped untouched.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok((key, started, icon)) = self.finished.try_recv() {
            let Some((chat, pending_start)) = self.pending.get(&key) else {
                continue;
            };
            if *pending_start != started {
                continue;
            }
            let chat = chat.clone();
            self.pending.remove(&key);
            changed = true;
            self.cache.insert(
                key.clone(),
                Entry {
                    icon: icon.clone(),
                    seen: self.clock,
                },
            );
            if let Some(current) = self.current.get_mut(&chat)
                && current.key.as_ref() == Some(&key)
            {
                current.icon = icon;
            }
            self.prune();
        }
        changed
    }

    /// Drops the least recently used entries above [`CACHE_LIMIT`].
    fn prune(&mut self) {
        let over = self.cache.len().saturating_sub(CACHE_LIMIT);
        if over == 0 {
            return;
        }
        let mut idle: Vec<(u64, AvatarKey)> = self
            .cache
            .iter()
            .map(|(key, entry)| (entry.seen, key.clone()))
            .collect();
        idle.sort_unstable_by_key(|(seen, _)| *seen);
        for (_, key) in idle.into_iter().take(over) {
            self.cache.remove(&key);
        }
    }

    /// Drops the least recently checked chats above [`CACHE_LIMIT`], so a long
    /// run through many unread chats keeps only a small map.
    fn prune_current(&mut self) {
        let over = self.current.len().saturating_sub(CACHE_LIMIT);
        if over == 0 {
            return;
        }
        let mut idle: Vec<(Instant, ChatKey)> = self
            .current
            .iter()
            .map(|(key, current)| (current.checked, key.clone()))
            .collect();
        idle.sort_unstable_by_key(|(checked, _)| *checked);
        for (_, key) in idle.into_iter().take(over) {
            self.current.remove(&key);
        }
    }
}

/// Decodes one cached avatar into a 32 by 32 circle.
///
/// This is the pure decoding half of [`TrayAvatars`], without the cache or
/// the thread, so a test can inspect the pixels directly.
fn decode(path: &Path) -> Option<MenuIcon> {
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::no_limits();
    limits.max_image_width = Some(MAX_SOURCE_SIDE);
    limits.max_image_height = Some(MAX_SOURCE_SIDE);
    limits.max_alloc = Some(MAX_SOURCE_ALLOC);
    reader.limits(limits);
    let square = reader.decode().ok()?.resize_to_fill(
        ICON_SIDE,
        ICON_SIDE,
        image::imageops::FilterType::Triangle,
    );
    let mut rgba = square.into_rgba8();
    circular_mask(&mut rgba);
    MenuIcon::from_rgba(rgba.into_raw(), ICON_SIDE, ICON_SIDE)
}

/// Fades the outside of a centered circle away over its last pixel.
fn circular_mask(picture: &mut image::RgbaImage) {
    let side = picture.width() as f32;
    let center = side / 2.0;
    let radius = side / 2.0;
    for (x, y, pixel) in picture.enumerate_pixels_mut() {
        let dx = x as f32 + 0.5 - center;
        let dy = y as f32 + 0.5 - center;
        let distance = (dx * dx + dy * dy).sqrt();
        // Fully opaque up to one pixel inside the edge, then a linear fade
        // to nothing at it.
        let feather = (radius - distance).clamp(0.0, 1.0);
        pixel[3] = (f32::from(pixel[3]) * feather).round() as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Writes a solid picture whose width and height differ, so the decode
    /// has a real crop to perform.
    fn write_colored_png(path: &Path, width: u32, height: u32, color: [u8; 4]) {
        let picture = image::RgbaImage::from_pixel(width, height, image::Rgba(color));
        image::DynamicImage::ImageRgba8(picture)
            .save(path)
            .expect("write the test PNG");
    }

    fn write_png(path: &Path, width: u32, height: u32) {
        write_colored_png(path, width, height, [200, 30, 40, 255]);
    }

    /// Polls until `TrayAvatars::icon` answers for the test picture.
    fn wait_for_icon(
        avatars: &mut TrayAvatars,
        account: &str,
        chat: &str,
        path: &Path,
    ) -> Option<Arc<MenuIcon>> {
        let waker = Waker::default();
        for _ in 0..400 {
            avatars.poll();
            if let Some(icon) = avatars.icon(account, chat, path, &waker) {
                return Some(icon);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    fn alpha(icon: &MenuIcon, x: u32, y: u32) -> u8 {
        let index = ((y * icon.width() + x) * 4 + 3) as usize;
        icon.rgba()[index]
    }

    fn icon() -> Arc<MenuIcon> {
        Arc::new(MenuIcon::from_rgba(vec![255; 32 * 32 * 4], 32, 32).expect("32 by 32 icon"))
    }

    fn set_modified(path: &Path, at: SystemTime) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .expect("open the test file")
            .set_modified(at)
            .expect("set the test file's modification time");
    }

    #[test]
    fn a_decoded_avatar_is_a_masked_square() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("avatar.png");
        write_png(&path, 64, 48);

        let icon = decode(&path).expect("decoded avatar");
        assert_eq!((icon.width(), icon.height()), (32, 32));
        assert_eq!(alpha(&icon, 16, 16), 255, "the center is opaque");
        for (x, y) in [(0, 0), (31, 0), (0, 31), (31, 31)] {
            assert_eq!(alpha(&icon, x, y), 0, "corner ({x}, {y}) is transparent");
        }
        let edge = alpha(&icon, 0, 16);
        assert!(
            (1..255).contains(&edge),
            "the edge is feathered, got {edge}"
        );
    }

    #[test]
    fn a_missing_empty_or_oversized_file_has_no_icon() {
        let directory = tempfile::tempdir().expect("temp directory");
        let missing = directory.path().join("missing.png");
        assert!(decode(&missing).is_none());
        assert!(AvatarKey::read("account", "chat", &missing).is_none());

        let empty = directory.path().join("empty.png");
        std::fs::write(&empty, []).expect("write the empty file");
        assert!(decode(&empty).is_none());
        assert!(AvatarKey::read("account", "chat", &empty).is_none());

        let oversized = directory.path().join("oversized.png");
        write_png(&oversized, MAX_SOURCE_SIDE + 1, 1);
        assert!(decode(&oversized).is_none());
    }

    #[test]
    fn rewriting_a_file_makes_a_new_key() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("avatar");
        let first_time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let second_time = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000);

        std::fs::write(&path, b"four").expect("write the first file");
        set_modified(&path, first_time);
        let first = AvatarKey::read("account", "chat", &path).expect("the first key");

        // The same path and length, with a new modification time.
        std::fs::write(&path, b"four").expect("rewrite the file");
        set_modified(&path, second_time);
        let rewritten = AvatarKey::read("account", "chat", &path).expect("the rewritten key");
        assert_ne!(first, rewritten);

        // The same modification time, with a new length.
        std::fs::write(&path, b"four!").expect("write the longer file");
        set_modified(&path, second_time);
        let longer = AvatarKey::read("account", "chat", &path).expect("the longer key");
        assert_ne!(rewritten, longer);
    }

    #[test]
    fn a_cached_icon_is_returned_without_decoding() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("avatar.png");
        write_png(&path, 32, 32);
        let key = AvatarKey::read("account", "chat", &path).expect("the avatar key");
        let cached = icon();
        let mut avatars = TrayAvatars::default();
        avatars.cache.insert(
            key,
            Entry {
                icon: Some(Arc::clone(&cached)),
                seen: 0,
            },
        );

        let returned = avatars
            .icon("account", "chat", &path, &Waker::default())
            .expect("the cached icon");
        assert!(Arc::ptr_eq(&returned, &cached));
        assert!(avatars.pending.is_empty());
    }

    #[test]
    fn a_pending_or_missing_avatar_starts_no_decode() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("avatar.png");
        write_png(&path, 32, 32);
        let key = AvatarKey::read("account", "chat", &path).expect("the avatar key");
        let mut avatars = TrayAvatars::default();
        avatars
            .pending
            .insert(key, (("account".into(), "chat".into()), 1));

        assert!(
            avatars
                .icon("account", "chat", &path, &Waker::default())
                .is_none()
        );
        assert_eq!(avatars.pending.len(), 1, "the running decode is kept");
        assert!(avatars.cache.is_empty());

        let missing = directory.path().join("missing.png");
        assert!(
            avatars
                .icon("account", "other", &missing, &Waker::default())
                .is_none()
        );
        assert_eq!(avatars.pending.len(), 1, "a missing file starts nothing");
    }

    #[test]
    fn a_chat_is_checked_at_most_once_per_window() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("avatar.png");
        write_colored_png(&path, 32, 32, [10, 20, 30, 255]);
        let mut avatars = TrayAvatars::default();
        let waker = Waker::default();
        assert!(avatars.icon("account", "chat", &path, &waker).is_none());
        let first = wait_for_icon(&mut avatars, "account", "chat", &path).expect("the first icon");

        // Removing the file must not matter inside the window: the answer is
        // the one already known, which proves the path is not stat'ed again.
        std::fs::remove_file(&path).expect("remove the test picture");
        let again = avatars
            .icon("account", "chat", &path, &waker)
            .expect("the current answer");
        assert!(Arc::ptr_eq(&first, &again));
        assert!(avatars.pending.is_empty(), "nothing was decoded again");

        // Past the window the same path is read again, and a missing file is
        // remembered as no icon.
        let chat_key = ("account".to_owned(), "chat".to_owned());
        avatars
            .current
            .get_mut(&chat_key)
            .expect("the current entry")
            .checked = Instant::now()
            .checked_sub(CHECK_EVERY + Duration::from_millis(1))
            .expect("an earlier instant");
        assert!(avatars.icon("account", "chat", &path, &waker).is_none());
        assert!(avatars.pending.is_empty());
        assert!(avatars.current[&chat_key].key.is_none());
    }

    #[test]
    fn a_different_path_for_the_same_chat_decodes_at_once() {
        let directory = tempfile::tempdir().expect("temp directory");
        let first_path = directory.path().join("first.png");
        let second_path = directory.path().join("second.png");
        write_colored_png(&first_path, 32, 32, [10, 20, 30, 255]);
        write_colored_png(&second_path, 32, 32, [40, 50, 60, 255]);
        let mut avatars = TrayAvatars::default();
        let waker = Waker::default();
        assert!(
            avatars
                .icon("account", "chat", &first_path, &waker)
                .is_none()
        );
        let first =
            wait_for_icon(&mut avatars, "account", "chat", &first_path).expect("the first icon");

        // A new path is a new file state even while the window is open.
        assert!(
            avatars
                .icon("account", "chat", &second_path, &waker)
                .is_none()
        );
        assert_eq!(avatars.pending.len(), 1);
        let second =
            wait_for_icon(&mut avatars, "account", "chat", &second_path).expect("the second icon");
        assert_ne!(first.rgba(), second.rgba());
        assert_eq!(
            avatars.current[&("account".to_owned(), "chat".to_owned())].path,
            second_path
        );
    }

    #[test]
    fn invalidating_a_chat_decodes_a_replacement_on_the_same_path() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("avatar.png");
        write_colored_png(&path, 32, 32, [200, 30, 40, 255]);
        let mut avatars = TrayAvatars::default();
        let waker = Waker::default();
        assert!(avatars.icon("account", "chat", &path, &waker).is_none());
        let first = wait_for_icon(&mut avatars, "account", "chat", &path).expect("the first icon");
        let old_key = avatars.current[&("account".to_owned(), "chat".to_owned())]
            .key
            .clone()
            .expect("the first key");

        // The phone replaces the picture in place, with a new modification
        // time, and invalidates the chat once the path is filed.
        write_colored_png(&path, 32, 32, [20, 150, 90, 255]);
        set_modified(
            &path,
            SystemTime::UNIX_EPOCH + Duration::from_secs(3_000_000),
        );
        avatars.invalidate("account", "chat");
        assert!(avatars.current.is_empty());
        assert!(!avatars.cache.contains_key(&old_key));

        assert!(avatars.icon("account", "chat", &path, &waker).is_none());
        assert_eq!(avatars.pending.len(), 1, "the replacement is decoded");
        let second =
            wait_for_icon(&mut avatars, "account", "chat", &path).expect("the replacement icon");
        assert_ne!(first.rgba(), second.rgba());
    }

    #[test]
    fn a_result_from_before_an_invalidation_is_dropped() {
        let mut avatars = TrayAvatars::default();
        let key = AvatarKey {
            account: "account".into(),
            chat: "chat".into(),
            path: PathBuf::from("avatar.png"),
            modified: SystemTime::UNIX_EPOCH,
            len: 1,
        };
        let chat = ("account".to_owned(), "chat".to_owned());
        avatars.pending.insert(key.clone(), (chat, 2));
        avatars
            .sender
            .send((key.clone(), 1, Some(icon())))
            .expect("send an outdated decode");

        assert!(!avatars.poll(), "an outdated result changes nothing");
        assert!(avatars.cache.is_empty());
        assert!(avatars.pending.contains_key(&key), "the new decode is kept");
    }

    #[test]
    fn poll_files_results_and_the_cache_stays_bounded() {
        let mut avatars = TrayAvatars::default();
        let cached = icon();
        let key = AvatarKey {
            account: "account".into(),
            chat: "chat".into(),
            path: PathBuf::from("avatar.png"),
            modified: SystemTime::UNIX_EPOCH,
            len: 1,
        };
        let chat = ("account".to_owned(), "chat".to_owned());
        avatars.pending.insert(key.clone(), (chat, 7));
        avatars
            .sender
            .send((key.clone(), 7, Some(Arc::clone(&cached))))
            .expect("send a finished decode");

        assert!(avatars.poll());
        assert!(!avatars.poll());
        assert!(!avatars.pending.contains_key(&key));
        assert!(Arc::ptr_eq(
            avatars.cache[&key].icon.as_ref().expect("the filed icon"),
            &cached
        ));

        let failed = AvatarKey {
            chat: "failed".into(),
            ..key.clone()
        };
        avatars
            .pending
            .insert(failed.clone(), (("account".into(), "failed".into()), 8));
        avatars
            .sender
            .send((failed.clone(), 8, None))
            .expect("send a failed decode");
        assert!(avatars.poll());
        assert!(avatars.cache[&failed].icon.is_none());

        for index in 0..CACHE_LIMIT + 8 {
            let key = AvatarKey {
                chat: format!("chat-{index}"),
                ..key.clone()
            };
            avatars.cache.insert(
                key,
                Entry {
                    icon: None,
                    seen: index as u64,
                },
            );
            avatars.current.insert(
                ("account".into(), format!("chat-{index}")),
                Current {
                    path: PathBuf::from("avatar.png"),
                    key: None,
                    icon: None,
                    checked: Instant::now(),
                },
            );
        }
        avatars.prune();
        avatars.prune_current();
        assert_eq!(avatars.cache.len(), CACHE_LIMIT);
        assert_eq!(avatars.current.len(), CACHE_LIMIT);
    }
}

//! One linked WhatsApp number inside the process.
//!
//! The window's [`crate::app::App`] owns a list of these. Views draw the
//! active account through `App`'s `Deref`. Each account has its own backend
//! thread, archive, and folders.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;

use crate::ai::audio::AiTranscriptState;
use crate::ai::auto_reply::AutoReplyGuard;
use crate::app::{AttachmentDraft, ComposerMention, Conversation};
use crate::backend::{Backend, LinkStatus, Waker};
use crate::model::{
    AccountId, Chat, ChatActivity, ChatFilter, ChatId, Contact, Label, LabelSyncState, Message,
    PollDraft, Status, StickerPack,
};
use crate::paths::{AccountDirs, AppDirs};
use crate::settings::{AccountSettings, ChatAutoReplyRule};

/// One WhatsApp account's runtime state.
pub struct Account {
    pub id: AccountId,
    pub dirs: AccountDirs,
    pub settings: AccountSettings,
    pub(crate) settings_dirty: bool,
    pub backend: Backend,
    pub link: LinkStatus,
    pub syncing: bool,
    pub sync_percent: Option<u32>,
    pub me: Option<String>,
    pub me_lid: Option<String>,
    pub me_name: Option<String>,
    pub me_about: Option<String>,
    /// The phone's "Disable link previews", for this account.
    pub link_previews_disabled: bool,
    pub chats: Vec<Chat>,
    pub contacts: HashMap<String, Contact>,
    pub conversations: HashMap<ChatId, Conversation>,
    pub open_chat: Option<ChatId>,
    /// This account's scheduled sends, soonest first, as the worker last
    /// published them.
    pub scheduled: Vec<crate::model::ScheduledMessage>,
    /// The date and time the schedule dialog is choosing, while it is open.
    pub schedule_draft: Option<crate::model::ScheduleDraft>,
    /// The date and time the snooze dialog is choosing, while it is open.
    pub snooze_draft: Option<crate::model::SnoozeDraft>,
    /// The number the next scheduled submission carries.
    pub(crate) schedule_sequence: u64,
    /// The submission whose answer the window waits for.
    pub(crate) schedule_awaiting: Option<u64>,
    /// The background-history state last sent to this account's worker: the
    /// switch and the chat on screen.
    pub(crate) prefetch_sent: Option<(bool, Option<ChatId>)>,
    pub scroll_chat_into_view: Option<ChatId>,
    pub drafts: HashMap<ChatId, String>,
    /// Counted homophone choices for this account, as its archive last
    /// published them. Only the ranking reads them.
    pub homophone_stats: Vec<crate::homophones::Stat>,
    /// What the assistant may do with new messages in each chat, as the
    /// encrypted archive stores it. The worker sends the whole list at
    /// startup, after a privacy-id merge, and on every confirmed change.
    pub ai_auto_reply_rules: BTreeMap<ChatId, ChatAutoReplyRule>,
    /// What this account already answered automatically: the messages it
    /// decided on, its waits and its answers in flight.
    pub ai_auto_reply_guard: AutoReplyGuard,
    /// Whether the open chat had a draft when opened. Keep its list priority
    /// stable while the reader types, clears, or sends that draft.
    pub(crate) open_draft_priority: bool,
    /// This account's media cache as last measured, for Settings. `None`
    /// until a measurement succeeds, so a failed one shows no numbers
    /// rather than zeroes.
    pub storage_stats: Option<crate::model::StorageStats>,
    /// The measurement being waited for; an older answer is dropped.
    pub storage_token: u64,
    /// Whether the media cache is being emptied.
    pub storage_clearing: bool,
    pub chat_export: Option<(u64, crate::archive::chat_export::Counts)>,
    pub(crate) chat_export_sequence: u64,
    pub(crate) chat_export_allowed_sent: Option<bool>,
    pub(crate) backup_allowed_sent: Option<bool>,
    pub(crate) attachment_drafts: HashMap<ChatId, AttachmentDraft>,
    pub(crate) draft_mentions: HashMap<ChatId, Vec<ComposerMention>>,
    pub search: String,
    pub search_selected: Option<ChatId>,
    pub search_hits: Vec<Message>,
    /// When the text last typed into the chat list's search is scanned for.
    /// Waiting out the typing makes a word cost one scan, not one per letter.
    pub search_due: Option<Instant>,
    /// Normalized forms of the names and previews the chat list's search
    /// compares, keyed by the text they came from. Normalizing ICU text costs
    /// microseconds, and repeating it for every chat on every frame made the
    /// whole window slow for as long as the search was open.
    pub search_keys: RefCell<HashMap<String, String>>,
    pub typing: HashMap<ChatId, Vec<(String, ChatActivity, Instant)>>,
    pub presence: HashMap<String, crate::app::Presence>,
    pub account_receipts_off: bool,
    pub(crate) avatars: HashMap<String, Option<PathBuf>>,
    pub(crate) avatar_requests: HashSet<String>,
    pub(crate) avatars_full: HashMap<String, Option<PathBuf>>,
    pub(crate) avatar_full_requests: HashSet<String>,
    pub(crate) played_told: HashSet<String>,
    /// What the interface shows for each voice message's transcript, by chat
    /// and message id. A message without an entry has no transcript yet.
    pub ai_transcripts: HashMap<(ChatId, String), AiTranscriptState>,
    /// Voice messages whose file is downloading so the direct mode can
    /// transcribe it; their download's answer resumes the transcription.
    pub ai_pending_download_transcribe: HashSet<(ChatId, String)>,
    /// Voice messages whose cached transcript was already asked for, so the
    /// same page does not ask the worker again.
    pub(crate) ai_transcript_queries: HashSet<(ChatId, String)>,
    /// What the interface shows for each message's translation, by chat and
    /// message id. A message without an entry was never translated here.
    pub ai_translations: HashMap<(ChatId, String), crate::ai::TranslationState>,
    /// Messages whose cached translation was already asked for, so the
    /// same page does not ask the worker again.
    pub(crate) ai_translation_queries: HashSet<(ChatId, String)>,
    /// Messages showing their translation instead of the original.
    /// Session state only, never persisted.
    pub showing_translated: HashSet<(ChatId, String)>,
    /// The last translation target each chat chose, as the encrypted
    /// archive stores it.
    pub chat_translate_prefs: HashMap<ChatId, crate::model::ChatTranslatePrefs>,
    /// How far each downloading attachment has got, by chat and message, as
    /// the worker last said.
    pub download_progress: HashMap<ChatId, HashMap<String, u8>>,
    /// Files going out, oldest first, for the strip above the composer.
    pub uploads: Vec<crate::model::Upload>,
    pub stickers: Vec<PathBuf>,
    pub stickers_received: Vec<PathBuf>,
    pub stickers_saved: Vec<PathBuf>,
    pub sticker_packs: Vec<StickerPack>,
    pub stickers_pending: bool,
    pub sticker_import_pending: bool,
    pub sticker_link: String,
    pub poll_draft: PollDraft,
    /// What the location dialog has to read, cleared when it opens.
    pub location_draft: String,
    pub poll_creating: bool,
    pub poll_voting: HashSet<(ChatId, String)>,
    pub contact_edit: Option<(String, String)>,
    /// Local notes kept on contacts, by contact id.
    pub contact_notes: HashMap<String, String>,
    /// The contact whose note is being edited, and the editor's text.
    pub contact_note_edit: Option<(String, String)>,
    pub new_contact_phone: crate::phone_input::PhoneInput,
    /// The country last picked in a phone field this session, so the
    /// next one starts there. Session state only, never persisted.
    pub last_phone_country: Option<phonenumber::country::Id>,
    pub new_contact_name: String,
    pub new_contact_last: String,
    pub new_contact_pending: bool,
    pub(crate) new_contact_sequence: u64,
    pub(crate) new_contact_request: Option<u64>,
    pub(crate) new_contact_dialog_request: Option<u64>,
    /// The group being put together in the New chat dialog, if any.
    pub new_group: Option<crate::new_group::Draft>,
    pub(crate) new_group_sequence: u64,
    /// The round of the last Add members dialog this account opened. A late
    /// answer from an earlier round is ignored.
    pub(crate) group_history_sequence: u64,
    /// The `CreateGroup` the window waits for; an earlier one's answer files
    /// its group and opens nothing.
    pub(crate) new_group_request: Option<u64>,
    pub pair_phone: String,
    pub show_archived: bool,
    /// Shows the snoozed chats in the list column instead of the ordinary
    /// list. Not persisted.
    pub show_snoozed: bool,
    /// Shows the scheduled messages in the list column instead of the
    /// ordinary list. Not persisted.
    pub show_scheduled: bool,
    /// The scheduled batch the list column's keyboard cursor is on. Not
    /// persisted.
    pub scheduled_cursor: Option<usize>,
    pub chat_filter: ChatFilter,
    /// The chip the Calls page's history shows.
    pub call_filter: crate::model::CallFilter,
    pub labels: Vec<Label>,
    /// How far this account's mirror of the phone's WhatsApp labels has been
    /// verified.
    pub label_sync: LabelSyncState,
    /// Starred messages, newest star first, and whether the left panel lists
    /// them instead of the chats.
    pub starred: Vec<crate::archive::Starred>,
    pub show_starred: bool,
    /// Received status updates still within their 24 hours, as the worker
    /// last published them.
    pub statuses: Vec<Status>,
    /// Our own statuses still live, as the worker last published them:
    /// recipients and viewers included.
    pub my_statuses: Vec<crate::model::MyStatus>,
    /// The account's status audience setting, once the phone's is known.
    pub status_privacy: Option<crate::model::StatusPrivacy>,
    /// The status composer being filled in, while one is open.
    pub status_draft: Option<crate::model::StatusDraft>,
    /// Our own status whose deletion is on its way to WhatsApp.
    pub status_deleting: Option<String>,
    /// Which status surface (composer, our posts, viewers, or a delete
    /// confirmation) covers the window for this account, if any.
    pub status_surface: Option<crate::model::StatusSurface>,
    /// How far each status's photo or video download has got, by sender and id.
    pub status_media_progress: HashMap<(String, String), u8>,
    /// Shows the status updates in the list column instead of the chats.
    pub show_status: bool,
    /// Ids of the starred messages of each chat, for the mark in the
    /// conversation. Filled when a chat opens and on every confirmed star.
    pub stars: HashMap<ChatId, HashSet<String>>,
    /// Ids of each chat's pinned messages, for its menu and its bubble mark.
    pub pins: HashMap<ChatId, HashSet<String>>,
    /// Active pins of each chat, for the line under its header.
    pub chat_pins: HashMap<ChatId, Vec<crate::archive::Pinned>>,
    /// A starred row asked to reply: the quote starts once the message it
    /// points at is loaded, because the composer drops a quote whose message
    /// has not arrived yet.
    pub reply_when_loaded: Option<(ChatId, String)>,
    pub account_privacy: crate::privacy::Snapshot,
    pub blocklist: crate::blocking::Blocklist,
    pub interactive_sending: HashSet<(ChatId, String)>,
    pub group_saving: HashSet<ChatId>,
    /// Chats whose disappearing-timer change is on its way to WhatsApp. The
    /// control stays disabled and the old timer stays visible until it lands.
    pub timer_saving: HashSet<ChatId>,
    pub(crate) reported_online: Option<bool>,
    /// Chats this account may pin; WhatsApp Plus raises it once known.
    pub pin_limit: usize,
    /// The call entries the Calls page lists, newest first, once read.
    pub call_log: Vec<Message>,
    pub call_log_loaded: bool,
    /// The call history row last picked on the Calls page, whose chat shows
    /// beside the list: its chat and its first call.
    pub picked_call: Option<(ChatId, String)>,
    /// Whether the new-call list covers the call history.
    pub new_call: bool,
    /// What the Calls list's search field holds.
    pub calls_search: String,
    /// What the new-call list's search field holds.
    pub new_call_search: String,
}

impl Account {
    /// Creates isolated chat, draft and backend state for one linked account.
    pub fn new(
        id: AccountId,
        dirs: AccountDirs,
        settings: AccountSettings,
        backend: Backend,
    ) -> Self {
        let open_chat = settings.last_chat.clone();
        let chat_filter = match settings
            .list_filter
            .as_deref()
            .and_then(crate::model::ListFilter::parse)
        {
            Some(crate::model::ListFilter::Chip(chip)) => chip,
            _ => ChatFilter::All,
        };
        let call_filter = crate::model::CallFilter::parse(settings.call_filter.as_deref());
        Self {
            id,
            dirs,
            settings,
            settings_dirty: false,
            backend,
            link: LinkStatus::Starting,
            syncing: false,
            sync_percent: None,
            me: None,
            me_lid: None,
            me_name: None,
            me_about: None,
            link_previews_disabled: false,
            chats: Vec::new(),
            contacts: HashMap::new(),
            conversations: HashMap::new(),
            open_chat,
            scheduled: Vec::new(),
            schedule_draft: None,
            snooze_draft: None,
            schedule_sequence: 0,
            schedule_awaiting: None,
            prefetch_sent: None,
            scroll_chat_into_view: None,
            drafts: HashMap::new(),
            homophone_stats: Vec::new(),
            ai_auto_reply_rules: BTreeMap::new(),
            ai_auto_reply_guard: AutoReplyGuard::new(),
            open_draft_priority: false,
            storage_stats: None,
            storage_token: 0,
            storage_clearing: false,
            chat_export: None,
            chat_export_sequence: 0,
            chat_export_allowed_sent: None,
            backup_allowed_sent: None,
            draft_mentions: HashMap::new(),
            attachment_drafts: HashMap::new(),
            search: String::new(),
            search_selected: None,
            search_hits: Vec::new(),
            search_due: None,
            search_keys: RefCell::new(HashMap::new()),
            typing: HashMap::new(),
            presence: HashMap::new(),
            account_receipts_off: false,
            avatars: HashMap::new(),
            avatar_requests: HashSet::new(),
            avatars_full: HashMap::new(),
            avatar_full_requests: HashSet::new(),
            played_told: HashSet::new(),
            ai_transcripts: HashMap::new(),
            ai_pending_download_transcribe: HashSet::new(),
            ai_transcript_queries: HashSet::new(),
            ai_translations: HashMap::new(),
            ai_translation_queries: HashSet::new(),
            showing_translated: HashSet::new(),
            chat_translate_prefs: HashMap::new(),
            download_progress: HashMap::new(),
            uploads: Vec::new(),
            stickers: Vec::new(),
            stickers_received: Vec::new(),
            stickers_saved: Vec::new(),
            sticker_packs: Vec::new(),
            stickers_pending: false,
            sticker_import_pending: false,
            sticker_link: String::new(),
            poll_draft: Default::default(),
            location_draft: String::new(),
            poll_creating: false,
            poll_voting: HashSet::new(),
            contact_edit: None,
            contact_notes: HashMap::new(),
            contact_note_edit: None,
            new_contact_phone: crate::phone_input::PhoneInput::new(
                crate::phone_input::country_by_id(phonenumber::country::Id::US)
                    .expect("the US is listed"),
            ),
            last_phone_country: None,
            new_contact_name: String::new(),
            new_contact_last: String::new(),
            new_contact_pending: false,
            new_contact_sequence: 0,
            new_contact_request: None,
            new_contact_dialog_request: None,
            new_group: None,
            new_group_sequence: 0,
            group_history_sequence: 0,
            new_group_request: None,
            pair_phone: String::new(),
            show_archived: false,
            show_snoozed: false,
            show_scheduled: false,
            scheduled_cursor: None,
            chat_filter,
            call_filter,
            labels: Vec::new(),
            label_sync: LabelSyncState::Unknown,
            starred: Vec::new(),
            show_starred: false,
            statuses: Vec::new(),
            my_statuses: Vec::new(),
            status_privacy: None,
            status_draft: None,
            status_deleting: None,
            status_surface: None,
            status_media_progress: HashMap::new(),
            show_status: false,
            stars: HashMap::new(),
            pins: HashMap::new(),
            chat_pins: HashMap::new(),
            reply_when_loaded: None,
            account_privacy: crate::privacy::Snapshot::default(),
            blocklist: Default::default(),
            interactive_sending: HashSet::new(),
            group_saving: HashSet::new(),
            timer_saving: HashSet::new(),
            reported_online: None,
            pin_limit: crate::backend::PINNED_CHATS,
            call_log: Vec::new(),
            call_log_loaded: false,
            picked_call: None,
            new_call: false,
            calls_search: String::new(),
            new_call_search: String::new(),
        }
    }

    /// Opens a live account from disk, migrating older global fields onto account 1.
    pub fn spawn(
        app_dirs: &AppDirs,
        id: AccountId,
        legacy: &crate::settings::Settings,
        waker: &Waker,
    ) -> std::io::Result<Self> {
        let dirs = app_dirs.account(&id);
        dirs.ensure()?;
        let path = dirs.settings_file();
        let mut settings = if path.exists() {
            AccountSettings::load(&path)
        } else if id.as_str() == "1" {
            // Only `App::new` spawns account 1 (an added account is numbered
            // 2 or higher), before the window's thread is marked, so this
            // write may wait for the disk and still fail the start.
            let migrated = AccountSettings::from_legacy(legacy);
            migrated.save(&path)?;
            migrated
        } else {
            AccountSettings::default()
        };
        resolve_wallpaper_path(&dirs, &mut settings);
        let backend = Backend::spawn(dirs.clone(), waker.clone());
        Ok(Self::new(id, dirs, settings, backend))
    }

    pub fn detached(
        app_dirs: &AppDirs,
        id: AccountId,
        settings: AccountSettings,
    ) -> std::io::Result<(Self, std::sync::mpsc::Sender<crate::backend::Event>)> {
        let dirs = app_dirs.account(&id);
        dirs.ensure()?;
        let (backend, events) = Backend::detached();
        Ok((Self::new(id, dirs, settings, backend), events))
    }

    /// Whether the device has linked data, including while offline.
    pub fn is_linked(&self) -> bool {
        matches!(
            self.link,
            LinkStatus::Connected | LinkStatus::Connecting | LinkStatus::Disconnected { .. }
        ) || (!self.chats.is_empty() && !matches!(self.link, LinkStatus::LoggedOut))
    }

    /// The taskbar count: unarchived, unmuted, unlocked chats that look
    /// unread. WhatsApp counts chats here, not the messages inside them.
    /// Channels are left out, as the Unread chip leaves them out.
    pub fn unread_chat_count(&self) -> u32 {
        let now = crate::util::now();
        let chats = self
            .chats
            .iter()
            .filter(|chat| chat.counts_unread(now))
            .count();
        u32::try_from(chats).unwrap_or(u32::MAX)
    }

    /// The name the switcher shows: the profile name, else the number,
    /// else "Account" and its number here.
    pub fn display_label(&self, locale: crate::i18n::Locale) -> String {
        if let Some(name) = self
            .me_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
        {
            return name.trim().to_owned();
        }
        if let Some(phone) = self.phone() {
            return phone;
        }
        crate::i18n::gettext(locale, "Account {id}").replace("{id}", self.id.as_str())
    }

    /// Returns or requests a cached profile picture from this account.
    pub fn avatar(&mut self, id: &str) -> Option<PathBuf> {
        if let Some(known) = self.avatars.get(id) {
            return known.clone();
        }
        if self.avatar_requests.insert(id.to_owned()) {
            self.backend.send(crate::backend::Command::FetchAvatar {
                id: id.to_owned(),
                full: false,
            });
        }
        None
    }

    /// Our phone number, formatted, once WhatsApp has told us.
    pub fn phone(&self) -> Option<String> {
        let me = self.me.as_deref()?;
        crate::model::phone_of(me).map(crate::util::phone)
    }

    pub fn mark_settings_dirty(&mut self) {
        self.settings_dirty = true;
    }

    /// Hands the account's settings to the app's file writer.
    pub fn save_settings(&mut self, files: &fastframe_file::Writer) {
        self.settings_dirty = false;
        if let Err(error) = self.settings.save_to(files, &self.dirs.settings_file()) {
            log::warn!("could not save account settings: {error}");
        }
    }
}

fn resolve_wallpaper_path(dirs: &AccountDirs, settings: &mut AccountSettings) {
    if settings
        .wallpaper_image
        .as_ref()
        .is_some_and(|path| path.exists())
    {
        return;
    }
    for extension in ["jpg", "png", "webp", "gif"] {
        let path = dirs.wallpaper_file(extension);
        if path.exists() {
            settings.wallpaper_image = Some(path);
            return;
        }
    }
    if settings
        .wallpaper_image
        .as_ref()
        .is_some_and(|path| !path.exists())
    {
        settings.wallpaper_image = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_account_starts_with_an_unknown_label_sync() {
        let directory = tempfile::tempdir().expect("temp directory");
        let dirs = crate::paths::AppDirs::under(directory.path()).as_account();
        let (backend, _events) = Backend::detached();
        let account = Account::new(
            AccountId("1".to_owned()),
            dirs,
            AccountSettings::default(),
            backend,
        );
        assert_eq!(account.label_sync, LabelSyncState::Unknown);
    }
}

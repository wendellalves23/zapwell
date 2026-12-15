//! The Ctrl+K quick switcher: one field over chats and contacts, message
//! hits split into words and phrases and media (labelled by kind), then
//! labels and accounts, plus the rail's destinations and a few actions.
//! Tabs under the field (All by default on every open) filter those
//! groups, and the dialog takes a window-sized share of the window with
//! its results area always at full height.
//! It is a dialog of its own: the field keeps keyboard focus, the
//! arrows move a cursor over the rows (exposed to a screen reader through
//! `list_nav`, never by moving focus), Enter or a click activates the row
//! under the cursor, and Escape or Ctrl+K again closes it and gives focus
//! back to whatever held it before.

use std::collections::HashSet;
use std::time::Instant;

use egui::{Align, CornerRadius, Layout, Rect, Sense, pos2, vec2};

use crate::account::Account;
use crate::app::App;
use crate::i18n::gettext;
use crate::model::{AccountId, Action, Chat, ChatId, Dialog, Message};
use crate::theme::{self, Icon, Palette};

use super::rail::Destination;
use super::widgets;

/// The switcher's own state, on the app beside the other dialogs' fields:
/// its text, the row the arrows reached, where focus was before it opened,
/// and the message hits for the query they answer (`hits_query`), gathered
/// through the chat list search's own archive scan.
#[derive(Clone, Debug)]
pub struct SwitcherState {
    pub query: String,
    pub cursor: usize,
    /// The tab under the field filtering the sections. Session state of
    /// this opening only: `SwitcherState::new` makes it `All` again every
    /// time the switcher opens, so the tab never persists across a close.
    pub tab: SwitcherTab,
    /// Set by the keyboard handler when an arrow step moved the cursor,
    /// so the next drawn frame scrolls it into view, once. Hover moves
    /// the cursor too but never sets this: scrolling to a hovered row
    /// slides a new row under a stationary pointer, which then selects
    /// itself and scrolls again, until the list runs to its end. `show`
    /// consumes and clears it.
    pub scroll_to_cursor: bool,
    /// Set on opening and whenever the query or tab changes, so the
    /// next drawn frame starts the list at its top instead of keeping
    /// the previous query's offset. `show` consumes and clears it.
    pub reset_scroll: bool,
    pub focus_before: Option<egui::Id>,
    /// The field takes focus on the next frame drawn, then this clears.
    pub focus_field: bool,
    /// Message hits for `hits_query`, by the account each came from.
    /// Locked chats are already filtered out of these on receipt.
    pub message_hits: Vec<(AccountId, Message)>,
    /// The query the hits answer, or none before the first scan lands, so
    /// "Searching…" can be told from "no messages".
    pub hits_query: Option<String>,
    /// When the typed query is scanned for, once typing rests.
    pub search_due: Option<Instant>,
}

impl SwitcherState {
    pub fn new(focus_before: Option<egui::Id>) -> Self {
        Self {
            query: String::new(),
            cursor: 0,
            tab: SwitcherTab::All,
            scroll_to_cursor: false,
            reset_scroll: true,
            focus_before,
            focus_field: true,
            message_hits: Vec::new(),
            hits_query: None,
            search_due: None,
        }
    }
}

/// One tab under the search field. `All` keeps every section in its drawn
/// order (including Labels, Accounts, Go to and Actions); each other tab
/// shows only its own section. The order here is the tab row's order and
/// the Ctrl+1 to Ctrl+5 jump order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwitcherTab {
    #[default]
    All,
    Chats,
    Contacts,
    Words,
    Media,
}

impl SwitcherTab {
    pub const EVERY: [Self; 5] = [
        Self::All,
        Self::Chats,
        Self::Contacts,
        Self::Words,
        Self::Media,
    ];

    /// The tab's place in `EVERY`, for its stable chip id and jumps.
    fn index(self) -> usize {
        match self {
            Self::All => 0,
            Self::Chats => 1,
            Self::Contacts => 2,
            Self::Words => 3,
            Self::Media => 4,
        }
    }

    /// The tab Ctrl+`number` (1-based in `EVERY`) jumps to, if any.
    pub(crate) fn from_jump(number: usize) -> Option<Self> {
        number
            .checked_sub(1)
            .and_then(|index| Self::EVERY.get(index).copied())
    }

    /// The next tab, wrapping after Media back to All.
    pub(crate) fn next(self) -> Self {
        Self::EVERY[(self.index() + 1) % Self::EVERY.len()]
    }

    /// The previous tab, wrapping before All back to Media.
    pub(crate) fn previous(self) -> Self {
        Self::EVERY[(self.index() + Self::EVERY.len() - 1) % Self::EVERY.len()]
    }

    /// The one section this tab shows, or `None` for `All`, which shows
    /// every section.
    fn section(self) -> Option<Section> {
        match self {
            Self::All => None,
            Self::Chats => Some(Section::Chats),
            Self::Contacts => Some(Section::Contacts),
            Self::Words => Some(Section::Words),
            Self::Media => Some(Section::Media),
        }
    }

    fn title(self, locale: crate::i18n::Locale) -> std::borrow::Cow<'static, str> {
        match self {
            // An existing msgid (the chat list filter's), reused as is.
            Self::All => gettext(locale, "All"),
            Self::Chats => Section::Chats.title(locale),
            Self::Contacts => Section::Contacts.title(locale),
            Self::Words => Section::Words.title(locale),
            Self::Media => Section::Media.title(locale),
        }
    }

    /// Stable id of this tab's chip, for tests and the demo.
    pub fn chip_id(self) -> egui::Id {
        egui::Id::unique(("switcher-tab", self.index()))
    }
}

/// One row of the switcher, in the section its kind names. Carries ids
/// only: activation turns it back into the actions the window already
/// knows, so a row from another account switches there first.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Chat {
        account: AccountId,
        chat: ChatId,
        title: String,
        detail: String,
        unread: u32,
    },
    Message {
        account: AccountId,
        chat: ChatId,
        message: String,
        title: String,
        snippet: String,
        /// The localized media kind ("Photo", "Video message", …) for a
        /// Media row, or `None` for a Words and phrases row.
        kind: Option<String>,
    },
    Contact {
        account: AccountId,
        id: ChatId,
        name: String,
    },
    Label {
        account: AccountId,
        label: String,
        name: String,
    },
    Account {
        account: AccountId,
        label: String,
        unread_chats: u32,
        current: bool,
    },
    Go {
        label: String,
        kind: Destination,
    },
    Act {
        label: String,
        kind: ActKind,
    },
}

/// What an Actions row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActKind {
    NewChat,
    Shortcuts,
    LockApp,
    ToggleSidebar,
}

/// The switcher's sections, in the order they are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Chats,
    Contacts,
    Words,
    Media,
    Labels,
    Accounts,
    GoTo,
    Actions,
}

impl Section {
    fn title(self, locale: crate::i18n::Locale) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Chats => gettext(locale, "Chats"),
            Self::Contacts => gettext(locale, "Contacts"),
            Self::Words => gettext(locale, "Words and phrases"),
            // A plain msgid of its own, not the info panel's contextual
            // "Media" tab: the two may translate differently.
            Self::Media => gettext(locale, "Media"),
            Self::Labels => gettext(locale, "Labels"),
            Self::Accounts => gettext(locale, "Accounts"),
            Self::GoTo => gettext(locale, "Go to"),
            Self::Actions => gettext(locale, "Actions"),
        }
    }
}

/// How many rows each section shows at most: labels, accounts, the
/// destinations and the actions show every match, as there are few of
/// either. Fixed counts, not derived from the window height, so the flat
/// row list the arrow keys walk stays stable while the window resizes.
const MAX_CHATS: usize = 12;
const MAX_CONTACTS: usize = 8;
const MAX_WORDS: usize = 12;
const MAX_MEDIA: usize = 12;

/// Every row the switcher offers for `query`, in section order. Pure over
/// the app's accounts: archived chats are included, locked chats never
/// are, and names are matched on their search keys over title, number
/// and last-message summary.
pub fn entries(app: &App, query: &str) -> Vec<Entry> {
    sections(app, query)
        .into_iter()
        .flat_map(|(_, list)| list)
        .collect()
}

/// Whether a message scan for the switcher's typed query is still due:
/// the query is not empty and no hits for it have landed yet.
pub(crate) fn search_pending(app: &App) -> bool {
    let Some(state) = &app.switcher else {
        return false;
    };
    let query = state.query.trim();
    !query.is_empty() && state.hits_query.as_deref() != Some(query)
}

/// The sections for `query`: chats, contacts, the message hits split
/// into words and phrases and media, labels, accounts (only with more
/// than one), then the destinations and actions.
fn sections(app: &App, query: &str) -> Vec<(Section, Vec<Entry>)> {
    let needle = crate::util::search_key(query.trim());
    let (words, media) = message_entries(app, query.trim());
    vec![
        (Section::Chats, chat_entries(app, &needle)),
        (Section::Contacts, contact_entries(app, &needle)),
        (Section::Words, words),
        (Section::Media, media),
        (Section::Labels, label_entries(app, &needle)),
        (Section::Accounts, account_entries(app, &needle)),
        (Section::GoTo, go_entries(app, &needle)),
        (Section::Actions, act_entries(app, &needle)),
    ]
}

/// The sections one tab shows: `All` keeps every section in order, any
/// other tab only its own. Sections keep their (possibly empty) place, so
/// the Words searching placeholder still has its section to hang from
/// when the Words tab (or All) is showing.
fn sections_for_tab(
    listed: Vec<(Section, Vec<Entry>)>,
    tab: SwitcherTab,
) -> Vec<(Section, Vec<Entry>)> {
    match tab.section() {
        None => listed,
        Some(wanted) => listed
            .into_iter()
            .filter(|(section, _)| *section == wanted)
            .collect(),
    }
}

/// Every row the given tab offers for `query`: the sections filtered to
/// the tab, flattened. The keyboard walks exactly this list.
pub(crate) fn entries_for_tab(app: &App, query: &str, tab: SwitcherTab) -> Vec<Entry> {
    sections_for_tab(sections(app, query), tab)
        .into_iter()
        .flat_map(|(_, list)| list)
        .collect()
}

/// How many rows one tab carries, from the already capped sections:
/// `All` counts every section's rows, any other tab its own. While a
/// message scan is pending the message-derived tabs (All, Words and
/// Media) carry no count (`None`), as a pending Words heading carries
/// none: the hits have not landed, so any number would be a false final
/// answer. The chats and contacts tabs are answered from memory at once
/// and always carry their count.
fn tab_count(listed: &[(Section, Vec<Entry>)], tab: SwitcherTab, pending: bool) -> Option<usize> {
    if pending
        && matches!(
            tab,
            SwitcherTab::All | SwitcherTab::Words | SwitcherTab::Media
        )
    {
        return None;
    }
    Some(match tab.section() {
        None => listed.iter().map(|(_, list)| list.len()).sum(),
        Some(wanted) => listed
            .iter()
            .find(|(section, _)| *section == wanted)
            .map_or(0, |(_, list)| list.len()),
    })
}

/// How well `key` (a search key) matches `needle`: a name prefix beats a
/// word prefix, which beats a substring. `None` for no match.
fn name_rank(key: &str, needle: &str) -> Option<u8> {
    if key.starts_with(needle) {
        return Some(0);
    }
    let words: Vec<&str> = key
        .split(|c: char| c.is_whitespace() || c.is_ascii_punctuation())
        .filter(|word| !word.is_empty())
        .collect();
    let parts: Vec<&str> = needle
        .split_whitespace()
        .filter(|part| !part.is_empty())
        .collect();
    if !parts.is_empty()
        && parts
            .iter()
            .all(|part| words.iter().any(|word| word.starts_with(part)))
    {
        return Some(1);
    }
    key.contains(needle).then_some(2)
}

/// Whether a phone number (digits) matches `needle`, as typed or as its
/// digits alone: "+1 (555)" finds "1555…".
fn phone_matches(phone: &str, needle: &str) -> bool {
    if phone.contains(needle) {
        return true;
    }
    let digits: String = needle.chars().filter(char::is_ascii_digit).collect();
    !digits.is_empty() && phone.contains(&digits)
}

fn chat_entries(app: &App, needle: &str) -> Vec<Entry> {
    struct Cand {
        entry: Entry,
        rank: u8,
        pinned: bool,
        activity: i64,
        account: AccountId,
        chat: ChatId,
    }
    let mut found = Vec::new();
    for (index, account) in app.accounts.iter().enumerate() {
        for chat in &account.chats {
            // A locked chat never appears here, not even its title.
            if chat.locked {
                continue;
            }
            let title = chat_title_for(app, index, account, chat);
            let rank = if needle.is_empty() {
                0
            } else {
                let key = crate::util::search_key(&title);
                match name_rank(&key, needle) {
                    Some(rank) => rank,
                    None if chat
                        .phone()
                        .is_some_and(|phone| phone_matches(phone, needle)) =>
                    {
                        3
                    }
                    None if chat.last.as_ref().is_some_and(|last| {
                        crate::util::search_matches(&crate::util::search_key(&last.summary), needle)
                    }) =>
                    {
                        4
                    }
                    None => continue,
                }
            };
            found.push(Cand {
                entry: Entry::Chat {
                    account: account.id.clone(),
                    chat: chat.id.clone(),
                    detail: chat
                        .last
                        .as_ref()
                        .map(|last| last.summary.clone())
                        .unwrap_or_default(),
                    title,
                    unread: chat.unread,
                },
                rank,
                pinned: chat.pinned,
                activity: chat.last_activity,
                account: account.id.clone(),
                chat: chat.id.clone(),
            });
        }
    }
    found.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| b.pinned.cmp(&a.pinned))
            .then_with(|| b.activity.cmp(&a.activity))
            .then_with(|| a.account.as_str().cmp(b.account.as_str()))
            .then_with(|| a.chat.cmp(&b.chat))
    });
    found.truncate(MAX_CHATS);
    found.into_iter().map(|cand| cand.entry).collect()
}

/// The message hits for `query` as words and media rows. The hits sort
/// newest first as one list, then partition stably into the two groups
/// (each keeping that order), and each group is capped on its own after
/// the partition, so newer text hits cannot starve older media hits of
/// their rows. The scan that fed the hits is unchanged, so a words-heavy
/// newest slice can still crowd older media out before this partition;
/// that limit predates the split and is not changed here.
///
/// Grouping reads `Message.content` before any snippet is shaped from
/// it, because the content is otherwise lost. Link-only text has no
/// media kind (see `Content::media_kind`): it was matched on its own
/// text and stays with the words and phrases, with no Links group.
fn message_entries(app: &App, query: &str) -> (Vec<Entry>, Vec<Entry>) {
    let Some(state) = &app.switcher else {
        return (Vec::new(), Vec::new());
    };
    if query.is_empty() || state.hits_query.as_deref() != Some(query) {
        return (Vec::new(), Vec::new());
    }
    let mut hits = state.message_hits.clone();
    hits.sort_by(|a, b| {
        b.1.timestamp
            .cmp(&a.1.timestamp)
            .then_with(|| a.0.as_str().cmp(b.0.as_str()))
            .then_with(|| a.1.chat.cmp(&b.1.chat))
            .then_with(|| a.1.id.cmp(&b.1.id))
    });
    let mut words = Vec::new();
    let mut media = Vec::new();
    for (account_id, message) in hits {
        let kind = message.content.media_kind(app.locale);
        let is_media = kind.is_some();
        let title = message_chat_title(app, &account_id, &message.chat);
        let entry = Entry::Message {
            account: account_id,
            chat: message.chat.clone(),
            message: message.id.clone(),
            title,
            snippet: message.summary_in(app.locale),
            kind: kind.map(|kind| kind.into_owned()),
        };
        if is_media {
            media.push(entry);
        } else {
            words.push(entry);
        }
    }
    words.truncate(MAX_WORDS);
    media.truncate(MAX_MEDIA);
    (words, media)
}

fn contact_entries(app: &App, needle: &str) -> Vec<Entry> {
    if needle.is_empty() {
        return Vec::new();
    }
    struct Cand {
        entry: Entry,
        rank: u8,
        name_key: String,
        account: AccountId,
        id: ChatId,
    }
    let mut found = Vec::new();
    for (index, account) in app.accounts.iter().enumerate() {
        let talked_to: HashSet<&str> = account.chats.iter().map(|chat| chat.id.as_str()).collect();
        for contact in account.contacts.values() {
            if crate::model::phone_of(&contact.id).is_none()
                || account.me.as_deref() == Some(contact.id.as_str())
                || talked_to.contains(contact.id.as_str())
            {
                continue;
            }
            let name = if index == app.active {
                app.display_name(&contact.id)
            } else {
                person_name_for(app.locale, account, &contact.id, None)
            };
            let name_key = crate::util::search_key(&name);
            let rank = match name_rank(&name_key, needle) {
                Some(rank) => rank,
                None if crate::model::phone_of(&contact.id)
                    .is_some_and(|phone| phone_matches(phone, needle)) =>
                {
                    3
                }
                None => continue,
            };
            found.push(Cand {
                entry: Entry::Contact {
                    account: account.id.clone(),
                    id: contact.id.clone(),
                    name,
                },
                rank,
                name_key,
                account: account.id.clone(),
                id: contact.id.clone(),
            });
        }
    }
    found.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| a.name_key.cmp(&b.name_key))
            .then_with(|| a.account.as_str().cmp(b.account.as_str()))
            .then_with(|| a.id.cmp(&b.id))
    });
    found.truncate(MAX_CONTACTS);
    found.into_iter().map(|cand| cand.entry).collect()
}

fn label_entries(app: &App, needle: &str) -> Vec<Entry> {
    struct Cand {
        entry: Entry,
        rank: u8,
        name_key: String,
        account: AccountId,
        label: String,
    }
    let mut found = Vec::new();
    for account in &app.accounts {
        for label in &account.labels {
            let name_key = crate::util::search_key(&label.name);
            let rank = if needle.is_empty() {
                0
            } else {
                match name_rank(&name_key, needle) {
                    Some(rank) => rank,
                    None => continue,
                }
            };
            found.push(Cand {
                entry: Entry::Label {
                    account: account.id.clone(),
                    label: label.id.clone(),
                    name: label.name.clone(),
                },
                rank,
                name_key,
                account: account.id.clone(),
                label: label.id.clone(),
            });
        }
    }
    found.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| a.name_key.cmp(&b.name_key))
            .then_with(|| a.account.as_str().cmp(b.account.as_str()))
            .then_with(|| a.label.cmp(&b.label))
    });
    found.into_iter().map(|cand| cand.entry).collect()
}

fn account_entries(app: &App, needle: &str) -> Vec<Entry> {
    if app.accounts.len() <= 1 {
        return Vec::new();
    }
    struct Cand {
        entry: Entry,
        rank: u8,
        current: bool,
        name_key: String,
        account: AccountId,
    }
    let mut found = Vec::new();
    for (index, account) in app.accounts.iter().enumerate() {
        let label = account.display_label(app.locale);
        let name_key = crate::util::search_key(&label);
        let rank = if needle.is_empty() {
            0
        } else {
            match name_rank(&name_key, needle) {
                Some(rank) => rank,
                None if account
                    .phone()
                    .is_some_and(|phone| phone_matches(&phone, needle)) =>
                {
                    3
                }
                None => continue,
            }
        };
        found.push(Cand {
            entry: Entry::Account {
                account: account.id.clone(),
                label,
                unread_chats: account.unread_chat_count(),
                current: index == app.active,
            },
            rank,
            current: index == app.active,
            name_key,
            account: account.id.clone(),
        });
    }
    found.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| b.current.cmp(&a.current))
            .then_with(|| a.name_key.cmp(&b.name_key))
            .then_with(|| a.account.as_str().cmp(b.account.as_str()))
    });
    found.into_iter().map(|cand| cand.entry).collect()
}

fn go_entries(app: &App, needle: &str) -> Vec<Entry> {
    let mut found: Vec<(u8, Entry)> = Vec::new();
    for kind in [
        Destination::Chats,
        Destination::Calls,
        Destination::Unified,
        Destination::Starred,
        Destination::Status,
        Destination::Archived,
        Destination::Snoozed,
        Destination::Scheduled,
        Destination::Locked,
        Destination::Settings,
    ] {
        if !kind.offered(app) {
            continue;
        }
        let label = match kind {
            Destination::Chats => gettext(app.locale, "Chats"),
            Destination::Calls => gettext(app.locale, "Calls"),
            Destination::Unified => gettext(app.locale, "All unread"),
            Destination::Starred => gettext(app.locale, "Starred messages"),
            Destination::Status => gettext(app.locale, "Status"),
            Destination::Archived => gettext(app.locale, "Archived"),
            Destination::Snoozed => gettext(app.locale, "Snoozed"),
            Destination::Scheduled => gettext(app.locale, "Scheduled messages"),
            Destination::Locked => gettext(app.locale, "Locked"),
            Destination::Settings => gettext(app.locale, "Settings"),
        }
        .into_owned();
        let rank = if needle.is_empty() {
            0
        } else {
            match name_rank(&crate::util::search_key(&label), needle) {
                Some(rank) => rank,
                None => continue,
            }
        };
        found.push((rank, Entry::Go { label, kind }));
    }
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, entry)| entry).collect()
}

fn act_entries(app: &App, needle: &str) -> Vec<Entry> {
    let mut wanted: Vec<(ActKind, std::borrow::Cow<'static, str>)> = Vec::new();
    if app.is_linked() {
        wanted.push((ActKind::NewChat, gettext(app.locale, "New chat")));
    }
    wanted.push((
        ActKind::Shortcuts,
        gettext(app.locale, "Keyboard shortcuts"),
    ));
    if app.settings.app_lock_hash.is_some() {
        wanted.push((ActKind::LockApp, gettext(app.locale, "Lock ZapWell")));
    }
    wanted.push((
        ActKind::ToggleSidebar,
        gettext(app.locale, "Show or hide the chat list"),
    ));
    let mut found: Vec<(u8, Entry)> = Vec::new();
    for (kind, label) in wanted {
        let label = label.into_owned();
        let rank = if needle.is_empty() {
            0
        } else {
            match name_rank(&crate::util::search_key(&label), needle) {
                Some(rank) => rank,
                None => continue,
            }
        };
        found.push((rank, Entry::Act { label, kind }));
    }
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, entry)| entry).collect()
}

/// What a row does, as the actions the window already applies. A row from
/// another account switches there first. Every kind but the two that open
/// a dialog in the switcher's place ends by closing it; those replace it,
/// which their apply clears the switcher state for.
pub fn activate(app: &App, entry: &Entry) -> Vec<Action> {
    fn prefix(app: &App, account: &AccountId) -> Vec<Action> {
        if &app.account().id == account {
            Vec::new()
        } else {
            vec![Action::SwitchAccount(account.clone())]
        }
    }
    match entry {
        Entry::Chat { account, chat, .. } => {
            let mut actions = prefix(app, account);
            actions.push(Action::OpenChat(chat.clone()));
            actions.push(Action::CloseDialog);
            actions
        }
        Entry::Message {
            account,
            chat,
            message,
            ..
        } => {
            let mut actions = prefix(app, account);
            actions.push(Action::OpenMessage {
                chat: chat.clone(),
                message: message.clone(),
            });
            actions.push(Action::CloseDialog);
            actions
        }
        Entry::Contact { account, id, name } => {
            let mut actions = prefix(app, account);
            actions.push(Action::StartChat {
                id: id.clone(),
                name: name.clone(),
                dismiss_dialog: true,
            });
            actions.push(Action::CloseDialog);
            actions
        }
        Entry::Label { account, label, .. } => {
            let mut actions = prefix(app, account);
            actions.extend(Destination::Chats.actions(app));
            actions.push(Action::SelectLabel(Some(label.clone())));
            actions.push(Action::CloseDialog);
            actions
        }
        Entry::Account { account, .. } => {
            vec![Action::SwitchAccount(account.clone()), Action::CloseDialog]
        }
        Entry::Go { kind, .. } => {
            let mut actions = kind.actions(app);
            actions.push(Action::CloseDialog);
            actions
        }
        Entry::Act { kind, .. } => match kind {
            ActKind::NewChat => vec![Action::ShowDialog(Dialog::NewChat)],
            ActKind::Shortcuts => vec![Action::ShowDialog(Dialog::Shortcuts)],
            ActKind::LockApp => vec![Action::LockApp, Action::CloseDialog],
            ActKind::ToggleSidebar => vec![Action::ToggleSidebar, Action::CloseDialog],
        },
    }
}

/// The title `chat` wears in `account`, as the list writes it: the app's
/// own title for the account on screen, the same resolution worked out
/// over that account's contacts for the others.
pub(super) fn chat_title_for(app: &App, index: usize, account: &Account, chat: &Chat) -> String {
    if index == app.active {
        app.chat_title(chat)
    } else {
        title_for_account(account, chat, app.locale)
    }
}

fn message_chat_title(app: &App, account_id: &AccountId, chat_id: &str) -> String {
    let Some(index) = app
        .accounts
        .iter()
        .position(|account| &account.id == account_id)
    else {
        return app.display_name(chat_id);
    };
    let account = &app.accounts[index];
    match account.chats.iter().find(|chat| chat.id == chat_id) {
        Some(chat) => chat_title_for(app, index, account, chat),
        None if index == app.active => app.display_name(chat_id),
        None => person_name_for(app.locale, account, chat_id, None),
    }
}

fn title_for_account(account: &Account, chat: &Chat, locale: crate::i18n::Locale) -> String {
    if chat.is_group()
        && (chat.name.trim().is_empty() || (chat.name == "Group" && !chat.group_subject_known))
    {
        let names = participant_names_for(locale, account, chat);
        return if names.is_empty() {
            gettext(locale, "Group").into_owned()
        } else {
            names
        };
    }
    if account.me.as_deref() == Some(chat.id.as_str()) {
        return match account
            .me_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
        {
            Some(name) => gettext(locale, "{name} (You)").replace("{name}", name.trim()),
            None => gettext(locale, "You").into_owned(),
        };
    }
    if chat.is_group() {
        return chat.name.clone();
    }
    person_name_for(locale, account, &chat.id, Some(chat))
}

/// The resolution `App::person_name_of` works out over one account's
/// contacts, for titles on accounts that are not on screen.
pub(super) fn person_name_for(
    locale: crate::i18n::Locale,
    account: &Account,
    id: &str,
    chat: Option<&Chat>,
) -> String {
    let contact = account.contacts.get(id);
    let present = |name: Option<&str>| name.filter(|name| !name.is_empty()).map(str::to_owned);
    let saved = present(contact.and_then(|contact| contact.full_name.as_deref()));
    let called = present(contact.and_then(|contact| contact.push_name.as_deref()));
    if let Some(name) = saved.or_else(|| called.map(|name| format!("~{name}"))) {
        return name;
    }
    let phone = crate::model::phone_of(id);
    let number_only = |name: &str| match phone {
        Some(_) => crate::model::is_number_only(name),
        None => name.chars().all(|c| c.is_ascii_digit()),
    };
    if let Some(chat) = chat.or_else(|| account.chats.iter().find(|chat| chat.id == id))
        && !chat.name.is_empty()
        && !number_only(&chat.name)
    {
        return chat.name.clone();
    }
    match phone {
        Some(digits) => crate::util::phone(digits),
        None => gettext(locale, "Unknown").into_owned(),
    }
}

/// The names an unnamed group wears, as `App::participant_names` joins
/// them, over one account's contacts.
fn participant_names_for(locale: crate::i18n::Locale, account: &Account, chat: &Chat) -> String {
    let me = account.me.as_deref();
    let mut names = Vec::new();
    let mut numbers = Vec::new();
    let mut seen = HashSet::new();
    for id in chat
        .participants
        .iter()
        .filter(|id| Some(id.as_str()) != me && seen.insert(id.as_str()))
    {
        let name = person_name_for(locale, account, id, None);
        if name.starts_with('+') || name == gettext(locale, "Unknown").as_ref() {
            numbers.push(name);
        } else {
            names.push(short_name_for(account, id, name.trim_start_matches('~')));
        }
    }
    names.sort_by_key(|name| name.to_lowercase());
    let mut counted = Vec::new();
    let mut iter = names.into_iter().peekable();
    while let Some(name) = iter.next() {
        let mut count = 1;
        while iter
            .peek()
            .is_some_and(|next| next.to_lowercase() == name.to_lowercase())
        {
            iter.next();
            count += 1;
        }
        counted.push(if count == 1 {
            name
        } else {
            format!("{name} x{count}")
        });
    }
    numbers.sort();
    counted.extend(numbers);
    if chat.participants.iter().any(|id| Some(id.as_str()) == me) {
        counted.push(gettext(locale, "You").into_owned());
    }
    counted.join(", ")
}

/// A group sender's full name over one account's contacts, with the push
/// name carried by the message when no contact is saved.
pub(super) fn sender_name_for(
    locale: crate::i18n::Locale,
    account: &Account,
    id: &str,
    hint: Option<&str>,
) -> String {
    let present = |name: Option<&str>| name.filter(|name| !name.is_empty()).map(str::to_owned);
    let contact = account.contacts.get(id);
    let saved = present(contact.and_then(|contact| contact.full_name.as_deref()));
    let called = present(contact.and_then(|contact| contact.push_name.as_deref()))
        .or_else(|| hint.map(str::to_owned));
    if let Some(name) = saved.or_else(|| called.map(|name| format!("~{name}"))) {
        return name;
    }
    person_name_for(locale, account, id, None)
}

pub(super) fn short_name_for(account: &Account, id: &str, name: &str) -> String {
    if name.starts_with('+') {
        return name.to_owned();
    }
    if let Some(first) = account
        .contacts
        .get(id)
        .and_then(|contact| contact.first_name())
    {
        return first.to_owned();
    }
    name.split_whitespace().next().unwrap_or(name).to_owned()
}

/// The results list takes at most this fraction of the window height…
const RESULTS_MAX_FRACTION: f32 = 0.80;
/// …less the room the heading, the search field and the tab row need
/// above it, so neither is ever clipped out of the dialog on a short
/// window: the dialog margins (44) plus the heading (about 22) plus the
/// gaps and the field (about 46) plus the tab row and its gaps (about
/// 40) come to 152.
const RESULTS_CHROME: f32 = 152.0;
/// The room the whole dialog chrome actually takes around the list,
/// measured at the minimum window (margins and stroke, heading, field,
/// tab row and every gap between them: 176 points, taken here as 180
/// for a little slack across fonts). The room cap in `results_height`
/// uses this, not the fraction budget above, so the clamped dialog
/// fits inside even the smallest reachable window instead of spilling
/// past its top and bottom edges.
const RESULTS_ROOM: f32 = 180.0;
/// The list never shrinks below this where the window has room for it…
const RESULTS_MIN: f32 = 240.0;
/// …and never grows past this on a tall one.
const RESULTS_MAX: f32 = 780.0;

/// How tall the results list is in a window `window_h` points high: up to
/// 80 percent of it, less the heading, field and tab row above the list,
/// clamped so they still fit on a short window and the list stops growing
/// on a tall one. At 800 points that is 488 points of rows. The clamp is
/// then capped by the room the window actually leaves above the chrome
/// (`RESULTS_ROOM`, never below 120), so at the smallest reachable
/// window (300 points, where the 240 floor alone plus the chrome would
/// overflow it) the dialog still fits whole: below reachable heights
/// the room cap, not the floor, owns the answer. The list always
/// reserves exactly this height (see `show`): a query with one result
/// gets the same dialog as one with many.
pub(crate) fn results_height(window_h: f32) -> f32 {
    (window_h * RESULTS_MAX_FRACTION - RESULTS_CHROME)
        .clamp(RESULTS_MIN, RESULTS_MAX)
        .min((window_h - RESULTS_ROOM).max(120.0))
}

/// How wide the dialog is in a window `window_w` points wide: three
/// quarters of it, capped at 920, and never more than the window less
/// the margins beside the dialog (with a 180 floor for a tiny window).
/// There is deliberately no 420 floor in the clamp: at a 480-wide
/// window three quarters is 360 and the margin guard owns the result,
/// where a 420 floor would fight it; three quarters reaches 420 on its
/// own at 560 wide, where the guard (512) no longer binds. At 1180
/// points this is 885, at 1600 the 920 cap.
pub(crate) fn results_width(window_w: f32) -> f32 {
    (window_w * 0.75)
        .clamp(180.0, 920.0)
        .min((window_w - 48.0).max(180.0))
}

/// Where the switcher dialog anchors from the window's top when ZapWell
/// draws its own caption buttons and a centered dialog would sit under
/// them: the caption row's height plus a small margin, or 0 for the
/// centered default (no drawn title bar, or a window tall enough that
/// the centered dialog already clears the captions). The dialogs layer
/// anchors the modal there; `list_height` shrinks the list to fit below
/// it, so neither end spills out of a short window.
pub(crate) fn caption_anchor_offset(ctx: &egui::Context) -> f32 {
    if !theme::drawn_titlebar(ctx) {
        return 0.0;
    }
    let window_h = ctx.content_rect().height();
    // The buttons' true foot (42 down on Linux, not the footprint's 41),
    // as every other header measures it.
    let caption = theme::caption_bottom(ctx);
    let dialog_h = results_height(window_h) + RESULTS_ROOM;
    if (window_h - dialog_h) / 2.0 >= caption {
        0.0
    } else {
        caption + 6.0
    }
}

/// How tall the results list is in this window: `results_height`, and
/// when the dialog anchors below the caption row, no taller than the
/// room that leaves below it (floored, so a minimum window still shows
/// a row or two under the captions rather than nothing).
pub(crate) fn list_height(ctx: &egui::Context) -> f32 {
    let window_h = ctx.content_rect().height();
    let base = results_height(window_h);
    let offset = caption_anchor_offset(ctx);
    if offset <= 0.0 {
        base
    } else {
        base.min((window_h - offset - RESULTS_ROOM).max(48.0))
    }
}

/// The dialog body: the heading, the field, and the rows. The field's
/// text is the switcher's own; typing in it restarts the scan wait.
pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    if app.switcher.is_none() {
        app.actions.push(Action::CloseDialog);
        return;
    }
    ui.horizontal(|ui| {
        theme::text(
            ui,
            gettext(app.locale, "Quick switcher"),
            theme::bold(18.0),
            palette.text,
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::icon_button(
                ui,
                Icon::X,
                16.0,
                palette.secondary,
                palette.text,
                &gettext(app.locale, "Close"),
            )
            .clicked()
            {
                app.actions.push(Action::CloseDialog);
            }
        });
    });
    ui.add_space(4.0);
    let field_id = egui::Id::unique("switcher-search");
    let width = ui.available_width();
    let mut query = app
        .switcher
        .as_ref()
        .map(|state| state.query.clone())
        .unwrap_or_default();
    let want_focus = app.switcher.as_ref().is_some_and(|state| state.focus_field);
    let hint = gettext(app.locale, "Search chats, messages, contacts");
    let response = widgets::search_field(ui, &palette, field_id, &mut query, hint.as_ref(), width);
    if want_focus || ui.memory(|memory| memory.focused().is_none()) {
        response.request_focus();
    }
    if let Some(state) = app.switcher.as_mut() {
        state.focus_field = false;
        if query != state.query {
            state.query.clone_from(&query);
            state.cursor = 0;
            state.scroll_to_cursor = false;
            state.reset_scroll = true;
            if state.query.trim().is_empty() {
                state.message_hits.clear();
                state.hits_query = None;
                state.search_due = None;
            } else {
                state.search_due = Some(Instant::now() + crate::app::SEARCH_DELAY);
            }
        }
    }
    let listed_all = sections(app, &query);
    let loading = search_pending(app);
    let locale = app.locale;
    let selected_tab = app
        .switcher
        .as_ref()
        .map(|state| state.tab)
        .unwrap_or_default();
    // The tab row under the field, in a horizontally scrolling strip so
    // a narrow dialog clips no tab and never pushes the field out. The
    // count is baked into the chip's label ("Chats (1)", as the section
    // headings write it) with a zero count argument, so the chip's own
    // accessible label is that text and not its "{label}, {count}
    // unread" filter wording; the chip still reports itself selected
    // or not through `WidgetInfo::selected`.
    ui.add_space(4.0);
    let mut clicked_tab: Option<SwitcherTab> = None;
    widgets::chip_scroll_row(ui, "switcher-tabs", |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 6.0);
            for tab in SwitcherTab::EVERY {
                let label = heading_text(&tab.title(locale), tab_count(&listed_all, tab, loading));
                let chip = widgets::filter_chip(ui, &palette, &label, 0, tab == selected_tab);
                #[cfg(any(test, feature = "demo"))]
                ui.ctx()
                    .data_mut(|data| data.insert_temp(tab.chip_id(), chip.rect));
                if chip.clicked() {
                    clicked_tab = Some(tab);
                }
            }
        });
    });
    if let Some(clicked) = clicked_tab
        && let Some(state) = app.switcher.as_mut()
    {
        state.tab = clicked;
        state.cursor = 0;
        state.scroll_to_cursor = false;
        state.reset_scroll = true;
        // Clicking a chip must not take typing away from the field:
        // it retakes focus next frame, as it does on opening.
        state.focus_field = true;
    }
    let tab = app
        .switcher
        .as_ref()
        .map(|state| state.tab)
        .unwrap_or_default();
    // Filter before anything counts rows, so the cursor clamp, the flat
    // list the arrows walk and every heading below speak for the tab on
    // screen only.
    let listed = sections_for_tab(listed_all, tab);
    let total: usize = listed.iter().map(|(_, list)| list.len()).sum();
    if let Some(state) = app.switcher.as_mut()
        && state.cursor >= total
    {
        state.cursor = total.saturating_sub(1);
    }
    let cursor = app.switcher.as_ref().map(|state| state.cursor).unwrap_or(0);
    // The keyboard's scroll signal and the query/tab reset are spent
    // on this frame: only a keyboard step scrolls (hover, the wheel
    // and scrollbar drags move the viewport freely, and nothing here
    // pulls it back), and a reset starts the list at its top once.
    let scroll_to_cursor = app
        .switcher
        .as_ref()
        .map(|state| state.scroll_to_cursor)
        .unwrap_or(false);
    let reset_scroll = app
        .switcher
        .as_ref()
        .map(|state| state.reset_scroll)
        .unwrap_or(false);
    if let Some(state) = app.switcher.as_mut() {
        state.scroll_to_cursor = false;
        state.reset_scroll = false;
    }
    ui.add_space(8.0);
    let list_id = egui::Id::unique("switcher-list");
    let height = list_height(ui.ctx());
    let width = ui.available_width();
    let mut index = 0usize;
    let mut active_row: Option<egui::Id> = None;
    let mut list_rect = Rect::ZERO;
    // Reserve the full height whatever the results: the allocate gives
    // the scroll area exactly this much room and it does not shrink to
    // its content, so one result shows the same dialog as many.
    ui.allocate_ui_with_layout(vec2(width, height), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("switcher-results")
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, false]);
        if reset_scroll {
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        let output = scroll.show(ui, |ui| {
            let rect = ui.available_rect_before_wrap();
            super::list_nav::container(
                ui,
                list_id,
                rect,
                || gettext(app.locale, "Quick switcher results").into_owned(),
                total,
            );
            if total == 0 && !loading {
                theme::text(
                    ui,
                    gettext(app.locale, "No results"),
                    theme::regular(13.0),
                    palette.secondary,
                );
            } else {
                for (section, list) in &listed {
                    let group_title = section.title(app.locale);
                    if list.is_empty() {
                        // While the scan runs, say so under the first message
                        // group, where the hits will land; only an answer that
                        // arrived may be empty, and there is exactly one such
                        // placeholder while the scan runs.
                        if *section == Section::Words && loading {
                            // No count yet: the scan has not landed, so a
                            // "(0)" would read as a final answer.
                            section_heading(ui, &palette, &group_title, None);
                            ui.horizontal(|ui| {
                                ui.add_space(14.0);
                                crate::motion::egui_spinner(ui);
                                theme::text(
                                    ui,
                                    gettext(app.locale, "Searching…"),
                                    theme::regular(13.0),
                                    palette.secondary,
                                );
                            });
                            ui.add_space(6.0);
                        }
                        continue;
                    }
                    section_heading(ui, &palette, &group_title, Some(list.len()));
                    for entry in list {
                        let row_index = index;
                        index += 1;
                        let selected = row_index == cursor;
                        let salt = entry_salt(entry);
                        let builder = super::list_nav::row_builder(ui, salt.as_str(), list_id);
                        let mut row_id: Option<egui::Id> = None;
                        let mut rect = Rect::ZERO;
                        ui.scope_builder(builder, |ui| {
                            row_id = Some(ui.scope_id());
                            rect = row(
                                app,
                                ui,
                                entry,
                                selected,
                                row_index,
                                &group_title,
                                scroll_to_cursor,
                            );
                            if selected {
                                active_row = Some(ui.scope_id());
                            }
                        });
                        if let Some(id) = row_id {
                            super::list_nav::mark_row(
                                ui.ctx(),
                                id,
                                entry_label(app, entry, &group_title),
                                row_index,
                                total,
                                rect,
                                Some(selected),
                            );
                        }
                        // The row under the pointer takes the cursor, so the
                        // arrows continue from there.
                        if ui.ctx().data(|data| {
                            data.get_temp::<bool>(row_hover_id(row_index))
                                .unwrap_or(false)
                        }) && let Some(state) = app.switcher.as_mut()
                        {
                            state.cursor = row_index;
                            ui.ctx()
                                .data_mut(|data| data.remove::<bool>(row_hover_id(row_index)));
                        }
                    }
                }
            }
            super::list_nav::set_active(ui.ctx(), list_id, active_row);
        });
        list_rect = output.inner_rect;
    });
    #[cfg(any(test, feature = "demo"))]
    ui.ctx().data_mut(|data| {
        data.insert_temp(egui::Id::unique(("switcher-layout", "list")), list_rect);
    });
}

/// Where a row reported its hover for this frame, so the loop above can
/// move the cursor out of the row's own scope. Temp data, never kept.
fn row_hover_id(index: usize) -> egui::Id {
    egui::Id::unique(("switcher-row-hover", index))
}

/// A row's stable salt for its list scope, from its identity.
fn entry_salt(entry: &Entry) -> String {
    match entry {
        Entry::Chat { account, chat, .. } => format!("chat:{account}:{chat}"),
        Entry::Message {
            account,
            chat,
            message,
            ..
        } => format!("message:{account}:{chat}:{message}"),
        Entry::Contact { account, id, .. } => format!("contact:{account}:{id}"),
        Entry::Label { account, label, .. } => format!("label:{account}:{label}"),
        Entry::Account { account, .. } => format!("account:{account}"),
        Entry::Go { kind, .. } => format!("go:{kind:?}"),
        Entry::Act { kind, .. } => format!("act:{kind:?}"),
    }
}

/// What a screen reader says for a row: its group first, then the row,
/// as "Media: Ada Lovelace, Photo: sunset" or "Go to: Settings". A media
/// row names its kind explicitly when the snippet does not already start
/// with it, so the announcement never depends on summary formatting.
fn entry_label(app: &App, entry: &Entry, group_title: &str) -> String {
    let label = match entry {
        Entry::Chat { title, detail, .. } => label_with_detail(title, detail),
        Entry::Message {
            title,
            snippet,
            kind,
            ..
        } => {
            let detail = match kind {
                Some(kind_word) if !snippet.starts_with(kind_word.as_str()) => {
                    if snippet.is_empty() {
                        kind_word.clone()
                    } else {
                        format!("{kind_word}: {snippet}")
                    }
                }
                _ => snippet.clone(),
            };
            label_with_detail(title, &detail)
        }
        Entry::Contact { name, id, .. } => crate::model::phone_of(id)
            .map(|phone| format!("{name}, {}", crate::util::phone(phone)))
            .unwrap_or_else(|| name.clone()),
        Entry::Label { name, .. } => name.clone(),
        Entry::Account {
            label,
            unread_chats,
            current,
            ..
        } => {
            let mut text = label.clone();
            if *current {
                text.push_str(", ");
                text.push_str(&gettext(app.locale, "current account"));
            }
            if *unread_chats > 0 {
                text.push_str(", ");
                text.push_str(
                    &gettext(app.locale, "{count} unread chats")
                        .replace("{count}", &unread_chats.to_string()),
                );
            }
            text
        }
        Entry::Go { label, .. } | Entry::Act { label, .. } => label.clone(),
    };
    if label.is_empty() {
        group_title.to_owned()
    } else {
        format!("{group_title}: {label}")
    }
}

fn label_with_detail(title: &str, detail: &str) -> String {
    if detail.is_empty() {
        title.to_owned()
    } else {
        format!("{title}, {detail}")
    }
}

/// A section heading's text: the label with its row count in
/// parentheses when the count is known. Concatenation, no new msgid:
/// the count is the rows shown, after the section's cap. `None` while a
/// scan is still pending, where any count would be a false final answer.
fn heading_text(label: &str, count: Option<usize>) -> String {
    match count {
        Some(count) => format!("{label} ({count})"),
        None => label.to_owned(),
    }
}

fn section_heading(ui: &mut egui::Ui, palette: &Palette, label: &str, count: Option<usize>) {
    ui.add_space(8.0);
    theme::text(
        ui,
        heading_text(label, count),
        theme::semibold(12.5),
        palette.accent,
    );
    ui.add_space(2.0);
}

/// Height of one switcher row.
const ROW_HEIGHT: f32 = 50.0;

/// One row: its picture or icon, title and detail, and its unread count.
/// Returns its rect; hover and clicks are reported through the app's
/// actions and the row-hover temp the caller reads.
fn row(
    app: &mut App,
    ui: &mut egui::Ui,
    entry: &Entry,
    selected: bool,
    row_index: usize,
    group_title: &str,
    scroll_into_view: bool,
) -> Rect {
    let palette = app.palette;
    let width = ui.available_width().max(1.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::click());
    theme::reveal_focus(&response);
    let spoken = entry_label(app, entry, group_title);
    let enabled = ui.is_enabled();
    response.widget_info(move || {
        egui::WidgetInfo::selected(egui::Role::Button, enabled, selected, &spoken)
    });
    // Only a keyboard step scrolls the list to the cursor. Hover also
    // selects, but scrolling for it would slide each next row under a
    // stationary pointer in turn and run the list to its end by itself,
    // and it would fight wheel scrolling and scrollbar drags.
    if selected && scroll_into_view {
        response.scroll_to_me(Some(Align::Center));
    }
    let hovered = response.hovered();
    if ui.is_rect_visible(rect) {
        if selected {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), palette.surface_active);
        } else if hovered {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), palette.surface_hover);
        }
        let (title, detail, unread, current) = row_texts(app, entry);
        let left_visual =
            Rect::from_center_size(pos2(rect.left() + 27.0, rect.center().y), vec2(38.0, 38.0));
        match entry {
            Entry::Chat { account, chat, .. } => {
                let picture = account_picture(app, account, chat);
                widgets::paint_avatar(
                    ui,
                    &palette,
                    left_visual,
                    &title,
                    chat.as_str(),
                    picture.as_deref(),
                );
            }
            Entry::Message { account, chat, .. } => {
                let picture = account_picture(app, account, chat);
                widgets::paint_avatar(
                    ui,
                    &palette,
                    left_visual,
                    &title,
                    chat.as_str(),
                    picture.as_deref(),
                );
            }
            Entry::Contact { account, id, .. } => {
                let picture = account_picture(app, account, id);
                widgets::paint_avatar(
                    ui,
                    &palette,
                    left_visual,
                    &title,
                    id.as_str(),
                    picture.as_deref(),
                );
            }
            Entry::Label { account, label, .. } => {
                let color = app
                    .accounts
                    .iter()
                    .find(|known| &known.id == account)
                    .and_then(|known| known.labels.iter().find(|known| &known.id == label))
                    .map(|known| super::labels::color_of(&palette, &known.color_hex))
                    .unwrap_or(palette.accent);
                ui.painter()
                    .circle_filled(left_visual.center(), 12.0, color);
            }
            Entry::Account { account, label, .. } => {
                let (me, picture) = app
                    .accounts
                    .iter()
                    .find(|known| &known.id == account)
                    .map(|known| {
                        let me = known.me.clone().unwrap_or_default();
                        let picture = known.avatars.get(&me).cloned().flatten().or_else(|| {
                            (!me.is_empty())
                                .then(|| known.dirs.avatar_file(&me, false))
                                .filter(|path| path.exists())
                        });
                        (me, picture)
                    })
                    .unwrap_or_default();
                widgets::paint_avatar(
                    ui,
                    &palette,
                    left_visual,
                    label,
                    if me.is_empty() {
                        account.as_str()
                    } else {
                        me.as_str()
                    },
                    picture.as_deref(),
                );
            }
            Entry::Go { kind, .. } => {
                kind.icon()
                    .image(palette.secondary, 19.0)
                    .paint_at(ui, left_visual);
            }
            Entry::Act { kind, .. } => {
                let icon = match kind {
                    ActKind::NewChat => Icon::SquarePen,
                    ActKind::Shortcuts => Icon::Keyboard,
                    ActKind::LockApp => Icon::Lock,
                    ActKind::ToggleSidebar => Icon::PanelLeft,
                };
                icon.image(palette.secondary, 19.0)
                    .paint_at(ui, left_visual);
            }
        }
        let x = left_visual.right() + 10.0;
        let mut right = rect.right() - 14.0;
        if current {
            let check =
                Rect::from_center_size(pos2(right - 8.0, rect.center().y), vec2(16.0, 16.0));
            Icon::Check.image(palette.accent, 16.0).paint_at(ui, check);
            right -= 24.0;
        } else if unread > 0 {
            let badge_width = widgets::badge(
                ui,
                &palette,
                pos2(right - 12.0, rect.center().y),
                unread,
                false,
            );
            right -= badge_width.max(24.0) + 4.0;
        }
        let text_width = (right - x).max(0.0);
        let title_line =
            widgets::line(ui, &title, theme::medium(14.0), palette.text, text_width, 1);
        if detail.is_empty() {
            title_line.paint(
                ui,
                pos2(x, rect.center().y - title_line.size().y / 2.0),
                palette.text,
            );
        } else {
            let detail_line = widgets::line(
                ui,
                &detail,
                theme::regular(12.0),
                palette.secondary,
                text_width,
                1,
            );
            let mut y = rect.center().y - (title_line.size().y + detail_line.size().y + 1.0) / 2.0;
            title_line.paint(ui, pos2(x, y), palette.text);
            y += title_line.size().y + 1.0;
            detail_line.paint(ui, pos2(x, y), palette.secondary);
        }
    }
    let clicked = response.clicked();
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if hovered {
        // The caller moves its cursor to this row by its index.
        ui.ctx()
            .data_mut(|data| data.insert_temp(row_hover_id(row_index), true));
    }
    if clicked {
        let actions = activate(app, entry);
        app.actions.extend(actions);
    }
    rect
}

/// The two lines a row shows, its unread count and account check.
fn row_texts(app: &App, entry: &Entry) -> (String, String, u32, bool) {
    match entry {
        Entry::Chat {
            account,
            detail,
            title,
            unread,
            ..
        } => {
            let detail = account_detail(app, account, detail);
            (title.clone(), detail, *unread, false)
        }
        Entry::Message {
            account,
            title,
            snippet,
            ..
        } => {
            let detail = account_detail(app, account, snippet);
            (title.clone(), detail, 0, false)
        }
        Entry::Contact { account, id, name } => {
            let phone = crate::model::phone_of(id)
                .map(crate::util::phone)
                .unwrap_or_default();
            let detail = account_detail(app, account, &phone);
            (name.clone(), detail, 0, false)
        }
        Entry::Label { account, name, .. } => {
            let detail = if app.accounts.len() > 1 {
                account_label(app, account)
            } else {
                String::new()
            };
            (name.clone(), detail, 0, false)
        }
        Entry::Account {
            account,
            label,
            unread_chats,
            current,
        } => {
            let detail = app
                .accounts
                .iter()
                .find(|known| &known.id == account)
                .and_then(|known| known.phone())
                .filter(|phone| phone != label)
                .unwrap_or_default();
            (label.clone(), detail, *unread_chats, *current)
        }
        Entry::Go { label, .. } | Entry::Act { label, .. } => {
            (label.clone(), String::new(), 0, false)
        }
    }
}

/// A chat row's detail beside its summary: the account's label first
/// when the row is another account's, so same-named chats tell apart.
fn account_detail(app: &App, account: &AccountId, detail: &str) -> String {
    if app.accounts.len() <= 1 || &app.account().id == account {
        detail.to_owned()
    } else {
        let label = account_label(app, account);
        if detail.is_empty() {
            label
        } else {
            format!("{label} · {detail}")
        }
    }
}

fn account_label(app: &App, account: &AccountId) -> String {
    app.accounts
        .iter()
        .find(|known| &known.id == account)
        .map(|known| known.display_label(app.locale))
        .unwrap_or_default()
}

/// A row picture without asking another account's backend for it: the
/// account on screen fetches as any row does, the others show what their
/// cache already holds.
pub(super) fn account_picture(
    app: &mut App,
    account: &AccountId,
    id: &str,
) -> Option<std::path::PathBuf> {
    if &app.account().id == account {
        app.avatar(id)
    } else {
        app.accounts
            .iter()
            .find(|known| &known.id == account)
            .and_then(|known| {
                known.avatars.get(id).cloned().flatten().or_else(|| {
                    let path = known.dirs.avatar_file(id, false);
                    path.exists().then_some(path)
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Chat, Contact, Label, LastMessage};

    fn headless() -> (tempfile::TempDir, App) {
        let root = tempfile::tempdir().unwrap();
        let app = App::headless(
            crate::paths::AppDirs::under(root.path()),
            crate::settings::Settings::default(),
        )
        .0;
        (root, app)
    }

    fn chat(id: &str, name: &str, activity: i64) -> Chat {
        let mut chat = Chat::new(id.into(), name.into());
        chat.last_activity = activity;
        chat
    }

    fn with_summary(chat: &mut Chat, summary: &str) {
        chat.last = Some(LastMessage {
            from_me: false,
            sender: chat.id.clone(),
            sender_name: None,
            summary: summary.into(),
            full: summary.into(),
            labelled: false,
            status: crate::model::Delivery::None,
        });
    }

    fn titles(entries: &[Entry]) -> Vec<String> {
        entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Chat { title, .. } => Some(title.clone()),
                _ => None,
            })
            .collect()
    }

    fn attachment() -> crate::model::Media {
        crate::model::Media {
            mime: "image/jpeg".into(),
            size: 1,
            width: None,
            height: None,
            album: None,
            path: None,
            state: crate::model::MediaState::Idle,
        }
    }

    fn hit(id: &str, timestamp: i64, content: crate::model::Content) -> crate::model::Message {
        crate::model::Message {
            id: id.into(),
            chat: "1@s.whatsapp.net".into(),
            sender: "1@s.whatsapp.net".into(),
            sender_name: None,
            from_me: false,
            timestamp,
            history_order: None,
            content,
            status: crate::model::Delivery::None,
            delivered_at: None,
            read_at: None,
            quoted: None,
            reactions: Vec::new(),
            channel_reactions: None,
            edited: false,
            mentions: Vec::new(),
            forwarded: false,
            thumbnail: None,
        }
    }

    fn answer_with_hits(app: &mut App, query: &str, hits: Vec<crate::model::Message>) {
        let account = app.account().id.clone();
        let mut state = SwitcherState::new(None);
        state.query = query.into();
        state.hits_query = Some(query.into());
        state.message_hits = hits.into_iter().map(|hit| (account.clone(), hit)).collect();
        app.switcher = Some(state);
    }

    /// The non-empty sections (the ones the dialog draws) with their titles.
    fn shown_sections(app: &App, query: &str) -> Vec<(String, Vec<Entry>)> {
        sections(app, query)
            .into_iter()
            .filter(|(_, list)| !list.is_empty())
            .map(|(section, list)| (section.title(app.locale).into_owned(), list))
            .collect()
    }

    fn message_ids(list: &[Entry]) -> Vec<String> {
        list.iter()
            .filter_map(|entry| match entry {
                Entry::Message { message, .. } => Some(message.clone()),
                _ => None,
            })
            .collect()
    }

    fn message_kinds(list: &[Entry]) -> Vec<Option<String>> {
        list.iter()
            .filter_map(|entry| match entry {
                Entry::Message { kind, .. } => Some(kind.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_empty_query_lists_recent_chats_labels_go_and_actions() {
        let (_root, mut app) = headless();
        let mut newer = chat("1@s.whatsapp.net", "Newer", 200);
        newer.pinned = true;
        let mut older = chat("2@s.whatsapp.net", "Older", 100);
        with_summary(&mut newer, "hello");
        with_summary(&mut older, "world");
        app.chats.extend([
            older,
            chat("3@s.whatsapp.net", "Newest unpinned", 300),
            newer,
        ]);
        app.labels.push(Label {
            id: "label-work".into(),
            name: "Work".into(),
            color_hex: "#3b82f6".into(),
            created_at: 1,
            wire: None,
        });
        let found = entries(&app, "");
        // Pinned first, then newest activity.
        assert_eq!(titles(&found), ["Newer", "Newest unpinned", "Older"]);
        assert!(
            found
                .iter()
                .any(|entry| matches!(entry, Entry::Label { name, .. } if name == "Work")),
            "labels show with no query: {found:?}"
        );
        assert!(
            !found
                .iter()
                .any(|entry| matches!(entry, Entry::Account { .. })),
            "one account has no Accounts section"
        );
        assert!(
            found.iter().any(|entry| matches!(
                entry,
                Entry::Go {
                    kind: Destination::Settings,
                    ..
                }
            )),
            "the destinations show: {found:?}"
        );
        assert!(
            found.iter().any(|entry| matches!(
                entry,
                Entry::Act {
                    kind: ActKind::NewChat,
                    ..
                }
            )),
            "linked, so New chat shows: {found:?}"
        );
        assert!(
            !found.iter().any(|entry| matches!(
                entry,
                Entry::Act {
                    kind: ActKind::LockApp,
                    ..
                }
            )),
            "no app lock password, so no Lock row"
        );
    }

    #[test]
    fn a_name_prefix_beats_a_word_prefix_beats_a_substring() {
        let (_root, mut app) = headless();
        app.chats.extend([
            chat("1@s.whatsapp.net", "Madagascar", 300),
            chat("2@s.whatsapp.net", "Ada Lovelace", 100),
            chat("3@s.whatsapp.net", "John Adam", 200),
        ]);
        let found = entries(&app, "ada");
        assert_eq!(
            titles(&found),
            ["Ada Lovelace", "John Adam", "Madagascar"],
            "prefix, then word prefix, then substring, whatever the activity: {found:?}"
        );
    }

    #[test]
    fn a_number_and_a_summary_match_after_names() {
        let (_root, mut app) = headless();
        let by_phone = chat("15550121234@s.whatsapp.net", "Bob", 100);
        let mut by_summary = chat("441632960123@s.whatsapp.net", "Carol", 200);
        with_summary(&mut by_summary, "the harbour lights");
        app.chats.extend([by_summary, by_phone]);
        assert_eq!(titles(&entries(&app, "555012")), ["Bob"]);
        assert_eq!(titles(&entries(&app, "harbour")), ["Carol"]);
    }

    #[test]
    fn archived_chats_are_included_and_locked_chats_never_are() {
        let (_root, mut app) = headless();
        let mut archived = chat("1@s.whatsapp.net", "Archived Ada", 100);
        archived.archived = true;
        let mut locked = chat("2@s.whatsapp.net", "Locked Ada", 200);
        locked.locked = true;
        app.chats.extend([archived, locked]);
        let found = entries(&app, "ada");
        assert_eq!(titles(&found), ["Archived Ada"], "{found:?}");
        assert!(
            !format!("{found:?}").contains("Locked Ada"),
            "a locked chat's title must not leak: {found:?}"
        );
    }

    #[test]
    fn chats_are_capped() {
        let (_root, mut app) = headless();
        for index in 0..15 {
            app.chats.push(chat(
                &format!("49170000{index:04}@s.whatsapp.net"),
                &format!("Alpha {index:02}"),
                1000 - index,
            ));
        }
        assert_eq!(MAX_CHATS, 12, "the stated chats cap");
        assert_eq!(titles(&entries(&app, "alpha")).len(), MAX_CHATS);
    }

    #[test]
    fn a_contact_without_a_chat_is_offered_and_one_with_one_is_not() {
        let (_root, mut app) = headless();
        app.contacts.insert(
            "15550121234@s.whatsapp.net".into(),
            Contact {
                id: "15550121234@s.whatsapp.net".into(),
                full_name: Some("Penny Nochat".into()),
                first_name: None,
                push_name: None,
            },
        );
        app.contacts.insert(
            "15550129999@s.whatsapp.net".into(),
            Contact {
                id: "15550129999@s.whatsapp.net".into(),
                full_name: Some("Penny Chatted".into()),
                first_name: None,
                push_name: None,
            },
        );
        app.chats
            .push(chat("15550129999@s.whatsapp.net", "Penny Chatted", 10));
        let found = entries(&app, "penny");
        let contacts: Vec<_> = found
            .iter()
            .filter_map(|entry| match entry {
                Entry::Contact { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(contacts, ["Penny Nochat"], "{found:?}");
        let entry = found
            .iter()
            .find(|entry| matches!(entry, Entry::Contact { .. }))
            .unwrap();
        assert_eq!(
            activate(&app, entry),
            [
                Action::StartChat {
                    id: "15550121234@s.whatsapp.net".into(),
                    name: "Penny Nochat".into(),
                    dismiss_dialog: true,
                },
                Action::CloseDialog,
            ]
        );
    }

    #[test]
    fn another_accounts_chat_activates_by_switching_first() {
        let (_root, mut app) = headless();
        let other_id = crate::model::AccountId::parse("2").unwrap();
        let (mut other, _events) = Account::detached(
            &app.dirs,
            other_id.clone(),
            crate::settings::AccountSettings::default(),
        )
        .unwrap();
        other.me_name = Some("Work Phone".into());
        other
            .chats
            .push(chat("15550003333@s.whatsapp.net", "Zoe Other", 500));
        app.accounts.push(other);

        let found = entries(&app, "zoe");
        let entry = found
            .iter()
            .find(|entry| matches!(entry, Entry::Chat { .. }))
            .expect("the other account's chat matches");
        assert!(
            matches!(entry, Entry::Chat { account, .. } if account == &other_id),
            "the entry carries its account: {entry:?}"
        );
        assert_eq!(
            activate(&app, entry),
            [
                Action::SwitchAccount(other_id),
                Action::OpenChat("15550003333@s.whatsapp.net".into()),
                Action::CloseDialog,
            ]
        );
        // With several accounts the Accounts section shows both.
        let accounts = entries(&app, "");
        assert_eq!(
            accounts
                .iter()
                .filter(|entry| matches!(entry, Entry::Account { .. }))
                .count(),
            2,
            "{accounts:?}"
        );
    }

    #[test]
    fn a_label_activates_through_chats_then_selects_itself() {
        let (_root, mut app) = headless();
        app.labels.push(Label {
            id: "label-work".into(),
            name: "Work".into(),
            color_hex: "#3b82f6".into(),
            created_at: 1,
            wire: None,
        });
        let found = entries(&app, "work");
        let entry = found
            .iter()
            .find(|entry| matches!(entry, Entry::Label { .. }))
            .unwrap();
        assert_eq!(
            activate(&app, entry),
            [
                Action::SelectLabel(Some("label-work".into())),
                Action::CloseDialog,
            ],
            "on the Chats page the destination needs no actions of its own"
        );
    }

    #[test]
    fn go_to_lists_scheduled_only_while_scheduled_exist() {
        let (_root, mut app) = headless();
        let scheduled_go = |app: &App| {
            entries(app, "").into_iter().find(|entry| {
                matches!(
                    entry,
                    Entry::Go {
                        kind: Destination::Scheduled,
                        ..
                    }
                )
            })
        };
        assert!(
            scheduled_go(&app).is_none(),
            "nothing scheduled, no destination"
        );
        app.scheduled.push(crate::model::ScheduledMessage {
            id: 1,
            batch: "batch-1".into(),
            position: 0,
            chat: "1@s.whatsapp.net".into(),
            created_at: 100,
            due_at: 200,
            status: crate::model::ScheduledStatus::Queued,
            body: Some("A message".into()),
            display: Some("A message".into()),
            mentions: Vec::new(),
            quoting: None,
            view_once: false,
            attachments: Vec::new(),
            error: None,
            attempts: 0,
            next_attempt_at: 0,
            dir: None,
        });
        let entry = scheduled_go(&app).expect("a waiting message offers Scheduled");
        assert!(
            matches!(&entry, Entry::Go { label, .. } if label == "Scheduled messages"),
            "{entry:?}"
        );
        assert_eq!(
            activate(&app, &entry),
            [Action::ShowScheduled(true), Action::CloseDialog],
            "activating it opens the scheduled list, as Archived and \
             Snoozed do through their own actions"
        );
    }

    #[test]
    fn message_hits_show_only_for_the_query_they_answer() {
        let (_root, mut app) = headless();
        let ada = chat("1@s.whatsapp.net", "Ada", 100);
        app.chats.push(ada);
        let mut hit = crate::model::Message {
            id: "m1".into(),
            chat: "1@s.whatsapp.net".into(),
            sender: "1@s.whatsapp.net".into(),
            sender_name: None,
            from_me: false,
            timestamp: 42,
            history_order: None,
            content: crate::model::Content::text("the engine"),
            status: crate::model::Delivery::None,
            delivered_at: None,
            read_at: None,
            quoted: None,
            reactions: Vec::new(),
            channel_reactions: None,
            edited: false,
            mentions: Vec::new(),
            forwarded: false,
            thumbnail: None,
        };
        let account = app.account().id.clone();
        let mut state = SwitcherState::new(None);
        state.query = "eng".into();
        state.message_hits = vec![(account.clone(), hit.clone())];
        app.switcher = Some(state);
        assert!(search_pending(&app), "no answer for this query yet");
        assert!(
            !entries(&app, "eng")
                .iter()
                .any(|entry| matches!(entry, Entry::Message { .. })),
            "hits for another query must not show"
        );
        app.switcher.as_mut().unwrap().hits_query = Some("eng".into());
        assert!(!search_pending(&app));
        let found = entries(&app, "eng");
        let entry = found
            .iter()
            .find(|entry| matches!(entry, Entry::Message { .. }))
            .expect("the answered hits show");
        assert_eq!(
            activate(&app, entry),
            [
                Action::OpenMessage {
                    chat: "1@s.whatsapp.net".into(),
                    message: "m1".into(),
                },
                Action::CloseDialog,
            ]
        );
        hit.id = "m2".into();
        let _ = hit;
    }

    #[test]
    fn sections_are_grouped_in_order_and_empty_groups_are_absent() {
        let (_root, mut app) = headless();
        app.chats
            .push(chat("1@s.whatsapp.net", "Ada Lovelace", 100));
        app.contacts.insert(
            "12025550137@s.whatsapp.net".into(),
            Contact {
                id: "12025550137@s.whatsapp.net".into(),
                full_name: Some("Dorothy Vaughan".into()),
                first_name: None,
                push_name: None,
            },
        );
        app.labels.push(Label {
            id: "label-family".into(),
            name: "Family".into(),
            color_hex: "#22c55e".into(),
            created_at: 2,
            wire: None,
        });
        let other_id = crate::model::AccountId::parse("2").unwrap();
        let (mut other, _events) = Account::detached(
            &app.dirs,
            other_id,
            crate::settings::AccountSettings::default(),
        )
        .unwrap();
        other.me_name = Some("Studio Ada".into());
        app.accounts.push(other);
        answer_with_hits(
            &mut app,
            "a",
            vec![
                hit("word", 20, crate::model::Content::text("the engine")),
                hit(
                    "photo",
                    10,
                    crate::model::Content::Image {
                        caption: Some("sunset".into()),
                        media: attachment(),
                        motion: None,
                    },
                ),
            ],
        );

        let shown = shown_sections(&app, "a");
        let titles: Vec<&str> = shown.iter().map(|(title, _)| title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Chats",
                "Contacts",
                "Words and phrases",
                "Media",
                "Labels",
                "Accounts",
                "Go to",
                "Actions"
            ],
            "every group in its drawn order: {shown:?}"
        );
        // Heading counts are the rows shown, after each section's cap:
        // the seeded groups each show their one matching row.
        let counts: Vec<usize> = shown.iter().map(|(_, list)| list.len()).collect();
        assert_eq!(counts[..5], [1, 1, 1, 1, 1], "counts: {shown:?}");
        assert!(
            shown[0]
                .1
                .iter()
                .any(|entry| matches!(entry, Entry::Chat { .. }))
        );
        assert!(
            shown[1]
                .1
                .iter()
                .any(|entry| matches!(entry, Entry::Contact { .. }))
        );
        assert!(matches!(&shown[2].1[0], Entry::Message { kind: None, .. }));
        assert!(matches!(
            &shown[3].1[0],
            Entry::Message { kind: Some(kind), .. } if kind == "Photo"
        ));
        assert!(
            shown[4]
                .1
                .iter()
                .any(|entry| matches!(entry, Entry::Label { .. }))
        );
        assert!(
            shown[5]
                .1
                .iter()
                .any(|entry| matches!(entry, Entry::Account { .. }))
        );
        assert!(
            shown[6]
                .1
                .iter()
                .any(|entry| matches!(entry, Entry::Go { .. }))
        );
        assert!(
            shown[7]
                .1
                .iter()
                .any(|entry| matches!(entry, Entry::Act { .. }))
        );

        // The flat list the arrows walk is the sections concatenated.
        let flat = entries(&app, "a");
        let concatenated: Vec<Entry> = sections(&app, "a")
            .into_iter()
            .flat_map(|(_, list)| list)
            .collect();
        assert_eq!(flat, concatenated);

        // A query only one group answers draws only that group.
        let (_root, mut lone) = headless();
        lone.chats
            .push(chat("1@s.whatsapp.net", "Ada Lovelace", 100));
        let shown = shown_sections(&lone, "ada");
        assert_eq!(
            shown
                .iter()
                .map(|(title, _)| title.as_str())
                .collect::<Vec<_>>(),
            ["Chats"],
            "{shown:?}"
        );
    }

    #[test]
    fn message_hits_split_into_words_and_media_by_kind() {
        let (_root, mut app) = headless();
        app.chats.push(chat("1@s.whatsapp.net", "Ada", 100));
        let linked = crate::model::Content::Text {
            text: "see https://example.com/engine".into(),
            preview: Some(crate::model::LinkPreview {
                url: "https://example.com/engine".into(),
                title: None,
                description: None,
            }),
        };
        // Interleaved kinds, handed over newest last: each group must
        // keep the sorted order with the other group's hits taken out,
        // whatever order the hits arrived in.
        let mut hits = vec![
            hit("word-new", 600, crate::model::Content::text("the engine")),
            hit(
                "photo",
                590,
                crate::model::Content::Image {
                    caption: Some("sunset".into()),
                    media: attachment(),
                    motion: None,
                },
            ),
            hit("link", 580, linked),
            hit(
                "video-note",
                570,
                crate::model::Content::Video {
                    caption: None,
                    media: attachment(),
                    seconds: Some(12),
                    gif: false,
                    note: true,
                },
            ),
            hit(
                "voice",
                550,
                crate::model::Content::Audio {
                    media: attachment(),
                    seconds: Some(42),
                    voice_note: true,
                    waveform: Vec::new(),
                },
            ),
            hit("word-old", 540, crate::model::Content::text("engine room")),
            hit(
                "document",
                530,
                crate::model::Content::Document {
                    media: attachment(),
                    file_name: "engine.pdf".into(),
                    caption: None,
                    pages: None,
                },
            ),
            hit(
                "sticker",
                520,
                crate::model::Content::Sticker {
                    media: attachment(),
                    animated: false,
                },
            ),
        ];
        hits.reverse();
        answer_with_hits(&mut app, "eng", hits);
        let shown = shown_sections(&app, "eng");
        let words = shown
            .iter()
            .find(|(title, _)| title == "Words and phrases")
            .expect("words show")
            .1
            .clone();
        let media = shown
            .iter()
            .find(|(title, _)| title == "Media")
            .expect("media show")
            .1
            .clone();
        // Link-only text is matched on its own text and stays in Words.
        assert_eq!(message_ids(&words), ["word-new", "link", "word-old"]);
        assert_eq!(message_kinds(&words), [None, None, None]);
        assert_eq!(
            message_ids(&media),
            ["photo", "video-note", "voice", "document", "sticker"]
        );
        assert_eq!(
            message_kinds(&media),
            [
                Some("Photo".to_owned()),
                Some("Video message".to_owned()),
                Some("Voice message".to_owned()),
                Some("Document".to_owned()),
                Some("Sticker".to_owned()),
            ]
            .to_vec()
        );
        // Words come before Media in the flat list, however new the media is.
        let flat = entries(&app, "eng");
        let word_at = flat
            .iter()
            .position(
                |entry| matches!(entry, Entry::Message { message, .. } if message == "word-old"),
            )
            .unwrap();
        let photo_at = flat
            .iter()
            .position(|entry| matches!(entry, Entry::Message { message, .. } if message == "photo"))
            .unwrap();
        assert!(word_at < photo_at, "{flat:?}");
    }

    #[test]
    fn words_and_media_are_capped_after_the_split() {
        let (_root, mut app) = headless();
        app.chats.push(chat("1@s.whatsapp.net", "Ada", 100));
        let mut hits: Vec<_> = (0..15)
            .map(|index| {
                hit(
                    &format!("w{index:02}"),
                    200 - index,
                    crate::model::Content::text("engine"),
                )
            })
            .collect();
        hits.extend((0..15).map(|index| {
            hit(
                &format!("p{index:02}"),
                150 - index,
                crate::model::Content::Image {
                    caption: None,
                    media: attachment(),
                    motion: None,
                },
            )
        }));
        answer_with_hits(&mut app, "eng", hits);
        let shown = shown_sections(&app, "eng");
        let words = &shown
            .iter()
            .find(|(title, _)| title == "Words and phrases")
            .unwrap()
            .1;
        let media = &shown.iter().find(|(title, _)| title == "Media").unwrap().1;
        assert_eq!((MAX_WORDS, MAX_MEDIA), (12, 12), "the stated message caps");
        assert_eq!(words.len(), MAX_WORDS);
        assert_eq!(media.len(), MAX_MEDIA);
        // Newest first within each group, the cap keeping the newest.
        assert_eq!(message_ids(words).first().unwrap(), "w00");
        assert_eq!(message_ids(words).last().unwrap(), "w11");
        assert_eq!(message_ids(media).first().unwrap(), "p00");
        assert_eq!(message_ids(media).last().unwrap(), "p11");
    }

    #[test]
    fn newer_words_do_not_starve_older_media_of_their_cap() {
        let (_root, mut app) = headless();
        app.chats.push(chat("1@s.whatsapp.net", "Ada", 100));
        let mut hits: Vec<_> = (0..15)
            .map(|index| {
                hit(
                    &format!("w{index:02}"),
                    300 - index,
                    crate::model::Content::text("engine"),
                )
            })
            .collect();
        hits.extend((0..3).map(|index| {
            hit(
                &format!("p{index:02}"),
                100 - index,
                crate::model::Content::Image {
                    caption: None,
                    media: attachment(),
                    motion: None,
                },
            )
        }));
        answer_with_hits(&mut app, "eng", hits);
        let shown = shown_sections(&app, "eng");
        let words = &shown
            .iter()
            .find(|(title, _)| title == "Words and phrases")
            .unwrap()
            .1;
        let media = &shown.iter().find(|(title, _)| title == "Media").unwrap().1;
        assert_eq!(words.len(), MAX_WORDS, "the words cap still applies");
        assert_eq!(
            message_ids(media),
            ["p00", "p01", "p02"],
            "every media hit keeps its row, capped only within Media"
        );
    }

    #[test]
    fn contacts_are_capped() {
        let (_root, mut app) = headless();
        for index in 0..10 {
            let id = format!("1555012{index:04}@s.whatsapp.net");
            app.contacts.insert(
                id.clone(),
                Contact {
                    id,
                    full_name: Some(format!("Penny {index:02}")),
                    first_name: None,
                    push_name: None,
                },
            );
        }
        let found = entries(&app, "penny");
        let contacts: Vec<_> = found
            .iter()
            .filter(|entry| matches!(entry, Entry::Contact { .. }))
            .collect();
        assert_eq!(MAX_CONTACTS, 8, "the stated contacts cap");
        assert_eq!(contacts.len(), MAX_CONTACTS, "{found:?}");
    }

    #[test]
    fn another_accounts_contact_row_carries_its_account_label() {
        let (_root, mut app) = headless();
        let other_id = crate::model::AccountId::parse("2").unwrap();
        let (mut other, _events) = Account::detached(
            &app.dirs,
            other_id.clone(),
            crate::settings::AccountSettings::default(),
        )
        .unwrap();
        other.me_name = Some("Work Phone".into());
        other.contacts.insert(
            "15550120001@s.whatsapp.net".into(),
            Contact {
                id: "15550120001@s.whatsapp.net".into(),
                full_name: Some("Penny Other".into()),
                first_name: None,
                push_name: None,
            },
        );
        app.accounts.push(other);
        app.contacts.insert(
            "15550120002@s.whatsapp.net".into(),
            Contact {
                id: "15550120002@s.whatsapp.net".into(),
                full_name: Some("Penny Mine".into()),
                first_name: None,
                push_name: None,
            },
        );
        let found = entries(&app, "penny");
        let detail_for = |name: &str| {
            let entry = found
                .iter()
                .find(|entry| matches!(entry, Entry::Contact { name: found_name, .. } if found_name == name))
                .unwrap_or_else(|| panic!("no {name} contact: {found:?}"));
            row_texts(&app, entry).1
        };
        assert_eq!(
            detail_for("Penny Other"),
            format!("Work Phone · {}", crate::util::phone("15550120001")),
            "another account's contact gains its account label, like a chat"
        );
        assert_eq!(
            detail_for("Penny Mine"),
            crate::util::phone("15550120002"),
            "the account on screen shows the number only"
        );
    }

    #[test]
    fn spoken_labels_name_their_group_and_media_its_kind() {
        let (_root, app) = headless();
        let account = app.account().id.clone();
        let message = |snippet: &str, kind: Option<&str>| Entry::Message {
            account: account.clone(),
            chat: "1@s.whatsapp.net".into(),
            message: "m1".into(),
            title: "Ada Lovelace".into(),
            snippet: snippet.into(),
            kind: kind.map(str::to_owned),
        };
        assert_eq!(
            entry_label(&app, &message("Photo: sunset", Some("Photo")), "Media"),
            "Media: Ada Lovelace, Photo: sunset"
        );
        // The kind is named even when the snippet does not start with it.
        assert_eq!(
            entry_label(&app, &message("sunset", Some("Photo")), "Media"),
            "Media: Ada Lovelace, Photo: sunset"
        );
        // A text hit has no kind prefix in its row label.
        let words = entry_label(&app, &message("the engine", None), "Words and phrases");
        assert_eq!(words, "Words and phrases: Ada Lovelace, the engine");
        assert!(!words.contains("Photo"), "{words}");
        let go = Entry::Go {
            label: "Settings".into(),
            kind: Destination::Settings,
        };
        assert_eq!(entry_label(&app, &go, "Go to"), "Go to: Settings");
    }

    #[test]
    fn a_pending_search_heading_carries_no_count() {
        // While the scan for a typed query is still pending the heading
        // is the bare label, never a false final "(0)".
        let (_root, mut app) = headless();
        let mut state = SwitcherState::new(None);
        state.query = "eng".into();
        app.switcher = Some(state);
        assert!(search_pending(&app), "no answer for this query yet");
        assert_eq!(heading_text("Words and phrases", None), "Words and phrases");
        assert_eq!(
            heading_text("Words and phrases", Some(5)),
            "Words and phrases (5)",
            "a landed section shows its rows after the cap"
        );
    }

    #[test]
    fn the_results_height_grows_with_the_window_but_leaves_room_for_the_field() {
        // 80 percent of the window less 152 of heading, field and tab
        // chrome, clamped between 240 and 780, then capped by the room
        // the window leaves above that chrome.
        assert!((results_height(800.0) - 488.0).abs() < 0.01);
        assert!((results_height(600.0) - 328.0).abs() < 0.01);
        // Below reachable heights the room cap's own 120 floor owns the
        // answer: at 240 the room above the measured chrome would be
        // only 60, floored to 120. No fit guarantee is claimed there
        // (120 + 152 of fraction chrome is already 272 > 240); it starts
        // at the app's reachable 300-point minimum window.
        assert!(
            (results_height(240.0) - 120.0).abs() < 0.01,
            "{}",
            results_height(240.0)
        );
        assert_eq!(RESULTS_MIN, 240.0, "the stated results floor");
        // At every reachable height, list plus the full measured room
        // fits inside the window (300: 120 + 180, exactly).
        for window_h in [300.0, 400.0, 600.0, 800.0] {
            assert!(
                results_height(window_h) + RESULTS_ROOM <= window_h,
                "{window_h}: {} + {RESULTS_ROOM} overflows",
                results_height(window_h)
            );
        }
        assert!(results_height(400.0) < results_height(600.0));
        assert!(results_height(600.0) < results_height(800.0));
        assert_eq!(results_height(2_000.0), RESULTS_MAX);
        assert_eq!(RESULTS_MAX, 780.0, "the stated results cap");
    }

    #[test]
    fn the_results_width_grows_with_the_window_to_its_cap() {
        let width = |window_w: f32| results_width(window_w);
        assert!((width(1_600.0) - 920.0).abs() < 0.01, "the 920 cap");
        assert!((width(1_180.0) - 885.0).abs() < 0.01, "three quarters");
        assert!((width(800.0) - 600.0).abs() < 0.01, "three quarters");
        // At 480 the margin guard owns the answer: three quarters is
        // 360, inside the window less 48 (432), so no 420 floor may
        // fight it up.
        assert!(
            (width(480.0) - 360.0).abs() < 0.01,
            "narrow: {width}",
            width = width(480.0)
        );
        assert!(
            (width(560.0) - 420.0).abs() < 0.01,
            "three quarters from here"
        );
        // A tiny window keeps the 180 floor and never spills past it.
        assert!((width(200.0) - 180.0).abs() < 0.01, "{}", width(200.0));
        assert!((width(100.0) - 180.0).abs() < 0.01, "{}", width(100.0));
        // Monotonic to the cap.
        assert!(width(480.0) < width(800.0));
        assert!(width(800.0) < width(1_180.0));
        assert!(width(1_180.0) < width(1_600.0));
        for window_w in [200.0, 480.0, 800.0, 1_180.0, 1_600.0] {
            assert!(
                width(window_w) <= (window_w - 48.0).max(180.0) + 0.01,
                "{window_w}: {} wider than its room",
                width(window_w)
            );
        }
    }

    #[test]
    fn sections_for_tab_keeps_all_and_filters_each_tab_to_its_section() {
        let go = |label: &str| Entry::Go {
            label: label.into(),
            kind: Destination::Chats,
        };
        let listed: Vec<(Section, Vec<Entry>)> = vec![
            (Section::Chats, vec![go("chat")]),
            (Section::Contacts, Vec::new()),
            (Section::Words, vec![go("word"), go("word two")]),
            (Section::Media, vec![go("media")]),
            (Section::Labels, vec![go("label")]),
            (Section::Accounts, vec![go("account")]),
            (Section::GoTo, vec![go("go to")]),
            (Section::Actions, vec![go("action")]),
        ];
        assert_eq!(
            sections_for_tab(listed.clone(), SwitcherTab::All),
            listed,
            "All is the identity, Labels and the rest included"
        );
        let only = |tab| {
            sections_for_tab(listed.clone(), tab)
                .into_iter()
                .map(|(section, list)| (section, list.len()))
                .collect::<Vec<_>>()
        };
        assert_eq!(only(SwitcherTab::Chats), [(Section::Chats, 1)]);
        assert_eq!(only(SwitcherTab::Words), [(Section::Words, 2)]);
        assert_eq!(only(SwitcherTab::Media), [(Section::Media, 1)]);
        // An empty group keeps its (rowless) place for the tabs, but no
        // flat row walks from it and no heading is drawn for it.
        assert_eq!(only(SwitcherTab::Contacts), [(Section::Contacts, 0)]);
        assert!(
            sections_for_tab(listed.clone(), SwitcherTab::Contacts)
                .iter()
                .flat_map(|(_, list)| list)
                .next()
                .is_none(),
            "no contacts, no rows"
        );
        // Labels, Accounts, Go to and Actions live in All only: no
        // single-group tab carries them.
        for tab in SwitcherTab::EVERY.into_iter().skip(1) {
            assert!(
                sections_for_tab(listed.clone(), tab)
                    .iter()
                    .all(|(section, _)| {
                        !matches!(
                            section,
                            Section::Labels | Section::Accounts | Section::GoTo | Section::Actions
                        )
                    }),
                "{tab:?} stays out of the All-only sections"
            );
        }
    }

    #[test]
    fn tab_counts_are_the_capped_section_totals() {
        let go = |count: usize| {
            (0..count)
                .map(|index| Entry::Go {
                    label: format!("row {index}"),
                    kind: Destination::Chats,
                })
                .collect::<Vec<_>>()
        };
        let listed: Vec<(Section, Vec<Entry>)> = vec![
            (Section::Chats, go(MAX_CHATS)),
            (Section::Contacts, go(MAX_CONTACTS)),
            (Section::Words, go(MAX_WORDS)),
            (Section::Media, go(MAX_MEDIA)),
            (Section::Labels, go(2)),
            (Section::Accounts, Vec::new()),
            (Section::GoTo, go(3)),
            (Section::Actions, go(1)),
        ];
        assert_eq!(
            tab_count(&listed, SwitcherTab::Chats, false),
            Some(MAX_CHATS)
        );
        assert_eq!(
            tab_count(&listed, SwitcherTab::Contacts, false),
            Some(MAX_CONTACTS)
        );
        assert_eq!(
            tab_count(&listed, SwitcherTab::Words, false),
            Some(MAX_WORDS)
        );
        assert_eq!(
            tab_count(&listed, SwitcherTab::Media, false),
            Some(MAX_MEDIA)
        );
        assert_eq!(
            tab_count(&listed, SwitcherTab::All, false),
            Some(MAX_CHATS + MAX_CONTACTS + MAX_WORDS + MAX_MEDIA + 2 + 3 + 1),
            "All counts every section's capped rows"
        );
        // While the scan is pending the message-derived tabs carry no
        // count; the memory-answered ones still do.
        for tab in [SwitcherTab::All, SwitcherTab::Words, SwitcherTab::Media] {
            assert_eq!(tab_count(&listed, tab, true), None, "{tab:?} while pending");
        }
        assert_eq!(
            tab_count(&listed, SwitcherTab::Chats, true),
            Some(MAX_CHATS)
        );
        assert_eq!(
            tab_count(&listed, SwitcherTab::Contacts, true),
            Some(MAX_CONTACTS)
        );
    }

    #[test]
    fn entries_for_tab_walk_only_that_tab() {
        let (_root, mut app) = headless();
        app.chats
            .push(chat("1@s.whatsapp.net", "Ada Lovelace", 100));
        app.contacts.insert(
            "12025550137@s.whatsapp.net".into(),
            Contact {
                id: "12025550137@s.whatsapp.net".into(),
                full_name: Some("Dorothy Vaughan".into()),
                first_name: None,
                push_name: None,
            },
        );
        answer_with_hits(
            &mut app,
            "a",
            vec![
                hit("word", 20, crate::model::Content::text("the engine")),
                hit(
                    "photo",
                    10,
                    crate::model::Content::Image {
                        caption: Some("sunset".into()),
                        media: attachment(),
                        motion: None,
                    },
                ),
            ],
        );
        assert_eq!(
            entries_for_tab(&app, "a", SwitcherTab::All),
            entries(&app, "a"),
            "All walks the whole flat list, as before tabs"
        );
        let chats = entries_for_tab(&app, "a", SwitcherTab::Chats);
        assert!(
            !chats.is_empty()
                && chats
                    .iter()
                    .all(|entry| matches!(entry, Entry::Chat { .. })),
            "{chats:?}"
        );
        let contacts = entries_for_tab(&app, "a", SwitcherTab::Contacts);
        assert!(
            contacts
                .iter()
                .any(|entry| matches!(entry, Entry::Contact { .. })),
            "{contacts:?}"
        );
        let words = entries_for_tab(&app, "a", SwitcherTab::Words);
        assert_eq!(message_ids(&words), ["word"], "{words:?}");
        let media = entries_for_tab(&app, "a", SwitcherTab::Media);
        assert_eq!(message_ids(&media), ["photo"], "{media:?}");
        assert!(
            matches!(&media[0], Entry::Message { kind: Some(kind), .. } if kind == "Photo"),
            "{media:?}"
        );
        // A fresh state opens on All: the tab does not persist across
        // openings because a new state is made each time (app.rs).
        let fresh = SwitcherState::new(None);
        assert_eq!(fresh.tab, SwitcherTab::All);
        assert_eq!(SwitcherTab::default(), SwitcherTab::All);
        assert!(
            !fresh.scroll_to_cursor && fresh.reset_scroll,
            "a fresh opening presents from the top and scrolls for no row"
        );
    }

    #[test]
    fn lock_app_appears_only_with_an_app_lock_password() {
        let (_root, mut app) = headless();
        app.chats.push(chat("1@s.whatsapp.net", "Ada", 1));
        assert!(!entries(&app, "").iter().any(|entry| matches!(
            entry,
            Entry::Act {
                kind: ActKind::LockApp,
                ..
            }
        )));
        app.settings.app_lock_hash = Some(crate::app_lock::verifier("secret"));
        let found = entries(&app, "");
        let entry = found
            .iter()
            .find(|entry| {
                matches!(
                    entry,
                    Entry::Act {
                        kind: ActKind::LockApp,
                        ..
                    }
                )
            })
            .expect("with a password, Lock shows");
        assert_eq!(
            activate(&app, entry),
            [Action::LockApp, Action::CloseDialog]
        );
    }
}

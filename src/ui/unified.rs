//! The unified unread page: the unread chats of every linked number in one
//! list, each row naming the number it belongs to. The page lives in the
//! chat list's column; choosing a row switches to that number and opens the
//! chat there, through `Action::OpenChatInAccount`.
//!
//! Nothing is stored for the page: its rows are read from the accounts in
//! memory on every frame, and opening it never marks a chat read. Reading
//! begins only when a row is opened, in the account that owns the chat.

use egui::{Key, Rect, Sense, pos2, vec2};

use crate::account::Account;
use crate::app::App;
use crate::i18n::gettext;
use crate::model::{Action, Chat, ChatId, Page, UnifiedFilter};
use crate::theme::{self, Icon, Palette};

use super::switcher::{account_picture, chat_title_for, sender_name_for, short_name_for};
use super::widgets;

/// How many linked numbers there are. A number still being added, or one
/// unlinked on the phone, does not count.
pub fn linked_count(app: &App) -> usize {
    app.accounts
        .iter()
        .filter(|account| account.is_linked())
        .count()
}

/// Whether a chat belongs in the unified list under `filter` at `now`.
///
/// The page follows the Unread chip: muted chats are listed, archived,
/// snoozed and locked chats are not, channels stay out, and broadcast lists
/// stay in. A chat marked unread by hand counts too. Mentions are only
/// those of unread chats, as their badge on the chat list is.
pub fn included(chat: &Chat, filter: UnifiedFilter, now: i64) -> bool {
    if chat.archived
        || chat.locked
        || chat.snoozed(now)
        || chat.is_channel()
        || chat.id == crate::model::CALL_LINK_CHAT
        || !chat.looks_unread()
    {
        return false;
    }
    match filter {
        UnifiedFilter::Unread => true,
        UnifiedFilter::Mentions => chat.unread > 0 && chat.unread_mention.is_some(),
    }
}

/// The chats of one account the page lists, in no particular order.
pub fn listed(account: &Account, filter: UnifiedFilter, now: i64) -> impl Iterator<Item = &Chat> {
    account
        .chats
        .iter()
        .filter(move |chat| included(chat, filter, now))
}

/// The two chip counts, over every linked account. They allocate nothing
/// and include muted chats, so the rail's badge can be read every frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub unread: u32,
    pub mentions: u32,
}

pub fn counts(app: &App) -> Counts {
    let now = crate::util::now();
    let mut counts = Counts::default();
    for account in app.accounts.iter().filter(|account| account.is_linked()) {
        for chat in &account.chats {
            if included(chat, UnifiedFilter::Unread, now) {
                counts.unread = counts.unread.saturating_add(1);
            }
            if included(chat, UnifiedFilter::Mentions, now) {
                counts.mentions = counts.mentions.saturating_add(1);
            }
        }
    }
    counts
}

/// The rail's badge: every unread chat the page would list, muted included.
pub fn unread_count(app: &App) -> u32 {
    counts(app).unread
}

/// Whether the rail offers the page: two numbers linked, and either
/// something unread or the page already open.
pub fn available(app: &App) -> bool {
    linked_count(app) >= 2 && (unread_count(app) > 0 || app.page == Page::Unified)
}

/// Whether the page can stay open: it still has two linked numbers.
pub fn two_linked(app: &App) -> bool {
    linked_count(app) >= 2
}

/// One row: a chat, its number, and what the row shows. The titles and
/// previews are worked out for the account that owns the chat, so two
/// numbers with the same chat id never share a name or a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub account: crate::model::AccountId,
    pub chat: ChatId,
    pub title: String,
    pub preview: String,
    pub account_label: String,
    pub activity: i64,
    pub unread: u32,
    pub marked_unread: bool,
    pub mentioned: bool,
    pub muted: bool,
    pub offline: bool,
}

/// The rows the page shows, in the order it shows them: newest activity
/// first, then the number and the chat, so equal timestamps never swap.
pub fn entries(app: &App, filter: UnifiedFilter) -> Vec<Row> {
    let now = crate::util::now();
    let needle = crate::util::search_key(app.unified_search.trim());
    let mut rows = Vec::new();
    for (index, account) in app.accounts.iter().enumerate() {
        if !account.is_linked() {
            continue;
        }
        let account_label = account.display_label(app.locale);
        for chat in listed(account, filter, now) {
            let title = chat_title_for(app, index, account, chat);
            let preview = preview_for(app, index, account, chat);
            if !needle.is_empty() && !row_matches(chat, &title, &preview, &account_label, &needle) {
                continue;
            }
            rows.push(Row {
                account: account.id.clone(),
                chat: chat.id.clone(),
                title,
                preview,
                account_label: account_label.clone(),
                activity: chat.last_activity,
                unread: chat.unread,
                marked_unread: chat.marked_unread,
                mentioned: chat.unread > 0 && chat.unread_mention.is_some(),
                muted: chat.muted(now),
                offline: !account.link.is_connected(),
            });
        }
    }
    rows.sort_by(|a, b| {
        b.activity
            .cmp(&a.activity)
            .then_with(|| a.account.as_str().cmp(b.account.as_str()))
            .then_with(|| a.chat.cmp(&b.chat))
    });
    rows
}

fn row_matches(chat: &Chat, title: &str, preview: &str, account: &str, needle: &str) -> bool {
    let phone = chat.phone().or_else(|| crate::model::phone_of(&chat.id));
    [title, preview, account]
        .into_iter()
        .any(|text| crate::util::search_key(text).contains(needle))
        || phone.is_some_and(|phone| phone.contains(needle))
}

/// The one-line preview a row shows: the chat's latest message, with the
/// sender's first name in a group and, on the account on screen only, the
/// mention names that account knows. Another account's text is left as it
/// arrived, because only its own contacts and chats can resolve it.
fn preview_for(app: &App, index: usize, account: &Account, chat: &Chat) -> String {
    let Some(last) = &chat.last else {
        return String::new();
    };
    let active = index == app.active;
    let mut preview = if active {
        app.resolve_mention_tokens(&last.summary)
    } else {
        last.summary.clone()
    };
    if !last.from_me && chat.is_group() {
        let sender = if active {
            app.display_name_or(&last.sender, last.sender_name.as_deref())
        } else {
            sender_name_for(
                app.locale,
                account,
                &last.sender,
                last.sender_name.as_deref(),
            )
        };
        let first = if active {
            app.short_name(&last.sender, &sender).to_owned()
        } else {
            short_name_for(account, &last.sender, &sender)
        };
        preview = format!("{first}: {preview}");
    }
    preview.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The page's search field and its two chips.
pub fn search_and_filters(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let width = ui.available_width();
    let hint = gettext(app.locale, "Search unread chats");
    let mut text = app.unified_search.clone();
    let response = widgets::search_field(
        ui,
        &palette,
        egui::Id::unique("unified-search"),
        &mut text,
        hint.as_ref(),
        width,
    );
    if text != app.unified_search {
        app.actions.push(Action::SearchUnified(text));
    }
    if app.focus_unified_search && ui.is_enabled() {
        app.focus_unified_search = false;
        response.request_focus();
    }
    let counts = counts(app);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 6.0);
        for filter in UnifiedFilter::EVERY {
            let count = match filter {
                UnifiedFilter::Unread => usize::try_from(counts.unread).unwrap_or(usize::MAX),
                UnifiedFilter::Mentions => usize::try_from(counts.mentions).unwrap_or(usize::MAX),
            };
            let chip = widgets::filter_chip(
                ui,
                &palette,
                filter.label(app.locale).as_ref(),
                count,
                app.unified_filter == filter,
            );
            if chip.clicked() {
                app.actions.push(Action::SetUnifiedFilter(filter));
            }
        }
    });
}

/// The list column's body on the unified page.
pub fn list(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let rows = entries(app, app.unified_filter);
    if rows.is_empty() {
        let (icon, title, body) = empty_state(app);
        widgets::empty_state(ui, &palette, icon, title.as_ref(), body.as_ref());
        return;
    }
    if let Some(cursor) = app.unified_cursor
        && cursor >= rows.len()
    {
        app.unified_cursor = rows.len().checked_sub(1);
    }
    let search_id = egui::Id::unique("unified-search");
    let search_focused = ui.memory(|memory| memory.has_focus(search_id));
    if search_focused && ui.is_enabled() {
        let (down, up, enter) = ui.input_mut(|input| {
            (
                super::keys::take_plain(input, Key::ArrowDown),
                super::keys::take_plain(input, Key::ArrowUp),
                super::keys::take_plain(input, Key::Enter),
            )
        });
        if down || up {
            let step = if down {
                super::list_nav::Step::Next
            } else {
                super::list_nav::Step::Previous
            };
            app.unified_cursor = stepped(app.unified_cursor, rows.len(), step);
        }
        if enter {
            open_cursor(app, &rows);
        }
    }
    // Rows touch: one clickable surface from top to bottom, no gaps or rules.
    ui.spacing_mut().item_spacing.y = 0.0;
    let row_height = theme::ROW_HEIGHT;
    let total = rows.len();
    let list_id = egui::Id::unique("unified-list");
    let output = egui::ScrollArea::vertical()
        .id_salt("unified-list")
        .auto_shrink([false, false])
        .show_rows(ui, row_height, total, |ui, range| {
            let rect = ui.available_rect_before_wrap();
            super::list_nav::container(
                ui,
                list_id,
                rect,
                || gettext(app.locale, "Unread chats across accounts").into_owned(),
                total,
            );
            if ui.memory(|memory| memory.has_focus(list_id)) {
                let page = (rect.height() / row_height).floor().max(1.0) as usize;
                if let Some(step) = super::list_nav::take_step(ui.ctx(), || page) {
                    app.unified_cursor = stepped(app.unified_cursor, total, step);
                }
                if ui.input_mut(|input| super::keys::take_plain(input, Key::Enter)) {
                    let step = app.unified_cursor.unwrap_or(0);
                    app.unified_cursor = Some(step);
                    open_cursor(app, &rows);
                }
            }
            let mut active_row: Option<egui::Id> = None;
            for index in range {
                let entry = &rows[index];
                let selected = app.unified_cursor == Some(index);
                let builder = super::list_nav::row_builder(
                    ui,
                    ("unified-row", entry.account.as_str(), entry.chat.as_str()),
                    list_id,
                );
                let mut row_id = None;
                let mut row_rect = Rect::ZERO;
                ui.scope_builder(builder, |ui| {
                    row_id = Some(ui.scope_id());
                    row_rect = row(app, ui, &palette, entry, selected).rect;
                    if selected {
                        active_row = Some(ui.scope_id());
                    }
                });
                if let Some(id) = row_id {
                    super::list_nav::mark_row(
                        ui.ctx(),
                        id,
                        row_label(app.locale, entry),
                        index,
                        total,
                        row_rect,
                        Some(selected),
                    );
                }
            }
            super::list_nav::set_active(ui.ctx(), list_id, active_row);
        });
    app.scroll_route
        .place(crate::app::ScrollPane::Chats, output.inner_rect);
}

/// The icon, title and body an empty page shows, in the order the page
/// tells them apart: a search with no hits, the Mentions chip with none,
/// history still arriving, and then nothing left unread.
fn empty_state(
    app: &App,
) -> (
    Icon,
    std::borrow::Cow<'static, str>,
    std::borrow::Cow<'static, str>,
) {
    if !app.unified_search.trim().is_empty() {
        (
            Icon::Search,
            gettext(app.locale, "No chats match"),
            gettext(app.locale, "Try another name, number, or message."),
        )
    } else if app.unified_filter == UnifiedFilter::Mentions {
        (
            Icon::Inbox,
            gettext(app.locale, "No unread mentions"),
            gettext(app.locale, "Mentions of you in unread chats appear here."),
        )
    } else if app.syncing {
        (
            Icon::Inbox,
            gettext(app.locale, "Loading your chats"),
            gettext(app.locale, "Receiving history from your phone."),
        )
    } else {
        (
            Icon::Inbox,
            gettext(app.locale, "All caught up"),
            gettext(
                app.locale,
                "New unread chats from every account appear here.",
            ),
        )
    }
}

fn open_cursor(app: &mut App, rows: &[Row]) {
    let index = app.unified_cursor.unwrap_or(0);
    let Some(row) = rows.get(index) else {
        return;
    };
    app.actions.push(Action::OpenChatInAccount {
        account: row.account.clone(),
        chat: row.chat.clone(),
    });
}

/// What a screen reader says for a row: the chat, its number, the preview,
/// and the marks the chat list shows.
fn row_label(locale: crate::i18n::Locale, row: &Row) -> String {
    let mut label = format!("{}, {}", row.title, row.account_label);
    if row.offline {
        label.push_str(", ");
        label.push_str(&gettext(locale, "Offline"));
    }
    if !row.preview.is_empty() {
        label.push_str(", ");
        label.push_str(&row.preview);
    }
    if row.unread > 0 {
        label.push_str(", ");
        label.push_str(&gettext(locale, "{} unread").replace("{}", &row.unread.to_string()));
    } else if row.marked_unread {
        label.push_str(", ");
        label.push_str(&gettext(locale, "unread"));
    }
    if row.mentioned {
        label.push_str(", ");
        label.push_str(&gettext(locale, "mention"));
    }
    if row.muted {
        label.push_str(", ");
        label.push_str(&gettext(locale, "muted"));
    }
    label
}

/// The cursor after `step` in a list of `len` rows. With no cursor yet, Down,
/// Home and PgDn start at the first row; Up, End and PgUp start at the last.
fn stepped(current: Option<usize>, len: usize, step: super::list_nav::Step) -> Option<usize> {
    use super::list_nav::Step;
    if len == 0 {
        return None;
    }
    match current {
        Some(current) => super::list_nav::step(Some(current), len, step),
        None => Some(match step {
            Step::Next | Step::First | Step::PageDown(_) => 0,
            Step::Previous | Step::Last | Step::PageUp(_) => len - 1,
        }),
    }
}

fn row(
    app: &mut App,
    ui: &mut egui::Ui,
    palette: &Palette,
    row: &Row,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), theme::ROW_HEIGHT),
        Sense::click(),
    );
    theme::reveal_focus(&response);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            selected,
            row_label(app.locale, row),
        )
    });
    if ui.is_rect_visible(rect) {
        if selected {
            widgets::row_highlight(ui, palette, rect, palette.surface_active);
        } else if response.hovered() {
            widgets::row_highlight(ui, palette, rect, palette.surface_hover);
        }
        let avatar_rect =
            Rect::from_center_size(pos2(rect.left() + 38.0, rect.center().y), vec2(48.0, 48.0));
        let picture = account_picture(app, &row.account, &row.chat);
        widgets::paint_avatar(
            ui,
            palette,
            avatar_rect,
            &row.title,
            &row.chat,
            picture.as_deref(),
        );
        let left = rect.left() + 76.0;
        let right = rect.right() - 14.0;
        let stamp = if row.activity > 0 {
            crate::util::chat_stamp(app.locale, row.activity)
        } else {
            String::new()
        };
        let unread = row.unread > 0 || row.marked_unread;
        let stamp_color = if unread && !row.muted {
            palette.accent
        } else {
            palette.dim
        };
        let stamp_galley = ui
            .painter()
            .layout_no_wrap(stamp, theme::regular(11.5), stamp_color);
        let name_top = rect.top() + 14.0;
        ui.painter().galley(
            pos2(right - stamp_galley.size().x, name_top + 1.0),
            stamp_galley.clone(),
            stamp_color,
        );
        let name_width = (right - stamp_galley.size().x - 8.0 - left).max(0.0);
        let name_font = if unread {
            theme::semibold(14.5)
        } else {
            theme::medium(14.5)
        };
        let name = widgets::line(ui, &row.title, name_font, palette.text, name_width, 1);
        name.paint(ui, pos2(left, name_top), palette.text);

        let line_y = rect.top() + 38.0;
        let mut badge_right = right;
        if unread {
            let width = widgets::unread_indicator(
                ui,
                palette,
                pos2(badge_right - 10.0, line_y + 8.0),
                row.unread,
                row.marked_unread,
                row.muted,
            );
            badge_right -= width + 6.0;
        }
        if row.mentioned {
            let width = widgets::mention_badge(ui, palette, pos2(badge_right - 10.0, line_y + 8.0));
            badge_right -= width + 6.0;
        }
        if row.muted {
            let icon_rect =
                Rect::from_center_size(pos2(badge_right - 8.0, line_y + 8.0), vec2(15.0, 15.0));
            Icon::VolumeX
                .image(palette.dim, 15.0)
                .paint_at(ui, icon_rect);
            badge_right -= 20.0;
        }
        if row.offline {
            let icon_rect =
                Rect::from_center_size(pos2(badge_right - 8.0, line_y + 8.0), vec2(14.0, 14.0));
            Icon::WifiOff
                .image(palette.dim, 14.0)
                .paint_at(ui, icon_rect);
            badge_right -= 20.0;
        }
        let preview_color = if unread && !row.muted {
            palette.secondary
        } else {
            palette.dim
        };
        let account = if row.offline {
            format!("{} · {}", row.account_label, gettext(app.locale, "Offline"))
        } else {
            row.account_label.clone()
        };
        let account_line = widgets::line(
            ui,
            &format!("{account} · "),
            theme::medium(12.5),
            palette.accent,
            (badge_right - left).max(0.0),
            1,
        );
        let account_width = account_line.size().x;
        account_line.paint(ui, pos2(left, line_y), palette.accent);
        let words = widgets::line(
            ui,
            &row.preview,
            theme::regular(13.0),
            preview_color,
            (badge_right - left - account_width).max(0.0),
            1,
        );
        words.paint(ui, pos2(left + account_width, line_y), preview_color);
    }
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        app.actions.push(Action::OpenChatInAccount {
            account: row.account.clone(),
            chat: row.chat.clone(),
        });
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{Backend, Command, LinkStatus};
    use crate::model::{AccountId, Delivery, LastMessage};
    use crate::settings::AccountSettings;
    use tokio::sync::mpsc::UnboundedReceiver;

    fn account(id: &str, dirs: &crate::paths::AppDirs, backend: Backend) -> Account {
        let id = AccountId::parse(id).expect("account id");
        let mut account = Account::new(
            id.clone(),
            dirs.account(&id),
            AccountSettings::default(),
            backend,
        );
        account.link = LinkStatus::Connected;
        account
    }

    fn chat(id: &str, name: &str, unread: u32, activity: i64) -> Chat {
        let mut chat = Chat::new(id.into(), name.into());
        chat.unread = unread;
        chat.last_activity = activity;
        chat.last = Some(LastMessage {
            from_me: false,
            sender: "1@s.whatsapp.net".into(),
            sender_name: None,
            summary: "A message".into(),
            full: "A message".into(),
            labelled: false,
            status: Delivery::None,
        });
        chat
    }

    fn app_with_two() -> (
        tempfile::TempDir,
        App,
        UnboundedReceiver<Command>,
        UnboundedReceiver<Command>,
    ) {
        let root = tempfile::tempdir().unwrap();
        let (mut app, _events) = App::headless(
            crate::paths::AppDirs::under(root.path()),
            crate::settings::Settings::default(),
        );
        let (first, first_commands) = Backend::recording();
        app.accounts[0].backend = first;
        app.accounts[0].link = LinkStatus::Connected;
        let (second_backend, second_commands) = Backend::recording();
        let mut second = account("2", &app.dirs, second_backend);
        second.me = Some("2@s.whatsapp.net".into());
        second.me_name = Some("Second".into());
        app.accounts.push(second);
        (root, app, first_commands, second_commands)
    }

    fn ctx() -> egui::Context {
        egui::Context::default()
    }

    fn run(app: &mut App, action: Action) {
        app.actions.push(action);
        app.apply_actions(&ctx());
    }

    fn commands(receiver: &mut UnboundedReceiver<Command>) -> Vec<Command> {
        let mut commands = Vec::new();
        while let Ok(command) = receiver.try_recv() {
            commands.push(command);
        }
        commands
    }

    #[test]
    fn the_inclusion_matrix_follows_the_unread_chip() {
        let now = 1_000;
        let mut base = chat("1@s.whatsapp.net", "Ada", 1, 10);
        let listed = |chat: &Chat, filter| included(chat, filter, now);
        assert!(listed(&base, UnifiedFilter::Unread));
        base.marked_unread = false;
        base.unread = 2;
        base.unread_mention = Some("m".into());
        assert!(listed(&base, UnifiedFilter::Mentions));

        let mut archived = base.clone();
        archived.archived = true;
        assert!(!listed(&archived, UnifiedFilter::Unread));
        let mut snoozed = base.clone();
        snoozed.snoozed_until = Some(now + 1);
        assert!(!listed(&snoozed, UnifiedFilter::Unread));
        let mut locked = base.clone();
        locked.locked = true;
        assert!(!listed(&locked, UnifiedFilter::Unread));
        let mut channel = base.clone();
        channel.id = "1@newsletter".into();
        channel.kind = crate::model::ChatKind::Broadcast;
        assert!(!listed(&channel, UnifiedFilter::Unread));
        let mut call = base.clone();
        call.id = crate::model::CALL_LINK_CHAT.into();
        assert!(!listed(&call, UnifiedFilter::Unread));
        let mut broadcast = base.clone();
        broadcast.id = "1@broadcast".into();
        broadcast.kind = crate::model::ChatKind::Broadcast;
        assert!(listed(&broadcast, UnifiedFilter::Unread));
        let mut muted = base.clone();
        muted.muted_until = Some(0);
        assert!(listed(&muted, UnifiedFilter::Unread));
        let mut marked = base.clone();
        marked.unread = 0;
        marked.marked_unread = true;
        marked.unread_mention = None;
        assert!(listed(&marked, UnifiedFilter::Unread));
        assert!(!listed(&marked, UnifiedFilter::Mentions));
        let mut mention_without_unread = base.clone();
        mention_without_unread.unread = 0;
        assert!(!listed(&mention_without_unread, UnifiedFilter::Mentions));
    }

    #[test]
    fn rows_order_by_activity_then_account_then_chat() {
        let (_root, mut app, _first, _second) = app_with_two();
        app.accounts[0].chats = vec![
            chat("a@s.whatsapp.net", "First A", 1, 100),
            chat("b@s.whatsapp.net", "First B", 1, 100),
            chat("c@s.whatsapp.net", "Later", 1, 200),
        ];
        app.accounts[1].chats = vec![chat("a@s.whatsapp.net", "Second A", 1, 100)];
        let rows = entries(&app, UnifiedFilter::Unread);
        let order: Vec<_> = rows
            .iter()
            .map(|row| (row.account.as_str(), row.chat.as_str()))
            .collect();
        assert_eq!(
            order,
            [
                ("1", "c@s.whatsapp.net"),
                ("1", "a@s.whatsapp.net"),
                ("1", "b@s.whatsapp.net"),
                ("2", "a@s.whatsapp.net"),
            ]
        );
    }

    #[test]
    fn the_same_chat_id_keeps_each_accounts_title() {
        let (_root, mut app, _first, _second) = app_with_two();
        app.accounts[0].chats = vec![chat("a@s.whatsapp.net", "First A", 1, 100)];
        app.accounts[1].chats = vec![chat("a@s.whatsapp.net", "Second A", 1, 100)];
        let rows = entries(&app, UnifiedFilter::Unread);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "First A");
        assert_eq!(rows[1].title, "Second A");
        assert_eq!(rows[0].account_label, "Account 1");
        assert_eq!(rows[1].account_label, "Second");
    }

    #[test]
    fn counts_and_availability() {
        let (_root, mut app, _first, _second) = app_with_two();
        assert_eq!(linked_count(&app), 2);
        assert!(!available(&app), "nothing unread yet");
        app.accounts[0].chats = vec![chat("a@s.whatsapp.net", "First", 1, 1)];
        app.accounts[1].chats = vec![
            chat("b@s.whatsapp.net", "Muted", 1, 1),
            chat("c@s.whatsapp.net", "Mention", 2, 2),
        ];
        app.accounts[1].chats[0].muted_until = Some(0);
        app.accounts[1].chats[1].unread_mention = Some("m".into());
        assert!(available(&app));
        assert_eq!(
            counts(&app),
            Counts {
                unread: 3,
                mentions: 1
            }
        );
        assert_eq!(unread_count(&app), 3, "the rail badge includes muted chats");
        app.page = Page::Unified;
        app.accounts[1].chats.clear();
        app.accounts[0].chats.clear();
        assert!(available(&app), "the open page is still offered");
        assert!(two_linked(&app));
        app.accounts[1].link = LinkStatus::LoggedOut;
        assert!(!two_linked(&app));
        assert!(!available(&app));
    }

    #[test]
    fn opening_from_account_two_marks_read_only_there() {
        let (_root, mut app, mut first, mut second) = app_with_two();
        app.accounts[0].chats = vec![chat("a@s.whatsapp.net", "First", 1, 1)];
        app.accounts[1].chats = vec![chat("b@s.whatsapp.net", "Second", 2, 2)];
        app.page = Page::Unified;
        run(
            &mut app,
            Action::OpenChatInAccount {
                account: AccountId("2".into()),
                chat: "b@s.whatsapp.net".into(),
            },
        );
        assert_eq!(app.active, 1);
        assert_eq!(app.page, Page::Chats);
        assert_eq!(app.open_chat.as_deref(), Some("b@s.whatsapp.net"));
        assert_eq!(app.accounts[1].chats[0].unread, 0);
        assert_eq!(app.accounts[0].chats[0].unread, 1);
        assert!(commands(&mut second).iter().any(|command| matches!(
            command,
            Command::MarkRead { chat, .. } if chat == "b@s.whatsapp.net"
        )));
        assert!(
            !commands(&mut first)
                .iter()
                .any(|command| matches!(command, Command::MarkRead { .. }))
        );
    }

    #[test]
    fn visiting_the_page_marks_nothing_read_and_changes_no_counts() {
        let (_root, mut app, mut first, mut second) = app_with_two();
        app.accounts[0].chats = vec![chat("a@s.whatsapp.net", "First", 1, 1)];
        app.accounts[1].chats = vec![chat("b@s.whatsapp.net", "Second", 2, 2)];
        let before = (
            app.accounts[0].chats[0].unread,
            app.accounts[1].chats[0].unread,
        );
        run(&mut app, Action::Open(Page::Unified));
        assert_eq!(app.page, Page::Unified);
        assert_eq!(unread_count(&app), 2);
        assert_eq!(
            (
                app.accounts[0].chats[0].unread,
                app.accounts[1].chats[0].unread
            ),
            before
        );
        assert!(
            !commands(&mut first)
                .iter()
                .any(|command| matches!(command, Command::MarkRead { .. }))
        );
        assert!(
            !commands(&mut second)
                .iter()
                .any(|command| matches!(command, Command::MarkRead { .. }))
        );
    }

    #[test]
    fn a_refused_switch_opens_nothing() {
        let (_root, mut app, _first, mut second) = app_with_two();
        app.accounts[1].chats = vec![chat("b@s.whatsapp.net", "Second", 2, 2)];
        app.page = Page::Unified;
        let mut draft = crate::new_group::Draft::adding("b@s.whatsapp.net".into(), Vec::new());
        draft.history_pending = true;
        app.new_group = Some(draft);
        run(
            &mut app,
            Action::OpenChatInAccount {
                account: AccountId("2".into()),
                chat: "b@s.whatsapp.net".into(),
            },
        );
        assert_eq!(app.active, 0);
        assert_eq!(app.page, Page::Unified);
        assert!(app.open_chat.is_none());
        assert!(
            !commands(&mut second)
                .iter()
                .any(|command| matches!(command, Command::MarkRead { .. }))
        );
    }

    #[test]
    fn a_row_opens_at_its_mention() {
        let (_root, mut app, _first, _second) = app_with_two();
        let mut mention = chat("b@s.whatsapp.net", "Second", 2, 2);
        mention.unread_mention = Some("m2".into());
        app.accounts[1].chats = vec![mention];
        app.page = Page::Unified;
        run(
            &mut app,
            Action::OpenChatInAccount {
                account: AccountId("2".into()),
                chat: "b@s.whatsapp.net".into(),
            },
        );
        assert_eq!(app.open_chat.as_deref(), Some("b@s.whatsapp.net"));
        assert_eq!(
            app.jump_highlight
                .as_ref()
                .map(|jump| jump.message.as_str()),
            Some("m2")
        );
    }

    #[test]
    fn a_locked_chat_never_reaches_the_page_or_its_tree() {
        let (_root, mut app, _first, _second) = app_with_two();
        app.accounts[0].chats = vec![
            chat("a@s.whatsapp.net", "Visible", 1, 1),
            chat("b@s.whatsapp.net", "Locked secret", 1, 2),
        ];
        app.accounts[0].chats[1].locked = true;
        app.accounts[1].chats = vec![chat("c@s.whatsapp.net", "Second", 1, 3)];
        app.page = Page::Unified;
        let rows = entries(&app, UnifiedFilter::Unread);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.title != "Locked secret"));
        let ctx = ctx();
        app.attach(&ctx);
        ctx.enable_accesskit();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1180.0, 780.0),
                )),
                ..Default::default()
            },
            |ui| app.frame_ui(ui),
        );
        output.textures_delta.clear();
        let tree = output
            .platform_output
            .accesskit_update
            .expect("accessibility tree");
        assert!(tree.nodes.iter().all(|(_, node)| {
            !node
                .label()
                .is_some_and(|label| label.contains("Locked secret"))
        }));
    }

    #[test]
    fn the_empty_states_name_what_is_missing() {
        let (_root, mut app, _first, _second) = app_with_two();
        app.unified_search = "nothing".into();
        assert_eq!(empty_state(&app).1, "No chats match");
        app.unified_search.clear();
        app.unified_filter = UnifiedFilter::Mentions;
        assert_eq!(empty_state(&app).1, "No unread mentions");
        app.unified_filter = UnifiedFilter::Unread;
        app.syncing = true;
        assert_eq!(empty_state(&app).1, "Loading your chats");
        app.syncing = false;
        assert_eq!(empty_state(&app).1, "All caught up");
    }

    #[test]
    fn the_list_and_search_walk_the_rows_from_the_keyboard() {
        let (_root, mut app, _first, _second) = app_with_two();
        app.accounts[0].chats = vec![
            chat("a@s.whatsapp.net", "First A", 1, 100),
            chat("b@s.whatsapp.net", "First B", 1, 90),
        ];
        app.accounts[1].chats = vec![chat("c@s.whatsapp.net", "Second C", 1, 80)];
        app.page = Page::Unified;
        let ctx = egui::Context::default();
        app.attach(&ctx);
        let input = |events| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1180.0, 780.0),
            )),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input(Vec::new()), |ui| app.frame_ui(ui));
        output.textures_delta.clear();
        // The search field starts the walk.
        let search = egui::Id::unique("unified-search");
        ctx.memory_mut(|memory| memory.request_focus(search));
        let mut output = ctx.run_ui(
            input(vec![egui::Event::Key {
                key: Key::ArrowDown,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]),
            |ui| app.frame_ui(ui),
        );
        output.textures_delta.clear();
        assert_eq!(app.unified_cursor, Some(0));
        // The list itself keeps the walk going.
        let list = egui::Id::unique("unified-list");
        ctx.memory_mut(|memory| memory.request_focus(list));
        let mut output = ctx.run_ui(
            input(vec![egui::Event::Key {
                key: Key::End,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]),
            |ui| app.frame_ui(ui),
        );
        output.textures_delta.clear();
        assert_eq!(app.unified_cursor, Some(2));
        ctx.enable_accesskit();
        let mut output = ctx.run_ui(input(Vec::new()), |ui| app.frame_ui(ui));
        output.textures_delta.clear();
        let tree = output
            .platform_output
            .accesskit_update
            .expect("accessibility tree");
        assert!(tree.nodes.iter().any(|(_, node)| {
            node.role() == egui::accesskit::Role::ListBox
                && node.label() == Some("Unread chats across accounts")
        }));
    }

    #[test]
    fn the_keyboard_walk_starts_on_the_first_row() {
        use super::super::list_nav::Step;
        assert_eq!(stepped(None, 3, Step::Next), Some(0));
        assert_eq!(stepped(None, 3, Step::Previous), Some(2));
        assert_eq!(stepped(None, 3, Step::First), Some(0));
        assert_eq!(stepped(None, 3, Step::Last), Some(2));
        assert_eq!(stepped(Some(0), 3, Step::Next), Some(1));
        assert_eq!(stepped(Some(2), 3, Step::Last), Some(2));
        assert_eq!(stepped(Some(1), 3, Step::PageDown(1)), Some(2));
        assert_eq!(stepped(None, 0, Step::Next), None);
    }
}

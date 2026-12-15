//! The navigation rail on the left of the chat list, as WhatsApp's desktop
//! clients have it: Chats and Calls at the top; Starred, Archived, Snoozed,
//! Scheduled messages and Locked chats (while there are any), Settings and our own avatar (the
//! account switcher) at the bottom. While the chat list is hidden, the chats'
//! avatars fill the rail between the two, so every chat is still one click
//! away. Beside the list they would only repeat it.

use egui::{CornerRadius, Frame, Margin, Rect, Sense, Vec2, vec2};

use crate::app::App;
use crate::i18n::gettext;
use crate::model::{Action, Page};
use crate::theme::{self, Icon, Palette};

use super::focus::{Stop, TabStop};
use super::widgets;

/// Width of the rail, on every platform.
pub const WIDTH: f32 = 52.0;
/// Height of one destination at the top: the list header's title and
/// search field sit level with Chats and Calls.
const CELL: f32 = 48.0;
/// The lit square behind a destination's icon.
const PLATE: f32 = 36.0;
/// A destination's icon.
const ICON: f32 = 20.0;
/// Our avatar at the foot of the rail.
const AVATAR: f32 = 32.0;
/// Space above the first destination, as the list header's own margin, and
/// between the bottom group's plates, the avatar and the window's edge.
const GAP: f32 = 8.0;
/// The least height the chats' avatars take. If the rail cannot fit this
/// and both groups, the whole rail scrolls below the window buttons.
const MIN_AVATARS: f32 = 64.0;
/// Width of the line between the destinations and the chats' avatars.
const DIVIDER: f32 = 24.0;
/// How far below the window's top the macOS traffic lights end, centred as
/// they are in the 60-point title bar, with a little room under them.
const LIGHTS_CLEARANCE: f32 = theme::TOP_BAR_HEIGHT / 2.0 + 12.0;

/// Where the rail was laid out, for layout tests.
pub(crate) fn rect_id() -> egui::Id {
    egui::Id::unique("nav-rail")
}

/// Stable id of a destination's button, for tests and the demo.
pub fn destination_id(destination: Destination) -> egui::Id {
    egui::Id::unique(("nav-rail-destination", destination as u8))
}

/// How far the macOS traffic lights reach past the rail: what a header
/// beside the rail leaves free at its left. Zero elsewhere and in full
/// screen. The caption buttons ZapWell draws on the left (GNOME) are not
/// counted here: headers measure their room from `ui::caption_room`.
pub fn lights_overhang(ctx: &egui::Context) -> f32 {
    if !theme::macos_chrome(ctx) {
        return 0.0;
    }
    (theme::traffic_light_inset(ctx) - WIDTH).max(0.0)
}

/// A place the rail leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    Chats,
    Calls,
    /// Unread chats across every linked number.
    Unified,
    Starred,
    /// Received status updates, kept for 24 hours.
    Status,
    Archived,
    Snoozed,
    Scheduled,
    Locked,
    Settings,
}

impl Destination {
    /// The icon the rail and the switcher draw for this destination: the
    /// clock is Scheduled's alone, and Status wears a dashed circle.
    pub fn icon(self) -> Icon {
        match self {
            Self::Chats => Icon::MessageCircle,
            Self::Calls => Icon::Phone,
            Self::Unified => Icon::Inbox,
            Self::Starred => Icon::Star,
            Self::Status => Icon::CircleDashed,
            Self::Archived => Icon::Archive,
            Self::Snoozed => Icon::Timer,
            Self::Scheduled => Icon::Clock,
            Self::Locked => Icon::Lock,
            Self::Settings => Icon::Settings,
        }
    }

    /// Whether the window shows this destination now: its icon is lit.
    pub fn lit(self, app: &App) -> bool {
        let chats = app.page == Page::Chats && !app.show_starred && !app.show_status;
        match self {
            Self::Chats => {
                chats
                    && !app.show_archived
                    && !app.show_snoozed
                    && !app.show_scheduled
                    && !app.locked_folder_open()
            }
            Self::Calls => app.page == Page::Calls,
            Self::Unified => app.page == Page::Unified,
            Self::Starred => app.page == Page::Chats && app.show_starred,
            Self::Status => app.page == Page::Chats && app.show_status,
            Self::Archived => chats && app.show_archived,
            Self::Snoozed => chats && app.show_snoozed,
            Self::Scheduled => chats && app.show_scheduled,
            Self::Locked => chats && app.locked_folder_open(),
            Self::Settings => matches!(app.page, Page::Settings | Page::Wallpaper),
        }
    }

    /// Whether the rail offers this destination: Archived while chats are
    /// archived, Snoozed while chats are snoozed, Scheduled while messages
    /// are scheduled and Locked while chats are locked, as their chips used
    /// to.
    pub fn offered(self, app: &App) -> bool {
        match self {
            Self::Unified => super::unified::available(app),
            Self::Status => {
                // A linked account can post its own status, so the page is
                // offered while linked and while our own posts are live,
                // not only while a contact's update is.
                app.show_status
                    || app.me.is_some()
                    || app
                        .my_statuses
                        .iter()
                        .any(|mine| !mine.status.is_expired(crate::util::now()))
                    || app
                        .statuses
                        .iter()
                        .any(|status| !status.is_expired(crate::util::now()))
            }
            Self::Archived => app.archived_count() > 0 || app.show_archived,
            Self::Snoozed => app.snoozed_count() > 0 || app.show_snoozed,
            Self::Scheduled => {
                super::schedule::listed_rows(app).next().is_some() || app.show_scheduled
            }
            Self::Locked => app.locked_count() > 0 || app.locked_folder_open(),
            _ => true,
        }
    }

    /// The actions that bring the window here. None of the destinations is
    /// a toggle but Settings, whose button closes it again as Escape does.
    pub fn actions(self, app: &App) -> Vec<Action> {
        let mut actions = Vec::new();
        let to_chats = |actions: &mut Vec<Action>| {
            if app.page != Page::Chats {
                actions.push(Action::Open(Page::Chats));
            }
            if app.show_starred {
                actions.push(Action::ToggleStarred);
            }
            if app.show_status {
                actions.push(Action::ShowStatus(false));
            }
            if app.show_scheduled {
                actions.push(Action::ShowScheduled(false));
            }
        };
        match self {
            Self::Chats => {
                to_chats(&mut actions);
                if app.show_archived {
                    actions.push(Action::ShowArchived(false));
                }
                if app.show_snoozed {
                    actions.push(Action::ShowSnoozed(false));
                }
                if app.locked_folder {
                    actions.push(Action::CloseLockedFolder);
                }
            }
            Self::Calls => {
                if app.page != Page::Calls {
                    actions.push(Action::Open(Page::Calls));
                }
            }
            Self::Unified => {
                if app.page != Page::Unified {
                    actions.push(Action::Open(Page::Unified));
                }
            }
            Self::Starred => {
                if app.page != Page::Chats {
                    actions.push(Action::Open(Page::Chats));
                }
                if !app.show_starred {
                    actions.push(Action::ToggleStarred);
                }
            }
            Self::Status => {
                if app.page != Page::Chats {
                    actions.push(Action::Open(Page::Chats));
                }
                if !app.sidebar_visible {
                    actions.push(Action::ToggleSidebar);
                }
                if !app.show_status {
                    actions.push(Action::ShowStatus(true));
                }
            }
            Self::Archived => {
                if !self.lit(app) {
                    to_chats(&mut actions);
                    // The archive opens in the list column, as it did.
                    if !app.sidebar_visible {
                        actions.push(Action::ToggleSidebar);
                    }
                    actions.push(Action::ShowArchived(true));
                }
            }
            Self::Snoozed => {
                if !self.lit(app) {
                    to_chats(&mut actions);
                    // The snoozed list opens in the list column, as the
                    // archive does.
                    if !app.sidebar_visible {
                        actions.push(Action::ToggleSidebar);
                    }
                    actions.push(Action::ShowSnoozed(true));
                }
            }
            Self::Scheduled => {
                if !self.lit(app) {
                    to_chats(&mut actions);
                    // The scheduled list opens in the list column, as the
                    // snoozed list does.
                    if !app.sidebar_visible {
                        actions.push(Action::ToggleSidebar);
                    }
                    actions.push(Action::ShowScheduled(true));
                }
            }
            Self::Locked => {
                if !self.lit(app) {
                    to_chats(&mut actions);
                    actions.push(Action::OpenLockedFolder);
                }
            }
            Self::Settings => actions.push(Action::ToggleSettings),
        }
        actions
    }
}

/// The rail as a fixed panel on the left, with the chats' avatars between
/// its two groups. `hidden` says the chat list is hidden: the rail then
/// offers to show it again and stands beside the conversation.
pub fn show(app: &mut App, ui: &mut egui::Ui, hidden: bool) {
    let palette = app.palette;
    // The rail reaches the window's left edge and, unless a title strip or a
    // pane above it took the top, its corners. Only the left corners are its
    // own; the right edge runs into the list.
    let available = ui.available_rect_before_wrap();
    let outer = crate::window_shape::outer_corners(ui.ctx(), available);
    let corners = CornerRadius {
        nw: outer.nw,
        sw: outer.sw,
        ..CornerRadius::ZERO
    };
    // Its own panel id: sharing the list's would hand that resizable panel
    // this narrow width, and it would save it as the list's width.
    let panel = egui::Panel::left("chat-rail")
        .resizable(false)
        .exact_size(WIDTH)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(palette.rail())
                .inner_margin(Margin::ZERO)
                .corner_radius(corners),
        );
    let response = panel.show(ui, |ui| {
        // The avatars keep the spacing they always had; the rest is tight.
        let row_gap = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        let width = ui.available_width();
        if super::macos_title_strip(app, ui.ctx()) {
            // The lights have a strip of their own above the rail. Its
            // destinations stay where they are beside the list.
            let below = (LIGHTS_CLEARANCE - super::title_strip_height(ui.ctx())).max(GAP);
            let (strip, _) = ui.allocate_exact_size(vec2(width, below), Sense::hover());
            super::titlebar_drag(ui, strip);
        } else if theme::traffic_light_inset(ui.ctx()) > 0.0 {
            // The traffic lights, or the caption buttons ZapWell draws where
            // the desktop puts them on the left (GNOME's round ones end 42
            // points down), take the rail's top; it starts under them.
            let (strip, _) = ui.allocate_exact_size(vec2(width, LIGHTS_CLEARANCE), Sense::hover());
            super::titlebar_drag(ui, strip);
        } else {
            ui.add_space(GAP);
        }
        let bottom: Vec<Destination> = [
            Destination::Unified,
            Destination::Starred,
            Destination::Status,
            Destination::Archived,
            Destination::Snoozed,
            Destination::Scheduled,
            Destination::Locked,
            Destination::Settings,
        ]
        .into_iter()
        .filter(|destination| destination.offered(app))
        .collect();
        let foot = bottom.len() as f32 * (PLATE + GAP) + GAP + AVATAR + GAP;
        let minimum = 2.0 * CELL
            + foot
            + if hidden {
                CELL + GAP + MIN_AVATARS
            } else {
                0.0
            };
        let height = ui.available_height().max(minimum);
        egui::ScrollArea::vertical()
            .id_salt("navigation-rail")
            .auto_shrink([false, false])
            .min_scrolled_height(0.0)
            .show(ui, |ui| {
                // Keep the usual spacing in a tall window. In a short one
                // the content keeps its minimum height and scrolls instead
                // of leaving the bottom buttons beyond the window.
                ui.set_height(height);
                for destination in [Destination::Chats, Destination::Calls] {
                    destination_button(app, ui, &palette, destination, CELL);
                }
                if hidden {
                    // A cell of its own under Calls: nothing above it moves
                    // when the list comes and goes.
                    show_list_button(app, ui, &palette);
                    ui.add_space(GAP / 2.0);
                    let line = Rect::from_center_size(
                        ui.cursor().min + vec2(width / 2.0, 0.0),
                        vec2(DIVIDER, 1.0),
                    );
                    ui.painter().rect_filled(line, 0.0, palette.outline);
                    ui.add_space(GAP / 2.0);
                    let middle = (ui.available_height() - foot).max(MIN_AVATARS);
                    ui.allocate_ui_with_layout(
                        vec2(width, middle),
                        egui::Layout::top_down(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = row_gap;
                            super::chats::compact_list(app, ui);
                        },
                    );
                }
                let rest = (ui.available_height() - foot).max(0.0);
                ui.add_space(rest);
                for destination in bottom {
                    ui.add_space(GAP);
                    destination_button(app, ui, &palette, destination, PLATE);
                }
                ui.add_space(GAP);
                ui.vertical_centered(|ui| {
                    super::accounts::avatar_button(app, ui, AVATAR).tab_stop(Stop::Profile);
                });
            });
    });
    let rect = response.response.rect;
    ui.ctx().data_mut(|data| data.insert_temp(rect_id(), rect));
    // No line between the rail and the list, whose shades tell them apart;
    // beside the conversation the rail ends as the list does.
    if hidden {
        widgets::paint_edge_beside(ui, &palette, rect);
    }
}

/// The button that brings the hidden chat list back.
fn show_list_button(app: &mut App, ui: &mut egui::Ui, palette: &Palette) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), CELL),
        egui::Layout::centered_and_justified(egui::Direction::TopDown),
        |ui| {
            if theme::icon_button(
                ui,
                Icon::PanelLeft,
                18.0,
                palette.secondary,
                palette.text,
                &super::keys::label("Show the chat list (Ctrl+B)"),
            )
            .tab_stop(Stop::Sidebar)
            .clicked()
            {
                app.actions.push(Action::ToggleSidebar);
            }
        },
    );
}

/// One destination: its icon on a rounded plate, lit as the selected chat
/// row is while the window shows it, with its name and shortcut in the
/// tooltip, in a cell `height` points tall.
fn destination_button(
    app: &mut App,
    ui: &mut egui::Ui,
    palette: &Palette,
    destination: Destination,
    height: f32,
) {
    let lit = destination.lit(app);
    let mut badge = 0;
    let icon = destination.icon();
    let (stop, label) = match destination {
        Destination::Chats => (
            Stop::Chats,
            format!(
                "{} ({})",
                gettext(app.locale, "Chats"),
                super::keys::label("Ctrl+Shift+1")
            ),
        ),
        Destination::Calls => (
            Stop::Calls,
            format!(
                "{} ({})",
                gettext(app.locale, "Calls"),
                super::keys::label("Ctrl+Shift+2")
            ),
        ),
        Destination::Unified => {
            // Every unread chat across the linked numbers, muted included.
            badge = super::unified::unread_count(app);
            (
                Stop::Unified,
                gettext(app.locale, "All unread").into_owned(),
            )
        }
        Destination::Starred => (
            Stop::Starred,
            gettext(app.locale, "Starred messages").into_owned(),
        ),
        Destination::Status => {
            // Contacts with a status this device has not shown yet.
            badge = crate::status::posters(&app.statuses, crate::util::now())
                .iter()
                .filter(|poster| poster.unseen())
                .count() as u32;
            (Stop::Status, gettext(app.locale, "Status").into_owned())
        }
        Destination::Archived => {
            // The count the Archived chip carried: archived chats unread.
            badge = app.archived_unread() as u32;
            (Stop::Archived, gettext(app.locale, "Archived").into_owned())
        }
        Destination::Snoozed => {
            // The count the Snoozed view carries: snoozed chats unread.
            badge = app.snoozed_unread() as u32;
            (Stop::Snoozed, gettext(app.locale, "Snoozed").into_owned())
        }
        Destination::Scheduled => {
            // The waiting messages, counted part by part.
            badge = super::schedule::waiting_count(app);
            (
                Stop::Scheduled,
                gettext(app.locale, "Scheduled messages").into_owned(),
            )
        }
        Destination::Locked => (Stop::Locked, gettext(app.locale, "Locked").into_owned()),
        // Same as before the rail: the label says what the click does now.
        Destination::Settings => (
            Stop::Settings,
            super::keys::label(if lit {
                "Close settings (Ctrl+,)"
            } else {
                "Settings (Ctrl+,)"
            }),
        ),
    };
    let (cell, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let plate = Rect::from_center_size(cell.center(), Vec2::splat(PLATE));
    let response = ui
        .interact(plate, destination_id(destination), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    theme::reveal_focus(&response);
    let spoken = if badge > 0 {
        format!("{label}, {badge}")
    } else {
        label.clone()
    };
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), lit, spoken.as_str())
    });
    if ui.is_rect_visible(plate) {
        let hovered = response.hovered() || response.has_focus();
        if lit {
            widgets::highlight_card(ui, palette, plate, palette.surface_active);
        } else if hovered {
            widgets::highlight_card(ui, palette, plate, palette.surface_hover);
        }
        let tint = if lit || hovered {
            palette.text
        } else {
            palette.secondary
        };
        let scale = if response.is_pointer_button_down_on() {
            0.92
        } else {
            1.0
        };
        theme::paint_icon(ui, icon, plate, ICON * scale, tint);
        if badge > 0 {
            widgets::unread_indicator(
                ui,
                palette,
                plate.right_top() + vec2(-3.0, 5.0),
                badge,
                false,
                false,
            );
        }
    }
    let response = response.on_hover_text(label).tab_stop(stop);
    if response.clicked() {
        let actions = destination.actions(app);
        app.actions.extend(actions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> (tempfile::TempDir, App) {
        let root = tempfile::tempdir().unwrap();
        let app = App::headless(
            crate::paths::AppDirs::under(root.path()),
            crate::settings::Settings::default(),
        )
        .0;
        (root, app)
    }

    #[test]
    fn one_destination_is_lit_at_a_time() {
        let (_root, mut app) = app();
        let lit = |app: &App| {
            [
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
            ]
            .into_iter()
            .filter(|destination| destination.lit(app))
            .collect::<Vec<_>>()
        };
        assert_eq!(lit(&app), [Destination::Chats]);
        app.show_archived = true;
        assert_eq!(lit(&app), [Destination::Archived]);
        app.show_archived = false;
        app.show_snoozed = true;
        assert_eq!(lit(&app), [Destination::Snoozed]);
        app.show_snoozed = false;
        app.show_status = true;
        assert_eq!(lit(&app), [Destination::Status]);
        app.show_status = false;
        app.show_scheduled = true;
        assert_eq!(lit(&app), [Destination::Scheduled]);
        app.show_scheduled = false;
        app.show_starred = true;
        assert_eq!(lit(&app), [Destination::Starred]);
        app.page = Page::Calls;
        assert_eq!(lit(&app), [Destination::Calls]);
        app.page = Page::Wallpaper;
        assert_eq!(lit(&app), [Destination::Settings]);
    }

    #[test]
    fn calls_and_starred_are_left_through_chats_not_toggled() {
        let (_root, mut app) = app();
        app.page = Page::Calls;
        assert!(
            Destination::Calls.actions(&app).is_empty(),
            "Calls is not a toggle"
        );
        assert!(matches!(
            Destination::Chats.actions(&app).as_slice(),
            [Action::Open(Page::Chats)]
        ));
        assert!(matches!(
            Destination::Starred.actions(&app).as_slice(),
            [Action::Open(Page::Chats), Action::ToggleStarred]
        ));
        app.page = Page::Chats;
        app.show_starred = true;
        assert!(Destination::Starred.actions(&app).is_empty());
        assert!(matches!(
            Destination::Chats.actions(&app).as_slice(),
            [Action::ToggleStarred]
        ));
    }

    /// All unread is offered from two linked numbers on, carries the
    /// unified count as its badge, lights on its page, and leaves through
    /// Chats' own actions.
    #[test]
    fn all_unread_needs_two_numbers_and_lights_on_its_page() {
        let (_root, mut app) = app();
        assert!(!Destination::Unified.offered(&app));
        let (second, _) = crate::account::Account::detached(
            &app.dirs,
            crate::model::AccountId("2".into()),
            crate::settings::AccountSettings::default(),
        )
        .unwrap();
        app.accounts.push(second);
        app.accounts[1].link = crate::backend::LinkStatus::Connected;
        assert!(!Destination::Unified.offered(&app), "nothing unread yet");
        let mut chat = crate::model::Chat::new("1@s.whatsapp.net".into(), "Ada".into());
        chat.unread = 1;
        chat.last_activity = 1;
        app.chats.push(chat);
        assert!(Destination::Unified.offered(&app));
        assert_eq!(super::super::unified::unread_count(&app), 1);
        assert!(!Destination::Unified.lit(&app));
        app.page = Page::Unified;
        assert!(Destination::Unified.lit(&app));
        assert_eq!(
            Destination::Unified.actions(&app),
            Vec::<Action>::new(),
            "the page is not a toggle"
        );
        assert!(matches!(
            Destination::Chats.actions(&app).as_slice(),
            [Action::Open(Page::Chats)]
        ));
    }

    /// Archived opens the archive in the list column, bringing a hidden
    /// list back, and Chats leaves it; it is offered only while chats are
    /// archived.
    #[test]
    fn archived_opens_in_the_list_and_chats_leaves_it() {
        let (_root, mut app) = app();
        assert!(!Destination::Archived.offered(&app));
        assert!(!Destination::Locked.offered(&app));
        let mut chat = crate::model::Chat::new("1@s.whatsapp.net".into(), "Ada".into());
        chat.archived = true;
        chat.last_activity = 1;
        app.chats.push(chat);
        assert!(Destination::Archived.offered(&app));
        app.sidebar_visible = false;
        assert!(matches!(
            Destination::Archived.actions(&app).as_slice(),
            [Action::ToggleSidebar, Action::ShowArchived(true)]
        ));
        app.sidebar_visible = true;
        app.show_archived = true;
        assert!(Destination::Archived.actions(&app).is_empty());
        assert!(matches!(
            Destination::Chats.actions(&app).as_slice(),
            [Action::ShowArchived(false)]
        ));
    }

    /// Snoozed mirrors Archived: offered only while a chat is snoozed, opens
    /// in the list column, and Chats leaves it. Its badge counts snoozed
    /// unread chats.
    #[test]
    fn snoozed_opens_in_the_list_and_chats_leaves_it() {
        let (_root, mut app) = app();
        assert!(!Destination::Snoozed.offered(&app));
        let mut chat = crate::model::Chat::new("1@s.whatsapp.net".into(), "Ada".into());
        chat.snoozed_until = Some(crate::util::now() + 3600);
        chat.unread = 2;
        chat.last_activity = 1;
        app.chats.push(chat);
        assert!(Destination::Snoozed.offered(&app));
        assert_eq!(app.snoozed_unread(), 1, "the badge's count");
        app.sidebar_visible = false;
        assert!(matches!(
            Destination::Snoozed.actions(&app).as_slice(),
            [Action::ToggleSidebar, Action::ShowSnoozed(true)]
        ));
        app.sidebar_visible = true;
        app.show_snoozed = true;
        assert!(Destination::Snoozed.actions(&app).is_empty());
        assert!(matches!(
            Destination::Chats.actions(&app).as_slice(),
            [Action::ShowSnoozed(false)]
        ));
    }

    fn scheduled_row(
        batch: &str,
        position: u32,
        status: crate::model::ScheduledStatus,
    ) -> crate::model::ScheduledMessage {
        crate::model::ScheduledMessage {
            id: position as i64,
            batch: batch.into(),
            position,
            chat: "1@s.whatsapp.net".into(),
            created_at: 100,
            due_at: 200,
            status,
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
        }
    }

    /// Scheduled mirrors Snoozed: offered only while this account has
    /// scheduled messages, opens in the list column, and Chats leaves it.
    /// Its badge counts waiting parts only.
    #[test]
    fn scheduled_opens_in_the_list_and_chats_leaves_it() {
        use crate::model::ScheduledStatus;
        let (_root, mut app) = app();
        assert!(!Destination::Scheduled.offered(&app));
        assert!(
            !Destination::Chats
                .actions(&app)
                .iter()
                .any(|action| matches!(action, Action::ShowScheduled(_))),
            "Chats leaves nothing it is not showing"
        );
        app.scheduled = vec![
            scheduled_row("waiting", 0, ScheduledStatus::Queued),
            scheduled_row("waiting", 1, ScheduledStatus::Queued),
            scheduled_row("sending", 0, ScheduledStatus::Sending),
            scheduled_row("failed", 0, ScheduledStatus::Failed),
        ];
        assert!(Destination::Scheduled.offered(&app));
        assert_eq!(
            super::super::schedule::waiting_count(&app),
            2,
            "waiting parts only: the two-part batch counts both parts, \
             sending and failed parts count nothing"
        );
        app.sidebar_visible = false;
        assert!(matches!(
            Destination::Scheduled.actions(&app).as_slice(),
            [Action::ToggleSidebar, Action::ShowScheduled(true)]
        ));
        app.sidebar_visible = true;
        app.show_scheduled = true;
        assert!(Destination::Scheduled.actions(&app).is_empty());
        assert!(matches!(
            Destination::Chats.actions(&app).as_slice(),
            [Action::ShowScheduled(false)]
        ));

        // Another account's waiting messages do not offer the destination
        // on this one.
        app.show_scheduled = false;
        app.scheduled.clear();
        let (second, _) = crate::account::Account::detached(
            &app.dirs,
            crate::model::AccountId("2".into()),
            crate::settings::AccountSettings::default(),
        )
        .unwrap();
        app.accounts.push(second);
        app.accounts[1].scheduled = vec![scheduled_row("other", 0, ScheduledStatus::Queued)];
        assert!(!Destination::Scheduled.offered(&app));
        assert_eq!(super::super::schedule::waiting_count(&app), 0);
    }

    /// Status is offered to a linked account (it can post its own) and
    /// while our own posts are live, even with no contact status at all;
    /// its badge still counts only unseen received posters.
    #[test]
    fn status_is_offered_once_linked_or_own_posts_exist() {
        let (_root, mut app) = app();
        assert!(!Destination::Status.offered(&app));
        app.me = Some("15550001111@s.whatsapp.net".into());
        assert!(Destination::Status.offered(&app), "linked, so it can post");
        app.me = None;
        assert!(!Destination::Status.offered(&app));
        let now = crate::util::now();
        app.my_statuses = vec![crate::model::MyStatus {
            status: crate::model::Status {
                id: "mine".into(),
                sender: "15550001111@s.whatsapp.net".into(),
                sender_name: None,
                timestamp: now,
                expires_at: now + crate::model::STATUS_TTL_SECS,
                content: crate::model::Content::text("mine"),
                thumbnail: None,
                seen: true,
                background_argb: None,
                font: None,
            },
            recipients: vec![],
            viewers: vec![],
        }];
        assert!(Destination::Status.offered(&app), "our own post is live");
        app.my_statuses[0].status.expires_at = now - 1;
        assert!(
            !Destination::Status.offered(&app),
            "an expired own post alone offers nothing, as for received ones"
        );
    }

    #[test]
    fn status_uses_the_dashed_circle_and_scheduled_the_clock() {
        assert_eq!(Destination::Status.icon(), Icon::CircleDashed);
        assert_eq!(Destination::Scheduled.icon(), Icon::Clock);
        for destination in [
            Destination::Chats,
            Destination::Calls,
            Destination::Unified,
            Destination::Starred,
            Destination::Status,
            Destination::Archived,
            Destination::Snoozed,
            Destination::Locked,
            Destination::Settings,
        ] {
            assert_ne!(
                destination.icon(),
                Icon::Clock,
                "{destination:?} wears the clock"
            );
        }
    }
}

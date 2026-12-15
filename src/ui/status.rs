//! Received status updates: the list column and the full-window viewer.
//!
//! A status is not a chat: its row never marks anything read, its viewer
//! sends no receipt, and both exist only while WhatsApp's 24 hours last.

use std::collections::HashSet;
use std::path::Path;

use egui::{
    Align2, Color32, CornerRadius, Frame, Rect, Sense, Stroke, UiBuilder, Vec2, pos2, vec2,
};

use crate::app::App;
use crate::i18n::{gettext, ngettext};
use crate::model::{
    Action, Content, Media, MediaState, Status, StatusDraft, StatusPrivacyMode, StatusSurface,
};
use crate::theme::{self, Icon, Palette};

use super::widgets;

/// The text stage backgrounds the composer offers, as `0xAARRGGBB`: the
/// deep green WhatsApp posts with first, then black, white, blue, amber and
/// purple.
pub const BACKGROUNDS: [u32; 6] = [
    0xFF1E_6E4F,
    0xFF00_0000,
    0xFFFF_FFFF,
    0xFF25_63EB,
    0xFFF5_9E0B,
    0xFF6D_28D9,
];

/// The ink a text stage reads best in on `argb`: dark on a light ground,
/// light on a dark one, by the ground's weighted brightness.
fn ink_on(argb: u32) -> Color32 {
    let red = ((argb >> 16) & 0xff) as f32;
    let green = ((argb >> 8) & 0xff) as f32;
    let blue = (argb & 0xff) as f32;
    let brightness = (0.299 * red + 0.587 * green + 0.114 * blue) / 255.0;
    if brightness > 0.6 {
        argb_color(0xFF11_1111)
    } else {
        Color32::WHITE
    }
}

/// A `0xAARRGGBB` protocol colour as the painter draws it.
fn argb_color(argb: u32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        ((argb >> 16) & 0xff) as u8,
        ((argb >> 8) & 0xff) as u8,
        (argb & 0xff) as u8,
        ((argb >> 24) & 0xff) as u8,
    )
}

/// How long a status has left, in words: whole hours (floored) while it has
/// an hour or more, then minutes rounded up to the next minute but capped
/// at 59, so the last hour reads "59 minutes left", never 60.
fn expiry_left(locale: crate::i18n::Locale, expires_at: i64, now: i64) -> String {
    let seconds = (expires_at - now).max(0) as u64;
    if seconds >= 3600 {
        let hours = seconds / 3600;
        ngettext(locale, "{} hour left", "{} hours left", hours as u32)
            .replace("{}", &hours.to_string())
    } else {
        let minutes = seconds.div_ceil(60).clamp(1, 59);
        ngettext(locale, "{} minute left", "{} minutes left", minutes as u32)
            .replace("{}", &minutes.to_string())
    }
}

/// The people a draft's audience resolves to, with what the window knows:
/// every contact id, the blocked ids it has actually read, and our own ids.
pub(crate) fn audience_count(app: &App, draft: &StatusDraft) -> usize {
    let Some(mode) = draft.mode else {
        return 0;
    };
    let contacts: Vec<String> = app.contacts.keys().cloned().collect();
    let blocked: HashSet<String> = app
        .blocklist
        .ids
        .clone()
        .unwrap_or_default()
        .into_iter()
        .collect();
    let me: Vec<String> = app.our_ids().into_iter().map(str::to_owned).collect();
    crate::status::resolve_audience(mode, &draft.picks, &contacts, &blocked, &me).len()
}

/// Whether a draft may be posted: still being composed, the blocklist
/// actually read (the worker refuses a post while it is unknown, and the
/// resolved count would overstate the audience without it), an audience
/// chosen that reaches somebody, and text or a picked file to post.
pub(crate) fn can_post(draft: &StatusDraft, resolved: usize, blocked_known: bool) -> bool {
    blocked_known
        && !draft.sending
        && draft.mode.is_some_and(StatusPrivacyMode::supported)
        && resolved > 0
        && if draft.media {
            draft.media_path.is_some()
        } else {
            !draft.text.trim().is_empty()
        }
}

/// The viewer's `Modal`, the layer it is drawn on.
pub(crate) fn modal_id() -> egui::Id {
    egui::Id::unique("status-viewer")
}

/// Stable id of one contact's row, for interaction tests.
pub fn poster_row_id(sender: &str) -> egui::Id {
    egui::Id::unique(("status-row", sender))
}

/// Where the viewer's stage was laid out, for layout and interaction tests.
pub(crate) fn stage_id() -> egui::Id {
    egui::Id::unique("status-stage")
}

/// The viewer's Reply button, for interaction tests.
pub fn reply_button_id() -> egui::Id {
    egui::Id::unique("status-reply-button")
}

/// One composer's background swatch, for interaction tests.
pub fn background_swatch_id(argb: u32) -> egui::Id {
    egui::Id::unique(("status-background", argb))
}

/// One composer's audience radio row (0 all contacts, 1 exclude, 2 only
/// share), for interaction tests.
pub fn audience_mode_id(index: usize) -> egui::Id {
    egui::Id::unique(("status-audience-mode", index))
}

/// One composer's checklist row, for interaction tests.
pub fn audience_row_id(id: &str) -> egui::Id {
    egui::Id::unique(("status-audience-row", id))
}

/// The composer's Post button, for interaction tests.
pub fn post_button_id() -> egui::Id {
    egui::Id::unique("status-post-button")
}

/// One of our own posts' Delete button, for interaction tests.
pub fn my_status_delete_id(id: &str) -> egui::Id {
    egui::Id::unique(("status-mine-delete", id))
}

/// The My Status dialog's New status button, for interaction tests.
pub fn new_status_button_id() -> egui::Id {
    egui::Id::unique("status-mine-new")
}

/// The delete confirmation's Delete button, for interaction tests.
pub fn confirm_delete_button_id() -> egui::Id {
    egui::Id::unique("status-confirm-delete")
}

fn compose_modal_id() -> egui::Id {
    egui::Id::unique("status-compose-modal")
}

fn mine_modal_id() -> egui::Id {
    egui::Id::unique("status-mine-modal")
}

fn viewers_modal_id() -> egui::Id {
    egui::Id::unique("status-viewers-modal")
}

fn confirm_delete_modal_id() -> egui::Id {
    egui::Id::unique("status-confirm-delete-modal")
}

/// The list column: our own status first, pinned above a row per contact
/// with a live status, newest first. Our row is there even with no contact
/// status at all, so posting is never hidden behind somebody else's post.
pub fn list(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let posters = crate::status::posters(&app.statuses, crate::util::now());
    my_status_row(app, ui);
    if posters.is_empty() {
        widgets::empty_state(
            ui,
            &palette,
            Icon::CircleDashed,
            gettext(app.locale, "No status updates").as_ref(),
            gettext(
                app.locale,
                "Status updates from your contacts appear here for 24 hours.",
            )
            .as_ref(),
        );
        return;
    }
    let mut actions = Vec::new();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for poster in &posters {
                row(app, ui, &palette, poster, &mut actions);
            }
        });
    app.actions.append(&mut actions);
}

/// Our own status at the head of the list: with nothing live, our picture
/// with a plus badge and the invitation to post; with a live post, the
/// picture ringed as an unseen contact's is, its latest words, how long it
/// has left, and who has seen it.
fn my_status_row(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let now = crate::util::now();
    let me = app.me.clone();
    let latest = app
        .my_statuses
        .iter()
        .filter(|mine| !mine.status.is_expired(now))
        .max_by(|a, b| {
            a.status
                .timestamp
                .cmp(&b.status.timestamp)
                .then_with(|| a.status.id.cmp(&b.status.id))
        })
        .map(|mine| {
            (
                mine.status.summary(),
                mine.status.expires_at,
                mine.viewers.len(),
            )
        });
    let title = gettext(locale, "My status").into_owned();
    let subtitle = match &latest {
        Some((summary, _, _)) => crate::markup::plain(summary, &[]),
        None => gettext(locale, "Add a status update").into_owned(),
    };
    let seen_by = latest
        .as_ref()
        .filter(|(_, _, viewers)| *viewers > 0)
        .map(|(_, _, viewers)| {
            gettext(locale, "Seen by {count}").replace("{count}", &viewers.to_string())
        });
    let countdown = latest
        .as_ref()
        .map(|(_, expires_at, _)| expiry_left(locale, *expires_at, now));
    let face = me
        .as_deref()
        .map(|id| app.display_name_or(id, None))
        .unwrap_or_default();
    let picture = me.as_deref().and_then(|id| app.avatar(id));
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), theme::ROW_HEIGHT),
        Sense::click(),
    );
    theme::reveal_focus(&response);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("{title}, {subtitle}"),
        )
    });
    if ui.is_rect_visible(rect) {
        if response.hovered() {
            widgets::row_highlight(ui, &palette, rect, palette.surface_hover);
        }
        let avatar_rect =
            Rect::from_center_size(pos2(rect.left() + 38.0, rect.center().y), Vec2::splat(48.0));
        widgets::paint_avatar(
            ui,
            &palette,
            avatar_rect,
            &face,
            me.as_deref().unwrap_or_default(),
            picture.as_deref(),
        );
        if latest.is_some() {
            ui.painter().circle_stroke(
                avatar_rect.center(),
                avatar_rect.width() / 2.0 + 2.0,
                Stroke::new(2.0, palette.accent),
            );
        } else {
            // The plus badge on our picture: there is something to add.
            let badge = pos2(avatar_rect.right() - 2.0, avatar_rect.bottom() - 2.0);
            ui.painter().circle_filled(badge, 10.0, palette.accent);
            theme::paint_icon(
                ui,
                Icon::Plus,
                Rect::from_center_size(badge, Vec2::splat(13.0)),
                13.0,
                Color32::WHITE,
            );
        }
        let left = rect.left() + 76.0;
        let right = rect.right() - 14.0;
        let right_room = if countdown.is_some() { 96.0 } else { 0.0 };
        let name_line = widgets::line(
            ui,
            &title,
            theme::medium(14.5),
            palette.text,
            right - left - right_room,
            1,
        );
        name_line.paint(ui, pos2(left, rect.top() + 14.0), palette.text);
        if let Some(countdown) = &countdown {
            ui.painter().text(
                pos2(right, rect.top() + 20.0),
                Align2::RIGHT_CENTER,
                countdown,
                theme::regular(11.5),
                palette.secondary,
            );
        }
        if let Some(seen_by) = &seen_by {
            ui.painter().text(
                pos2(right, rect.top() + 46.0),
                Align2::RIGHT_CENTER,
                seen_by,
                theme::regular(11.5),
                palette.secondary,
            );
        }
        let preview_line = widgets::line(
            ui,
            &subtitle,
            theme::regular(13.0),
            palette.secondary,
            right - left - if seen_by.is_some() { 84.0 } else { 0.0 },
            1,
        );
        preview_line.paint(ui, pos2(left, rect.top() + 40.0), palette.secondary);
    }
    if response.clicked() {
        app.actions.push(if latest.is_some() {
            Action::OpenMyStatus
        } else {
            Action::OpenStatusComposer
        });
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
}

/// One contact's status row: their picture, with a ring while an update is
/// unseen, their name, the latest update's words, its time and how many
/// updates there are.
fn row(
    app: &mut App,
    ui: &mut egui::Ui,
    palette: &Palette,
    poster: &crate::status::Poster,
    actions: &mut Vec<Action>,
) {
    let name = app.display_name_or(&poster.sender, poster.latest.sender_name.as_deref());
    let summary = poster.latest.summary();
    let words = crate::markup::plain(&summary, &[]);
    let stamp = crate::util::chat_stamp(app.locale, poster.latest.timestamp);
    let count = if poster.count > 1 {
        Some(
            ngettext(app.locale, "{} update", "{} updates", poster.count as u32)
                .replace("{}", &poster.count.to_string()),
        )
    } else {
        None
    };
    let picture = app.avatar(&poster.sender);
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), theme::ROW_HEIGHT),
        Sense::click(),
    );
    theme::reveal_focus(&response);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("{name}, {words}"),
        )
    });
    if ui.is_rect_visible(rect) {
        if response.hovered() {
            widgets::row_highlight(ui, palette, rect, palette.surface_hover);
        }
        let avatar_rect =
            Rect::from_center_size(pos2(rect.left() + 38.0, rect.center().y), Vec2::splat(48.0));
        widgets::paint_avatar(
            ui,
            palette,
            avatar_rect,
            &name,
            &poster.sender,
            picture.as_deref(),
        );
        if poster.unseen() {
            // A ring around the picture marks what this device has not shown.
            ui.painter().circle_stroke(
                avatar_rect.center(),
                avatar_rect.width() / 2.0 + 2.0,
                Stroke::new(2.0, palette.accent),
            );
        }
        let left = rect.left() + 76.0;
        let right = rect.right() - 14.0;
        let name_line = widgets::line(
            ui,
            &name,
            theme::medium(14.5),
            palette.text,
            right - left - 48.0,
            1,
        );
        name_line.paint(ui, pos2(left, rect.top() + 14.0), palette.text);
        ui.painter().text(
            pos2(right, rect.top() + 20.0),
            Align2::RIGHT_CENTER,
            stamp,
            theme::regular(11.5),
            palette.secondary,
        );
        let preview = if words.is_empty() {
            gettext(app.locale, "Photo").into_owned()
        } else {
            words
        };
        let preview_line = widgets::line(
            ui,
            &preview,
            theme::regular(13.0),
            palette.secondary,
            right - left - if count.is_some() { 74.0 } else { 0.0 },
            1,
        );
        preview_line.paint(ui, pos2(left, rect.top() + 40.0), palette.secondary);
        if let Some(count) = count {
            ui.painter().text(
                pos2(right, rect.top() + 46.0),
                Align2::RIGHT_CENTER,
                count,
                theme::regular(11.5),
                if poster.unseen() {
                    palette.accent
                } else {
                    palette.secondary
                },
            );
        }
    }
    if response.clicked() {
        actions.push(Action::OpenStatusViewer {
            sender: poster.sender.clone(),
        });
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
}

/// The open viewer: one status on the stage, the contact's header, and the
/// controls that step through the sequence or close it.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(view) = app.status_view.clone() else {
        return;
    };
    let now = crate::util::now();
    let sequence = crate::status::sequence(&app.statuses, now);
    if sequence.is_empty() {
        app.actions.push(Action::CloseStatus);
        return;
    }
    let index = crate::status::position(&sequence, &view).unwrap_or(0);
    let Some(status) = app
        .statuses
        .iter()
        .find(|status| status.sender == view.sender && status.id == view.id)
        .cloned()
    else {
        app.actions.push(Action::CloseStatus);
        return;
    };
    if !status.seen {
        app.actions.push(Action::StatusSeen {
            sender: status.sender.clone(),
            id: status.id.clone(),
        });
    }
    let name = app.display_name_or(&status.sender, status.sender_name.as_deref());
    let picture = app.avatar(&status.sender);
    let stamp = crate::util::chat_stamp(app.locale, status.timestamp);
    let progress = app
        .status_media_progress
        .get(&(status.sender.clone(), status.id.clone()))
        .copied();
    let key = crate::status::video_key(&status.sender, &status.id);
    let video = app.video.status(&key);
    if video.is_some() {
        app.video.saw(&key);
    }
    let palette = app.palette;
    let locale = app.locale;
    let mut actions: Vec<Action> = Vec::new();
    let can_previous = index > 0;
    let can_next = index + 1 < sequence.len();

    let screen = ctx.content_rect();
    crate::window_shape::paint_modal_dim(
        ctx,
        egui::LayerId::new(egui::Order::Foreground, modal_id()),
        palette.shadow,
    );
    let area = egui::Area::new(modal_id())
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min);
    let response = egui::Modal::new(modal_id())
        .area(area)
        .frame(Frame::new())
        .backdrop_color(Color32::TRANSPARENT)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            let window = Rect::from_min_size(screen.min, screen.size());
            ui.painter().rect_filled(
                window,
                crate::window_shape::outer_corners(ctx, window),
                palette.overlay,
            );
            let width = (screen.width() - 80.0).clamp(300.0, 460.0);
            // The card fits the window: at the minimum height its 360-point
            // floor would centre it past the top and bottom edges, and where
            // ZapWell draws caption buttons its header would sit under them.
            // Keep the card below their row there, shrunk to the room below.
            let caption = if theme::drawn_titlebar(ctx) && !theme::macos_chrome(ctx) {
                theme::caption_bottom(ctx)
            } else {
                0.0
            };
            let desired = (screen.height() - 80.0).clamp(360.0, 700.0);
            let top = (screen.center().y - desired / 2.0)
                .max(screen.top() + 6.0)
                .max(screen.top() + caption + 6.0);
            let height = desired.min((screen.bottom() - 6.0 - top).max(160.0));
            let card = Rect::from_min_size(
                pos2(screen.center().x - width / 2.0, top),
                vec2(width, height),
            );
            // A release outside the card closes the viewer. A click widget
            // behind the card would also take the clicks a disabled
            // prev/next control lets fall through, closing the viewer
            // under a control the reader meant only to press in vain.
            if ui.input(|input| {
                input.pointer.button_released(egui::PointerButton::Primary)
                    && input
                        .pointer
                        .interact_pos()
                        .is_some_and(|pos| !card.contains(pos))
            }) {
                actions.push(Action::CloseStatus);
            }
            ui.painter()
                .rect_filled(card, CornerRadius::same(14), palette.panel);
            let inner = card.shrink(16.0);
            let mut panel = ui.new_child(UiBuilder::new().max_rect(inner));
            panel.set_clip_rect(card);

            let header = Rect::from_min_size(inner.min, vec2(inner.width(), 44.0));
            let mut head = panel.new_child(UiBuilder::new().max_rect(header));
            head.horizontal(|ui| {
                widgets::avatar(
                    ui,
                    &palette,
                    &name,
                    &status.sender,
                    36.0,
                    picture.as_deref(),
                );
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.add_space(2.0);
                    theme::text(ui, &name, theme::medium(15.0), palette.text);
                    theme::text(ui, &stamp, theme::regular(12.0), palette.secondary);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::icon_button(
                        ui,
                        Icon::X,
                        18.0,
                        palette.secondary,
                        palette.text,
                        &gettext(locale, "Close"),
                    )
                    .clicked()
                    {
                        actions.push(Action::CloseStatus);
                    }
                });
            });

            let footer = Rect::from_min_size(
                pos2(inner.left(), inner.bottom() - 40.0),
                vec2(inner.width(), 40.0),
            );
            let stage_rect = Rect::from_min_max(
                pos2(inner.left(), header.bottom() + 8.0),
                pos2(inner.right(), footer.top() - 8.0),
            );
            ui.painter()
                .rect_filled(stage_rect, CornerRadius::same(10), palette.surface);
            ui.ctx()
                .data_mut(|data| data.insert_temp(stage_id(), stage_rect));
            let mut stage_ui = panel.new_child(UiBuilder::new().max_rect(stage_rect));
            stage_ui.set_clip_rect(stage_rect);
            stage(
                &mut stage_ui,
                &palette,
                locale,
                &status,
                stage_rect,
                progress,
                video.as_ref(),
                &mut actions,
            );

            let mut foot = panel.new_child(UiBuilder::new().max_rect(footer));
            foot.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(gettext(
                        locale,
                        "Statuses disappear 24 hours after they are posted.",
                    ))
                    .size(11.0)
                    .color(palette.secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(can_next, |ui| {
                        if theme::icon_button(
                            ui,
                            Icon::ChevronRight,
                            18.0,
                            palette.secondary,
                            palette.text,
                            &gettext(locale, "Next status"),
                        )
                        .clicked()
                        {
                            actions.push(Action::StatusStep(1));
                        }
                    });
                    ui.add_enabled_ui(can_previous, |ui| {
                        if theme::icon_button(
                            ui,
                            Icon::ChevronLeft,
                            18.0,
                            palette.secondary,
                            palette.text,
                            &gettext(locale, "Previous status"),
                        )
                        .clicked()
                        {
                            actions.push(Action::StatusStep(-1));
                        }
                    });
                    let reply = theme::icon_button(
                        ui,
                        Icon::Reply,
                        18.0,
                        palette.secondary,
                        palette.text,
                        &gettext(locale, "Reply"),
                    );
                    #[cfg(any(test, feature = "demo"))]
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(reply_button_id(), reply.rect));
                    if reply.clicked() {
                        actions.push(Action::StatusReply {
                            sender: status.sender.clone(),
                            id: status.id.clone(),
                        });
                    }
                });
            });
        });
    if response.should_close() {
        actions.push(Action::CloseStatus);
    }
    app.actions.append(&mut actions);
}

/// The status surfaces over the window beside the viewer: the composer, our
/// own posts, who saw one, and deleting one. Each is a modal of its own, as
/// the viewer is; Escape and the backdrop close the one on screen, and the
/// keys for them live with the viewer's in `ui::keys`.
pub fn overlay(app: &mut App, ctx: &egui::Context) {
    let Some(surface) = app.account().status_surface.clone() else {
        return;
    };
    match surface {
        StatusSurface::Compose => surface_modal(
            app,
            ctx,
            compose_modal_id(),
            480.0,
            720.0,
            &Action::CloseStatusComposer,
            compose,
        ),
        StatusSurface::Mine => surface_modal(
            app,
            ctx,
            mine_modal_id(),
            480.0,
            600.0,
            &Action::CloseMyStatus,
            mine,
        ),
        StatusSurface::Viewers(id) => {
            surface_modal(
                app,
                ctx,
                viewers_modal_id(),
                420.0,
                560.0,
                &Action::CloseStatusViewers,
                |app, ui| viewers(app, ui, &id),
            );
        }
        StatusSurface::ConfirmDelete(id) => {
            surface_modal(
                app,
                ctx,
                confirm_delete_modal_id(),
                380.0,
                240.0,
                &Action::CancelDeleteStatus,
                |app, ui| confirm_delete(app, ui, &id),
            );
        }
    }
}

/// One centred status card over the dimmed window, as the viewer lays its
/// stage out: the card keeps clear of drawn caption buttons in a short
/// window, the backdrop behind it closes, and its layer takes the keyboard.
fn surface_modal(
    app: &mut App,
    ctx: &egui::Context,
    id: egui::Id,
    width: f32,
    desired_height: f32,
    close: &Action,
    add: impl FnOnce(&mut App, &mut egui::Ui),
) {
    let palette = app.palette;
    let screen = ctx.content_rect();
    crate::window_shape::paint_modal_dim(
        ctx,
        egui::LayerId::new(egui::Order::Foreground, id),
        palette.shadow,
    );
    ctx.memory_mut(|memory| {
        memory.set_modal_layer(egui::LayerId::new(egui::Order::Foreground, id));
    });
    let mut backdrop_close = false;
    let area = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min);
    let response = egui::Modal::new(id)
        .area(area)
        .frame(Frame::new())
        .backdrop_color(Color32::TRANSPARENT)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            let window = Rect::from_min_size(screen.min, screen.size());
            ui.painter().rect_filled(
                window,
                crate::window_shape::outer_corners(ctx, window),
                palette.overlay,
            );
            let caption = if theme::drawn_titlebar(ctx) && !theme::macos_chrome(ctx) {
                theme::caption_bottom(ctx)
            } else {
                0.0
            };
            let w = width.min((screen.width() - 16.0).max(120.0));
            let desired = desired_height.min((screen.height() - 80.0).max(160.0));
            let top = (screen.center().y - desired / 2.0)
                .max(screen.top() + 6.0)
                .max(screen.top() + caption + 6.0);
            let height = desired.min((screen.bottom() - 6.0 - top).max(120.0));
            let card = Rect::from_min_size(pos2(screen.center().x - w / 2.0, top), vec2(w, height));
            // A release outside the card closes it. A click widget behind
            // the card would also take the clicks a disabled control lets
            // fall through, closing the surface under a control the reader
            // meant only to press in vain.
            if ui.input(|input| {
                input.pointer.button_released(egui::PointerButton::Primary)
                    && input
                        .pointer
                        .interact_pos()
                        .is_some_and(|pos| !card.contains(pos))
            }) {
                backdrop_close = true;
            }
            ui.painter()
                .rect_filled(card, CornerRadius::same(14), palette.panel);
            let inner = card.shrink(16.0);
            let mut panel = ui.new_child(UiBuilder::new().max_rect(inner));
            panel.set_clip_rect(card);
            add(app, &mut panel);
        });
    if backdrop_close || response.should_close() {
        app.actions.push(close.clone());
    }
}

/// A surface's heading: its title and the close that takes it away.
fn surface_header(app: &mut App, ui: &mut egui::Ui, title: &str, close: &Action) {
    let palette = app.palette;
    ui.horizontal(|ui| {
        theme::text(ui, title, theme::bold(18.0), palette.text);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
                app.actions.push(close.clone());
            }
        });
    });
    ui.add_space(6.0);
}

/// The people the audience checklist offers: our contacts who are people a
/// status can reach, without ourselves and without anybody the blocklist
/// this window has read names, by display name and matching the search.
fn audience_checklist(app: &App, search: &str) -> Vec<(String, String)> {
    let needle = crate::util::search_key(search.trim());
    let needle_digits = crate::phone_input::needle_digits(&needle);
    let ours = app.our_ids();
    let blocked = app.blocklist.ids.clone().unwrap_or_default();
    let mut rows: Vec<(String, String)> = app
        .contacts
        .values()
        .filter(|contact| {
            crate::status::is_status_user_id(&contact.id)
                && !ours.contains(&contact.id.as_str())
                && !blocked.contains(&contact.id)
        })
        .map(|contact| (contact.id.clone(), app.display_name(&contact.id)))
        .filter(|(id, name)| {
            needle.is_empty()
                || crate::util::search_matches(&crate::util::search_key(name), &needle)
                || crate::model::phone_of(id).is_some_and(|phone| {
                    phone.contains(&needle)
                        || (!needle_digits.is_empty() && phone.contains(&needle_digits))
                })
        })
        .collect();
    rows.sort_by_key(|(_, name)| crate::util::search_key(name));
    rows
}

/// The status composer: styled text with its live preview, or a picked
/// photo or video with its caption, and who may see it. Its fields are the
/// draft's own, written as the reader edits them (the schedule draft's
/// precedent); the post itself goes out as `PublishStatus` when it is
/// offered, and closing keeps the draft.
fn compose(app: &mut App, ui: &mut egui::Ui) {
    let Some(snapshot) = app.account().status_draft.clone() else {
        app.actions.push(Action::CloseStatusComposer);
        return;
    };
    let palette = app.palette;
    let locale = app.locale;
    let resolved = audience_count(app, &snapshot);
    let blocked_known = app.blocklist.ids.is_some();
    let postable = can_post(&snapshot, resolved, blocked_known);
    let checklist = audience_checklist(app, &snapshot.search);
    let unsupported_phone_list = app
        .account()
        .status_privacy
        .as_ref()
        .is_some_and(|privacy| privacy.mode == StatusPrivacyMode::Unsupported);
    let mut media = snapshot.media;
    let mut mode = snapshot.mode;
    let mut background = if snapshot.background_argb == 0 {
        BACKGROUNDS[0]
    } else {
        snapshot.background_argb
    };

    surface_header(
        app,
        ui,
        &gettext(locale, "New status"),
        &Action::CloseStatusComposer,
    );
    let scroll_height = (ui.available_height() - 56.0).max(80.0);
    egui::ScrollArea::vertical()
        .id_salt("status-compose")
        .max_height(scroll_height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if theme::soft_button(
                    ui,
                    &palette,
                    Some(Icon::Pencil),
                    &gettext(locale, "Text"),
                    !media,
                )
                .clicked()
                {
                    media = false;
                    if let Some(draft) = app.account_mut().status_draft.as_mut() {
                        draft.media = false;
                    }
                }
                if theme::soft_button(
                    ui,
                    &palette,
                    Some(Icon::Image),
                    &gettext(locale, "Photo or video"),
                    media,
                )
                .clicked()
                {
                    media = true;
                    if let Some(draft) = app.account_mut().status_draft.as_mut() {
                        draft.media = true;
                    }
                }
            });
            ui.add_space(8.0);
            if media {
                compose_media(app, ui, &palette, locale, &snapshot);
            } else {
                compose_text(app, ui, &palette, locale, &snapshot, &mut background);
            }
            ui.add_space(10.0);
            theme::text(
                ui,
                gettext(locale, "Who can see this status"),
                theme::semibold(15.0),
                palette.text,
            );
            ui.add_space(2.0);
            if unsupported_phone_list {
                theme::paragraph(
                    ui,
                    gettext(
                        locale,
                        "Your phone's custom status list is not supported here. You can still choose who sees this post.",
                    ),
                    theme::regular(12.5),
                    palette.secondary,
                );
                ui.add_space(4.0);
            }
            for (value, label) in [
                (StatusPrivacyMode::Contacts, gettext(locale, "All contacts")),
                (
                    StatusPrivacyMode::DenyList,
                    gettext(locale, "Exclude contacts"),
                ),
                (
                    StatusPrivacyMode::AllowList,
                    gettext(locale, "Only share with"),
                ),
            ] {

                let selected = mode == Some(value);
                let (rect, response) = ui.allocate_exact_size(
                    vec2(ui.available_width(), 36.0),
                    Sense::click(),
                );
                theme::reveal_focus(&response);
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::RadioButton,
                        ui.is_enabled(),
                        selected,
                        label.as_ref(),
                    )
                });
                #[cfg(any(test, feature = "demo"))]
                {
                    let index = match value {
                        StatusPrivacyMode::Contacts => 0,
                        StatusPrivacyMode::DenyList => 1,
                        StatusPrivacyMode::AllowList => 2,
                        StatusPrivacyMode::Unsupported => 3,
                    };
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(audience_mode_id(index), rect));
                }
                if ui.is_rect_visible(rect) {
                    if response.hovered() || selected {
                        widgets::dialog_row_highlight(ui, rect, palette.surface_hover);
                    }
                    let centre = pos2(rect.left() + 18.0, rect.center().y);
                    let ring = if selected {
                        palette.accent
                    } else {
                        palette.secondary
                    };
                    ui.painter()
                        .circle_stroke(centre, 9.0, Stroke::new(1.5, ring));
                    if selected {
                        ui.painter().circle_filled(centre, 4.5, palette.accent);
                    }
                    let line = widgets::line(
                        ui,
                        &label,
                        theme::regular(14.0),
                        palette.text,
                        rect.width() - 48.0,
                        1,
                    );
                    line.paint(ui, pos2(rect.left() + 38.0, rect.center().y - line.size().y / 2.0), palette.text);
                }
                if response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    mode = Some(value);
                    if let Some(draft) = app.account_mut().status_draft.as_mut() {
                        draft.mode = Some(value);
                    }
                }
            }
            match mode {
                None => {
                    theme::paragraph(
                        ui,
                        gettext(locale, "Choose who can see this status"),
                        theme::regular(12.5),
                        palette.secondary,
                    );
                }
                Some(StatusPrivacyMode::Contacts) => {}
                Some(_) => {
                    ui.add_space(6.0);
                    let mut search = snapshot.search.clone();
                    let width = ui.available_width();
                    widgets::search_field(
                        ui,
                        &palette,
                        egui::Id::unique("status-audience-search"),
                        &mut search,
                        &gettext(locale, "Search contacts"),
                        width,
                    );
                    if search != snapshot.search
                        && let Some(draft) = app.account_mut().status_draft.as_mut()
                    {
                        draft.search = search;
                    }
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .id_salt("status-audience-contacts")
                        .max_height(176.0)
                        .min_scrolled_height(0.0)
                        .auto_shrink([false, true])
                        .show_rows(ui, 44.0, checklist.len(), |ui, range| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for (id, name) in &checklist[range] {
                                let picked = snapshot.picks.iter().any(|pick| pick == id);
                                if audience_row(app, ui, id, name, picked)
                                    && let Some(draft) =
                                        app.account_mut().status_draft.as_mut()
                                {
                                    if let Some(at) =
                                        draft.picks.iter().position(|pick| pick == id)
                                    {
                                        draft.picks.remove(at);
                                    } else {
                                        draft.picks.push(id.clone());
                                    }
                                }
                            }
                        });
                    if checklist.is_empty() {
                        theme::text(
                            ui,
                            gettext(locale, "No matching contacts"),
                            theme::regular(13.0),
                            palette.secondary,
                        );
                    }
                }
            }
            // No count while the blocklist is unread: it would be resolved
            // against nobody blocked, which the worker will not post to.
            if mode.is_some() && blocked_known {
                ui.add_space(6.0);
                let count = audience_count(app, &snapshot);
                theme::text(
                    ui,
                    ngettext(
                        locale,
                        "{count} will see this status",
                        "{count} will see this status",
                        count as u32,
                    )
                    .replace("{count}", &count.to_string()),
                    theme::regular(13.0),
                    palette.secondary,
                );
            }
            ui.add_space(8.0);
            let mut save_default = snapshot.save_default;
            if ui
                .add(egui::Checkbox::new(
                    &mut save_default,
                    gettext(locale, "Use as my default for new statuses"),
                ))
                .changed()
                && let Some(draft) = app.account_mut().status_draft.as_mut()
            {
                draft.save_default = save_default;
            }
        });
    ui.add_space(6.0);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if snapshot.sending {
            theme::spinner(ui, 16.0, palette.accent);
            ui.add_space(4.0);
        }
        if theme::soft_button(ui, &palette, None, &gettext(locale, "Cancel"), false).clicked() {
            app.actions.push(Action::CloseStatusComposer);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let post = ui
                .add_enabled_ui(postable, |ui| {
                    theme::pill_button(ui, &palette, &gettext(locale, "Post"), true)
                })
                .inner;
            #[cfg(any(test, feature = "demo"))]
            ui.ctx()
                .data_mut(|data| data.insert_temp(post_button_id(), post.rect));
            if postable && post.clicked() {
                app.actions.push(Action::PublishStatus);
            }
        });
    });
}

/// The composer's text half: its words, its six grounds, and the stage they
/// make, drawn by the viewer's own `stage` over a temporary status.
fn compose_text(
    app: &mut App,
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: crate::i18n::Locale,
    snapshot: &StatusDraft,
    background: &mut u32,
) {
    let mut text = snapshot.text.clone();
    let format = egui::TextFormat::simple(theme::regular(16.0), palette.text);
    let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, _: f32| {
        crate::bidi::layout_field(ui, buffer.as_str(), &format)
    };
    Frame::new()
        .fill(palette.surface)
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 24.0).max(1.0));
            ui.add(
                egui::TextEdit::multiline(&mut text)
                    .id(egui::Id::unique("status-compose-text"))
                    .hint_text(
                        egui::RichText::new(gettext(locale, "Write a status update"))
                            .color(palette.dim)
                            .font(theme::regular(16.0)),
                    )
                    .font(theme::regular(16.0))
                    .text_color(palette.text)
                    .frame(Frame::NONE)
                    .desired_width(ui.available_width().max(1.0))
                    .desired_rows(3)
                    .layouter(&mut layouter),
            );
        });
    if text != snapshot.text
        && let Some(draft) = app.account_mut().status_draft.as_mut()
    {
        draft.text = text;
    }
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for argb in BACKGROUNDS {
            let selected = *background == argb;
            let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
            theme::reveal_focus(&response);
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::Button,
                    ui.is_enabled(),
                    selected,
                    format!("{:06X}", argb & 0x00ff_ffff),
                )
            });
            #[cfg(any(test, feature = "demo"))]
            ui.ctx()
                .data_mut(|data| data.insert_temp(background_swatch_id(argb), rect));
            if ui.is_rect_visible(rect) {
                ui.painter()
                    .circle_filled(rect.center(), 13.0, argb_color(argb));
                if selected {
                    ui.painter().circle_stroke(
                        rect.center(),
                        15.0,
                        Stroke::new(2.0, palette.accent),
                    );
                }
            }
            if response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                *background = argb;
                if let Some(draft) = app.account_mut().status_draft.as_mut() {
                    draft.background_argb = argb;
                    draft.font = 0;
                }
            }
        }
    });
    ui.add_space(8.0);
    let now = crate::util::now();
    let preview = Status {
        id: "status-preview".into(),
        sender: app.me.clone().unwrap_or_default(),
        sender_name: None,
        timestamp: now,
        expires_at: now.saturating_add(crate::model::STATUS_TTL_SECS),
        content: Content::text(snapshot.text.clone()),
        thumbnail: None,
        seen: true,
        background_argb: Some(*background),
        font: Some(0),
    };
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width().max(1.0), 150.0), Sense::hover());
    let mut stage_ui = ui.new_child(UiBuilder::new().max_rect(rect));
    stage_ui.set_clip_rect(rect);
    let mut unused = Vec::new();
    stage(
        &mut stage_ui,
        palette,
        locale,
        &preview,
        rect,
        None,
        None,
        &mut unused,
    );
}

/// A clip where a picture would be: its play badge and its file name, in
/// the same box a picture fills. The image loader cannot decode a video.
fn video_placeholder(ui: &egui::Ui, rect: Rect, path: &Path, palette: &Palette) {
    let centre = rect.center() - vec2(0.0, 6.0);
    let radius = (rect.width().min(rect.height()) / 4.0).clamp(8.0, 26.0);
    ui.painter().circle_filled(
        centre,
        radius,
        Color32::from_rgba_unmultiplied(0, 0, 0, 120),
    );
    theme::paint_icon(
        ui,
        Icon::Play,
        Rect::from_center_size(centre, Vec2::splat(radius * 1.1)),
        radius * 1.1,
        Color32::WHITE,
    );
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !name.is_empty() {
        let line = widgets::line(
            ui,
            &name,
            theme::regular(11.0),
            palette.secondary,
            (rect.width() - 12.0).max(1.0),
            1,
        );
        line.paint(
            ui,
            pos2(
                rect.center().x - line.size().x / 2.0,
                rect.bottom() - line.size().y - 5.0,
            ),
            palette.secondary,
        );
    }
}

/// The composer's photo or video half: the picked file's picture (there is
/// no cropper for a status), the choice that fills it, and its caption.
fn compose_media(
    app: &mut App,
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: crate::i18n::Locale,
    snapshot: &StatusDraft,
) {
    let path = snapshot.media_path.clone();
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width().max(1.0), 170.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(10), palette.surface);
    match path.as_deref().filter(|path| path.is_file()) {
        Some(path) if crate::app::Pending::is_picture_file(path) => {
            let size = fit_size(texture_size_for_file(ui, path), rect.size());
            let mut stage_ui = ui.new_child(UiBuilder::new().max_rect(rect));
            stage_ui.set_clip_rect(rect);
            stage_ui.allocate_ui_with_layout(
                rect.size(),
                egui::Layout::centered_and_justified(egui::Direction::TopDown),
                |ui| {
                    ui.add(
                        widgets::file_image(ui, path)
                            .fit_to_exact_size(size)
                            .corner_radius(8.0),
                    );
                },
            );
        }
        Some(path) => video_placeholder(ui, rect, path, palette),
        None => {
            theme::paint_icon(
                ui,
                Icon::Image,
                Rect::from_center_size(rect.center(), Vec2::splat(44.0)),
                44.0,
                palette.dim,
            );
        }
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let pick = if path.is_some() {
            gettext(locale, "Change photo or video")
        } else {
            gettext(locale, "Choose photo or video")
        };
        if theme::soft_button(ui, palette, Some(Icon::Image), &pick, false).clicked() {
            app.actions.push(Action::PickStatusMedia);
        }
        if path.is_some()
            && theme::soft_button(
                ui,
                palette,
                Some(Icon::Trash),
                &gettext(locale, "Remove"),
                false,
            )
            .clicked()
        {
            app.actions.push(Action::ClearStatusMedia);
        }
    });
    ui.add_space(8.0);
    let mut caption = snapshot.caption.clone();
    let format = egui::TextFormat::simple(theme::regular(15.0), palette.text);
    let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, _: f32| {
        crate::bidi::layout_field(ui, buffer.as_str(), &format)
    };
    Frame::new()
        .fill(palette.surface)
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 24.0).max(1.0));
            ui.add(
                egui::TextEdit::singleline(&mut caption)
                    .id(egui::Id::unique("status-compose-caption"))
                    .hint_text(
                        egui::RichText::new(gettext(locale, "Add a caption"))
                            .color(palette.dim)
                            .font(theme::regular(15.0)),
                    )
                    .font(theme::regular(15.0))
                    .text_color(palette.text)
                    .frame(Frame::NONE)
                    .desired_width(ui.available_width().max(1.0))
                    .layouter(&mut layouter),
            );
        });
    if caption != snapshot.caption
        && let Some(draft) = app.account_mut().status_draft.as_mut()
    {
        draft.caption = caption;
    }
}

/// One checklist row in the composer: a contact with its check box. The row
/// and the box both pick; the pick itself is written to the draft.
fn audience_row(app: &mut App, ui: &mut egui::Ui, id: &str, name: &str, picked: bool) -> bool {
    let palette = app.palette;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    theme::reveal_focus(&response);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), picked, name)
    });
    #[cfg(any(test, feature = "demo"))]
    ui.ctx()
        .data_mut(|data| data.insert_temp(audience_row_id(id), rect));
    let mut toggled = false;
    if ui.is_rect_visible(rect) {
        if response.hovered() || picked {
            widgets::dialog_row_highlight(ui, rect, palette.surface_hover);
        }
        let check = Rect::from_center_size(
            pos2(rect.right() - 16.0, rect.center().y),
            Vec2::splat(20.0),
        );
        toggled = super::widgets::round_check(ui, &palette, check, id, picked, true, name);
        let avatar =
            Rect::from_center_size(pos2(rect.left() + 21.0, rect.center().y), Vec2::splat(34.0));
        let picture = app.avatar(id);
        super::widgets::paint_avatar(ui, &palette, avatar, name, id, picture.as_deref());
        let left = rect.left() + 46.0;
        let width = rect.width() - 84.0;
        let line = super::widgets::line(ui, name, theme::medium(14.0), palette.text, width, 1);
        line.paint(
            ui,
            pos2(left, rect.center().y - line.size().y / 2.0),
            palette.text,
        );
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
        || toggled
}

/// Our own live statuses, newest first: each one's thumbnail or ground,
/// its words and stamp, how long it has left, who saw it, and its delete.
fn mine(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let now = crate::util::now();
    surface_header(
        app,
        ui,
        &gettext(locale, "My status"),
        &Action::CloseMyStatus,
    );
    let mut live: Vec<crate::model::MyStatus> = app
        .my_statuses
        .iter()
        .filter(|mine| !mine.status.is_expired(now))
        .cloned()
        .collect();
    live.sort_by(|a, b| {
        b.status
            .timestamp
            .cmp(&a.status.timestamp)
            .then_with(|| b.status.id.cmp(&a.status.id))
    });
    let scroll_height = (ui.available_height() - 44.0).max(80.0);
    egui::ScrollArea::vertical()
        .id_salt("status-mine")
        .max_height(scroll_height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if live.is_empty() {
                theme::paragraph(
                    ui,
                    gettext(locale, "You have no live status updates"),
                    theme::regular(14.0),
                    palette.secondary,
                );
                return;
            }
            for mine in &live {
                let status = &mine.status;
                let summary = crate::markup::plain(&status.summary(), &[]);
                let stamp = crate::util::chat_stamp(locale, status.timestamp);
                let left = expiry_left(locale, status.expires_at, now);
                let deleting = app.status_deleting.as_deref() == Some(status.id.as_str());
                Frame::new()
                    .fill(palette.surface)
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width((ui.available_width() - 20.0).max(1.0));
                        ui.horizontal(|ui| {
                            mine_thumb(ui, &palette, status);
                            ui.add_space(8.0);
                            ui.vertical(|ui| {
                                ui.set_width((ui.available_width() - 76.0).max(1.0));
                                let line = widgets::line(
                                    ui,
                                    &summary,
                                    theme::semibold(13.5),
                                    palette.text,
                                    ui.available_width().max(1.0),
                                    2,
                                );
                                let (spot, _) = ui.allocate_exact_size(line.size(), Sense::hover());
                                line.paint(ui, spot.min, palette.text);
                                theme::text(
                                    ui,
                                    format!("{stamp} · {left}"),
                                    theme::regular(12.0),
                                    palette.secondary,
                                );
                                if !mine.viewers.is_empty() {
                                    ui.horizontal(|ui| {
                                        theme::text(
                                            ui,
                                            gettext(locale, "Seen by {count}").replace(
                                                "{count}",
                                                &mine.viewers.len().to_string(),
                                            ),
                                            theme::regular(12.5),
                                            palette.secondary,
                                        );
                                        if theme::soft_button(
                                            ui,
                                            &palette,
                                            None,
                                            &gettext(locale, "Viewers"),
                                            false,
                                        )
                                        .clicked()
                                        {
                                            app.actions.push(Action::OpenStatusViewers {
                                                id: status.id.clone(),
                                            });
                                        }
                                    });
                                }
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                                let delete = ui
                                    .add_enabled_ui(!deleting, |ui| {
                                        theme::soft_button(
                                            ui,
                                            &palette,
                                            Some(Icon::Trash),
                                            &gettext(locale, "Delete"),
                                            false,
                                        )
                                    })
                                    .inner;
                                #[cfg(any(test, feature = "demo"))]
                                ui.ctx().data_mut(|data| {
                                    data.insert_temp(my_status_delete_id(&status.id), delete.rect)
                                });
                                if !deleting && delete.clicked() {
                                    app.actions.push(Action::AskDeleteStatus {
                                        id: status.id.clone(),
                                    });
                                }
                            });
                        });
                    });
                ui.add_space(6.0);
            }
        });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if theme::pill_button(ui, &palette, &gettext(locale, "Close"), false).clicked() {
            app.actions.push(Action::CloseMyStatus);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let added = theme::pill_button(ui, &palette, &gettext(locale, "New status"), true);
            #[cfg(any(test, feature = "demo"))]
            ui.ctx()
                .data_mut(|data| data.insert_temp(new_status_button_id(), added.rect));
            if added.clicked() {
                app.actions.push(Action::OpenStatusComposer);
            }
        });
    });
}

/// One of our posts' square: its downloaded picture when it has one, its
/// ground with its first letter for text, else the picture placeholder.
fn mine_thumb(ui: &mut egui::Ui, palette: &Palette, status: &Status) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
    let path = status
        .media()
        .and_then(|media| media.path.as_deref())
        .filter(|path| path.is_file());
    if let Some(path) = path.filter(|path| crate::app::Pending::is_picture_file(path)) {
        let size = fit_size(texture_size_for_file(ui, path), rect.size());
        let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(
            egui::Layout::centered_and_justified(egui::Direction::TopDown),
        ));
        child.add(
            widgets::file_image(ui, path)
                .fit_to_exact_size(size)
                .corner_radius(8.0),
        );
        return;
    }
    if let Content::Video { .. } = status.content
        && let Some(path) = status.media().and_then(|media| media.path.as_deref())
    {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), palette.chat);
        video_placeholder(ui, rect, path, palette);
        return;
    }
    let fill = status
        .background_argb
        .map(argb_color)
        .unwrap_or(palette.chat);
    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    if status.media().is_some() {
        let icon = if matches!(status.content, Content::Video { .. }) {
            Icon::Play
        } else {
            Icon::Image
        };
        theme::paint_icon(
            ui,
            icon,
            Rect::from_center_size(rect.center(), Vec2::splat(24.0)),
            24.0,
            palette.dim,
        );
    } else if let Some(letter) = status.summary().chars().next() {
        let ink = status.background_argb.map(ink_on).unwrap_or(palette.text);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            letter.to_string(),
            theme::semibold(22.0),
            ink,
        );
    }
}

/// Who has seen one of our own statuses, oldest view first.
fn viewers(app: &mut App, ui: &mut egui::Ui, id: &str) {
    let palette = app.palette;
    let locale = app.locale;
    surface_header(
        app,
        ui,
        &gettext(locale, "Viewers"),
        &Action::CloseStatusViewers,
    );
    let Some(mine) = app
        .account()
        .my_statuses
        .iter()
        .find(|mine| mine.status.id == id)
        .cloned()
    else {
        app.actions.push(Action::CloseStatusViewers);
        return;
    };
    let scroll_height = (ui.available_height() - 44.0).max(80.0);
    egui::ScrollArea::vertical()
        .id_salt("status-viewers")
        .max_height(scroll_height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if mine.viewers.is_empty() {
                theme::paragraph(
                    ui,
                    gettext(locale, "No viewers yet"),
                    theme::regular(14.0),
                    palette.secondary,
                );
                return;
            }
            for viewer in &mine.viewers {
                let name = app.display_name_or(&viewer.id, None);
                let stamp = crate::util::chat_stamp(locale, viewer.viewed_at);
                let picture = app.avatar(&viewer.id);
                ui.horizontal(|ui| {
                    widgets::avatar(ui, &palette, &name, &viewer.id, 36.0, picture.as_deref());
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        theme::text(ui, &name, theme::medium(14.5), palette.text);
                        theme::text(ui, &stamp, theme::regular(12.0), palette.secondary);
                    });
                });
                ui.add_space(8.0);
            }
        });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if theme::pill_button(ui, &palette, &gettext(locale, "Close"), false).clicked() {
            app.actions.push(Action::CloseStatusViewers);
        }
    });
}

/// Deleting one of our own statuses, asked once in a line.
fn confirm_delete(app: &mut App, ui: &mut egui::Ui, id: &str) {
    let palette = app.palette;
    let locale = app.locale;
    theme::text(
        ui,
        gettext(locale, "Delete this status update?"),
        theme::semibold(16.0),
        palette.text,
    );
    ui.add_space(4.0);
    theme::paragraph(
        ui,
        gettext(locale, "People who received it will no longer see it."),
        theme::regular(13.5),
        palette.secondary,
    );
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let delete = theme::pill_button(ui, &palette, &gettext(locale, "Delete"), true);
            #[cfg(any(test, feature = "demo"))]
            ui.ctx()
                .data_mut(|data| data.insert_temp(confirm_delete_button_id(), delete.rect));
            if delete.clicked() {
                app.actions.push(Action::RevokeStatus { id: id.to_owned() });
                app.actions.push(Action::CancelDeleteStatus);
            }
            if theme::soft_button(ui, &palette, None, &gettext(locale, "Cancel"), false).clicked() {
                app.actions.push(Action::CancelDeleteStatus);
            }
        });
    });
}

/// Draws one status's body inside `rect`: its words, its photo, or its video
/// and poster. A missing attachment offers its download where it would show.
#[allow(clippy::too_many_arguments)]
fn stage(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: crate::i18n::Locale,
    status: &Status,
    rect: Rect,
    progress: Option<u8>,
    video: Option<&crate::video::Status>,
    actions: &mut Vec<Action>,
) {
    match &status.content {
        Content::Text { text, .. } => {
            // A posted background colours the stage and chooses its ink; the
            // font is not drawn, as no face here can be relied on. Without
            // one the stage keeps the chat colour, as it always did.
            let (fill, ink) = match status.background_argb {
                Some(argb) => (argb_color(argb), ink_on(argb)),
                None => (palette.chat, palette.text),
            };
            let width = rect.width() - 32.0;
            let line = widgets::line(ui, text, theme::regular(24.0), ink, width, 14);
            let size = line.size();
            let at = pos2(rect.center().x - size.x / 2.0, rect.top() + 28.0);
            ui.painter().rect_filled(rect, CornerRadius::same(10), fill);
            line.paint(ui, at, ink);
        }
        Content::Image { media, .. } => {
            picture(ui, palette, locale, status, media, rect, progress, actions)
        }
        Content::Video { media, .. } => video_stage(
            ui, palette, locale, status, media, rect, progress, video, actions,
        ),
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn picture(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: crate::i18n::Locale,
    status: &Status,
    media: &Media,
    rect: Rect,
    progress: Option<u8>,
    actions: &mut Vec<Action>,
) {
    if let Some(path) = media.path.as_deref().filter(|path| path.is_file()) {
        let size = fit_size(texture_size_for_file(ui, path), rect.size());
        ui.allocate_ui_with_layout(
            rect.size(),
            egui::Layout::centered_and_justified(egui::Direction::TopDown),
            |ui| {
                ui.add(
                    widgets::file_image(ui, path)
                        .fit_to_exact_size(size)
                        .corner_radius(8.0),
                );
            },
        );
        return;
    }
    if let Some(thumbnail) = status.thumbnail.as_deref() {
        let uri = super::conversation::thumbnail_uri(
            ui.ctx(),
            "status",
            &format!("{}-{}", status.sender, status.id),
            thumbnail,
        );
        let size = fit_size(texture_size_for_size(ui, &uri), rect.size());
        ui.allocate_ui_with_layout(
            rect.size(),
            egui::Layout::centered_and_justified(egui::Direction::TopDown),
            |ui| {
                ui.add(egui::Image::new(uri).fit_to_exact_size(size));
            },
        );
        if let Some(percent) = progress {
            progress_ring(ui, palette, rect, percent);
        }
        download_target(ui, rect, palette, locale, status, media, actions);
        return;
    }
    placeholder(ui, palette, locale, status, media, rect, progress, actions);
}

#[allow(clippy::too_many_arguments)]
fn video_stage(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: crate::i18n::Locale,
    status: &Status,
    media: &Media,
    rect: Rect,
    progress: Option<u8>,
    video: Option<&crate::video::Status>,
    actions: &mut Vec<Action>,
) {
    if let Some(frame) = video.and_then(|status| status.frame.as_ref()) {
        let size = fit_size(frame.size_vec2(), rect.size());
        ui.allocate_ui_with_layout(
            rect.size(),
            egui::Layout::centered_and_justified(egui::Direction::TopDown),
            |ui| {
                ui.add(
                    egui::Image::from_texture(egui::load::SizedTexture::new(
                        frame.id(),
                        frame.size_vec2(),
                    ))
                    .fit_to_exact_size(size)
                    .corner_radius(8.0),
                );
            },
        );
        let playing = video.is_some_and(|status| status.state == crate::video::State::Playing);
        if !playing {
            play_badge(ui, rect);
        }
        let response = ui.interact(rect, ui.scope_id().with("status-video"), Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                ui.is_enabled(),
                gettext(locale, "Play or pause the status video"),
            )
        });
        if response.clicked() {
            actions.push(Action::PlayStatusVideo {
                sender: status.sender.clone(),
                id: status.id.clone(),
            });
        }
        return;
    }
    if let Some(thumbnail) = status.thumbnail.as_deref() {
        let uri = super::conversation::thumbnail_uri(
            ui.ctx(),
            "status",
            &format!("{}-{}", status.sender, status.id),
            thumbnail,
        );
        let size = fit_size(texture_size_for_size(ui, &uri), rect.size());
        ui.allocate_ui_with_layout(
            rect.size(),
            egui::Layout::centered_and_justified(egui::Direction::TopDown),
            |ui| {
                ui.add(egui::Image::new(uri).fit_to_exact_size(size));
            },
        );
    }
    if media.path.as_deref().is_some_and(Path::is_file) {
        play_badge(ui, rect);
        let response = ui.interact(rect, ui.scope_id().with("status-video"), Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                ui.is_enabled(),
                gettext(locale, "Play or pause the status video"),
            )
        });
        if response.clicked() {
            actions.push(Action::PlayStatusVideo {
                sender: status.sender.clone(),
                id: status.id.clone(),
            });
        }
        return;
    }
    placeholder(ui, palette, locale, status, media, rect, progress, actions);
}

#[allow(clippy::too_many_arguments)]
fn placeholder(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: crate::i18n::Locale,
    status: &Status,
    media: &Media,
    rect: Rect,
    progress: Option<u8>,
    actions: &mut Vec<Action>,
) {
    let _ = media;
    theme::paint_icon(
        ui,
        Icon::Image,
        Rect::from_center_size(rect.center(), Vec2::splat(48.0)),
        48.0,
        palette.dim,
    );
    if let Some(percent) = progress {
        progress_ring(ui, palette, rect, percent);
    }
    download_target(ui, rect, palette, locale, status, media, actions);
}

/// A photo or video that is not here yet: its whole stage is the click that
/// asks the worker for it, or retries after a failure.
fn download_target(
    ui: &mut egui::Ui,
    rect: Rect,
    palette: &Palette,
    locale: crate::i18n::Locale,
    status: &Status,
    media: &Media,
    actions: &mut Vec<Action>,
) {
    let failed = matches!(media.state, MediaState::Failed(_));
    let label = if failed {
        gettext(locale, "Click to retry").into_owned()
    } else {
        gettext(locale, "Click to download").into_owned()
    };
    ui.painter().text(
        pos2(rect.center().x, rect.bottom() - 28.0),
        Align2::CENTER_CENTER,
        &label,
        theme::regular(13.0),
        palette.secondary,
    );
    let response = ui.interact(rect, ui.scope_id().with("status-download"), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label));
    if response.clicked() {
        actions.push(Action::DownloadStatus {
            sender: status.sender.clone(),
            id: status.id.clone(),
        });
    }
}

fn play_badge(ui: &mut egui::Ui, rect: Rect) {
    let center = rect.center();
    ui.painter()
        .circle_filled(center, 30.0, Color32::from_rgba_unmultiplied(0, 0, 0, 120));
    theme::paint_icon(
        ui,
        Icon::Play,
        Rect::from_center_size(center, Vec2::splat(26.0)),
        26.0,
        Color32::WHITE,
    );
}

/// A ring around the stage's edge showing how far a download has gone.
fn progress_ring(ui: &egui::Ui, palette: &Palette, rect: Rect, percent: u8) {
    let radius = (rect.width().min(rect.height()) / 2.0 - 14.0).max(12.0);
    let center = rect.center();
    ui.painter()
        .circle_stroke(center, radius, Stroke::new(3.0, palette.outline));
    let fraction = f32::from(percent.min(100)) / 100.0;
    if fraction <= 0.0 {
        return;
    }
    let steps = (fraction * 64.0).ceil() as usize;
    let mut points = Vec::with_capacity(steps + 1);
    for step in 0..=steps {
        let angle = -std::f32::consts::FRAC_PI_2
            + std::f32::consts::TAU * fraction * (step as f32 / steps.max(1) as f32);
        points.push(center + vec2(angle.cos(), angle.sin()) * radius);
    }
    ui.painter()
        .add(egui::Shape::line(points, Stroke::new(3.0, palette.accent)));
}

fn fit_size(size: Vec2, bounds: Vec2) -> Vec2 {
    if size.x <= 0.0 || size.y <= 0.0 {
        return bounds;
    }
    let scale = (bounds.x / size.x).min(bounds.y / size.y).min(4.0);
    (size * scale).min(bounds)
}

fn texture_size_for_file(ui: &egui::Ui, path: &Path) -> Vec2 {
    match widgets::file_image(ui, path).load_for_size(ui.ctx(), Vec2::splat(1024.0)) {
        Ok(egui::load::TexturePoll::Ready { texture }) => texture.size,
        _ => Vec2::splat(256.0),
    }
}

fn texture_size_for_size(ui: &egui::Ui, uri: &str) -> Vec2 {
    match egui::Image::new(uri).load_for_size(ui.ctx(), Vec2::splat(1024.0)) {
        Ok(egui::load::TexturePoll::Ready { texture }) => texture.size,
        _ => Vec2::splat(256.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each offered ground reads in the ink chosen for it, and the black
    /// and white extremes read the way any ground would expect.
    #[test]
    fn stage_ink_follows_the_background_brightness() {
        let dark_on_light = argb_color(0xFF11_1111);
        for argb in BACKGROUNDS {
            let ink = ink_on(argb);
            if argb == 0xFFFF_FFFF || argb == 0xFFF5_9E0B {
                assert_eq!(ink, dark_on_light, "{argb:#010x} takes dark ink");
            } else {
                assert_eq!(ink, Color32::WHITE, "{argb:#010x} takes light ink");
            }
        }
        assert_eq!(ink_on(0xFFFF_FFFF), dark_on_light, "white takes dark ink");
        assert_eq!(ink_on(0xFF00_0000), Color32::WHITE, "black takes light ink");
    }

    #[test]
    fn a_status_expiry_counts_down_in_hours_then_minutes() {
        use crate::i18n::Locale;
        let now = 1_700_000_000;
        assert_eq!(
            expiry_left(Locale::English, now + 5 * 3600 + 30, now),
            "5 hours left"
        );
        assert_eq!(expiry_left(Locale::English, now + 3600, now), "1 hour left");
        assert_eq!(
            expiry_left(Locale::English, now + 3599, now),
            "59 minutes left"
        );
        assert_eq!(expiry_left(Locale::English, now + 60, now), "1 minute left");
        assert_eq!(expiry_left(Locale::English, now - 5, now), "1 minute left");
    }

    #[test]
    fn a_draft_posts_only_with_audience_somebody_and_something_to_post() {
        let draft = StatusDraft {
            text: "hello".into(),
            mode: Some(StatusPrivacyMode::Contacts),
            ..Default::default()
        };
        assert!(can_post(&draft, 1, true));
        assert!(
            !can_post(&draft, 1, false),
            "an unread blocklist posts nothing, as the worker refuses it"
        );
        assert!(!can_post(&draft, 0, true), "nobody seeing it is not a post");
        let mut draft = StatusDraft {
            mode: Some(StatusPrivacyMode::Contacts),
            ..Default::default()
        };
        assert!(!can_post(&draft, 3, true), "empty text posts nothing");
        draft.text = "  ".into();
        assert!(!can_post(&draft, 3, true), "blank text posts nothing");
        draft.text = "hello".into();
        draft.mode = None;
        assert!(!can_post(&draft, 3, true), "no audience chosen");
        draft.mode = Some(StatusPrivacyMode::Unsupported);
        assert!(
            !can_post(&draft, 3, true),
            "an unsupported mode is no audience"
        );
        draft.mode = Some(StatusPrivacyMode::Contacts);
        draft.sending = true;
        assert!(!can_post(&draft, 3, true), "already sending");
        let media = StatusDraft {
            media: true,
            mode: Some(StatusPrivacyMode::Contacts),
            ..Default::default()
        };
        assert!(!can_post(&media, 3, true), "media needs its picked file");
        let media = StatusDraft {
            media_path: Some("photo.jpg".into()),
            ..media
        };
        assert!(can_post(&media, 3, true), "the picked file posts");
    }
}

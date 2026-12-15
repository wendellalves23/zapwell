//! Received status updates: the list column and the full-window viewer.
//!
//! A status is not a chat: its row never marks anything read, its viewer
//! sends no receipt, and both exist only while WhatsApp's 24 hours last.

use std::path::Path;

use egui::{
    Align2, Color32, CornerRadius, Frame, Rect, Sense, Stroke, UiBuilder, Vec2, pos2, vec2,
};

use crate::app::App;
use crate::i18n::{gettext, ngettext};
use crate::model::{Action, Content, Media, MediaState, Status};
use crate::theme::{self, Icon, Palette};

use super::widgets;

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

/// The list column: a row per contact with a live status, newest first.
pub fn list(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let posters = crate::status::posters(&app.statuses, crate::util::now());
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
            let (_, backdrop) = ui.allocate_exact_size(window.size(), Sense::CLICK);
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
                });
            });
            if backdrop.clicked() {
                actions.push(Action::CloseStatus);
            }
        });
    if response.should_close() {
        actions.push(Action::CloseStatus);
    }
    app.actions.append(&mut actions);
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
            let width = rect.width() - 32.0;
            let line = widgets::line(ui, text, theme::regular(24.0), palette.text, width, 14);
            let size = line.size();
            let at = pos2(rect.center().x - size.x / 2.0, rect.top() + 28.0);
            // Text statuses sit on a colour chosen for a readable stage.
            ui.painter()
                .rect_filled(rect, CornerRadius::same(10), palette.chat);
            line.paint(ui, at, palette.text);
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

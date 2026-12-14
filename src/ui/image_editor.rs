//! Crops and turns a staged picture over the whole window, before it is sent.

use egui::{Align, Color32, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2, pos2, vec2};

use super::widgets;
use crate::app::{App, Pending};
use crate::model::{
    Action, CropEdge, PICTURE_STROKE_COLORS, PICTURE_STROKE_WIDTHS, PictureCrop, PictureSource,
    PictureStroke,
};
use crate::theme::{self, Icon};

/// Room left around the cropper, in points.
const MARGIN: f32 = 28.0;
/// Height of the row of controls above and below the picture.
const BAR: f32 = 44.0;
/// Side of a corner or edge handle, in points.
const HANDLE: f32 = 13.0;
/// How far around a handle a drag still counts as gripping it.
const GRIP: f32 = 22.0;
/// The crop's border, in points.
const BORDER: f32 = 2.0;
/// The round button that keeps the crop, like the composer's send button.
const KEEP: f32 = 36.0;
/// Height of the stroke controls' strip, shown above the bottom bar while
/// drawing. The picture's room shrinks by it, so the strip never covers it.
const TOOLBAR: f32 = 40.0;
/// Diameter of a stroke colour swatch.
const SWATCH: f32 = 22.0;
/// Room a width or colour choice keeps around its disc.
const PICK: f32 = 28.0;

/// A change asked for by the controls under the picture. It is recorded while
/// the window is drawn and applied afterwards, so the edit is not consumed
/// from inside the closure that borrows it.
#[derive(Clone, Copy)]
enum Change {
    Reset,
    Turn { clockwise: bool },
    SetDrawing(bool),
    SetColor(u8),
    SetWidth(u8),
    UndoStroke,
    ClearStrokes,
}

/// The cropper's layer.
pub(crate) fn area_id() -> egui::Id {
    egui::Id::unique("picture-editor")
}

/// Where the cropper notes its "Keep this crop" button, which focus enters
/// on when the keys or a screen reader opened it.
pub(crate) fn keep_note_id() -> egui::Id {
    egui::Id::unique("picture-editor-keep")
}

/// Where the cropper notes its "Cancel (Esc)" button rect, for tests.
pub fn cancel_rect_id() -> egui::Id {
    egui::Id::unique("picture-editor-cancel-rect")
}

/// Where the cropper notes its "Keep this crop" button rect, for tests.
pub fn keep_rect_id() -> egui::Id {
    egui::Id::unique("picture-editor-keep-rect")
}

/// Draws the cropper over the whole window and records whatever its controls
/// asked for. The staged picture is left alone until the crop is kept.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut edit) = app.picture_edit.clone() else {
        return;
    };
    let palette = app.palette;
    let locale = app.locale;
    // Captured before the edit is borrowed mutably, so the closure does not
    // need the whole app.
    let source = edit.source.clone();
    let pasted = pasted_texture(app, ctx, &edit);
    let screen = ctx.content_rect();
    let mut actions = Vec::new();
    let mut change = None;
    // It covers the window, so it keeps the keyboard as the viewer does:
    // Tab walks its own controls, never the chat hidden under it. The
    // pointer already met only the cropper.
    ctx.memory_mut(|memory| {
        memory.set_modal_layer(egui::LayerId::new(egui::Order::Foreground, area_id()));
    });
    egui::Area::new(area_id())
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::hover());
            // The window takes the theme's own colour, so the controls on it
            // read in a light theme as in a dark one.
            ui.painter().rect_filled(
                rect,
                crate::window_shape::outer_corners(ctx, rect),
                palette.window,
            );
            let room = rect.shrink(MARGIN);
            let top = Rect::from_min_size(room.min, vec2(room.width(), BAR));
            // The bar's top drags the window where ZapWell draws its own
            // title bar, and its buttons stay clear of the caption
            // buttons drawn over the window's corners, as the image
            // viewer's header does: beside them where they fit, under
            // them where the bar is too narrow for both.
            super::caption_drag(ui, top);
            let caption = super::caption_room(ui.ctx(), top, 120.0);
            let top = Rect::from_min_max(
                pos2(top.left() + caption.left, top.top() + caption.top),
                pos2(top.right() - caption.right, top.bottom() + caption.top),
            );
            let bottom =
                Rect::from_min_size(pos2(room.min.x, room.max.y - BAR), vec2(room.width(), BAR));
            let (wide, tall) = edit.displayed_size();
            // While drawing, the stroke strip takes its room from the
            // picture's, directly above the bottom bar; cropping alone
            // keeps the room it always had.
            let strip = if edit.drawing { TOOLBAR } else { 0.0 };
            let inner = Rect::from_min_max(
                pos2(room.min.x, top.max.y),
                pos2(room.max.x, bottom.min.y - strip),
            );
            let picture = fitted(vec2(wide as f32, tall as f32), inner);
            let scale = picture.width() / wide.max(1) as f32;
            if let Some(id) = texture(ui, &source, pasted.as_ref(), picture.size()) {
                paint_turned(ui, id, picture, edit.turns);
            }
            if edit.drawing {
                // Drawing takes the pointer whole: the crop keeps its shade
                // and border, but its handles step aside, and a drag that
                // runs off the picture hugs its edge instead of stopping.
                // `Sense::DRAG` is not focusable, as with the crop below.
                let response = ui
                    .interact(picture, ui.scope_id().with("draw-inside"), Sense::DRAG)
                    .on_hover_cursor(egui::CursorIcon::Crosshair);
                if response.drag_started() {
                    if let Some(at) = response.interact_pointer_pos() {
                        edit.strokes.push(PictureStroke {
                            color: PICTURE_STROKE_COLORS[edit.stroke_color as usize],
                            width: PICTURE_STROKE_WIDTHS[edit.stroke_width as usize],
                            points: vec![to_normalized(at, picture)],
                        });
                    }
                } else if response.dragged()
                    && let Some(at) = response.interact_pointer_pos()
                    && let Some(last) = edit.strokes.last_mut()
                {
                    let point = to_normalized(at, picture);
                    if (point.0 - last.points.last().map_or(0.0, |start| start.0)).abs() > 0.0005
                        || (point.1 - last.points.last().map_or(0.0, |start| start.1)).abs()
                            > 0.0005
                    {
                        last.points.push(point);
                    }
                }
            } else {
                // The region is kept in the picture's pixels, so a drag is turned
                // into pixels before it is applied.
                let moving = ui.interact(
                    to_screen(edit.crop, picture, scale),
                    ui.scope_id().with("crop-inside"),
                    Sense::DRAG,
                );
                if moving.dragged() {
                    let delta = moving.drag_delta() / scale;
                    edit.crop = edit.crop.drag(
                        CropEdge::Inside,
                        delta.x.round() as i64,
                        delta.y.round() as i64,
                        wide,
                        tall,
                    );
                }
                for (edge, at) in handles(to_screen(edit.crop, picture, scale)) {
                    let grip = Rect::from_center_size(at, Vec2::splat(GRIP));
                    let response = ui
                        .interact(
                            grip,
                            ui.scope_id().with(("crop-edge", edge as u8)),
                            Sense::DRAG,
                        )
                        .on_hover_cursor(cursor(edge));
                    if response.dragged() {
                        let delta = response.drag_delta() / scale;
                        edit.crop = edit.crop.drag(
                            edge,
                            delta.x.round() as i64,
                            delta.y.round() as i64,
                            wide,
                            tall,
                        );
                    }
                }
            }
            shade_outside(
                ui,
                palette,
                picture,
                to_screen(edit.crop, picture, scale),
                !edit.drawing,
            );
            paint_strokes(ui, &edit.strokes, picture);
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(top)
                    .layout(Layout::right_to_left(Align::Center)),
                |ui| {
                    let close = crate::i18n::gettext(locale, "Cancel (Esc)");
                    let cancel = theme::icon_button(
                        ui,
                        Icon::X,
                        18.0,
                        palette.secondary,
                        palette.text,
                        &close,
                    );
                    #[cfg(any(test, feature = "demo"))]
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(cancel_rect_id(), cancel.rect));
                    if cancel.clicked() {
                        actions.push(Action::CancelPictureEdit);
                    }
                    let keep = crate::i18n::gettext(locale, "Keep this crop");
                    let kept = theme::circle_button(
                        ui,
                        Icon::Check,
                        KEEP,
                        palette.accent,
                        palette.accent_hover,
                        palette.on_accent,
                        &keep,
                    );
                    #[cfg(any(test, feature = "demo"))]
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(keep_rect_id(), kept.rect));
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(keep_note_id(), kept.id));
                    if kept.clicked() {
                        actions.push(Action::ApplyPictureEdit);
                    }
                },
            );
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(bottom)
                    .layout(Layout::right_to_left(Align::Center)),
                |ui| {
                    let reset = crate::i18n::gettext(locale, "Reset");
                    if theme::pill_button(ui, &palette, &reset, false).clicked() {
                        change = Some(Change::Reset);
                    }
                    let right = crate::i18n::gettext(locale, "Turn right");
                    if theme::icon_button(
                        ui,
                        Icon::RotateRight,
                        18.0,
                        palette.secondary,
                        palette.text,
                        &right,
                    )
                    .clicked()
                    {
                        change = Some(Change::Turn { clockwise: true });
                    }
                    let left = crate::i18n::gettext(locale, "Turn left");
                    if theme::icon_button(
                        ui,
                        Icon::RotateLeft,
                        18.0,
                        palette.secondary,
                        palette.text,
                        &left,
                    )
                    .clicked()
                    {
                        change = Some(Change::Turn { clockwise: false });
                    }
                    if draw_toggle(ui, &palette, locale, edit.drawing).clicked() {
                        change = Some(Change::SetDrawing(!edit.drawing));
                    }
                },
            );
            if edit.drawing {
                let strip_rect = Rect::from_min_size(
                    pos2(room.min.x, bottom.min.y - TOOLBAR),
                    vec2(room.width(), TOOLBAR),
                );
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(strip_rect)
                        .layout(Layout::right_to_left(Align::Center)),
                    |ui| {
                        let has_strokes = !edit.strokes.is_empty();
                        ui.add_enabled_ui(has_strokes, |ui| {
                            let clear = crate::i18n::gettext(locale, "Clear strokes");
                            if theme::icon_button(
                                ui,
                                Icon::Eraser,
                                18.0,
                                palette.secondary,
                                palette.text,
                                &clear,
                            )
                            .clicked()
                            {
                                change = Some(Change::ClearStrokes);
                            }
                            let undo = crate::i18n::gettext(locale, "Undo stroke");
                            if theme::icon_button(
                                ui,
                                Icon::Undo,
                                18.0,
                                palette.secondary,
                                palette.text,
                                &undo,
                            )
                            .clicked()
                            {
                                change = Some(Change::UndoStroke);
                            }
                        });
                        ui.add_space(8.0);
                        for (index, diameter) in [6.0f32, 12.0, 20.0].iter().enumerate() {
                            let label = crate::i18n::gettext(
                                locale,
                                ["Thin stroke", "Medium stroke", "Thick stroke"][index],
                            );
                            if width_pick(
                                ui,
                                &palette,
                                *diameter,
                                edit.stroke_width as usize == index,
                                &label,
                            )
                            .clicked()
                            {
                                change = Some(Change::SetWidth(index as u8));
                            }
                        }
                        ui.add_space(8.0);
                        for (index, name) in [
                            "White", "Black", "Red", "Orange", "Yellow", "Green", "Blue", "Pink",
                        ]
                        .iter()
                        .enumerate()
                        {
                            let label = crate::i18n::gettext(locale, name);
                            if color_pick(
                                ui,
                                &palette,
                                PICTURE_STROKE_COLORS[index],
                                edit.stroke_color as usize == index,
                                &label,
                            )
                            .clicked()
                            {
                                change = Some(Change::SetColor(index as u8));
                            }
                        }
                    },
                );
            }
        });
    match change {
        Some(Change::Reset) => edit = edit.reset(),
        Some(Change::Turn { clockwise }) => edit = edit.turned(clockwise),
        Some(Change::SetDrawing(drawing)) => edit.drawing = drawing,
        Some(Change::SetColor(color)) => edit.stroke_color = color,
        Some(Change::SetWidth(width)) => edit.stroke_width = width,
        Some(Change::UndoStroke) => {
            edit.strokes.pop();
        }
        Some(Change::ClearStrokes) => edit.strokes.clear(),
        None => {}
    }
    app.picture_edit = Some(edit);
    app.actions.extend(actions);
}

/// The largest rectangle of `shape`'s proportions centred in `room`.
fn fitted(shape: Vec2, room: Rect) -> Rect {
    let scale = (room.width() / shape.x.max(1.0)).min(room.height() / shape.y.max(1.0));
    Rect::from_center_size(room.center(), shape * scale)
}

/// The texture to draw a pasted picture with, built from its buffer when the
/// strip no longer has it. Cropping a pasted picture leaves a file on disk and
/// takes the strip's copy of the pixels with it, so on the second visit the
/// pixels have to come from the buffer the crop was taken from.
fn pasted_texture(
    app: &mut App,
    ctx: &egui::Context,
    edit: &crate::model::PictureEdit,
) -> Option<egui::TextureHandle> {
    if let Some(at) = app.staged_at(edit.target)
        && let Some(Pending::Picture {
            texture: Some(handle),
            ..
        }) = app.pending.get(at).map(|staged| &staged.item)
    {
        return Some(handle.clone());
    }
    let PictureSource::Pasted(rgba) = &edit.source else {
        return None;
    };
    let key = std::sync::Arc::as_ptr(rgba) as usize;
    if let Some((cached, handle)) = &app.picture_texture
        && *cached == key
    {
        return Some(handle.clone());
    }
    let image = pasted_image(rgba, edit.width, edit.height)?;
    let handle = ctx.load_texture(
        format!("edited-picture-{key}"),
        image,
        egui::TextureOptions::LINEAR,
    );
    app.picture_texture = Some((key, handle.clone()));
    Some(handle)
}

/// A pasted buffer as an image to upload, capped the way the strip caps its own
/// copy so a large paste does not meet the GPU's texture limit here.
fn pasted_image(rgba: &[u8], width: u32, height: u32) -> Option<egui::ColorImage> {
    let full = image::RgbaImage::from_raw(width.max(1), height.max(1), rgba.to_vec())?;
    let small = if width > 1024 || height > 1024 {
        let scale = 1024.0 / width.max(height) as f32;
        let (wide, tall) = (
            ((width as f32 * scale) as u32).max(1),
            ((height as f32 * scale) as u32).max(1),
        );
        image::imageops::resize(&full, wide, tall, image::imageops::FilterType::Triangle)
    } else {
        full
    };
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [small.width() as usize, small.height() as usize],
        &small,
    ))
}

/// The picture's texture, once it is ready to draw.
fn texture(
    ui: &mut egui::Ui,
    source: &PictureSource,
    pasted: Option<&egui::TextureHandle>,
    size: Vec2,
) -> Option<egui::TextureId> {
    match source {
        PictureSource::File(path) => {
            let image = widgets::file_image(ui, path);
            match image.load_for_size(ui.ctx(), size) {
                Ok(egui::load::TexturePoll::Ready { texture }) => Some(texture.id),
                _ => None,
            }
        }
        PictureSource::Pasted(_) => pasted.map(egui::TextureHandle::id),
    }
}

/// Which corner of the texture each corner of the picture takes, turned by
/// whole quarter turns clockwise. Read as the picture's own corners, going
/// clockwise from the top left.
fn turned_corners(turns: u8) -> [Pos2; 4] {
    let quarter = usize::from(turns % 4);
    let corners = [
        Pos2::new(0.0, 0.0),
        Pos2::new(1.0, 0.0),
        Pos2::new(1.0, 1.0),
        Pos2::new(0.0, 1.0),
    ];
    [
        corners[(4 - quarter) % 4],
        corners[(5 - quarter) % 4],
        corners[(6 - quarter) % 4],
        corners[(7 - quarter) % 4],
    ]
}

/// Draws the picture into `rect`, turned by whole quarter turns clockwise.
/// The turn is taken out of the texture's own corners, so the pixels are
/// never copied and turning a picture costs nothing.
fn paint_turned(ui: &egui::Ui, texture: egui::TextureId, rect: Rect, turns: u8) {
    let places = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    let mut mesh = egui::epaint::Mesh {
        texture_id: texture,
        ..Default::default()
    };
    for (place, uv) in places.into_iter().zip(turned_corners(turns)) {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: place,
            uv,
            color: Color32::WHITE,
        });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// Where a crop's edges and corners are on screen.
fn handles(crop: Rect) -> [(CropEdge, Pos2); 8] {
    [
        (CropEdge::TopLeft, crop.left_top()),
        (CropEdge::Top, crop.center_top()),
        (CropEdge::TopRight, crop.right_top()),
        (CropEdge::Right, crop.right_center()),
        (CropEdge::BottomRight, crop.right_bottom()),
        (CropEdge::Bottom, crop.center_bottom()),
        (CropEdge::BottomLeft, crop.left_bottom()),
        (CropEdge::Left, crop.left_center()),
    ]
}

/// The crop's place on screen, given where the picture is drawn.
fn to_screen(crop: PictureCrop, picture: Rect, scale: f32) -> Rect {
    Rect::from_min_size(
        picture.min + vec2(crop.x as f32 * scale, crop.y as f32 * scale),
        vec2(crop.width as f32 * scale, crop.height as f32 * scale),
    )
}

/// The cursor that fits the edge being dragged.
fn cursor(edge: CropEdge) -> egui::CursorIcon {
    match edge {
        CropEdge::Left | CropEdge::Right => egui::CursorIcon::ResizeHorizontal,
        CropEdge::Top | CropEdge::Bottom => egui::CursorIcon::ResizeVertical,
        CropEdge::TopLeft | CropEdge::BottomRight => egui::CursorIcon::ResizeNwSe,
        CropEdge::TopRight | CropEdge::BottomLeft => egui::CursorIcon::ResizeNeSw,
        CropEdge::Inside => egui::CursorIcon::Grab,
    }
}

/// The Draw toggle: a pencil in a circle that fills with the accent while
/// drawing, exposed to readers and keyboard users as a checkbox, as the
/// composer's view-once choice is.
fn draw_toggle(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    locale: crate::i18n::Locale,
    drawing: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(KEEP), Sense::click());
    theme::reveal_focus(&response);
    theme::focus_outline(ui, response.id, rect, KEEP / 2.0);
    let label = crate::i18n::gettext(locale, "Draw");
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::CheckBox,
            ui.is_enabled(),
            drawing,
            label.clone(),
        )
    });
    #[cfg(any(test, feature = "demo"))]
    crate::ui::focus::name_button(ui.ctx(), &label, response.id);
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let fill = if drawing {
            if hovered {
                palette.accent_hover
            } else {
                palette.accent
            }
        } else if hovered {
            palette.surface_hover
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().circle_filled(rect.center(), KEEP / 2.0, fill);
        let color = if drawing {
            palette.on_accent
        } else {
            palette.secondary
        };
        theme::paint_icon(ui, Icon::Pencil, rect, 20.0, color);
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label)
}

/// A stroke colour choice: a disc of the colour itself, ringed in the
/// accent while it is the colour the next stroke takes.
fn color_pick(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    color: [u8; 3],
    current: bool,
    label: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(PICK), Sense::click());
    theme::reveal_focus(&response);
    theme::focus_outline(ui, response.id, rect, PICK / 2.0);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            current,
            label.to_owned(),
        )
    });
    #[cfg(any(test, feature = "demo"))]
    crate::ui::focus::name_button(ui.ctx(), label, response.id);
    if ui.is_rect_visible(rect) {
        let centre = rect.center();
        ui.painter().circle_filled(
            centre,
            SWATCH / 2.0,
            Color32::from_rgb(color[0], color[1], color[2]),
        );
        if current {
            ui.painter().rect_stroke(
                Rect::from_center_size(centre, Vec2::splat(SWATCH)),
                SWATCH / 2.0,
                Stroke::new(2.0, palette.accent),
                StrokeKind::Inside,
            );
        }
        if response.hovered() || response.has_focus() {
            ui.painter().rect_stroke(
                Rect::from_center_size(centre, Vec2::splat(SWATCH)),
                SWATCH / 2.0,
                Stroke::new(1.0, palette.secondary.gamma_multiply(0.5)),
                StrokeKind::Inside,
            );
        }
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label.to_owned())
}

/// A stroke width choice: a disc of the width itself, ringed in the accent
/// while it is the width the next stroke takes.
fn width_pick(
    ui: &mut egui::Ui,
    palette: &theme::Palette,
    diameter: f32,
    current: bool,
    label: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(PICK), Sense::click());
    theme::reveal_focus(&response);
    theme::focus_outline(ui, response.id, rect, PICK / 2.0);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            current,
            label.to_owned(),
        )
    });
    #[cfg(any(test, feature = "demo"))]
    crate::ui::focus::name_button(ui.ctx(), label, response.id);
    if ui.is_rect_visible(rect) {
        let centre = rect.center();
        ui.painter()
            .circle_filled(centre, diameter / 2.0, palette.text);
        if current {
            ui.painter().rect_stroke(
                Rect::from_center_size(centre, Vec2::splat(diameter.max(SWATCH))),
                diameter.max(SWATCH) / 2.0,
                Stroke::new(2.0, palette.accent),
                StrokeKind::Inside,
            );
        }
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label.to_owned())
}

/// Draws the strokes over the picture (and over the shade outside the
/// crop, so what will be cut away still shows). A lone point paints its
/// disc; joined points get round joins from the discs at each point.
fn paint_strokes(ui: &egui::Ui, strokes: &[PictureStroke], picture: Rect) {
    let short = picture.width().min(picture.height());
    for stroke in strokes {
        let color = Color32::from_rgb(stroke.color[0], stroke.color[1], stroke.color[2]);
        let width = (stroke.width * short).max(1.0);
        let points: Vec<Pos2> = stroke
            .points
            .iter()
            .map(|point| to_screen_point(*point, picture))
            .collect();
        for pair in points.windows(2) {
            ui.painter()
                .line_segment([pair[0], pair[1]], Stroke::new(width, color));
        }
        for point in &points {
            ui.painter().circle_filled(*point, width / 2.0, color);
        }
    }
}

/// A pointer position on the picture as normalised coordinates, clamped to
/// the picture: a drag runs past its edge and the stroke hugs it instead.
fn to_normalized(at: Pos2, picture: Rect) -> (f32, f32) {
    (
        ((at.x - picture.min.x) / picture.width()).clamp(0.0, 1.0),
        ((at.y - picture.min.y) / picture.height()).clamp(0.0, 1.0),
    )
}

/// A stroke point's place on screen.
fn to_screen_point(point: (f32, f32), picture: Rect) -> Pos2 {
    pos2(
        picture.min.x + point.0 * picture.width(),
        picture.min.y + point.1 * picture.height(),
    )
}

/// Fades what the crop leaves out toward the window, and marks the crop's
/// border in the theme's accent, with its handles unless drawing took them.
fn shade_outside(
    ui: &egui::Ui,
    palette: theme::Palette,
    picture: Rect,
    crop: Rect,
    show_handles: bool,
) {
    let shade = palette.window.gamma_multiply(0.7);
    for outside in [
        Rect::from_min_max(picture.min, pos2(picture.max.x, crop.min.y)),
        Rect::from_min_max(pos2(picture.min.x, crop.max.y), picture.max),
        Rect::from_min_max(
            pos2(picture.min.x, crop.min.y),
            pos2(crop.min.x, crop.max.y),
        ),
        Rect::from_min_max(
            pos2(crop.max.x, crop.min.y),
            pos2(picture.max.x, crop.max.y),
        ),
    ] {
        if outside.is_positive() {
            ui.painter().rect_filled(outside, 0.0, shade);
        }
    }
    ui.painter().rect_stroke(
        crop,
        0.0,
        Stroke::new(BORDER, palette.accent),
        StrokeKind::Inside,
    );
    if !show_handles {
        return;
    }
    for (_, at) in handles(crop) {
        let handle = Rect::from_center_size(at, Vec2::splat(HANDLE));
        ui.painter().rect_filled(handle, 2.0, palette.accent);
        ui.painter().rect_stroke(
            handle,
            2.0,
            Stroke::new(1.0, palette.on_accent),
            StrokeKind::Inside,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_fills_the_room_in_one_direction() {
        let room = Rect::from_min_size(egui::pos2(10.0, 10.0), vec2(1000.0, 500.0));
        let wide = fitted(vec2(1920.0, 1080.0), room);
        assert!((wide.height() - 500.0).abs() < 0.01);
        assert!((wide.width() - 500.0 * 16.0 / 9.0).abs() < 0.01);
        assert_eq!(wide.center(), room.center());
        let tall = fitted(vec2(100.0, 1000.0), room);
        assert!((tall.height() - 500.0).abs() < 0.01 && tall.width() < 60.0);
    }

    #[test]
    fn a_point_round_trips_between_screen_and_normalised() {
        let picture = Rect::from_min_size(pos2(10.0, 20.0), vec2(200.0, 100.0));
        for point in [(0.0, 0.0), (0.25, 0.5), (1.0, 1.0), (0.9, 0.1)] {
            assert_eq!(
                to_normalized(to_screen_point(point, picture), picture),
                point,
                "{point:?} comes back as itself"
            );
        }
        // Past the edges, a point hugs the picture instead of leaving it.
        assert_eq!(to_normalized(pos2(-50.0, 500.0), picture), (0.0, 1.0));
        assert_eq!(to_normalized(pos2(500.0, -50.0), picture), (1.0, 0.0));
    }

    #[test]
    fn a_quarter_turn_clockwise_puts_the_top_left_at_the_top_right() {
        assert_eq!(
            turned_corners(1),
            [
                Pos2::new(0.0, 1.0),
                Pos2::new(0.0, 0.0),
                Pos2::new(1.0, 0.0),
                Pos2::new(1.0, 1.0),
            ]
        );
    }

    #[test]
    fn turning_takes_whole_quarters_and_comes_back_round() {
        assert_eq!(
            turned_corners(0),
            [
                Pos2::new(0.0, 0.0),
                Pos2::new(1.0, 0.0),
                Pos2::new(1.0, 1.0),
                Pos2::new(0.0, 1.0),
            ]
        );
        assert_eq!(turned_corners(4), turned_corners(0));
        assert_eq!(turned_corners(7), turned_corners(3));
        // Half a turn puts each corner where the one across from it was.
        assert_eq!(turned_corners(2)[0], Pos2::new(1.0, 1.0));
        assert_eq!(turned_corners(2)[1], Pos2::new(0.0, 1.0));
    }
}

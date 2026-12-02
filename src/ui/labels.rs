//! Label chips, the label menu, and the label manager.
//!
//! Labels made on this computer never leave it: a name, a colour, and the
//! chats wearing them stay in the local archive. WhatsApp labels are mirrored
//! from the phone's app state; creating one here, or assigning a chat to an
//! imported one, sends the label and its chat assignments through WhatsApp so
//! they appear on the phone and the other linked devices. Message labels are
//! not synced.

use std::borrow::Cow;

use egui::{Color32, CornerRadius, Rect, Sense, Stroke, pos2, vec2};

use crate::app::App;
use crate::archive::{LABEL_LIMIT, NAME_LIMIT, WIRE_LABEL_COLORS, WIRE_LABEL_LIMIT};
use crate::i18n::{Locale, gettext, ngettext, pgettext};
use crate::model::{Action, Chat, Dialog, Label, LabelSyncState};
use crate::theme::{self, Icon, Palette};

use super::focus::{Stop, TabStop};
use super::widgets;

/// Colours offered when a local label is made or edited.
pub const PRESET_COLORS: [&str; 10] = [
    "#3b82f6", "#22c55e", "#eab308", "#f97316", "#ef4444", "#ec4899", "#a855f7", "#14b8a6",
    "#64748b", "#0ea5e9",
];

const ROW_HEIGHT: f32 = 34.0;
const ANNOTATED_ROW_HEIGHT: f32 = 42.0;

/// Stable label-chip id used by interaction tests.
pub fn chip_id(label: &str) -> egui::Id {
    egui::Id::unique(("label-chip", label))
}

/// Stable id for the label chip row, used by interaction tests.
pub fn chip_row_id() -> egui::Id {
    egui::Id::unique("label-chip-row")
}

/// Stable id for the divider between WhatsApp and local label chips.
pub fn chip_divider_id() -> egui::Id {
    egui::Id::unique("label-chip-divider")
}

/// Stable id for the manager's name field.
pub fn name_field_id() -> egui::Id {
    egui::Id::unique("label-name-field")
}

/// Stable id for one row of the manager.
pub fn label_row_id(id: &str) -> egui::Id {
    egui::Id::unique(("label-row", id))
}

/// Stable id for a colour swatch, in the manager and in a row being edited.
pub fn swatch_id(hex: &str) -> egui::Id {
    egui::Id::unique(("label-swatch", hex))
}

/// Stable id for one of the manager's source choices.
pub fn source_button_id(sync: bool) -> egui::Id {
    egui::Id::unique(("label-source", sync))
}

/// Stable id for the manager's create button.
pub fn create_button_id() -> egui::Id {
    egui::Id::unique("label-create")
}

/// Stable id for the manager's "Sync now" button.
pub fn refresh_button_id() -> egui::Id {
    egui::Id::unique("label-refresh")
}

/// Stable id for a row's rename action.
fn edit_button_id(id: &str) -> egui::Id {
    egui::Id::unique(("label-edit", id))
}

/// Stable id for a row's delete action.
fn delete_button_id(id: &str) -> egui::Id {
    egui::Id::unique(("label-delete", id))
}

/// Reads a `#rrggbb` colour, falling back to the theme accent.
pub fn color_of(palette: &Palette, hex: &str) -> Color32 {
    let digits = hex.trim_start_matches('#');
    if digits.len() != 6 {
        return palette.accent;
    }
    let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    match (channel(0), channel(2), channel(4)) {
        (Some(red), Some(green), Some(blue)) => Color32::from_rgb(red, green, blue),
        _ => palette.accent,
    }
}

/// The spoken name of a preset colour, for screen readers.
fn color_name(locale: Locale, hex: &str) -> Cow<'static, str> {
    match hex {
        "#3b82f6" => pgettext(locale, "label colour", "Blue"),
        "#22c55e" => pgettext(locale, "label colour", "Green"),
        "#eab308" => pgettext(locale, "label colour", "Yellow"),
        "#f97316" => pgettext(locale, "label colour", "Orange"),
        "#ef4444" => pgettext(locale, "label colour", "Red"),
        "#ec4899" => pgettext(locale, "label colour", "Pink"),
        "#a855f7" => pgettext(locale, "label colour", "Purple"),
        "#14b8a6" => pgettext(locale, "label colour", "Teal"),
        "#64748b" => pgettext(locale, "label colour", "Grey"),
        "#0ea5e9" => pgettext(locale, "label colour", "Sky blue"),
        "#ff9485" => pgettext(locale, "label colour", "Salmon"),
        "#64c4ff" => pgettext(locale, "label colour", "Light blue"),
        "#ffd429" => pgettext(locale, "label colour", "Yellow"),
        "#dfaef0" => pgettext(locale, "label colour", "Lilac"),
        "#99b6c1" => pgettext(locale, "label colour", "Blue grey"),
        "#55ccb3" => pgettext(locale, "label colour", "Mint"),
        "#ff9dff" => pgettext(locale, "label colour", "Pink"),
        "#d3a91d" => pgettext(locale, "label colour", "Gold"),
        "#6d7cce" => pgettext(locale, "label colour", "Indigo"),
        "#d7e752" => pgettext(locale, "label colour", "Lime"),
        "#00d0e2" => pgettext(locale, "label colour", "Cyan"),
        "#ffc5c7" => pgettext(locale, "label colour", "Rose"),
        "#93ceac" => pgettext(locale, "label colour", "Sage"),
        "#f74848" => pgettext(locale, "label colour", "Red"),
        "#00a0f2" => pgettext(locale, "label colour", "Azure"),
        "#83e422" => pgettext(locale, "label colour", "Bright green"),
        "#ffaf04" => pgettext(locale, "label colour", "Amber"),
        "#b5ebff" => pgettext(locale, "label colour", "Sky"),
        "#9ba6ff" => pgettext(locale, "label colour", "Periwinkle"),
        "#9368cf" => pgettext(locale, "label colour", "Violet"),
        _ => pgettext(locale, "label colour", "Colour"),
    }
}

/// The palette the create row offers for the chosen source.
fn palette_for(sync: bool) -> &'static [&'static str] {
    if sync {
        &WIRE_LABEL_COLORS
    } else {
        &PRESET_COLORS
    }
}

/// The label the chip rows show as chosen. Chips read as unchosen in the
/// archive and the locked folder, which the label filter does not reach.
fn active_label(app: &App) -> Option<String> {
    if app.show_archived || app.locked_folder_open() {
        return None;
    }
    app.label_filter.clone()
}

/// A row of label chips under the built-in ones, once there is a label.
///
/// The row has no All chip of its own: a label is one more choice beside the
/// built-in chips, so picking it lets go of them, picking one of them lets go
/// of it, and All above shows every chat again.
pub fn chip_row(app: &mut App, ui: &mut egui::Ui, palette: &Palette) {
    // The row appears with the labels, not before them.
    if app.labels.is_empty() {
        return;
    }
    ui.add_space(2.0);
    let row = widgets::chip_scroll_row(ui, "label-chips", |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 6.0);
            label_chips(app, ui, palette);
            ui.add_space(4.0);
        });
    });
    let hidden = row.content_size.x - row.state.clamped_offset().x - row.inner_rect.width();
    if hidden > 0.5 {
        widgets::fade_right(ui, row.inner_rect, super::chats::CHIP_FADE, palette.panel);
    }
    ui.ctx()
        .data_mut(|data| data.insert_temp(chip_row_id(), row.inner_rect));
}

fn label_chips(app: &mut App, ui: &mut egui::Ui, palette: &Palette) {
    let active = active_label(app);
    let rows: Vec<(String, String, usize, Color32, bool)> = app
        .labels
        .iter()
        .map(|label| {
            (
                label.id.clone(),
                label.name.clone(),
                app.label_unread(&label.id),
                color_of(palette, &label.color_hex),
                label.is_whatsapp(),
            )
        })
        .collect();
    let (wire, local): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|(_, _, _, _, is_wire)| *is_wire);
    let both = !wire.is_empty() && !local.is_empty();
    let mut pick: Option<Option<String>> = None;
    let mut index = 0;
    let mut chip = |ui: &mut egui::Ui, row: (String, String, usize, Color32, bool), index| {
        let (id, name, count, color, _) = row;
        let selected = active.as_deref() == Some(id.as_str());
        let response = widgets::dotted_chip(ui, palette, Some(color), &name, count, selected)
            .tab_stop(Stop::Label(u8::try_from(index).unwrap_or(u8::MAX)));
        ui.ctx()
            .data_mut(|data| data.insert_temp(chip_id(&id), response.rect));
        if response.clicked() {
            // A second click on the active chip returns to every chat, the
            // way the other chips behave.
            pick = Some((!selected).then_some(id));
        }
    };
    for row in wire {
        chip(ui, row, index);
        index += 1;
    }
    if both {
        label_chip_divider(ui, palette);
    } else {
        ui.ctx()
            .data_mut(|data| data.remove::<Rect>(chip_divider_id()));
    }
    for row in local {
        chip(ui, row, index);
        index += 1;
    }
    let locale = app.locale;
    if theme::icon_button(
        ui,
        Icon::Plus,
        15.0,
        palette.secondary,
        palette.text,
        &gettext(locale, "Manage labels"),
    )
    .tab_stop(Stop::ManageLabels)
    .clicked()
    {
        app.actions.push(Action::ShowDialog(Dialog::Labels));
    }
    if let Some(label) = pick {
        app.actions.push(Action::SelectLabel(label));
    }
}

/// The line between the phone's labels and this computer's own.
fn label_chip_divider(ui: &mut egui::Ui, palette: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, 18.0), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        Stroke::new(1.0, palette.outline),
    );
    ui.ctx()
        .data_mut(|data| data.insert_temp(chip_divider_id(), rect));
}

/// The labels a chat wears, as a submenu of the chat's context menu.
pub fn chat_menu(app: &mut App, ui: &mut egui::Ui, chat: &Chat, palette: &Palette) {
    let locale = app.locale;
    let manage = gettext(locale, "Manage labels…");
    // Owned, since the rows below change `app`. The phone's labels come first
    // in its order, then this computer's own in creation order.
    let labels: Vec<(String, String, bool, bool)> = app
        .labels
        .iter()
        .map(|label| {
            (
                label.id.clone(),
                label.name.clone(),
                app.chat_wears(chat, &label.id),
                label.is_whatsapp(),
            )
        })
        .collect();
    let names: Vec<&str> = labels
        .iter()
        .map(|(_, name, _, _)| name.as_str())
        .chain([manage.as_ref()])
        .collect();
    widgets::submenu(
        ui,
        palette,
        Icon::Tag,
        &gettext(locale, "Labels"),
        &names,
        |ui| {
            let wire = labels.iter().filter(|(_, _, _, wire)| *wire);
            let local = labels.iter().filter(|(_, _, _, wire)| !*wire);
            let both = labels.iter().any(|(_, _, _, wire)| *wire)
                && labels.iter().any(|(_, _, _, wire)| !*wire);
            for (id, name, worn, _) in wire {
                add_chat_label(app, ui, chat, palette, id, name, *worn);
            }
            if both {
                widgets::menu_separator(ui, palette);
            }
            for (id, name, worn, _) in local {
                add_chat_label(app, ui, chat, palette, id, name, *worn);
            }
            if !labels.is_empty() {
                widgets::menu_separator(ui, palette);
            }
            if widgets::menu_item(ui, palette, Some(Icon::Pencil), &manage) {
                app.actions.push(Action::ShowDialog(Dialog::Labels));
            }
        },
    );
}

/// One chat label row: its check mark follows the chat, and so does its
/// accessible checked state.
fn add_chat_label(
    app: &mut App,
    ui: &mut egui::Ui,
    chat: &Chat,
    palette: &Palette,
    id: &str,
    name: &str,
    worn: bool,
) {
    let icon = worn.then_some(Icon::Check);
    let response = widgets::menu_item_response(ui, palette, icon, name, true);
    if !response.clicked() {
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), worn, name)
        });
    }
    if response.clicked() {
        let mut next: Vec<String> = chat.labels.clone();
        if worn {
            next.retain(|label| label != id);
        } else {
            next.push(id.to_owned());
        }
        app.actions.push(Action::SetChatLabels {
            chat: chat.id.clone(),
            labels: next,
        });
    }
}

/// The manager: create, rename, recolour and delete labels.
pub fn manager(app: &mut App, ui: &mut egui::Ui, palette: &Palette) {
    let locale = app.locale;
    ui.horizontal(|ui| {
        theme::text(
            ui,
            gettext(locale, "Labels"),
            theme::bold(18.0),
            palette.text,
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::icon_button(
                ui,
                Icon::X,
                16.0,
                palette.secondary,
                palette.text,
                &gettext(locale, "Close"),
            )
            .clicked()
            {
                app.actions.push(Action::CloseDialog);
            }
        });
    });
    theme::paragraph(
        ui,
        gettext(
            locale,
            "Labels on this computer stay on this computer. They never reach your phone, WhatsApp, or anyone you chat with.",
        ),
        theme::regular(12.5),
        palette.dim,
    );
    theme::paragraph(
        ui,
        gettext(
            locale,
            "WhatsApp labels are part of your WhatsApp account. ZapWell mirrors the labels your phone already has. Creating one here, or adding a chat to one, sends its name, colour, order and chat assignments through WhatsApp app state.",
        ),
        theme::regular(12.5),
        palette.dim,
    );
    ui.add_space(10.0);
    status_line(app, ui, palette);
    ui.add_space(8.0);
    create_area(app, ui, palette);
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(6.0);
    label_sections(app, ui, palette);
}

/// How far the phone's labels have been verified, and a way to ask again.
fn status_line(app: &mut App, ui: &mut egui::Ui, palette: &Palette) {
    let locale = app.locale;
    let (status, color) = match app.label_sync {
        LabelSyncState::Unknown => (
            gettext(locale, "WhatsApp labels have not been checked yet."),
            palette.dim,
        ),
        LabelSyncState::Checking => (
            gettext(locale, "Checking WhatsApp labels…"),
            palette.secondary,
        ),
        LabelSyncState::Partial => (
            gettext(
                locale,
                "Some WhatsApp labels are loaded. ZapWell keeps checking for the rest.",
            ),
            palette.warning,
        ),
        LabelSyncState::Synced => (
            gettext(locale, "WhatsApp labels are up to date."),
            palette.accent,
        ),
        LabelSyncState::Unavailable => (
            gettext(
                locale,
                "WhatsApp labels could not be checked. ZapWell keeps what it has and tries again while connected.",
            ),
            palette.danger,
        ),
    };
    theme::paragraph(ui, status, theme::regular(12.5), color);
    if app.is_connected() {
        let response = theme::soft_button(
            ui,
            palette,
            Some(Icon::Refresh),
            &gettext(locale, "Sync now"),
            false,
        );
        ui.ctx()
            .data_mut(|data| data.insert_temp(refresh_button_id(), response.rect));
        if response.clicked() {
            app.actions.push(Action::RefreshLabels);
        }
    }
}

/// The source choice, the consent it needs, and the new label's name and
/// colour.
fn create_area(app: &mut App, ui: &mut egui::Ui, palette: &Palette) {
    let locale = app.locale;
    ui.horizontal(|ui| {
        source_choice(app, ui, palette, false);
        source_choice(app, ui, palette, true);
    });
    if app.label_create_sync {
        theme::paragraph(
            ui,
            gettext(
                locale,
                "Creating a WhatsApp label adds it to your WhatsApp account. The label and its chat assignments appear on your phone and other linked devices.",
            ),
            theme::regular(12.5),
            palette.warning,
        );
    }
    let used = app
        .labels
        .iter()
        .filter(|label| label.is_whatsapp() == app.label_create_sync)
        .count();
    let limit = if app.label_create_sync {
        WIRE_LABEL_LIMIT
    } else {
        LABEL_LIMIT
    };
    if used >= limit {
        let message = if app.label_create_sync {
            gettext(
                locale,
                "You have {limit} WhatsApp labels, the most WhatsApp keeps.",
            )
        } else {
            gettext(
                locale,
                "You have {limit} labels on this computer, the most ZapWell keeps.",
            )
        }
        .replace("{limit}", &limit.to_string());
        theme::paragraph(ui, message, theme::regular(12.5), palette.warning);
        return;
    }
    if app.label_create_sync && (app.label_sync != LabelSyncState::Synced || !app.is_connected()) {
        theme::paragraph(
            ui,
            gettext(
                locale,
                "WhatsApp labels are not ready yet. Try again once they finish syncing.",
            ),
            theme::regular(12.5),
            palette.warning,
        );
        return;
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let field = ui.add(
            egui::TextEdit::singleline(&mut app.label_name)
                .id(name_field_id())
                .hint_text(gettext(locale, "New label"))
                .char_limit(NAME_LIMIT)
                .desired_width(190.0)
                .font(theme::regular(14.0)),
        );
        if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
            create(app);
        }
        if !app.label_name.trim().is_empty() {
            let response = theme::soft_button(
                ui,
                palette,
                Some(Icon::Plus),
                &gettext(locale, "Create"),
                false,
            );
            ui.ctx()
                .data_mut(|data| data.insert_temp(create_button_id(), response.rect));
            if response.clicked() {
                create(app);
            }
        }
    });
    swatches(app, ui, palette);
}

fn source_choice(app: &mut App, ui: &mut egui::Ui, palette: &Palette, sync: bool) {
    let locale = app.locale;
    let selected = app.label_create_sync == sync;
    let (label, icon) = if sync {
        (gettext(locale, "WhatsApp"), Icon::Smartphone)
    } else {
        (gettext(locale, "On this computer"), Icon::Monitor)
    };
    let response = theme::soft_button(ui, palette, Some(icon), &label, selected);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::RadioButton,
            ui.is_enabled(),
            selected,
            label.as_ref(),
        )
    });
    ui.ctx()
        .data_mut(|data| data.insert_temp(source_button_id(sync), response.rect));
    if response.clicked() {
        set_source(app, sync);
    }
}

/// Chooses the source and keeps the colour inside its palette.
fn set_source(app: &mut App, sync: bool) {
    if app.label_create_sync == sync {
        return;
    }
    app.label_create_sync = sync;
    let colors = palette_for(sync);
    if !colors
        .iter()
        .any(|hex| app.label_color.eq_ignore_ascii_case(hex))
    {
        app.label_color = colors[0].to_owned();
    }
}

/// The two groups of labels, in a bounded scroll area.
fn label_sections(app: &mut App, ui: &mut egui::Ui, palette: &Palette) {
    let labels = app.labels.clone();
    let wire: Vec<Label> = labels.into_iter().filter(Label::is_whatsapp).collect();
    let local: Vec<Label> = app
        .labels
        .iter()
        .filter(|label| !label.is_whatsapp())
        .cloned()
        .collect();
    let max_height = (ui.ctx().content_rect().height() * 0.42).clamp(160.0, 340.0);
    egui::ScrollArea::vertical()
        .id_salt("label-manager-scroll")
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            label_section(app, ui, palette, &wire, true);
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            label_section(app, ui, palette, &local, false);
        });
}

fn label_section(
    app: &mut App,
    ui: &mut egui::Ui,
    palette: &Palette,
    labels: &[Label],
    sync: bool,
) {
    let locale = app.locale;
    let (title, icon, limit, empty) = if sync {
        (
            gettext(locale, "WhatsApp"),
            Icon::Smartphone,
            WIRE_LABEL_LIMIT,
            gettext(
                locale,
                "No WhatsApp labels yet. Create one above to add it to your WhatsApp account.",
            ),
        )
    } else {
        (
            gettext(locale, "On this computer"),
            Icon::Monitor,
            LABEL_LIMIT,
            gettext(
                locale,
                "No labels on this computer yet. Create one above, then add chats to it from their right-click menu.",
            ),
        )
    };
    ui.horizontal(|ui| {
        theme::icon(ui, icon, 15.0, palette.secondary);
        theme::text(ui, title, theme::semibold(13.5), palette.text);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            theme::text(
                ui,
                format!("{}/{}", labels.len(), limit),
                theme::regular(12.0),
                palette.dim,
            );
        });
    });
    if labels.is_empty() {
        theme::paragraph(ui, empty, theme::regular(12.5), palette.dim);
        return;
    }
    for label in labels {
        let note = wire_note(locale, label, now_ms());
        label_row(app, ui, palette, label, note.as_ref());
    }
}

/// What the phone says about a label, shown under its name.
struct WireNote {
    text: String,
    muted: bool,
}

fn wire_note(locale: Locale, label: &Label, now_ms: i64) -> Option<WireNote> {
    let wire = label.wire.as_ref()?;
    let mut notes = Vec::new();
    let muted = wire.muted_until_ms.is_some_and(|until| until > now_ms);
    if !wire.active {
        notes.push(gettext(locale, "Turned off on your phone").into_owned());
    }
    if muted {
        notes.push(gettext(locale, "Muted on your phone").into_owned());
    }
    if wire.immutable {
        notes.push(gettext(locale, "Managed by WhatsApp").into_owned());
    }
    (!notes.is_empty()).then(|| WireNote {
        text: notes.join(" · "),
        muted,
    })
}

fn label_row(
    app: &mut App,
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &Label,
    note: Option<&WireNote>,
) {
    let locale = app.locale;
    let height = if note.is_some() {
        ANNOTATED_ROW_HEIGHT
    } else {
        ROW_HEIGHT
    };
    let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.ctx()
        .data_mut(|data| data.insert_temp(label_row_id(&label.id), rect));
    let editing = app
        .label_editing
        .as_ref()
        .is_some_and(|(id, _)| id == &label.id);
    if editing {
        let mut draft = app.label_editing.take().expect("editing a label");
        let mut field = egui::TextEdit::singleline(&mut draft.1)
            .id(rename_field_id(&label.id))
            .font(theme::regular(13.5));
        if !label.is_whatsapp() {
            field = field.char_limit(NAME_LIMIT);
        }
        let field = ui.put(
            Rect::from_min_size(rect.left_center() + vec2(0.0, -12.0), vec2(180.0, 24.0)),
            field,
        );
        let swatch_rect =
            Rect::from_min_size(rect.left_center() + vec2(190.0, -9.0), vec2(18.0, 18.0));
        let swatch = ui.interact(swatch_rect, swatch_id(&label.id), Sense::click());
        swatch.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, gettext(locale, "Next colour"))
        });
        ui.painter().rect_filled(
            swatch_rect,
            CornerRadius::same(4),
            color_of(palette, &label.color_hex),
        );
        let typed = draft.1.trim().to_owned();
        let name = if typed.is_empty() {
            label.name.clone()
        } else {
            typed
        };
        if swatch.clicked() {
            // A new colour keeps the row open, with what is typed so far.
            app.actions.push(Action::UpdateLabel {
                id: label.id.clone(),
                name,
                color_hex: next_color(&label.color_hex, palette_for(label.is_whatsapp())),
            });
            app.label_editing = Some(draft);
        } else if field.lost_focus() {
            // Enter saves; Escape or a click elsewhere keeps the old name.
            if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                app.actions.push(Action::UpdateLabel {
                    id: label.id.clone(),
                    name,
                    color_hex: label.color_hex.clone(),
                });
            }
        } else {
            app.label_editing = Some(draft);
        }
        return;
    }
    let count = app
        .chats
        .iter()
        .filter(|chat| app.chat_wears(chat, &label.id))
        .count();
    let worn =
        ngettext(locale, "{} chat", "{} chats", count as u32).replace("{}", &count.to_string());
    let worn_width = ui
        .painter()
        .layout_no_wrap(worn.clone(), theme::regular(12.0), palette.dim)
        .size()
        .x;
    let worn_left = rect.right() - 62.0 - worn_width;
    let text_top = if note.is_some() {
        rect.top() + 5.0
    } else {
        rect.center().y - 8.0
    };
    let name_width = (worn_left - rect.left() - 24.0 - 8.0).max(40.0);
    let mut spoken = format!("{}, {worn}", label.name);
    if let Some(note) = note {
        spoken.push_str(", ");
        spoken.push_str(&note.text);
    }
    row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, spoken.as_str()));
    let swatch_rect = Rect::from_min_size(rect.left_center() + vec2(0.0, -7.0), vec2(14.0, 14.0));
    ui.painter().rect_filled(
        swatch_rect,
        CornerRadius::same(4),
        color_of(palette, &label.color_hex),
    );
    let name = widgets::line(
        ui,
        &label.name,
        theme::medium(13.5),
        palette.text,
        name_width,
        1,
    );
    name.paint(ui, pos2(rect.left() + 24.0, text_top), palette.text);
    let worn_line = widgets::line(ui, &worn, theme::regular(12.0), palette.dim, worn_width, 1);
    worn_line.paint(ui, pos2(worn_left, text_top + 1.0), palette.dim);
    if let Some(note) = note {
        let note_left = if note.muted {
            theme::paint_icon(
                ui,
                Icon::BellOff,
                Rect::from_min_size(
                    pos2(rect.left() + 22.0, rect.top() + 24.0),
                    vec2(12.0, 12.0),
                ),
                12.0,
                palette.dim,
            );
            rect.left() + 38.0
        } else {
            rect.left() + 24.0
        };
        let note_width = (worn_left - note_left - 6.0).max(40.0);
        let note_line = widgets::line(
            ui,
            &note.text,
            theme::regular(11.5),
            palette.dim,
            note_width,
            1,
        );
        note_line.paint(ui, pos2(note_left, rect.top() + 23.0), palette.dim);
    }
    let sync_ready = app.label_sync == LabelSyncState::Synced;
    let immutable = label.wire.as_ref().is_some_and(|wire| wire.immutable);
    let editable = !label.is_whatsapp() || (sync_ready && !immutable);
    let reason = if label.is_whatsapp() && !sync_ready {
        Some(gettext(
            locale,
            "available once WhatsApp labels finish syncing",
        ))
    } else if immutable {
        Some(gettext(locale, "managed by WhatsApp"))
    } else {
        None
    };
    let edit_rect = Rect::from_min_size(rect.right_center() + vec2(-54.0, -11.0), vec2(24.0, 22.0));
    let delete_rect =
        Rect::from_min_size(rect.right_center() + vec2(-28.0, -11.0), vec2(24.0, 22.0));
    let edit = ui.interact(edit_rect, edit_button_id(&label.id), Sense::click());
    let rename = gettext(locale, "Rename or recolour");
    let edit_accessible = match &reason {
        Some(reason) => format!("{rename}. {reason}"),
        None => rename.to_string(),
    };
    edit.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, editable, edit_accessible.as_str())
    });
    theme::reveal_focus(&edit);
    theme::paint_icon(
        ui,
        Icon::Pencil,
        edit_rect,
        14.0,
        if !editable {
            palette.dim
        } else if edit.hovered() {
            palette.text
        } else {
            palette.secondary
        },
    );
    if edit.clicked() && editable {
        app.label_editing = Some((label.id.clone(), label.name.clone()));
        ui.memory_mut(|memory| memory.request_focus(rename_field_id(&label.id)));
    }
    match &reason {
        Some(reason) => {
            edit.on_hover_text(reason.as_ref());
        }
        None => {
            edit.on_hover_text(rename.as_ref());
        }
    }
    let trash = ui.interact(delete_rect, delete_button_id(&label.id), Sense::click());
    let remove = gettext(locale, "Delete this label. Its chats keep their messages.");
    let remove_accessible = match &reason {
        Some(reason) => format!("{remove}. {reason}"),
        None => remove.to_string(),
    };
    trash.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, editable, remove_accessible.as_str())
    });
    theme::reveal_focus(&trash);
    theme::paint_icon(
        ui,
        Icon::Trash,
        delete_rect,
        14.0,
        if !editable {
            palette.dim
        } else if trash.hovered() {
            palette.danger
        } else {
            palette.secondary
        },
    );
    if trash.clicked() && editable {
        app.actions.push(Action::DeleteLabel(label.id.clone()));
    }
    match &reason {
        Some(reason) => {
            trash.on_hover_text(reason.as_ref());
        }
        None => {
            trash.on_hover_text(remove.as_ref());
        }
    }
}

fn now_ms() -> i64 {
    crate::util::now().saturating_mul(1000)
}

/// Stable id for the field that renames one label.
fn rename_field_id(id: &str) -> egui::Id {
    egui::Id::unique(("label-rename", id))
}

/// Sends the label the create row describes.
fn create(app: &mut App) {
    let name = app.label_name.trim().to_owned();
    if name.is_empty() {
        return;
    }
    let color_hex = app.label_color.clone();
    app.actions.push(Action::CreateLabel {
        name,
        color_hex,
        sync: app.label_create_sync,
    });
}

/// The next preset colour after this one, so a click always changes something.
fn next_color(hex: &str, colors: &[&str]) -> String {
    match colors
        .iter()
        .position(|preset| preset.eq_ignore_ascii_case(hex))
    {
        Some(at) => colors[(at + 1) % colors.len()].to_owned(),
        // A colour that is not in the palette steps onto the first one.
        None => colors[0].to_owned(),
    }
}

fn swatches(app: &mut App, ui: &mut egui::Ui, palette: &Palette) {
    let locale = app.locale;
    let colors = palette_for(app.label_create_sync);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
        for hex in colors {
            let selected = app.label_color.eq_ignore_ascii_case(hex);
            let (rect, response) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::RadioButton,
                    true,
                    selected,
                    color_name(locale, hex),
                )
            });
            theme::reveal_focus(&response);
            ui.ctx()
                .data_mut(|data| data.insert_temp(swatch_id(hex), rect));
            ui.painter()
                .rect_filled(rect, CornerRadius::same(4), color_of(palette, hex));
            if selected || response.has_focus() {
                ui.painter().rect_stroke(
                    rect.expand(1.5),
                    CornerRadius::same(5),
                    Stroke::new(1.5, palette.text),
                    egui::StrokeKind::Outside,
                );
            }
            if response.clicked() {
                app.label_color = (*hex).to_owned();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::backend::LinkStatus;
    use crate::model::WIRE_LABEL_PREFIX;
    use crate::paths::AppDirs;
    use crate::settings::Settings;

    fn label(id: &str, name: &str) -> Label {
        Label {
            id: id.to_owned(),
            name: name.to_owned(),
            color_hex: "#22c55e".to_owned(),
            created_at: 1,
            wire: None,
        }
    }

    fn wire_label(
        wire_id: &str,
        name: &str,
        active: bool,
        immutable: bool,
        muted_until_ms: Option<i64>,
    ) -> Label {
        Label {
            id: format!("{WIRE_LABEL_PREFIX}{wire_id}"),
            name: name.to_owned(),
            color_hex: WIRE_LABEL_COLORS[1].to_owned(),
            created_at: 1,
            wire: Some(crate::model::WireLabel {
                wire_id: wire_id.to_owned(),
                color_index: Some(1),
                order_index: Some(0),
                active,
                immutable,
                muted_until_ms,
            }),
        }
    }

    fn headless() -> (App, tempfile::TempDir) {
        let directory = tempfile::tempdir().unwrap();
        let (mut app, _events) =
            App::headless(AppDirs::under(directory.path()), Settings::default());
        app.locale = Locale::English;
        (app, directory)
    }

    /// Draws the label chips once, so their rects are recorded.
    fn draw(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(420.0, 240.0))),
            events,
            ..Default::default()
        };
        let palette = app.palette;
        let mut output = ctx.run_ui(input, |ui| {
            chip_row(app, ui, &palette);
        });
        output.textures_delta.clear();
    }

    fn manager_frame(
        app: &mut App,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> Vec<egui::epaint::ClippedShape> {
        let palette = app.palette;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            ui.set_width(416.0);
            manager(app, ui, &palette);
        });
        output.textures_delta.clear();
        output.shapes
    }

    /// Every text the manager painted.
    fn manager_texts(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<String> {
        fn visit(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| visit(shape, out)),
                _ => {}
            }
        }
        let shapes = manager_frame(app, ctx, events);
        let mut out = Vec::new();
        for clipped in shapes {
            visit(&clipped.shape, &mut out);
        }
        out
    }

    fn click(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    }

    fn node_text(node: &egui::accesskit::Node) -> Option<&str> {
        node.label().or_else(|| node.value())
    }

    /// Clicks one of a row's action icons after the row has been drawn.
    fn click_row_action(app: &mut App, ctx: &egui::Context, id: &str, edit: bool) {
        manager_frame(app, ctx, Vec::new());
        let button = if edit {
            edit_button_id(id)
        } else {
            delete_button_id(id)
        };
        let pos = ctx
            .read_response(button)
            .unwrap_or_else(|| panic!("no action for {id}"))
            .rect
            .center();
        manager_frame(app, ctx, click(pos));
    }

    #[test]
    fn a_label_chip_picks_its_label_and_a_second_click_shows_all() {
        let (mut app, _directory) = headless();
        app.labels = vec![label("label-1", "Work")];
        let ctx = egui::Context::default();
        app.attach(&ctx);
        draw(&mut app, &ctx, Vec::new());
        let rect = ctx
            .data(|data| data.get_temp::<Rect>(chip_id("label-1")))
            .expect("the label chip is drawn");
        let pos = rect.center();
        draw(&mut app, &ctx, click(pos));
        assert!(
            app.actions
                .contains(&Action::SelectLabel(Some("label-1".into()))),
            "a click picks the label"
        );
        app.actions.clear();
        app.label_filter = Some("label-1".into());
        draw(&mut app, &ctx, Vec::new());
        draw(&mut app, &ctx, click(pos));
        assert!(
            app.actions.contains(&Action::SelectLabel(None)),
            "a second click on the active chip shows every chat"
        );
    }

    #[test]
    fn the_label_row_appears_with_the_first_label() {
        let (mut app, _directory) = headless();
        let ctx = egui::Context::default();
        app.attach(&ctx);
        draw(&mut app, &ctx, Vec::new());
        let drawn = |ctx: &egui::Context, id| ctx.data(|data| data.get_temp::<Rect>(id)).is_some();
        assert!(
            !drawn(&ctx, chip_row_id()),
            "no label row before there is a label"
        );
        app.labels = vec![label("label-1", "Work")];
        draw(&mut app, &ctx, Vec::new());
        assert!(drawn(&ctx, chip_row_id()), "the row appears with a label");
        assert!(
            drawn(&ctx, chip_id("label-1")),
            "each label gets its own chip"
        );
    }

    #[test]
    fn whatsapp_chips_come_first_behind_a_divider() {
        let (mut app, _directory) = headless();
        // Deliberately the wrong order: the row orders the two kinds itself.
        app.labels = vec![
            label("label-1", "Work"),
            wire_label("1", "Clients", true, false, None),
        ];
        let ctx = egui::Context::default();
        app.attach(&ctx);
        draw(&mut app, &ctx, Vec::new());
        let rect = |ctx: &egui::Context, id| {
            ctx.data(|data| data.get_temp::<Rect>(id))
                .expect("the chip row was drawn")
        };
        let wire = rect(&ctx, chip_id("wa:1"));
        let divider = rect(&ctx, chip_divider_id());
        let local = rect(&ctx, chip_id("label-1"));
        assert!(
            wire.left() < divider.left() && divider.right() <= local.left(),
            "WhatsApp chips, the divider, then local chips: {wire:?} {divider:?} {local:?}"
        );
        app.labels.retain(|label| !label.is_whatsapp());
        draw(&mut app, &ctx, Vec::new());
        assert!(
            ctx.data(|data| data.get_temp::<Rect>(chip_divider_id()))
                .is_none(),
            "a divider only separates the two kinds"
        );
    }

    #[test]
    fn the_manager_creates_the_chosen_source() {
        let (mut app, _directory) = headless();
        app.link = LinkStatus::Connected;
        app.label_sync = LabelSyncState::Synced;
        let ctx = egui::Context::default();
        app.attach(&ctx);
        manager_frame(&mut app, &ctx, Vec::new());
        let source = ctx
            .data(|data| data.get_temp::<Rect>(source_button_id(true)))
            .expect("the WhatsApp source is drawn");
        manager_frame(&mut app, &ctx, click(source.center()));
        assert!(app.label_create_sync, "the source toggle picks WhatsApp");
        app.label_name = "Clients".into();
        manager_frame(&mut app, &ctx, Vec::new());
        let create = ctx
            .data(|data| data.get_temp::<Rect>(create_button_id()))
            .expect("the create button is drawn");
        manager_frame(&mut app, &ctx, click(create.center()));
        assert!(
            app.actions.contains(&Action::CreateLabel {
                name: "Clients".into(),
                color_hex: app.label_color.clone(),
                sync: true,
            }),
            "a WhatsApp label is created as one: {:?}",
            app.actions
        );
    }

    #[test]
    fn the_manager_uses_the_selected_sources_limit() {
        let (mut app, _directory) = headless();
        app.link = LinkStatus::Connected;
        app.label_sync = LabelSyncState::Synced;
        let ctx = egui::Context::default();
        app.attach(&ctx);
        for sync in [false, true] {
            app.labels = if sync {
                (0..WIRE_LABEL_LIMIT)
                    .map(|index| {
                        wire_label(
                            &index.to_string(),
                            &format!("Wire {index}"),
                            true,
                            false,
                            None,
                        )
                    })
                    .collect()
            } else {
                (0..LABEL_LIMIT)
                    .map(|index| label(&format!("label-{index}"), &format!("Local {index}")))
                    .collect()
            };
            app.label_create_sync = sync;
            let texts = manager_texts(&mut app, &ctx, Vec::new());
            let expected = if sync {
                format!("You have {WIRE_LABEL_LIMIT} WhatsApp labels, the most WhatsApp keeps.")
            } else {
                format!("You have {LABEL_LIMIT} labels on this computer, the most ZapWell keeps.")
            };
            assert!(
                texts.iter().any(|text| text == &expected),
                "expected {expected:?} in {texts:?}"
            );
        }
    }

    #[test]
    fn the_manager_names_each_sync_state_and_offers_sync_when_connected() {
        let (mut app, _directory) = headless();
        app.link = LinkStatus::Connected;
        let ctx = egui::Context::default();
        app.attach(&ctx);
        for (state, expected) in [
            (LabelSyncState::Checking, "Checking WhatsApp labels…"),
            (
                LabelSyncState::Partial,
                "Some WhatsApp labels are loaded. ZapWell keeps checking for the rest.",
            ),
            (LabelSyncState::Synced, "WhatsApp labels are up to date."),
            (
                LabelSyncState::Unavailable,
                "WhatsApp labels could not be checked. ZapWell keeps what it has and tries again while connected.",
            ),
        ] {
            app.label_sync = state;
            let texts = manager_texts(&mut app, &ctx, Vec::new());
            assert!(
                texts.iter().any(|text| text == expected),
                "{state:?}: expected {expected:?} in {texts:?}"
            );
            assert!(
                texts.iter().any(|text| text == "Sync now"),
                "{state:?}: a connected account can ask again"
            );
        }
        app.link = LinkStatus::Starting;
        let texts = manager_texts(&mut app, &ctx, Vec::new());
        assert!(
            !texts.iter().any(|text| text == "Sync now"),
            "without a connection there is nothing to ask: {texts:?}"
        );
    }

    #[test]
    fn wire_labels_explain_their_phone_state() {
        let (mut app, _directory) = headless();
        let muted_until = now_ms().saturating_add(60_000);
        app.labels = vec![
            wire_label("1", "Off", false, false, None),
            wire_label("2", "Quiet", true, false, Some(muted_until)),
            wire_label("3", "Managed", true, true, None),
            label("label-1", "Work"),
        ];
        app.label_sync = LabelSyncState::Synced;
        let ctx = egui::Context::default();
        app.attach(&ctx);
        let texts = manager_texts(&mut app, &ctx, Vec::new());
        for expected in [
            "Turned off on your phone",
            "Muted on your phone",
            "Managed by WhatsApp",
        ] {
            assert!(
                texts.iter().any(|text| text.contains(expected)),
                "expected {expected:?} in {texts:?}"
            );
        }
    }

    #[test]
    fn wire_actions_wait_for_sync_and_respect_immutable_labels() {
        let (mut app, _directory) = headless();
        app.link = LinkStatus::Connected;
        app.labels = vec![wire_label("1", "Clients", true, false, None)];
        let id = "wa:1";
        let ctx = egui::Context::default();
        app.attach(&ctx);

        app.label_sync = LabelSyncState::Partial;
        app.actions.clear();
        click_row_action(&mut app, &ctx, id, true);
        assert!(
            app.label_editing.is_none(),
            "an unverified label cannot be renamed"
        );
        assert!(
            !app.actions
                .iter()
                .any(|action| matches!(action, Action::UpdateLabel { .. })),
            "no edit is sent before the mirror is verified"
        );
        click_row_action(&mut app, &ctx, id, false);
        assert!(
            !app.actions
                .iter()
                .any(|action| matches!(action, Action::DeleteLabel(_))),
            "no delete is sent before the mirror is verified"
        );

        app.label_sync = LabelSyncState::Synced;
        click_row_action(&mut app, &ctx, id, true);
        assert!(
            app.label_editing
                .as_ref()
                .is_some_and(|(editing, _)| editing == id),
            "a verified label opens its editor"
        );
        app.label_editing = None;
        app.actions.clear();
        click_row_action(&mut app, &ctx, id, false);
        assert!(
            app.actions.contains(&Action::DeleteLabel(id.into())),
            "a verified label can be deleted: {:?}",
            app.actions
        );

        app.labels = vec![wire_label("1", "Clients", true, true, None)];
        app.label_sync = LabelSyncState::Synced;
        app.actions.clear();
        click_row_action(&mut app, &ctx, id, true);
        assert!(app.label_editing.is_none(), "WhatsApp manages this label");
        click_row_action(&mut app, &ctx, id, false);
        assert!(
            !app.actions
                .iter()
                .any(|action| matches!(action, Action::DeleteLabel(_))),
            "an immutable label cannot be deleted"
        );

        app.labels = vec![wire_label("1", "Clients", false, false, None)];
        app.actions.clear();
        click_row_action(&mut app, &ctx, id, false);
        assert!(
            app.actions.contains(&Action::DeleteLabel(id.into())),
            "a label turned off on the phone can still be deleted here"
        );
    }

    #[test]
    fn the_manager_copy_distinguishes_local_and_whatsapp_labels() {
        let (mut app, _directory) = headless();
        app.link = LinkStatus::Connected;
        app.label_sync = LabelSyncState::Synced;
        let ctx = egui::Context::default();
        app.attach(&ctx);
        let texts = manager_texts(&mut app, &ctx, Vec::new());
        assert!(
            texts.iter().any(|text| text.contains(
                "Labels on this computer stay on this computer. They never reach your phone"
            )),
            "local labels are explained: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text.contains(
                "Creating one here, or adding a chat to one, sends its name, colour, order and chat assignments"
            )),
            "WhatsApp labels are explained: {texts:?}"
        );
        let consent = "Creating a WhatsApp label adds it to your WhatsApp account. The label and its chat assignments appear on your phone and other linked devices.";
        assert!(
            !texts.iter().any(|text| text == consent),
            "local creation needs no WhatsApp consent: {texts:?}"
        );
        app.label_create_sync = true;
        let texts = manager_texts(&mut app, &ctx, Vec::new());
        assert!(
            texts.iter().any(|text| text == consent),
            "WhatsApp creation states where the label appears: {texts:?}"
        );
    }

    #[test]
    fn the_manager_exposes_its_choices_to_a_screen_reader() {
        let (mut app, _directory) = headless();
        app.link = LinkStatus::Connected;
        app.label_sync = LabelSyncState::Synced;
        app.label_create_sync = true;
        app.labels = vec![wire_label("1", "Clients", true, true, None)];
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        app.attach(&ctx);
        let palette = app.palette;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                ui.set_width(416.0);
                manager(&mut app, ui, &palette);
            },
        );
        output.textures_delta.clear();
        let tree = output
            .platform_output
            .accesskit_update
            .expect("accessibility tree");
        let nodes: Vec<_> = tree.nodes.iter().map(|(_, node)| node).collect();
        let node = |label: &str| {
            nodes
                .iter()
                .find(|node| node_text(node) == Some(label))
                .unwrap_or_else(|| panic!("no {label:?} node"))
        };
        let source = |label: &str| {
            nodes
                .iter()
                .find(|node| {
                    node.label() == Some(label) && node.role() == egui::accesskit::Role::RadioButton
                })
                .unwrap_or_else(|| panic!("no {label:?} source"))
        };
        assert_eq!(
            source("On this computer").toggled(),
            Some(egui::accesskit::Toggled::False)
        );
        assert_eq!(
            source("WhatsApp").toggled(),
            Some(egui::accesskit::Toggled::True)
        );
        let status = node("WhatsApp labels are up to date.");
        assert_eq!(status.role(), egui::accesskit::Role::Label);
        let row = nodes
            .iter()
            .find(|node| node_text(node).is_some_and(|label| label.contains("Managed by WhatsApp")))
            .expect("the row states its phone state");
        assert_eq!(row.role(), egui::accesskit::Role::Label);
        for prefix in ["Rename or recolour", "Delete this label"] {
            let action = nodes
                .iter()
                .find(|node| node.label().is_some_and(|label| label.starts_with(prefix)))
                .unwrap_or_else(|| panic!("no {prefix:?} action"));
            assert_eq!(action.role(), egui::accesskit::Role::Button);
            assert!(
                action.is_disabled(),
                "{prefix:?} is disabled while WhatsApp manages the label"
            );
        }
    }

    #[test]
    fn a_colour_falls_back_when_it_is_not_hex() {
        let palette = Palette::dark();
        assert_eq!(
            color_of(&palette, "#22c55e"),
            Color32::from_rgb(34, 197, 94)
        );
        assert_eq!(color_of(&palette, "22c55e"), Color32::from_rgb(34, 197, 94));
        assert_eq!(color_of(&palette, "green"), palette.accent);
        assert_eq!(color_of(&palette, "#12345"), palette.accent);
    }

    #[test]
    fn a_click_walks_the_preset_colours() {
        assert_eq!(
            next_color(PRESET_COLORS[0], &PRESET_COLORS),
            PRESET_COLORS[1]
        );
        assert_eq!(
            next_color(PRESET_COLORS[PRESET_COLORS.len() - 1], &PRESET_COLORS),
            PRESET_COLORS[0]
        );
        assert_eq!(next_color("#ffffff", &PRESET_COLORS), PRESET_COLORS[0]);
        assert_eq!(
            next_color(WIRE_LABEL_COLORS[0], &WIRE_LABEL_COLORS),
            WIRE_LABEL_COLORS[1]
        );
    }

    #[test]
    fn every_offered_colour_has_a_name() {
        for hex in PRESET_COLORS.into_iter().chain(WIRE_LABEL_COLORS) {
            assert_ne!(color_name(Locale::English, hex), "Colour", "{hex}");
        }
    }
}

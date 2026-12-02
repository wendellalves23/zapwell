//! New chat's New group steps: choosing the members, then naming the group.
//! The group info panel's Add members dialog chooses people, then who among
//! them receives recent text messages.
//!
//! The draft lives in `Account::new_group`; this view edits only its name
//! and the dialog's search, and pushes `Action`s for everything else.

use egui::{Align, CornerRadius, Frame, Layout, Margin, Rect, Sense, pos2, vec2};

use crate::app::App;
use crate::model::Action;
use crate::new_group::{Draft, Stage};
use crate::theme::{self, Icon};

/// The id the new group's photo is drawn under before it has a chat.
const PREVIEW_ID: &str = "new-group@g.us";
const ROW_HEIGHT: f32 = 52.0;
// Leave room for the modal frame, the action row, and their spacing.
const BODY_INSET: f32 = 104.0;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    match app.new_group.as_ref().map(|draft| draft.stage) {
        Some(Stage::Choosing) => choosing(app, ui),
        Some(Stage::Naming) => naming(app, ui),
        Some(Stage::Sharing) => sharing(app, ui),
        Some(Stage::Done) => done(app, ui),
        None => {}
    }
}

/// The id of the rect a member row was drawn in, for tests.
#[cfg(any(test, feature = "demo"))]
pub fn member_row_id(id: &str) -> egui::Id {
    egui::Id::unique(("new-group-member", id))
}

/// The id of the rect a sharing row was drawn in, for tests.
#[cfg(any(test, feature = "demo"))]
pub fn sharing_row_id(id: &str) -> egui::Id {
    egui::Id::unique(("group-history-member", id))
}

/// The dialog's heading, with Back before it and Close after it. While a
/// request is running both are disabled: the add cannot be recalled.
fn header(app: &mut App, ui: &mut egui::Ui, label: &str, blocked: bool) {
    let palette = app.palette;
    let back = crate::i18n::gettext(app.locale, "Back");
    ui.horizontal(|ui| {
        let back = ui
            .add_enabled_ui(!blocked, |ui| {
                theme::icon_button(
                    ui,
                    Icon::ArrowLeft,
                    16.0,
                    palette.secondary,
                    palette.text,
                    &back,
                )
            })
            .inner;
        if back.clicked() {
            app.actions.push(Action::NewGroupBack);
        }
        theme::text(ui, label, theme::bold(18.0), palette.text);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let close = ui
                .add_enabled_ui(!blocked, |ui| {
                    theme::icon_button(
                        ui,
                        Icon::X,
                        16.0,
                        palette.secondary,
                        palette.text,
                        &crate::i18n::gettext(app.locale, "Close"),
                    )
                })
                .inner;
            if close.clicked() {
                app.actions.push(Action::CloseDialog);
            }
        });
    });
    ui.add_space(4.0);
}

fn choosing(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let adding = app
        .new_group
        .as_ref()
        .is_some_and(|draft| draft.adding.is_some());
    let busy = app.new_group.as_ref().is_some_and(|draft| draft.busy());
    let members = app
        .new_group
        .as_ref()
        .map(|draft| draft.members.clone())
        .unwrap_or_default();
    body(ui, "choose-group-members", |ui, height| {
        member_picker(app, ui, &members, adding, height);
    });
    ui.add_space(8.0);
    let ready = app
        .new_group
        .as_ref()
        .is_some_and(crate::new_group::Draft::can_advance);
    ui.horizontal(|ui| {
        if busy {
            theme::spinner(ui, 16.0, palette.accent);
        }
        theme::text(
            ui,
            crate::i18n::ngettext(
                app.locale,
                "{count} selected",
                "{count} selected",
                members.len() as u32,
            )
            .replace("{count}", &members.len().to_string()),
            theme::regular(13.5),
            palette.secondary,
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let next = crate::i18n::gettext(app.locale, "Next");
            let pick = crate::i18n::gettext(app.locale, "Choose at least one person");
            let clicked = ui
                .add_enabled_ui(ready, |ui| {
                    theme::pill_button(ui, &palette, &next, true).on_disabled_hover_text(pick)
                })
                .inner
                .clicked();
            if clicked && ready {
                app.actions.push(Action::NewGroupNext);
            }
        });
    });
}

/// Bounds the scrolling content while keeping the action row in the dialog.
fn body<R>(ui: &mut egui::Ui, id: &str, contents: impl FnOnce(&mut egui::Ui, f32) -> R) -> R {
    let height = (ui.ctx().content_rect().height() - BODY_INSET).max(1.0);
    egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(height)
        .min_scrolled_height(0.0)
        .auto_shrink([false, true])
        .show(ui, |ui| contents(ui, height))
        .inner
}

fn member_picker(app: &mut App, ui: &mut egui::Ui, members: &[String], adding: bool, height: f32) {
    let palette = app.palette;
    let top = ui.cursor().top();
    let heading = if adding {
        crate::i18n::gettext(app.locale, "Add members")
    } else {
        crate::i18n::gettext(app.locale, "Add group members")
    };
    header(
        app,
        ui,
        &heading,
        app.new_group.as_ref().is_some_and(Draft::busy),
    );
    if !members.is_empty() {
        egui::ScrollArea::vertical()
            .id_salt("new-group-picked-members")
            .max_height((height / 4.0).min(102.0))
            .min_scrolled_height(0.0)
            .auto_shrink([false, true])
            .show(ui, |ui| chips(app, ui, members));
        ui.add_space(2.0);
    }
    let width = ui.available_width();
    let hint = crate::i18n::gettext(app.locale, "Search contacts");
    let search = super::widgets::search_field(
        ui,
        &palette,
        egui::Id::unique("new-chat-search"),
        &mut app.new_chat_search,
        &hint,
        width,
    );
    if ui.memory(|memory| memory.focused().is_none()) {
        search.request_focus();
        if !ui.clip_rect().contains_rect(search.rect) {
            search.scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
        }
    }
    theme::reveal_focus_in(ui, &search);
    ui.add_space(4.0);
    let needle = crate::util::search_key(app.new_chat_search.trim());
    let mut contacts = super::dialogs::contact_choices(app, &needle);
    if let Some(draft) = app.new_group.as_ref() {
        // Adding offers only people outside the group.
        contacts.retain(|contact| draft.offers(&contact.id));
    }
    let max_height = (height - (ui.cursor().top() - top)).clamp(ROW_HEIGHT, 420.0);
    egui::ScrollArea::vertical()
        .id_salt("new-group-contacts")
        .max_height(max_height)
        .min_scrolled_height(0.0)
        .auto_shrink([false, true])
        .show_rows(ui, ROW_HEIGHT, contacts.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for contact in &contacts[range] {
                member_row(app, ui, &contact.id, members.contains(&contact.id));
            }
        });
    if contacts.is_empty() {
        ui.add_space(8.0);
        theme::text(
            ui,
            crate::i18n::gettext(app.locale, "No matching contacts"),
            theme::regular(13.0),
            palette.secondary,
        );
    }
}

/// The people picked so far, each a chip that lets them go when clicked.
fn chips(app: &mut App, ui: &mut egui::Ui, members: &[String]) {
    let palette = app.palette;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for id in members {
            let name = app.display_name(id);
            let picture = app.avatar(id);
            let label = crate::i18n::gettext(app.locale, "Remove {name}").replace("{name}", &name);
            let line = super::widgets::line(ui, &name, theme::medium(13.0), palette.text, 140.0, 1);
            let avatar = 22.0;
            let size = vec2(4.0 + avatar + 6.0 + line.size().x + 6.0 + 12.0 + 8.0, 30.0);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            theme::reveal_focus(&response);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
            if ui.is_rect_visible(rect) {
                let fill = if response.hovered() || response.has_focus() {
                    palette.surface_hover
                } else {
                    palette.surface
                };
                ui.painter().rect_filled(rect, CornerRadius::same(15), fill);
                let face = Rect::from_center_size(
                    pos2(rect.left() + 4.0 + avatar / 2.0, rect.center().y),
                    egui::Vec2::splat(avatar),
                );
                super::widgets::paint_avatar(ui, &palette, face, &name, id, picture.as_deref());
                line.paint(
                    ui,
                    pos2(face.right() + 6.0, rect.center().y - line.size().y / 2.0),
                    palette.text,
                );
                let cross = Rect::from_center_size(
                    pos2(rect.right() - 8.0 - 6.0, rect.center().y),
                    egui::Vec2::splat(12.0),
                );
                theme::paint_icon(ui, Icon::X, cross, 12.0, palette.secondary);
            }
            if response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(&label)
                .clicked()
            {
                app.actions.push(Action::ToggleNewGroupMember(id.clone()));
            }
        }
    });
}

/// One contact with its check box. The row and the box both pick.
fn member_row(app: &mut App, ui: &mut egui::Ui, id: &str, picked: bool) {
    let palette = app.palette;
    let name = app.display_name(id);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    theme::reveal_focus(&response);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), picked, &name)
    });
    #[cfg(any(test, feature = "demo"))]
    ui.ctx()
        .data_mut(|data| data.insert_temp(member_row_id(id), rect));
    let mut toggled = false;
    if ui.is_rect_visible(rect) {
        if response.hovered() || picked {
            super::widgets::dialog_row_highlight(ui, rect, palette.surface_hover);
        }
        let check = Rect::from_center_size(
            pos2(rect.right() - 18.0, rect.center().y),
            egui::Vec2::splat(20.0),
        );
        toggled = super::widgets::round_check(ui, &palette, check, id, picked, true, &name);
        let avatar = Rect::from_center_size(
            pos2(rect.left() + 23.0, rect.center().y),
            egui::Vec2::splat(38.0),
        );
        let picture = app.avatar(id);
        super::widgets::paint_avatar(ui, &palette, avatar, &name, id, picture.as_deref());
        let left = rect.left() + 50.0;
        let width = rect.width() - 90.0;
        let detail = crate::model::phone_of(id).map(crate::util::phone);
        let line = super::widgets::line(ui, &name, theme::medium(14.5), palette.text, width, 1);
        match detail.filter(|phone| *phone != name) {
            Some(phone) => {
                let phone =
                    super::widgets::line(ui, &phone, theme::regular(12.5), palette.dim, width, 1);
                line.paint(ui, pos2(left, rect.top() + 8.0), palette.text);
                phone.paint(ui, pos2(left, rect.top() + 29.0), palette.dim);
            }
            None => line.paint(
                ui,
                pos2(left, rect.center().y - line.size().y / 2.0),
                palette.text,
            ),
        }
    }
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
        || toggled
    {
        app.actions
            .push(Action::ToggleNewGroupMember(id.to_owned()));
    }
}

fn sharing(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let Some(draft) = app.new_group.clone() else {
        return;
    };
    let Some(chat) = draft.adding.clone() else {
        return;
    };
    let ephemeral = app
        .chat(&chat)
        .is_some_and(|chat| chat.disappearing_timer().is_some());
    body(ui, "group-history-sharing", |ui, height| {
        sharing_details(app, ui, &draft, ephemeral, height);
    });
    ui.add_space(8.0);

    let ready = app
        .new_group
        .as_ref()
        .is_some_and(crate::new_group::Draft::can_add);
    let sharing = !ephemeral && !draft.sharing.is_empty();
    let primary = if sharing {
        crate::i18n::gettext(app.locale, "Add and share")
    } else {
        crate::i18n::gettext(app.locale, "Add without sharing")
    };
    ui.horizontal(|ui| {
        if draft.busy() {
            theme::spinner(ui, 16.0, palette.accent);
            let said = if sharing {
                crate::i18n::gettext(app.locale, "Adding and sharing recent messages…")
            } else {
                crate::i18n::gettext(app.locale, "Adding…")
            };
            theme::text(ui, said, theme::regular(12.5), palette.secondary);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let clicked = ui
                .add_enabled_ui(ready, |ui| theme::pill_button(ui, &palette, &primary, true))
                .inner
                .clicked();
            if clicked && ready {
                app.actions.push(Action::AddGroupMembers);
            }
            let back = crate::i18n::gettext(app.locale, "Back");
            if ui
                .add_enabled_ui(!draft.busy(), |ui| {
                    theme::pill_button(ui, &palette, &back, false)
                })
                .inner
                .clicked()
            {
                app.actions.push(Action::NewGroupBack);
            }
        });
    });
}

/// A wrapped paragraph that keeps its own layout (and bidi) rather than a
/// label's.
fn paragraph(ui: &mut egui::Ui, text: &str, font: egui::FontId, color: egui::Color32, rows: usize) {
    let line = super::widgets::line(ui, text, font, color, ui.available_width(), rows);
    let (spot, _) = ui.allocate_exact_size(line.size(), Sense::hover());
    line.paint(ui, spot.min, color);
}

fn sharing_details(app: &mut App, ui: &mut egui::Ui, draft: &Draft, ephemeral: bool, height: f32) {
    let palette = app.palette;
    let heading = crate::i18n::gettext(app.locale, "Add members");
    header(app, ui, &heading, draft.busy());
    ui.add_space(4.0);
    let blurb = crate::i18n::gettext(
        app.locale,
        "Recent text messages can be shared with the people you add. Choose who receives them. Nothing is shared with anyone left unticked.",
    );
    paragraph(ui, &blurb, theme::regular(13.5), palette.secondary, 4);
    ui.add_space(8.0);
    if ephemeral {
        let note = crate::i18n::gettext(
            app.locale,
            "Disappearing messages are on in this group, so recent messages will not be shared.",
        );
        paragraph(ui, &note, theme::regular(13.5), palette.text, 4);
        return;
    }
    let max_height = (height * 0.6).clamp(ROW_HEIGHT, 420.0);
    egui::ScrollArea::vertical()
        .id_salt("group-history-members")
        .max_height(max_height)
        .min_scrolled_height(0.0)
        .auto_shrink([false, true])
        .show_rows(ui, ROW_HEIGHT, draft.members.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for id in &draft.members[range] {
                sharing_row(app, ui, id, draft.sharing(id), !draft.busy());
            }
        });
}

/// One picked person and the check box that decides whether recent messages
/// go to them. Nothing is ticked until the reader ticks it.
fn sharing_row(app: &mut App, ui: &mut egui::Ui, id: &str, ticked: bool, enabled: bool) {
    let palette = app.palette;
    let name = app.display_name(id);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    theme::reveal_focus(&response);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &name));
    #[cfg(any(test, feature = "demo"))]
    ui.ctx()
        .data_mut(|data| data.insert_temp(sharing_row_id(id), rect));
    let mut toggled = false;
    if ui.is_rect_visible(rect) {
        if response.hovered() || ticked {
            super::widgets::dialog_row_highlight(ui, rect, palette.surface_hover);
        }
        let check = Rect::from_center_size(
            pos2(rect.right() - 18.0, rect.center().y),
            egui::Vec2::splat(20.0),
        );
        toggled = super::widgets::round_check(ui, &palette, check, id, ticked, enabled, &name);
        let avatar = Rect::from_center_size(
            pos2(rect.left() + 23.0, rect.center().y),
            egui::Vec2::splat(38.0),
        );
        let picture = app.avatar(id);
        super::widgets::paint_avatar(ui, &palette, avatar, &name, id, picture.as_deref());
        let left = rect.left() + 50.0;
        let width = rect.width() - 90.0;
        let line = super::widgets::line(ui, &name, theme::medium(14.5), palette.text, width, 1);
        line.paint(
            ui,
            pos2(left, rect.center().y - line.size().y / 2.0),
            if enabled { palette.text } else { palette.dim },
        );
    }
    if enabled
        && (response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            || toggled)
    {
        app.actions
            .push(Action::ToggleGroupHistoryMember(id.to_owned()));
    }
}

fn done(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let Some(draft) = app.new_group.clone() else {
        return;
    };
    let busy = draft.busy();
    let added_names: Vec<String> = draft
        .added
        .as_ref()
        .map(|added| added.added.iter().map(|id| app.display_name(id)).collect())
        .unwrap_or_default();
    let refused: Vec<(String, crate::group_admin::Refusal)> = draft
        .added
        .as_ref()
        .map(|added| {
            added
                .refused
                .iter()
                .map(|(id, why)| (app.display_name(id), *why))
                .collect()
        })
        .unwrap_or_default();
    let refused_lines = crate::group_admin::refused_messages(app.locale, &refused);
    let history_line = draft
        .history_result()
        .and_then(|result| crate::group_admin::history_message(app.locale, &result));
    body(ui, "group-history-result", |ui, _| {
        let heading = crate::i18n::gettext(app.locale, "Add members");
        header(app, ui, &heading, busy);
        ui.add_space(8.0);
        if !added_names.is_empty() {
            let count = added_names.len();
            let said = crate::i18n::ngettext(
                app.locale,
                "{count} person added to the group",
                "{count} people added to the group",
                count as u32,
            )
            .replace("{count}", &count.to_string());
            theme::text(ui, said, theme::medium(14.5), palette.text);
            let names = super::widgets::line(
                ui,
                &added_names.join(", "),
                theme::regular(13.0),
                palette.secondary,
                ui.available_width(),
                3,
            );
            let (spot, _) = ui.allocate_exact_size(names.size(), Sense::hover());
            names.paint(ui, spot.min, palette.secondary);
        }
        for line in &refused_lines {
            paragraph(ui, line, theme::regular(13.0), palette.secondary, 4);
        }
        if added_names.is_empty() && refused_lines.is_empty() {
            theme::text(
                ui,
                crate::i18n::gettext(app.locale, "Nobody was added."),
                theme::regular(13.0),
                palette.secondary,
            );
        }
        ui.add_space(8.0);
        if draft.history_pending || draft.retrying {
            ui.horizontal(|ui| {
                theme::spinner(ui, 16.0, palette.accent);
                theme::text(
                    ui,
                    crate::i18n::gettext(app.locale, "Sharing recent messages…"),
                    theme::regular(13.0),
                    palette.secondary,
                );
            });
        } else if let Some(line) = history_line {
            paragraph(ui, &line, theme::regular(13.5), palette.text, 4);
        }
    });
    ui.add_space(8.0);
    let retry = app
        .new_group
        .as_ref()
        .is_some_and(crate::new_group::Draft::can_retry);
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_enabled_ui(!busy, |ui| {
                    theme::pill_button(
                        ui,
                        &palette,
                        &crate::i18n::gettext(app.locale, "Done"),
                        true,
                    )
                })
                .inner
                .clicked()
            {
                app.actions.push(Action::CloseDialog);
            }
            if retry
                && theme::soft_button(
                    ui,
                    &palette,
                    None,
                    &crate::i18n::gettext(app.locale, "Try again"),
                    false,
                )
                .clicked()
            {
                app.actions.push(Action::RetryGroupHistory);
            }
        });
    });
}

fn naming(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let Some(draft) = app.new_group.clone() else {
        return;
    };
    let submitted = body(ui, "name-group", |ui, _| naming_details(app, ui, &draft));
    ui.add_space(12.0);

    let ready = app.new_group.as_ref().is_some_and(Draft::can_create);
    ui.horizontal(|ui| {
        if draft.creating {
            theme::spinner(ui, 16.0, palette.accent);
            theme::text(
                ui,
                crate::i18n::gettext(app.locale, "Creating the group…"),
                theme::regular(12.5),
                palette.secondary,
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let create = crate::i18n::gettext(app.locale, "Create");
            let needs_name = crate::i18n::gettext(app.locale, "Enter a name for the group.");
            let clicked = ui
                .add_enabled_ui(ready, |ui| {
                    theme::pill_button(ui, &palette, &create, true)
                        .on_disabled_hover_text(needs_name)
                })
                .inner
                .clicked();
            if (clicked || submitted) && ready {
                app.actions.push(Action::CreateGroup);
            }
            let back = crate::i18n::gettext(app.locale, "Back");
            if ui
                .add_enabled_ui(!draft.creating, |ui| {
                    theme::pill_button(ui, &palette, &back, false)
                })
                .inner
                .clicked()
            {
                app.actions.push(Action::NewGroupBack);
            }
        });
    });
}

fn naming_details(app: &mut App, ui: &mut egui::Ui, draft: &Draft) -> bool {
    let palette = app.palette;
    let heading = crate::i18n::gettext(app.locale, "New group");
    // New group keeps its old behaviour: its title bar can still close while
    // WhatsApp creates it. Only the Add members sharing/result steps lock.
    header(app, ui, &heading, false);
    ui.add_space(4.0);
    // The photo, optional: the group dialog's picking and cropping.
    ui.vertical_centered(|ui| {
        super::widgets::avatar(
            ui,
            &palette,
            draft.subject(),
            PREVIEW_ID,
            96.0,
            draft.picture.as_deref(),
        );
    });
    ui.add_space(2.0);
    let add = crate::i18n::gettext(app.locale, "Add group photo");
    let change = crate::i18n::gettext(app.locale, "Change photo");
    let remove = crate::i18n::gettext(app.locale, "Remove photo");
    let labels: Vec<&str> = if draft.picture.is_some() {
        vec![change.as_ref(), remove.as_ref()]
    } else {
        vec![add.as_ref()]
    };
    let spacing = ui.spacing().item_spacing.x;
    let row: f32 = labels
        .iter()
        .map(|label| theme::soft_button_width(ui, label, true) + spacing)
        .sum::<f32>()
        - spacing;
    ui.horizontal(|ui| {
        ui.add_space(((ui.available_width() - row) / 2.0).max(0.0));
        ui.add_enabled_ui(!draft.creating, |ui| {
            if draft.picture.is_some() {
                if theme::soft_button(ui, &palette, Some(Icon::Image), &change, false).clicked() {
                    app.actions.push(Action::PickNewGroupPicture);
                }
                if theme::soft_button(ui, &palette, Some(Icon::Trash), &remove, false).clicked() {
                    app.actions.push(Action::RemoveNewGroupPicture);
                }
            } else if theme::soft_button(ui, &palette, Some(Icon::Image), &add, false).clicked() {
                app.actions.push(Action::PickNewGroupPicture);
            }
        });
    });
    ui.add_space(8.0);

    let hint = crate::i18n::gettext(app.locale, "Group name (required)");
    let format = egui::TextFormat::simple(theme::regular(16.0), palette.text);
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, _: f32| {
        crate::bidi::layout_field(ui, text.as_str(), &format)
    };
    let mut name = draft.name.clone();
    let align = if crate::bidi::base_rtl(&name) {
        Align::RIGHT
    } else {
        Align::LEFT
    };
    let typed = name.chars().count();
    let field = Frame::new()
        .fill(palette.surface)
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let counter = super::widgets::line(
                    ui,
                    &format!("{typed}/{}", crate::model::GROUP_NAME_LIMIT),
                    theme::regular(12.0),
                    palette.dim,
                    80.0,
                    1,
                );
                let width = (ui.available_width() - counter.size().x - 8.0).max(40.0);
                let response = ui.add_enabled(
                    !draft.creating,
                    egui::TextEdit::singleline(&mut name)
                        .id(name_field_id())
                        .hint_text(
                            egui::RichText::new(hint.as_ref())
                                .color(palette.dim)
                                .font(theme::regular(16.0)),
                        )
                        .font(theme::regular(16.0))
                        .text_color(palette.text)
                        .frame(Frame::NONE)
                        .char_limit(crate::model::GROUP_NAME_LIMIT)
                        .desired_width(width)
                        .align(egui::Align2([align, egui::Align::TOP]))
                        .layouter(&mut layouter),
                );
                let (spot, _) = ui.allocate_exact_size(counter.size(), Sense::hover());
                counter.paint(ui, spot.min, palette.dim);
                response
            })
            .inner
        });
    theme::focus_outline(
        ui,
        field.inner.id,
        field.response.rect,
        f32::from(theme::RADIUS),
    );
    let viewport_size = ui.ctx().content_rect().size();
    let previous_size = ui.data_mut(|data| {
        let id = field.inner.id.with("viewport-size");
        let previous = data.get_temp::<egui::Vec2>(id);
        data.insert_temp(id, viewport_size);
        previous
    });
    let shrank = previous_size
        .is_some_and(|previous| viewport_size.x < previous.x || viewport_size.y < previous.y);
    let autofocus = !draft.creating && ui.memory(|memory| memory.focused().is_none());
    if autofocus {
        field.inner.request_focus();
    }
    // Reveal the focused field when the window shrinks, then leave scrolling to the user.
    if (autofocus || (shrank && field.inner.has_focus()))
        && !ui.clip_rect().contains_rect(field.response.rect)
    {
        ui.scroll_to_rect_animation(
            field.response.rect,
            None,
            egui::style::ScrollAnimation::none(),
        );
    }
    theme::reveal_focus_in(ui, &field.inner);
    let submitted =
        field.inner.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    if let Some(edited) = app.new_group.as_mut() {
        edited.name = name;
    }
    ui.add_space(8.0);

    let names: Vec<String> = draft
        .members
        .iter()
        .map(|id| app.display_name(id))
        .collect();
    theme::text(
        ui,
        crate::i18n::ngettext(
            app.locale,
            "{count} member besides you",
            "{count} members besides you",
            names.len() as u32,
        )
        .replace("{count}", &names.len().to_string()),
        theme::medium(13.5),
        palette.text,
    );
    let list = super::widgets::line(
        ui,
        &names.join(", "),
        theme::regular(13.0),
        palette.secondary,
        ui.available_width(),
        2,
    );
    let (spot, _) = ui.allocate_exact_size(list.size(), Sense::hover());
    list.paint(ui, spot.min, palette.secondary);
    submitted
}

/// The new group's name field.
pub fn name_field_id() -> egui::Id {
    egui::Id::unique("new-group-name")
}

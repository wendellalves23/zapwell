//! Scheduling one composer submission, and the queue it joins.

use std::collections::BTreeMap;

use egui::{Align, Layout, Margin, Rect, Sense};

use crate::app::{App, Pending, ScheduleProblem};
use crate::model::{
    Action, SchedulePreset, ScheduledError, ScheduledMessage, ScheduledStatus, SnoozePreset,
};
use crate::theme::{self, Icon};

use super::focus::{Stop, TabStop};

/// The words for a scheduled send that did not go out. An upload failure is
/// settled after the file tasks finish, so it is worded here; the rest stays
/// with the shared composer helper.
fn schedule_problem_text(locale: crate::i18n::Locale, problem: ScheduleProblem) -> String {
    match problem {
        ScheduleProblem::Error(ScheduledError::UploadFailed) => {
            crate::i18n::gettext(locale, "The attachment could not be sent.").into_owned()
        }
        problem => crate::app::schedule_problem_text(locale, problem),
    }
}

fn title(app: &mut App, ui: &mut egui::Ui, label: &str) {
    let palette = app.palette;
    ui.horizontal(|ui| {
        theme::icon(ui, Icon::Clock, 20.0, palette.accent);
        theme::text(ui, label, theme::bold(18.0), palette.text);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::icon_button(
                ui,
                Icon::X,
                16.0,
                palette.secondary,
                palette.text,
                &crate::i18n::gettext(app.locale, "Close"),
            )
            .clicked()
            {
                app.actions.push(Action::CloseDialog);
            }
        });
    });
}

/// The one-line text of a scheduled row, or its attachment's name or kind.
fn summary(locale: crate::i18n::Locale, row: &ScheduledMessage) -> String {
    let line = row
        .display
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .or_else(|| row.body.as_deref().filter(|text| !text.trim().is_empty()))
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "));
    if let Some(line) = line {
        return line;
    }
    if let Some(attachment) = row.attachments.first() {
        if !attachment.name.trim().is_empty() {
            return attachment.name.clone();
        }
        return if attachment.width.is_some() {
            crate::i18n::gettext(locale, "Photo").into_owned()
        } else if attachment.documents {
            crate::i18n::gettext(locale, "Document").into_owned()
        } else {
            crate::i18n::gettext(locale, "File").into_owned()
        };
    }
    crate::i18n::gettext(locale, "Scheduled message").into_owned()
}

/// Rows grouped by submission, the soonest first.
fn group_batches(rows: Vec<ScheduledMessage>) -> Vec<Vec<ScheduledMessage>> {
    let mut by_batch: BTreeMap<String, Vec<ScheduledMessage>> = BTreeMap::new();
    for row in rows {
        by_batch.entry(row.batch.clone()).or_default().push(row);
    }
    let mut groups: Vec<Vec<ScheduledMessage>> = by_batch.into_values().collect();
    for group in &mut groups {
        group.sort_by_key(|row| row.position);
    }
    groups.sort_by_key(|group| {
        (
            group.iter().map(|row| row.due_at).min().unwrap_or(0),
            group.iter().map(|row| row.created_at).min().unwrap_or(0),
        )
    });
    groups
}

/// A submission's state: being sent if any part is, else failed if any part
/// is, else waiting.
fn batch_status(group: &[ScheduledMessage]) -> (ScheduledStatus, Option<ScheduledError>) {
    if group
        .iter()
        .any(|row| row.status == ScheduledStatus::Sending)
    {
        return (ScheduledStatus::Sending, None);
    }
    if let Some(error) = group
        .iter()
        .find(|row| row.status == ScheduledStatus::Failed)
        .map(|row| row.error.unwrap_or(ScheduledError::Unavailable))
    {
        return (ScheduledStatus::Failed, Some(error));
    }
    (ScheduledStatus::Queued, None)
}

/// A batch with a part being sent cannot be cancelled or deleted.
fn batch_blocked(group: &[ScheduledMessage]) -> bool {
    group
        .iter()
        .any(|row| row.status == ScheduledStatus::Sending)
}

/// The rows the scheduled list shows, counts and offers: every row whose
/// chat is not locked, as on every other list surface. A locked chat can
/// hold scheduled rows, but its title and text stay out of this list, its
/// badge count and its rail entry, exactly as the unified page excludes it;
/// opening its rows from here would refuse anyway outside the locked
/// folder. A row whose chat is not loaded is listed, keeping the fallback
/// title the card already uses for it. The per-chat queue dialog of an open
/// chat is unchanged.
pub fn listed_rows(app: &App) -> impl Iterator<Item = &ScheduledMessage> {
    app.scheduled
        .iter()
        .filter(move |row| app.chat(&row.chat).is_none_or(|chat| !chat.locked))
}

/// How many scheduled parts are still waiting: the rail badge's count, part
/// by part as the queue holds them, so a multi-part submission counts each
/// of its parts and nothing being sent, failed or locked-chat counts at all.
pub fn waiting_count(app: &App) -> u32 {
    listed_rows(app)
        .filter(|row| row.status == ScheduledStatus::Queued)
        .count() as u32
}

/// A submission's state in words for the scheduled list: being sent if any
/// part is, interrupted if it failed that way, else failed or waiting.
pub fn batch_state_label(locale: crate::i18n::Locale, group: &[ScheduledMessage]) -> String {
    let (status, error) = batch_status(group);
    // Each literal sits in its own call so xgettext can extract it.
    match status {
        ScheduledStatus::Queued => crate::i18n::gettext(locale, "Waiting"),
        ScheduledStatus::Sending => crate::i18n::gettext(locale, "Sending"),
        ScheduledStatus::Failed => {
            if error == Some(ScheduledError::Interrupted) {
                crate::i18n::gettext(locale, "Interrupted")
            } else {
                crate::i18n::gettext(locale, "Failed")
            }
        }
    }
    .into_owned()
}

fn status_label(locale: crate::i18n::Locale, status: ScheduledStatus) -> String {
    // Each literal sits in its own call so xgettext can extract it.
    match status {
        ScheduledStatus::Queued => crate::i18n::gettext(locale, "Waiting"),
        ScheduledStatus::Sending => crate::i18n::gettext(locale, "Sending"),
        ScheduledStatus::Failed => crate::i18n::gettext(locale, "Failed"),
    }
    .into_owned()
}

fn hour_label(hour: i8) -> String {
    if crate::util::twelve_hour_clock() {
        let (hour, meridiem) = match hour {
            0 => (12, "AM"),
            1..=11 => (hour, "AM"),
            12 => (12, "PM"),
            _ => (hour - 12, "PM"),
        };
        format!("{hour} {meridiem}")
    } else {
        format!("{hour:02}")
    }
}

fn set_draft_time(app: &mut App, due: i64, preset: SchedulePreset) {
    let Some(when) = crate::util::local_datetime(due) else {
        return;
    };
    if let Some(draft) = app.account_mut().schedule_draft.as_mut() {
        draft.date = when.date();
        draft.hour = when.hour();
        draft.minute = when.minute();
        draft.preset = Some(preset);
    }
}

/// When a snooze preset comes due, from `now` on `today`. A preset whose
/// time the clock skips (a daylight-saving gap) has no instant: `None`, and
/// the preset is not applied rather than guessed at.
fn snooze_preset_due(preset: SnoozePreset, now: i64, today: jiff::civil::Date) -> Option<i64> {
    match preset {
        SnoozePreset::In1Hour => Some(crate::util::next_schedule_slot(now, 60 * 60, 5 * 60)),
        SnoozePreset::TomorrowAt9 => crate::util::add_days(today, 1)
            .and_then(|date| crate::util::schedule_timestamp(date, 9, 0)),
        SnoozePreset::NextWeekAt9 => crate::util::add_days(today, 7)
            .and_then(|date| crate::util::schedule_timestamp(date, 9, 0)),
    }
}

fn set_snooze_preset(app: &mut App, preset: SnoozePreset) {
    let Some(due) = snooze_preset_due(preset, crate::util::now(), crate::util::today()) else {
        return;
    };
    let Some(when) = crate::util::local_datetime(due) else {
        return;
    };
    if let Some(draft) = app.account_mut().snooze_draft.as_mut() {
        draft.date = when.date();
        draft.hour = when.hour();
        draft.minute = when.minute();
        draft.preset = Some(preset);
    }
}

/// A snooze time inside the allowed window, when `due` is one.
fn snoozed_valid(due: Option<i64>, now: i64) -> Option<i64> {
    due.filter(|due| {
        *due >= now + crate::util::SNOOZE_MIN_LEAD && *due <= now + crate::util::SNOOZE_MAX_LEAD
    })
}

/// Chooses when the open composer's submission goes out.
pub fn compose(app: &mut App, ui: &mut egui::Ui, chat: &str) {
    if app
        .account()
        .schedule_draft
        .as_ref()
        .is_none_or(|draft| draft.chat != chat)
    {
        app.actions.push(Action::CloseDialog);
        return;
    }
    let palette = app.palette;
    let locale = app.locale;
    title(app, ui, &crate::i18n::gettext(locale, "Schedule message"));
    ui.add_space(4.0);

    // What will go: the typed text and each staged attachment's name and kind.
    let width = ui.available_width().max(1.0);
    egui::Frame::new()
        .fill(palette.surface)
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width((width - 24.0).max(1.0));
            let typed = app.composer.trim();
            if !typed.is_empty() {
                let line = super::widgets::line(
                    ui,
                    typed,
                    theme::regular(13.5),
                    palette.text,
                    ui.available_width().max(1.0),
                    3,
                );
                let (rect, _) = ui.allocate_exact_size(line.size(), egui::Sense::hover());
                line.paint(ui, rect.min, palette.text);
                if !app.pending.is_empty() {
                    ui.add_space(6.0);
                }
            }
            if !app.pending.is_empty() {
                egui::ScrollArea::vertical()
                    .id_salt("schedule-attachments")
                    .max_height(110.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for staged in &app.pending {
                            let (icon, name, kind) = match &staged.item {
                                Pending::Picture { .. } => (
                                    Icon::Image,
                                    crate::i18n::gettext(locale, "Image").into_owned(),
                                    crate::i18n::gettext(locale, "Photo").into_owned(),
                                ),
                                Pending::File(path) => (
                                    Icon::Paperclip,
                                    path.file_name().map_or_else(
                                        || crate::i18n::gettext(locale, "File").into_owned(),
                                        |name| name.to_string_lossy().into_owned(),
                                    ),
                                    crate::i18n::gettext(locale, "File").into_owned(),
                                ),
                                Pending::Document(path) => (
                                    Icon::FileText,
                                    path.file_name().map_or_else(
                                        || crate::i18n::gettext(locale, "Document").into_owned(),
                                        |name| name.to_string_lossy().into_owned(),
                                    ),
                                    crate::i18n::gettext(locale, "Document").into_owned(),
                                ),
                            };
                            ui.horizontal(|ui| {
                                theme::icon(ui, icon, 14.0, palette.secondary);
                                theme::text(ui, name, theme::regular(13.0), palette.text);
                                theme::text(ui, kind, theme::regular(11.5), palette.dim);
                            });
                        }
                    });
            }
        });
    ui.add_space(8.0);

    // The chosen local date and time. The minute choices are the five-minute
    // marks the quick buttons land on.
    let today = crate::util::today();
    {
        let Some(draft) = app.account_mut().schedule_draft.as_mut() else {
            app.actions.push(Action::CloseDialog);
            return;
        };
        ui.horizontal(|ui| {
            let date_width = (ui.available_width() - 170.0).clamp(110.0, 220.0);
            egui::ComboBox::from_id_salt("schedule-date")
                .selected_text(crate::util::schedule_date_label(locale, draft.date))
                .width(date_width)
                .show_ui(ui, |ui| {
                    for days in 0..=14 {
                        let date = crate::util::add_days(today, days).unwrap_or(today);
                        if ui
                            .selectable_label(
                                draft.date == date,
                                crate::util::schedule_date_label(locale, date),
                            )
                            .clicked()
                        {
                            draft.date = date;
                            draft.preset = None;
                        }
                    }
                });
            egui::ComboBox::from_id_salt("schedule-hour")
                .selected_text(hour_label(draft.hour))
                .width(70.0)
                .show_ui(ui, |ui| {
                    for hour in 0..=23 {
                        if ui
                            .selectable_label(draft.hour == hour, hour_label(hour))
                            .clicked()
                        {
                            draft.hour = hour;
                            draft.preset = None;
                        }
                    }
                });
            egui::ComboBox::from_id_salt("schedule-minute")
                .selected_text(format!("{:02}", draft.minute))
                .width(60.0)
                .show_ui(ui, |ui| {
                    for minute in (0..60).step_by(5) {
                        if ui
                            .selectable_label(draft.minute == minute, format!("{minute:02}"))
                            .clicked()
                        {
                            draft.minute = minute;
                            draft.preset = None;
                        }
                    }
                });
        });
    }
    let preset = app
        .account()
        .schedule_draft
        .as_ref()
        .and_then(|draft| draft.preset);
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        if theme::soft_button(
            ui,
            &palette,
            None,
            &crate::i18n::gettext(locale, "In 15 minutes"),
            preset == Some(SchedulePreset::In15Minutes),
        )
        .clicked()
        {
            set_draft_time(
                app,
                crate::util::next_schedule_slot(crate::util::now(), 15 * 60, 5 * 60),
                SchedulePreset::In15Minutes,
            );
        }
        if theme::soft_button(
            ui,
            &palette,
            None,
            &crate::i18n::gettext(locale, "In 1 hour"),
            preset == Some(SchedulePreset::In1Hour),
        )
        .clicked()
        {
            set_draft_time(
                app,
                crate::util::next_schedule_slot(crate::util::now(), 60 * 60, 5 * 60),
                SchedulePreset::In1Hour,
            );
        }
        if theme::soft_button(
            ui,
            &palette,
            None,
            &crate::i18n::gettext(locale, "Tomorrow at 9:00"),
            preset == Some(SchedulePreset::TomorrowAt9),
        )
        .clicked()
            && let Some(draft) = app.account_mut().schedule_draft.as_mut()
        {
            if let Some(tomorrow) = crate::util::add_days(today, 1) {
                draft.date = tomorrow;
            }
            draft.hour = 9;
            draft.minute = 0;
            draft.preset = Some(SchedulePreset::TomorrowAt9);
        }
    });
    ui.add_space(6.0);

    // The same words the queue and the toast use, and why it cannot go.
    let draft = app.account().schedule_draft.clone();
    let due = draft
        .as_ref()
        .and_then(|draft| crate::util::schedule_timestamp(draft.date, draft.hour, draft.minute));
    let now = crate::util::now();
    let valid_due = due.filter(|due| {
        (*due >= now + crate::util::SCHEDULE_MIN_LEAD)
            && (*due <= now + crate::util::SCHEDULE_MAX_LEAD)
    });
    let can_send = app.chat(chat).is_some_and(|chat| chat.can_send());
    if let Some(due) = valid_due {
        theme::text(
            ui,
            crate::util::schedule_stamp(locale, due),
            theme::medium(13.5),
            palette.accent,
        );
    } else {
        theme::paragraph(
            ui,
            schedule_problem_text(locale, ScheduleProblem::TimeInvalid),
            theme::regular(12.5),
            palette.danger,
        );
    }
    if !can_send {
        theme::paragraph(
            ui,
            crate::i18n::gettext(locale, "You can no longer send messages in this chat."),
            theme::regular(12.5),
            palette.danger,
        );
    }
    ui.add_space(4.0);
    theme::paragraph(
        ui,
        crate::i18n::gettext(
            locale,
            "Messages are sent while ZapWell is open. If it is closed at that time, the message is sent when it opens again.",
        ),
        theme::regular(11.5),
        palette.dim,
    );
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if theme::soft_button(
            ui,
            &palette,
            None,
            &crate::i18n::gettext(locale, "Cancel"),
            false,
        )
        .clicked()
        {
            app.actions.push(Action::CloseDialog);
        }
        let enabled = valid_due.is_some() && can_send;
        if ui
            .add_enabled_ui(enabled, |ui| {
                theme::pill_button(
                    ui,
                    &palette,
                    &crate::i18n::gettext(locale, "Schedule"),
                    true,
                )
            })
            .inner
            .clicked()
            && let Some(due) = valid_due
        {
            app.actions.push(Action::SchedulePending {
                account: app.account().id.clone(),
                chat: chat.to_owned(),
                due_at: due,
                text: app.composer.clone(),
                mentions: app.composer_mentions(),
            });
        }
    });
}

/// Chooses until when a chat stays out of the list, in this client only.
/// Unlike a scheduled send there is nothing to wait for in the composer and
/// no connection to check: the choice is stored locally and takes effect
/// when the worker confirms it.
pub fn snooze(app: &mut App, ui: &mut egui::Ui, chat: &str) {
    if app
        .account()
        .snooze_draft
        .as_ref()
        .is_none_or(|draft| draft.chat != chat)
    {
        app.actions.push(Action::CloseDialog);
        return;
    }
    let palette = app.palette;
    let locale = app.locale;
    title(app, ui, &crate::i18n::gettext(locale, "Snooze until…"));
    ui.add_space(4.0);
    if let Some(row) = app.chat(chat) {
        let name = app.chat_title(row);
        theme::paragraph(ui, name, theme::semibold(14.0), palette.text);
    }
    ui.add_space(4.0);

    let today = crate::util::today();
    {
        let Some(draft) = app.account_mut().snooze_draft.as_mut() else {
            app.actions.push(Action::CloseDialog);
            return;
        };
        ui.horizontal(|ui| {
            let date_width = (ui.available_width() - 170.0).clamp(110.0, 220.0);
            egui::ComboBox::from_id_salt("snooze-date")
                .selected_text(crate::util::schedule_date_label(locale, draft.date))
                .width(date_width)
                .show_ui(ui, |ui| {
                    for days in 0..=14 {
                        let date = crate::util::add_days(today, days).unwrap_or(today);
                        if ui
                            .selectable_label(
                                draft.date == date,
                                crate::util::schedule_date_label(locale, date),
                            )
                            .clicked()
                        {
                            draft.date = date;
                            draft.preset = None;
                        }
                    }
                });
            egui::ComboBox::from_id_salt("snooze-hour")
                .selected_text(hour_label(draft.hour))
                .width(70.0)
                .show_ui(ui, |ui| {
                    for hour in 0..=23 {
                        if ui
                            .selectable_label(draft.hour == hour, hour_label(hour))
                            .clicked()
                        {
                            draft.hour = hour;
                            draft.preset = None;
                        }
                    }
                });
            egui::ComboBox::from_id_salt("snooze-minute")
                .selected_text(format!("{:02}", draft.minute))
                .width(60.0)
                .show_ui(ui, |ui| {
                    for minute in (0..60).step_by(5) {
                        if ui
                            .selectable_label(draft.minute == minute, format!("{minute:02}"))
                            .clicked()
                        {
                            draft.minute = minute;
                            draft.preset = None;
                        }
                    }
                });
        });
    }
    let preset = app
        .account()
        .snooze_draft
        .as_ref()
        .and_then(|draft| draft.preset);
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        if theme::soft_button(
            ui,
            &palette,
            None,
            &crate::i18n::gettext(locale, "In 1 hour"),
            preset == Some(SnoozePreset::In1Hour),
        )
        .clicked()
        {
            set_snooze_preset(app, SnoozePreset::In1Hour);
        }
        if theme::soft_button(
            ui,
            &palette,
            None,
            &crate::i18n::gettext(locale, "Tomorrow at 9:00"),
            preset == Some(SnoozePreset::TomorrowAt9),
        )
        .clicked()
        {
            set_snooze_preset(app, SnoozePreset::TomorrowAt9);
        }
        if theme::soft_button(
            ui,
            &palette,
            None,
            &crate::i18n::gettext(locale, "Next week at 9:00"),
            preset == Some(SnoozePreset::NextWeekAt9),
        )
        .clicked()
        {
            set_snooze_preset(app, SnoozePreset::NextWeekAt9);
        }
    });
    ui.add_space(6.0);

    let draft = app.account().snooze_draft.clone();
    let due = draft
        .as_ref()
        .and_then(|draft| crate::util::schedule_timestamp(draft.date, draft.hour, draft.minute));
    let valid_due = snoozed_valid(due, crate::util::now());
    if let Some(due) = valid_due {
        theme::text(
            ui,
            crate::util::schedule_stamp(locale, due),
            theme::medium(13.5),
            palette.accent,
        );
    } else {
        theme::paragraph(
            ui,
            crate::i18n::gettext(
                locale,
                "Choose a time between 1 minute and 14 days from now.",
            ),
            theme::regular(12.5),
            palette.danger,
        );
    }
    ui.add_space(4.0);
    theme::paragraph(
        ui,
        crate::i18n::gettext(
            locale,
            "This chat stays out of your list until then. If ZapWell is closed, it comes back when ZapWell opens again.",
        ),
        theme::regular(11.5),
        palette.dim,
    );
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if theme::soft_button(
            ui,
            &palette,
            None,
            &crate::i18n::gettext(locale, "Cancel"),
            false,
        )
        .clicked()
        {
            app.actions.push(Action::CloseDialog);
        }
        if ui
            .add_enabled_ui(valid_due.is_some(), |ui| {
                theme::pill_button(ui, &palette, &crate::i18n::gettext(locale, "Snooze"), true)
            })
            .inner
            .clicked()
            && let Some(due) = valid_due
        {
            app.actions
                .push(Action::SetSnoozed(chat.to_owned(), Some(due)));
            app.actions.push(Action::CloseDialog);
        }
    });
}

/// Lists the chat's scheduled submissions, soonest first, with a way to
/// cancel each one that is not already being sent.
pub fn queue(app: &mut App, ui: &mut egui::Ui, chat: &str) {
    let palette = app.palette;
    let locale = app.locale;
    title(app, ui, &crate::i18n::gettext(locale, "Scheduled messages"));
    ui.add_space(4.0);
    let rows: Vec<ScheduledMessage> = app
        .scheduled
        .iter()
        .filter(|row| row.chat == chat)
        .cloned()
        .collect();
    if rows.is_empty() {
        theme::paragraph(
            ui,
            crate::i18n::gettext(locale, "Nothing scheduled in this chat"),
            theme::semibold(14.0),
            palette.text,
        );
        theme::paragraph(
            ui,
            crate::i18n::gettext(
                locale,
                "Hold Send or use the clock beside it to choose a time.",
            ),
            theme::regular(12.5),
            palette.dim,
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if theme::pill_button(ui, &palette, &crate::i18n::gettext(locale, "Close"), false)
                .clicked()
            {
                app.actions.push(Action::CloseDialog);
            }
        });
        return;
    }
    let groups = group_batches(rows);
    let height = (ui.ctx().content_rect().height() - 230.0).clamp(120.0, 460.0);
    egui::ScrollArea::vertical()
        .id_salt(("scheduled-queue", chat))
        .max_height(height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_width(ui.available_width().max(1.0));
            for group in &groups {
                let first = &group[0];
                let (status, error) = batch_status(group);
                let blocked = batch_blocked(group);
                egui::Frame::new()
                    .fill(palette.surface)
                    .corner_radius(egui::CornerRadius::same(10))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().max(1.0));
                        ui.horizontal(|ui| {
                            theme::text(
                                ui,
                                crate::util::schedule_stamp(locale, first.due_at),
                                theme::medium(12.5),
                                palette.secondary,
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let color = match status {
                                    ScheduledStatus::Queued => palette.secondary,
                                    ScheduledStatus::Sending => palette.accent,
                                    ScheduledStatus::Failed => palette.danger,
                                };
                                theme::text(
                                    ui,
                                    status_label(locale, status),
                                    theme::medium(12.0),
                                    color,
                                );
                            });
                        });
                        ui.add_space(4.0);
                        let line = super::widgets::line(
                            ui,
                            &summary(locale, first),
                            theme::regular(13.5),
                            palette.text,
                            ui.available_width().max(1.0),
                            2,
                        );
                        let (rect, _) = ui.allocate_exact_size(line.size(), egui::Sense::hover());
                        line.paint(ui, rect.min, palette.text);
                        if group.len() > 1 {
                            let count = crate::i18n::ngettext(
                                locale,
                                "{count} message",
                                "{count} messages",
                                group.len() as u32,
                            )
                            .replace("{count}", &group.len().to_string());
                            theme::text(ui, count, theme::regular(11.5), palette.dim);
                        }
                        if let Some(error) = error {
                            theme::paragraph(
                                ui,
                                schedule_problem_text(locale, ScheduleProblem::Error(error)),
                                theme::regular(12.0),
                                palette.danger,
                            );
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let deleting = status == ScheduledStatus::Failed
                                    && group
                                        .iter()
                                        .all(|row| row.status == ScheduledStatus::Failed);
                                let (label, icon) = if deleting {
                                    (crate::i18n::gettext(locale, "Delete"), Icon::Trash)
                                } else {
                                    (crate::i18n::gettext(locale, "Cancel"), Icon::X)
                                };
                                let response = ui
                                    .add_enabled_ui(!blocked, |ui| {
                                        theme::soft_button(ui, &palette, Some(icon), &label, false)
                                    })
                                    .inner;
                                if blocked {
                                    response.on_disabled_hover_text(crate::i18n::gettext(
                                        locale,
                                        "This message is already being sent.",
                                    ));
                                } else if response.clicked() {
                                    app.actions.push(Action::CancelScheduled {
                                        account: app.account().id.clone(),
                                        batch: first.batch.clone(),
                                    });
                                }
                            });
                        });
                    });
                ui.add_space(6.0);
            }
        });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if theme::pill_button(ui, &palette, &crate::i18n::gettext(locale, "Close"), false).clicked()
        {
            app.actions.push(Action::CloseDialog);
        }
    });
}

/// The cursor after `step` in a list of `len` batches. With no cursor yet,
/// Down, Home and PgDn start at the first (soonest) batch; Up, End and PgUp
/// start at the last, as the unified list's cursor does.
fn cursor_stepped(
    current: Option<usize>,
    len: usize,
    step: super::list_nav::Step,
) -> Option<usize> {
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

/// The scheduled list in the chat list's column: every listed batch of the
/// account (locked chats' rows never appear, see `listed_rows`), soonest
/// first, each card opening its chat. Opening the column reads the batches
/// already in memory and sends nothing; cancelling a batch from its card
/// goes through the ordinary cancel, as the per-chat queue does. The list
/// itself is one Tab stop (`Stop::ScheduledList`, arrows and Enter as the
/// unified list walks), and each card's Cancel/Delete is its own indexed
/// stop after it (`Stop::ScheduledCancel`), so a batch can be cancelled
/// from the keyboard here and not only by pointer or from the per-chat
/// queue dialog; a batch being sent has its button disabled and takes no
/// stop.
pub fn list_column(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let groups = group_batches(listed_rows(app).cloned().collect());
    if groups.is_empty() {
        super::widgets::empty_state(
            ui,
            &palette,
            Icon::Clock,
            crate::i18n::gettext(locale, "No scheduled messages").as_ref(),
            crate::i18n::gettext(
                locale,
                "Messages you schedule will appear here, with the time they will go out.",
            )
            .as_ref(),
        );
        return;
    }
    if let Some(cursor) = app.scheduled_cursor
        && cursor >= groups.len()
    {
        app.scheduled_cursor = groups.len().checked_sub(1);
    }
    let list_id = egui::Id::unique("scheduled-list");
    let mut moved = false;
    let mut enter_pressed = false;
    let output = egui::ScrollArea::vertical()
        .id_salt("scheduled-list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width().max(1.0));
            let rect = ui.available_rect_before_wrap();
            super::list_nav::container(
                ui,
                list_id,
                rect,
                || crate::i18n::gettext(locale, "Scheduled messages").into_owned(),
                groups.len(),
            )
            .tab_stop(Stop::ScheduledList);
            if ui.memory(|memory| memory.has_focus(list_id)) {
                let page = (rect.height() / 120.0).floor().max(1.0) as usize;
                if let Some(step) = super::list_nav::take_step(ui.ctx(), || page) {
                    let before = app.scheduled_cursor;
                    app.scheduled_cursor = cursor_stepped(before, groups.len(), step);
                    moved = app.scheduled_cursor != before;
                }
                if ui.input_mut(|input| super::keys::take_plain(input, egui::Key::Enter)) {
                    if app.scheduled_cursor.is_none() {
                        app.scheduled_cursor = Some(0);
                    }
                    enter_pressed = true;
                }
            }
            let mut active_row: Option<egui::Id> = None;
            for (index, group) in groups.iter().enumerate() {
                let first = &group[0];
                let (status, error) = batch_status(group);
                let blocked = batch_blocked(group);
                let state = batch_state_label(locale, group);
                let title = match app.chat(&first.chat) {
                    Some(chat) => app.chat_title(chat),
                    None => app.chat_title_of(&first.chat),
                };
                let text = summary(locale, first);
                let row_label = format!("{title}, {state}, {text}");
                let selected = app.scheduled_cursor == Some(index);
                let builder = super::list_nav::row_builder(
                    ui,
                    ("scheduled-row", first.chat.as_str(), first.batch.as_str()),
                    list_id,
                );
                let mut row_id = None;
                let mut row_rect = Rect::ZERO;
                ui.scope_builder(builder, |ui| {
                    row_id = Some(ui.scope_id());
                    // Register the card from its previous frame's rect
                    // before its contents, as a bubble does, so the Cancel
                    // button inside it wins clicks over the card. (An
                    // interact after the contents would shadow the button:
                    // later interacts are on top in egui.)
                    let card_id = egui::Id::unique(("scheduled-card", first.batch.as_str()));
                    let rect_id = card_id.with("rect");
                    let previous = ui.ctx().data(|data| data.get_temp::<Rect>(rect_id));
                    let early = previous.map(|rect| ui.interact(rect, card_id, Sense::click()));
                    let mut button_rect: Option<Rect> = None;
                    let frame = egui::Frame::new()
                        .fill(if selected {
                            palette.surface_active
                        } else {
                            palette.surface
                        })
                        .corner_radius(egui::CornerRadius::same(10))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().max(1.0));
                            let state_color = match status {
                                ScheduledStatus::Queued => palette.secondary,
                                ScheduledStatus::Sending => palette.accent,
                                ScheduledStatus::Failed => palette.danger,
                            };
                            let state_width = ui
                                .painter()
                                .layout_no_wrap(state.clone(), theme::medium(12.0), state_color)
                                .size()
                                .x;
                            ui.horizontal(|ui| {
                                let available = ui.available_width().max(1.0);
                                let title_line = super::widgets::line(
                                    ui,
                                    &title,
                                    theme::semibold(14.0),
                                    palette.text,
                                    (available - state_width - 8.0).max(1.0),
                                    1,
                                );
                                let (rect, _) =
                                    ui.allocate_exact_size(title_line.size(), egui::Sense::hover());
                                title_line.paint(ui, rect.min, palette.text);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    theme::text(ui, &state, theme::medium(12.0), state_color);
                                });
                            });
                            ui.add_space(4.0);
                            theme::text(
                                ui,
                                crate::util::schedule_stamp(locale, first.due_at),
                                theme::medium(12.5),
                                palette.secondary,
                            );
                            ui.add_space(2.0);
                            let line = super::widgets::line(
                                ui,
                                &text,
                                theme::regular(13.5),
                                palette.text,
                                ui.available_width().max(1.0),
                                2,
                            );
                            let (rect, _) =
                                ui.allocate_exact_size(line.size(), egui::Sense::hover());
                            line.paint(ui, rect.min, palette.text);
                            if group.len() > 1 {
                                let count = crate::i18n::ngettext(
                                    locale,
                                    "{count} message",
                                    "{count} messages",
                                    group.len() as u32,
                                )
                                .replace("{count}", &group.len().to_string());
                                theme::text(ui, count, theme::regular(11.5), palette.dim);
                            }
                            if let Some(error) = error {
                                theme::paragraph(
                                    ui,
                                    schedule_problem_text(locale, ScheduleProblem::Error(error)),
                                    theme::regular(12.0),
                                    palette.danger,
                                );
                            }
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let deleting = status == ScheduledStatus::Failed
                                        && group
                                            .iter()
                                            .all(|row| row.status == ScheduledStatus::Failed);
                                    let (label, icon) = if deleting {
                                        (crate::i18n::gettext(locale, "Delete"), Icon::Trash)
                                    } else {
                                        (crate::i18n::gettext(locale, "Cancel"), Icon::X)
                                    };
                                    let response = ui
                                        .add_enabled_ui(!blocked, |ui| {
                                            theme::soft_button(
                                                ui,
                                                &palette,
                                                Some(icon),
                                                &label,
                                                false,
                                            )
                                        })
                                        .inner
                                        // A disabled (sending) button takes
                                        // no stop, as it takes no click.
                                        .tab_stop(Stop::ScheduledCancel(index));
                                    button_rect = Some(response.rect);
                                    if blocked {
                                        response.on_disabled_hover_text(crate::i18n::gettext(
                                            locale,
                                            "This message is already being sent.",
                                        ));
                                    } else if response.clicked() {
                                        app.actions.push(Action::CancelScheduled {
                                            account: app.account().id.clone(),
                                            batch: first.batch.clone(),
                                        });
                                    }
                                });
                            });
                        });
                    let card_rect = frame.response.rect;
                    row_rect = card_rect;
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(rect_id, card_rect));
                    // A click anywhere but the button opens the chat, and a
                    // click on Cancel never does: the button registered
                    // over the card above already took its own click, and
                    // the pointer check keeps the card from opening too.
                    let pointer = ui.input(|input| input.pointer.hover_pos());
                    let inside_button = button_rect
                        .is_some_and(|rect| pointer.is_some_and(|pos| rect.contains(pos)));
                    if moved && selected {
                        frame.response.scroll_to_me(Some(Align::Center));
                    }
                    if selected {
                        active_row = Some(ui.scope_id());
                    }
                    if let Some(response) = early {
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::Button,
                                ui.is_enabled(),
                                row_label.as_str(),
                            )
                        });
                        let response = if inside_button {
                            response
                        } else {
                            response.on_hover_cursor(egui::CursorIcon::PointingHand)
                        };
                        if response.clicked() && !inside_button {
                            app.actions.push(Action::OpenChat(first.chat.clone()));
                        }
                    }
                });
                if let Some(id) = row_id {
                    super::list_nav::mark_row(
                        ui.ctx(),
                        id,
                        row_label,
                        index,
                        groups.len(),
                        row_rect,
                        Some(selected),
                    );
                }
                ui.add_space(6.0);
            }
            super::list_nav::set_active(ui.ctx(), list_id, active_row);
        });
    if enter_pressed {
        let index = app.scheduled_cursor.unwrap_or(0);
        if let Some(group) = groups.get(index) {
            app.actions.push(Action::OpenChat(group[0].chat.clone()));
        }
    }
    app.scroll_route
        .place(crate::app::ScrollPane::Chats, output.inner_rect);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(batch: &str, position: u32, due_at: i64, status: ScheduledStatus) -> ScheduledMessage {
        ScheduledMessage {
            id: position as i64,
            batch: batch.into(),
            position,
            chat: "chat".into(),
            created_at: due_at,
            due_at,
            status,
            body: Some(format!("message {position}")),
            display: Some(format!("message {position}")),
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

    #[test]
    fn the_queue_groups_parts_by_submission_and_soonest_first() {
        let groups = group_batches(vec![
            row("late", 0, 300, ScheduledStatus::Queued),
            row("early", 1, 100, ScheduledStatus::Queued),
            row("early", 0, 100, ScheduledStatus::Queued),
            row("middle", 0, 200, ScheduledStatus::Queued),
        ]);
        let batches: Vec<&str> = groups.iter().map(|group| group[0].batch.as_str()).collect();
        assert_eq!(batches, ["early", "middle", "late"]);
        assert_eq!(groups[0].len(), 2);
        assert_eq!(groups[0][0].position, 0);
    }

    #[test]
    fn a_sending_part_blocks_cancelling_its_whole_submission() {
        let sending = vec![
            row("a", 0, 100, ScheduledStatus::Sending),
            row("a", 1, 100, ScheduledStatus::Queued),
        ];
        assert!(batch_blocked(&sending));
        assert_eq!(batch_status(&sending).0, ScheduledStatus::Sending);
        let waiting = vec![row("b", 0, 100, ScheduledStatus::Queued)];
        assert!(!batch_blocked(&waiting));
        assert_eq!(batch_status(&waiting).0, ScheduledStatus::Queued);
        let failed = vec![row("c", 0, 100, ScheduledStatus::Failed)];
        assert!(!batch_blocked(&failed));
        assert_eq!(batch_status(&failed).0, ScheduledStatus::Failed);
    }

    #[test]
    fn the_list_names_each_batch_state() {
        let locale = crate::i18n::Locale::English;
        assert_eq!(
            batch_state_label(locale, &[row("a", 0, 100, ScheduledStatus::Queued)]),
            "Waiting"
        );
        assert_eq!(
            batch_state_label(locale, &[row("a", 0, 100, ScheduledStatus::Sending)]),
            "Sending"
        );
        let mut failed = row("a", 0, 100, ScheduledStatus::Failed);
        failed.error = Some(ScheduledError::QuoteUnavailable);
        assert_eq!(batch_state_label(locale, &[failed]), "Failed");
        let mut interrupted = row("a", 0, 100, ScheduledStatus::Failed);
        interrupted.error = Some(ScheduledError::Interrupted);
        assert_eq!(
            batch_state_label(locale, &[interrupted]),
            "Interrupted",
            "an interrupted send says so, rather than a plain failure"
        );
        // A sending part names the whole batch, as the queue does.
        let mixed = vec![
            row("a", 0, 100, ScheduledStatus::Sending),
            row("a", 1, 100, ScheduledStatus::Queued),
        ];
        assert_eq!(batch_state_label(locale, &mixed), "Sending");
    }

    #[test]
    fn batches_group_across_chats_soonest_first() {
        let mut ada_first = row("ada-batch", 1, 100, ScheduledStatus::Queued);
        ada_first.chat = "ada".into();
        let mut ada_second = row("ada-batch", 0, 100, ScheduledStatus::Queued);
        ada_second.chat = "ada".into();
        let mut grace = row("grace-batch", 0, 50, ScheduledStatus::Queued);
        grace.chat = "grace".into();
        let mut late = row("late-batch", 0, 300, ScheduledStatus::Queued);
        late.chat = "grace".into();
        // Ada's parts sit either side of Grace's row in the input and stay
        // one batch; the groups order by their soonest part.
        let groups = group_batches(vec![ada_first, grace, ada_second, late]);
        let batches: Vec<&str> = groups.iter().map(|group| group[0].batch.as_str()).collect();
        assert_eq!(batches, ["grace-batch", "ada-batch", "late-batch"]);
        assert_eq!(groups[1].len(), 2);
        assert_eq!(groups[1][0].position, 0);
        assert!(groups[1].iter().all(|row| row.chat == "ada"));
    }

    /// A locked chat's scheduled rows never reach the list, its badge or
    /// the rail entry, as on the unified page; with the view open and only
    /// locked rows left, it still opens on its empty state.
    #[test]
    fn a_locked_chats_scheduled_rows_stay_out_of_the_list() {
        use crate::ui::rail::Destination;
        let root = tempfile::tempdir().unwrap();
        let (mut app, _events) = App::headless(
            crate::paths::AppDirs::under(root.path()),
            crate::settings::Settings::default(),
        );
        let mut locked_chat =
            crate::model::Chat::new("5@s.whatsapp.net".into(), "Locked Secret".into());
        locked_chat.locked = true;
        app.chats = vec![
            locked_chat,
            crate::model::Chat::new("1@s.whatsapp.net".into(), "Ada Visible".into()),
        ];
        let mut locked_row = row("locked-batch", 0, 100, ScheduledStatus::Queued);
        locked_row.chat = "5@s.whatsapp.net".into();
        locked_row.body = Some("locked secret words".into());
        locked_row.display = Some("locked secret words".into());
        let mut visible_row = row("visible-batch", 0, 200, ScheduledStatus::Queued);
        visible_row.chat = "1@s.whatsapp.net".into();
        visible_row.body = Some("visible words".into());
        visible_row.display = Some("visible words".into());
        app.account_mut().scheduled = vec![locked_row.clone(), visible_row];
        app.account_mut().link = crate::backend::LinkStatus::Connected;
        app.show_scheduled = true;

        assert_eq!(waiting_count(&app), 1, "only the visible part counts");
        assert!(Destination::Scheduled.offered(&app));

        let ctx = egui::Context::default();
        app.attach(&ctx);
        let texts = |app: &mut App| {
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
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<String>>()
        };
        let shown = texts(&mut app);
        assert!(
            shown.iter().any(|text| text.contains("visible words")),
            "the visible row shows: {shown:?}"
        );
        assert!(
            !shown
                .iter()
                .any(|text| text.contains("Locked Secret") || text.contains("locked secret words")),
            "no locked title or text in any drawn shape: {shown:?}"
        );

        // Only the locked row remains, still not offered or counted, and
        // the open view falls back to its empty state.
        app.account_mut().scheduled = vec![locked_row];
        assert_eq!(waiting_count(&app), 0);
        assert!(
            Destination::Scheduled.offered(&app),
            "the open flag still offers it"
        );
        let shown = texts(&mut app);
        assert!(
            shown.iter().any(|text| text == "No scheduled messages"),
            "the empty state shows with only locked rows: {shown:?}"
        );
        assert!(
            !shown
                .iter()
                .any(|text| text.contains("Locked Secret") || text.contains("locked secret words")),
            "still nothing locked drawn: {shown:?}"
        );
    }

    #[test]
    fn a_failed_row_without_a_reason_still_reads_as_unavailable() {
        let mut row = row("a", 0, 100, ScheduledStatus::Failed);
        row.error = None;
        assert_eq!(
            batch_status(&[row]),
            (ScheduledStatus::Failed, Some(ScheduledError::Unavailable))
        );
    }

    /// Tuesday 14 November 2023, 22:13:20 UTC: a fixed clock for the snooze
    /// dialog's presets, so their times are exact.
    const SNOOZE_NOW: i64 = 1_700_000_000;
    const SNOOZE_CHAT: &str = "1@s.whatsapp.net";

    fn snooze_clock() -> crate::util::fixed_clock::Guard {
        crate::util::fixed_clock::set(crate::util::fixed_clock::Clock {
            now: SNOOZE_NOW,
            zone: jiff::tz::TimeZone::UTC,
            twelve_hour: false,
        })
    }

    #[test]
    fn snooze_presets_land_on_their_times() {
        let _clock = snooze_clock();
        let today = jiff::civil::date(2023, 11, 14);
        assert_eq!(
            snooze_preset_due(SnoozePreset::In1Hour, SNOOZE_NOW, today),
            Some(1_700_003_700),
            "23:15 today, the next five-minute slot past an hour from now"
        );
        assert_eq!(
            snooze_preset_due(SnoozePreset::TomorrowAt9, SNOOZE_NOW, today),
            Some(1_700_038_800),
            "09:00 tomorrow"
        );
        assert_eq!(
            snooze_preset_due(SnoozePreset::NextWeekAt9, SNOOZE_NOW, today),
            Some(1_700_557_200),
            "09:00 seven days on"
        );
        assert_eq!(
            snoozed_valid(Some(SNOOZE_NOW + 59), SNOOZE_NOW),
            None,
            "too soon"
        );
        assert_eq!(
            snoozed_valid(Some(SNOOZE_NOW + 60), SNOOZE_NOW),
            Some(SNOOZE_NOW + 60),
            "a minute ahead is allowed"
        );
        assert_eq!(
            snoozed_valid(Some(SNOOZE_NOW + crate::util::SNOOZE_MAX_LEAD), SNOOZE_NOW),
            Some(SNOOZE_NOW + crate::util::SNOOZE_MAX_LEAD),
            "fourteen days ahead is allowed"
        );
        assert_eq!(
            snoozed_valid(
                Some(SNOOZE_NOW + crate::util::SNOOZE_MAX_LEAD + 1),
                SNOOZE_NOW
            ),
            None,
            "further is not"
        );
        assert_eq!(
            snoozed_valid(None, SNOOZE_NOW),
            None,
            "no instant, no snooze"
        );
    }

    fn snooze_app() -> (tempfile::TempDir, App, egui::Context) {
        let root = tempfile::tempdir().unwrap();
        let (mut app, _events) = App::headless(
            crate::paths::AppDirs::under(root.path()),
            crate::settings::Settings::default(),
        );
        app.chats = vec![crate::model::Chat::new(
            SNOOZE_CHAT.into(),
            "Ada Lovelace".into(),
        )];
        app.account_mut().snooze_draft = Some(crate::model::SnoozeDraft {
            chat: SNOOZE_CHAT.into(),
            date: jiff::civil::date(2023, 11, 14),
            hour: 11,
            minute: 15,
            preset: Some(SnoozePreset::In1Hour),
        });
        let ctx = egui::Context::default();
        app.attach(&ctx);
        (root, app, ctx)
    }

    fn snooze_frame(
        app: &mut App,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> Vec<egui::epaint::ClippedShape> {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 700.0),
                )),
                events,
                ..Default::default()
            },
            |ui| snooze(app, ui, SNOOZE_CHAT),
        );
        output.textures_delta.clear();
        output.shapes
    }

    fn label_at(shapes: &[egui::epaint::ClippedShape], label: &str) -> Option<egui::Pos2> {
        shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                let position = text.visual_bounding_rect().center();
                clipped.clip_rect.contains(position).then_some(position)
            }
            _ => None,
        })
    }

    fn click_snooze_label(app: &mut App, ctx: &egui::Context, label: &str) {
        let shapes = snooze_frame(app, ctx, vec![]);
        let position =
            label_at(&shapes, label).unwrap_or_else(|| panic!("no {label:?} in the snooze dialog"));
        for pressed in [true, false] {
            snooze_frame(
                app,
                ctx,
                vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        snooze_frame(app, ctx, vec![]);
    }

    #[test]
    fn snooze_preset_buttons_set_and_light_the_draft() {
        let _clock = snooze_clock();
        let (_root, mut app, ctx) = snooze_app();
        click_snooze_label(&mut app, &ctx, "Tomorrow at 9:00");
        let draft = app.account().snooze_draft.clone().expect("the draft");
        assert_eq!(draft.preset, Some(SnoozePreset::TomorrowAt9));
        assert_eq!(draft.date, jiff::civil::date(2023, 11, 15));
        assert_eq!((draft.hour, draft.minute), (9, 0));

        click_snooze_label(&mut app, &ctx, "Next week at 9:00");
        let draft = app.account().snooze_draft.clone().expect("the draft");
        assert_eq!(draft.preset, Some(SnoozePreset::NextWeekAt9));
        assert_eq!(draft.date, jiff::civil::date(2023, 11, 21));
        assert_eq!((draft.hour, draft.minute), (9, 0));
    }

    /// Picking an hour by hand is a custom choice, so no preset stays lit.
    #[test]
    fn picking_an_hour_by_hand_clears_the_preset() {
        let _clock = snooze_clock();
        let (_root, mut app, ctx) = snooze_app();
        // The hour combo shows the draft's hour, 11; opening it lists the
        // hours, and 08 is one of the visible ones.
        click_snooze_label(&mut app, &ctx, "11");
        // The combo's popup shows its first hours without scrolling.
        click_snooze_label(&mut app, &ctx, "08");
        let draft = app.account().snooze_draft.clone().expect("the draft");
        assert_eq!(draft.hour, 8);
        assert_eq!(draft.preset, None, "a manual pick clears the preset");
    }

    /// A chosen time in the past cannot be confirmed; a valid one pushes the
    /// snooze for the dialog's chat and closes.
    #[test]
    fn a_past_choice_cannot_confirm_and_a_valid_one_snoozes() {
        let _clock = snooze_clock();
        let (_root, mut app, ctx) = snooze_app();
        if let Some(draft) = app.account_mut().snooze_draft.as_mut() {
            draft.hour = 9;
            draft.minute = 0;
            draft.preset = None;
        }
        click_snooze_label(&mut app, &ctx, "Snooze");
        assert!(
            !app.actions
                .iter()
                .any(|action| matches!(action, Action::SetSnoozed(_, _))),
            "a past time snoozes nothing: {:?}",
            app.actions
        );

        if let Some(draft) = app.account_mut().snooze_draft.as_mut() {
            draft.hour = 23;
            draft.minute = 15;
        }
        click_snooze_label(&mut app, &ctx, "Snooze");
        assert!(
            app.actions.iter().any(|action| matches!(
                action,
                Action::SetSnoozed(id, Some(1_700_003_700)) if id == SNOOZE_CHAT
            )),
            "confirms with the dialog's chat and time: {:?}",
            app.actions
        );
        assert!(
            app.actions
                .iter()
                .any(|action| matches!(action, Action::CloseDialog)),
            "and closes the dialog"
        );
    }
}

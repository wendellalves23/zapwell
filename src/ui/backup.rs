//! The encrypted-backup and restore wizards.
//!
//! They are modals of their own, not entries of [`crate::model::Dialog`],
//! because the passphrase must stay in this module's fields: the app reads it
//! only when an action is applied, and the worker or the restore thread takes
//! it from there. Closing a wizard drops the text.

use egui::{CornerRadius, Frame, Margin, Stroke};

use crate::app::{App, BackupWizard, RestoreState};
use crate::i18n::{Locale, gettext};
use crate::model::{Action, BackupPreview};
use crate::theme::{self, Palette};

/// One modal's width, never wider than a narrow window allows.
fn modal_width(ctx: &egui::Context) -> f32 {
    440.0_f32.min((ctx.content_rect().width() - 48.0).max(180.0))
}

/// Draws whichever flow is open. An escape or a click beside either modal
/// cancels it unless it is already installing.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if app.backup_wizard.is_none() && app.restore.is_none() {
        return;
    }
    // Taken before any field is drawn: a text editor would otherwise consume
    // Escape while surrendering focus, and the modal would stay.
    let escaped =
        ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if escaped {
        if app.restore.is_some() {
            match &app.restore {
                Some(RestoreState::Stopping)
                | Some(RestoreState::Installing)
                | Some(RestoreState::Restart)
                | Some(RestoreState::Failed { stopped: true, .. }) => {}
                _ => app.actions.push(Action::CancelRestore),
            }
        } else {
            app.actions.push(Action::CancelBackup);
        }
    }
    if let Some(mut wizard) = app.backup_wizard.take() {
        let (locale, palette) = (app.locale, app.palette);
        let mut actions = Vec::new();
        let width = modal_width(ctx);
        let response = run_modal(ctx, &palette, "backup-dialog", width, |ui| {
            draw_backup(ui, locale, &palette, &mut wizard, &mut actions);
        });
        if response.should_close() {
            actions.push(Action::CancelBackup);
        }
        app.backup_wizard = Some(wizard);
        app.actions.extend(actions);
    }
    if let Some(mut restore) = app.restore.take() {
        let (locale, palette) = (app.locale, app.palette);
        let label = app.account().display_label(locale);
        let mut actions = Vec::new();
        let width = modal_width(ctx);
        let response = run_modal(ctx, &palette, "restore-dialog", width, |ui| {
            draw_restore(ui, locale, &palette, &label, &mut restore, &mut actions);
        });
        if response.should_close() {
            match &restore {
                RestoreState::Stopping
                | RestoreState::Installing
                | RestoreState::Restart
                | RestoreState::Failed { stopped: true, .. } => {}
                _ => actions.push(Action::CancelRestore),
            }
        }
        app.restore = Some(restore);
        app.actions.extend(actions);
    }
}

fn frame(palette: &Palette) -> Frame {
    Frame::new()
        .fill(palette.overlay)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(CornerRadius::same(theme::RADIUS + 4))
        .inner_margin(Margin::same(22))
        .shadow(palette.modal_shadow())
}

fn run_modal(
    ctx: &egui::Context,
    palette: &Palette,
    id: &'static str,
    width: f32,
    content: impl FnOnce(&mut egui::Ui),
) -> egui::ModalResponse<()> {
    crate::window_shape::paint_modal_dim(
        ctx,
        egui::LayerId::new(egui::Order::Foreground, egui::Id::unique(id)),
        palette.shadow,
    );
    egui::Modal::new(egui::Id::unique(id))
        .frame(frame(palette))
        .backdrop_color(egui::Color32::TRANSPARENT)
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 8.0;
            content(ui);
        })
}

fn title(ui: &mut egui::Ui, palette: &Palette, text: &str) {
    theme::text(ui, text, theme::medium(20.0), palette.text);
    ui.add_space(2.0);
}

fn heading(ui: &mut egui::Ui, palette: &Palette, text: &str) {
    ui.add_space(2.0);
    theme::text(ui, text, theme::semibold(13.0), palette.text);
}

fn items(ui: &mut egui::Ui, palette: &Palette, items: &[&str]) {
    for item in items {
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            theme::paragraph(
                ui,
                format!("• {item}"),
                theme::regular(12.5),
                palette.secondary,
            );
        });
    }
}

fn busy(ui: &mut egui::Ui, palette: &Palette, label: &str) {
    theme::paragraph(ui, label, theme::regular(13.0), palette.secondary);
    ui.horizontal(|ui| {
        theme::spinner(ui, 18.0, palette.accent);
    });
}

fn progress(ui: &mut egui::Ui, palette: &Palette, done: u64, total: u64) {
    let fraction = (total > 0).then(|| done as f32 / total as f32);
    ui.horizontal(|ui| {
        theme::progress(ui, 24.0, fraction, palette.accent);
        if let Some(fraction) = fraction {
            theme::text(
                ui,
                format!("{}%", (fraction * 100.0).round() as u32),
                theme::medium(12.5),
                palette.secondary,
            );
        }
    });
}

fn cancel_and(ui: &mut egui::Ui, palette: &Palette, locale: Locale, primary: &str) -> Option<bool> {
    ui.add_space(6.0);
    let mut cancel = false;
    let mut confirm = false;
    ui.horizontal(|ui| {
        cancel = theme::pill_button(ui, palette, &gettext(locale, "Cancel"), false).clicked();
        confirm = theme::pill_button(ui, palette, primary, true).clicked();
    });
    (cancel || confirm).then_some(confirm)
}

/// The included list the backup's manifest also records. Each label is a
/// literal `gettext` call, so the translation template can find it.
fn included_items(locale: Locale) -> Vec<String> {
    vec![
        gettext(locale, "Text messages and captions").into_owned(),
        gettext(locale, "Chats, contacts and groups").into_owned(),
        gettext(locale, "Labels, favorites, stars and pins").into_owned(),
        gettext(locale, "Contact notes").into_owned(),
        gettext(locale, "Unsent drafts").into_owned(),
        gettext(locale, "Scheduled message text").into_owned(),
        gettext(locale, "Polls and call history").into_owned(),
        gettext(locale, "Sticker metadata").into_owned(),
        gettext(locale, "Assistant rules").into_owned(),
        gettext(locale, "Locked chats, protected by this passphrase").into_owned(),
        gettext(locale, "The searchable text index").into_owned(),
    ]
}

fn excluded_items(locale: Locale) -> Vec<String> {
    vec![
        gettext(locale, "Downloaded attachments and media").into_owned(),
        gettext(locale, "Saved stickers").into_owned(),
        gettext(locale, "Wallpaper").into_owned(),
        gettext(locale, "App and per-number settings").into_owned(),
        gettext(locale, "Session keys and the linked device").into_owned(),
        gettext(locale, "Copies of scheduled attachments").into_owned(),
        gettext(locale, "AI transcripts").into_owned(),
        gettext(locale, "Logs").into_owned(),
    ]
}

fn draw_backup(
    ui: &mut egui::Ui,
    locale: Locale,
    palette: &Palette,
    wizard: &mut BackupWizard,
    actions: &mut Vec<Action>,
) {
    match wizard {
        BackupWizard::Included {
            passphrase,
            confirm,
            error,
        } => {
            title(ui, palette, &gettext(locale, "Encrypted backup"));
            theme::paragraph(
                ui,
                gettext(
                    locale,
                    "A passphrase-protected file with this number's messages. Attachments, settings and session keys are not included.",
                ),
                theme::regular(13.0),
                palette.secondary,
            );
            heading(ui, palette, &gettext(locale, "Included"));
            let included = included_items(locale);
            let included_refs: Vec<&str> = included.iter().map(String::as_str).collect();
            items(ui, palette, &included_refs);
            heading(ui, palette, &gettext(locale, "Not included"));
            let excluded = excluded_items(locale);
            let excluded_refs: Vec<&str> = excluded.iter().map(String::as_str).collect();
            items(ui, palette, &excluded_refs);
            ui.add_space(6.0);
            let passphrase_hint = gettext(locale, "Passphrase (at least 8 characters)");
            let confirm_hint = gettext(locale, "Type the passphrase again");
            let passphrase_id = egui::Id::unique("backup-passphrase");
            let confirm_id = egui::Id::unique("backup-passphrase-confirm");
            let submit = ui
                .memory(|memory| memory.has_focus(passphrase_id) || memory.has_focus(confirm_id))
                && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            let field = ui.add(
                egui::TextEdit::singleline(passphrase)
                    .id(passphrase_id)
                    .password(true)
                    .hint_text(passphrase_hint)
                    .desired_width(f32::INFINITY),
            );
            if ui.memory(|memory| memory.focused().is_none()) {
                field.request_focus();
            }
            ui.add(
                egui::TextEdit::singleline(confirm)
                    .id(confirm_id)
                    .password(true)
                    .hint_text(confirm_hint)
                    .desired_width(f32::INFINITY),
            );
            if let Some(error) = error {
                theme::paragraph(ui, error.as_str(), theme::regular(12.5), palette.danger);
            }
            theme::paragraph(
                ui,
                gettext(locale, "There is no way to recover a forgotten passphrase."),
                theme::regular(12.5),
                palette.danger,
            );
            if let Some(confirm) = cancel_and(ui, palette, locale, &gettext(locale, "Back up…")) {
                actions.push(if confirm {
                    Action::ChooseBackupTarget
                } else {
                    Action::CancelBackup
                });
            }
            if submit {
                actions.push(Action::ChooseBackupTarget);
            }
        }
        BackupWizard::Choosing => {
            title(ui, palette, &gettext(locale, "Encrypted backup"));
            theme::paragraph(
                ui,
                gettext(locale, "Choose where to save the backup…"),
                theme::regular(13.0),
                palette.secondary,
            );
            ui.horizontal(|ui| {
                theme::spinner(ui, 18.0, palette.accent);
            });
            if theme::pill_button(ui, palette, &gettext(locale, "Cancel"), false).clicked() {
                actions.push(Action::CancelBackup);
            }
        }
        BackupWizard::Writing { phase, done, total } => {
            title(ui, palette, &gettext(locale, "Encrypted backup"));
            let label = match phase {
                crate::backup::Phase::Working => gettext(locale, "Writing the backup…"),
                crate::backup::Phase::Verifying => gettext(locale, "Checking the written backup…"),
            };
            theme::paragraph(ui, label, theme::regular(13.0), palette.secondary);
            progress(ui, palette, *done, *total);
            if theme::pill_button(ui, palette, &gettext(locale, "Cancel"), false).clicked() {
                actions.push(Action::CancelBackup);
            }
        }
        BackupWizard::Done { path, bytes } => {
            title(ui, palette, &gettext(locale, "Backup saved"));
            theme::selectable_text(
                ui,
                path.display().to_string(),
                theme::regular(12.5),
                palette.text,
            );
            theme::paragraph(
                ui,
                gettext(
                    locale,
                    "The file is {size}. Keep this passphrase somewhere safe: without it the backup cannot be opened.",
                )
                .replace("{size}", &crate::util::bytes(*bytes)),
                theme::regular(13.0),
                palette.secondary,
            );
            if theme::pill_button(ui, palette, &gettext(locale, "Close"), true).clicked() {
                actions.push(Action::CancelBackup);
            }
        }
        BackupWizard::Failed(error) => {
            title(ui, palette, &gettext(locale, "Backup failed"));
            theme::paragraph(ui, error.as_str(), theme::regular(13.0), palette.danger);
            if theme::pill_button(ui, palette, &gettext(locale, "Close"), true).clicked() {
                actions.push(Action::CancelBackup);
            }
        }
    }
}

fn draw_restore(
    ui: &mut egui::Ui,
    locale: Locale,
    palette: &Palette,
    label: &str,
    restore: &mut RestoreState,
    actions: &mut Vec<Action>,
) {
    match restore {
        RestoreState::Choosing => {
            title(ui, palette, &gettext(locale, "Restore a backup"));
            theme::paragraph(
                ui,
                gettext(
                    locale,
                    "This replaces the messages stored on this computer with the backup's. Messages newer than the backup are lost. Attachments are not in the backup and download again from WhatsApp when available.",
                ),
                theme::regular(13.0),
                palette.secondary,
            );
            theme::paragraph(
                ui,
                gettext(
                    locale,
                    "The current archive is kept until the restored one opens.",
                ),
                theme::regular(12.5),
                palette.secondary,
            );
            if let Some(confirm) =
                cancel_and(ui, palette, locale, &gettext(locale, "Choose backup file…"))
            {
                actions.push(if confirm {
                    Action::ChooseRestoreBundle
                } else {
                    Action::CancelRestore
                });
            }
        }
        RestoreState::Passphrase {
            bundle,
            passphrase,
            error,
        } => {
            title(ui, palette, &gettext(locale, "Restore a backup"));
            theme::text(
                ui,
                bundle
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                theme::medium(13.0),
                palette.text,
            );
            let hint = gettext(locale, "Backup passphrase");
            let id = egui::Id::unique("restore-passphrase");
            let submit = ui.memory(|memory| memory.has_focus(id))
                && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            let field = ui.add(
                egui::TextEdit::singleline(passphrase)
                    .id(id)
                    .password(true)
                    .hint_text(hint)
                    .desired_width(f32::INFINITY),
            );
            if ui.memory(|memory| memory.focused().is_none()) {
                field.request_focus();
            }
            if let Some(error) = error {
                theme::paragraph(ui, error.as_str(), theme::regular(12.5), palette.danger);
            }
            if let Some(confirm) = cancel_and(ui, palette, locale, &gettext(locale, "Open backup"))
            {
                actions.push(if confirm {
                    Action::SubmitRestorePassphrase
                } else {
                    Action::CancelRestore
                });
            }
            if submit {
                actions.push(Action::SubmitRestorePassphrase);
            }
        }
        RestoreState::Verifying { done, total, .. } => {
            title(ui, palette, &gettext(locale, "Restore a backup"));
            theme::paragraph(
                ui,
                gettext(locale, "Reading and checking the backup…"),
                theme::regular(13.0),
                palette.secondary,
            );
            progress(ui, palette, *done, *total);
            if theme::pill_button(ui, palette, &gettext(locale, "Cancel"), false).clicked() {
                actions.push(Action::CancelRestore);
            }
        }
        RestoreState::Preview { preview, .. } => {
            title(ui, palette, &gettext(locale, "Restore this backup?"));
            restore_preview(ui, palette, locale, label, preview);
            if let Some(confirm) =
                cancel_and(ui, palette, locale, &gettext(locale, "Restore this backup"))
            {
                actions.push(if confirm {
                    Action::ConfirmRestore
                } else {
                    Action::CancelRestore
                });
            }
        }
        RestoreState::Stopping => {
            title(ui, palette, &gettext(locale, "Restore a backup"));
            busy(
                ui,
                palette,
                &gettext(locale, "Stopping ZapWell's background work…"),
            );
        }
        RestoreState::Installing => {
            title(ui, palette, &gettext(locale, "Restore a backup"));
            busy(
                ui,
                palette,
                &gettext(locale, "Installing the restored archive…"),
            );
        }
        RestoreState::Restart => {
            title(ui, palette, &gettext(locale, "Backup restored"));
            theme::paragraph(
                ui,
                gettext(
                    locale,
                    "ZapWell must quit and start again to open the restored messages.",
                ),
                theme::regular(13.0),
                palette.secondary,
            );
            ui.add_space(6.0);
            if theme::pill_button(ui, palette, &gettext(locale, "Quit ZapWell"), true).clicked() {
                actions.push(Action::QuitAfterRestore);
            }
        }
        RestoreState::Failed { message, stopped } => {
            title(ui, palette, &gettext(locale, "Restore failed"));
            theme::paragraph(ui, message.as_str(), theme::regular(13.0), palette.danger);
            if *stopped {
                theme::paragraph(
                    ui,
                    gettext(
                        locale,
                        "ZapWell's background work has stopped. Quit and start it again to return to the previous archive.",
                    ),
                    theme::regular(12.5),
                    palette.secondary,
                );
                ui.add_space(6.0);
                if theme::pill_button(ui, palette, &gettext(locale, "Quit ZapWell"), true).clicked()
                {
                    actions.push(Action::Quit);
                }
            } else if theme::pill_button(ui, palette, &gettext(locale, "Close"), true).clicked() {
                actions.push(Action::CancelRestore);
            }
        }
    }
}

fn restore_preview(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    current_label: &str,
    preview: &BackupPreview,
) {
    let different = !preview.account_label.is_empty() && preview.account_label != current_label;
    if different {
        let another = gettext(locale, "another account");
        theme::paragraph(
            ui,
            gettext(
                locale,
                "This backup was made for {account}, not this number.",
            )
            .replace(
                "{account}",
                if preview.account_label.trim().is_empty() {
                    another.as_ref()
                } else {
                    &preview.account_label
                },
            ),
            theme::regular(13.0),
            palette.warning,
        );
    }
    if preview.newer_version {
        theme::paragraph(
            ui,
            gettext(
                locale,
                "This backup was made by ZapWell {version}, which is newer than this build. Parts may not be readable.",
            )
            .replace("{version}", &preview.app_version),
            theme::regular(13.0),
            palette.warning,
        );
    }
    theme::paragraph(
        ui,
        gettext(
            locale,
            "This replaces the messages stored on this computer with the backup's. Messages newer than the backup are lost. Attachments are not in the backup.",
        ),
        theme::regular(13.0),
        palette.secondary,
    );
    let made = match preview.created {
        Some(created) => {
            let local = created.to_zoned_datetime(jiff::tz::TimeZone::system());
            crate::util::long_date(locale, local.date())
        }
        None => preview.created_at.clone(),
    };
    let account = if preview.account_label.trim().is_empty() {
        gettext(locale, "Unknown").into_owned()
    } else {
        preview.account_label.clone()
    };
    let rows = [
        (gettext(locale, "Account").into_owned(), account),
        (
            gettext(locale, "Made").into_owned(),
            format!("{made} · ZapWell {}", preview.app_version),
        ),
        (
            gettext(locale, "Archive").into_owned(),
            gettext(locale, "{size}, {chats} chats, {messages} messages")
                .replace("{size}", &crate::util::bytes(preview.bytes))
                .replace("{chats}", &preview.chats.to_string())
                .replace("{messages}", &preview.messages.to_string()),
        ),
        (
            gettext(locale, "Format").into_owned(),
            preview.format.to_string(),
        ),
    ];
    for (name, value) in rows {
        ui.horizontal(|ui| {
            ui.add_space(2.0);
            theme::text(ui, name, theme::medium(12.5), palette.secondary);
            theme::text(ui, value, theme::regular(12.5), palette.text);
        });
    }
    heading(ui, palette, &gettext(locale, "Included"));
    let included = localized_items(locale, &preview.included);
    let refs: Vec<&str> = included.iter().map(String::as_str).collect();
    items(ui, palette, &refs);
    heading(ui, palette, &gettext(locale, "Not included"));
    let excluded = localized_items(locale, &preview.excluded);
    let refs: Vec<&str> = excluded.iter().map(String::as_str).collect();
    items(ui, palette, &refs);
}

fn localized_items(locale: Locale, items: &[String]) -> Vec<String> {
    items
        .iter()
        .map(|item| match item.as_str() {
            "chats" => gettext(locale, "Chats").into_owned(),
            "messages" => gettext(locale, "Messages").into_owned(),
            "contacts" => gettext(locale, "Contacts").into_owned(),
            "drafts" => gettext(locale, "Drafts").into_owned(),
            "labels" => gettext(locale, "Labels").into_owned(),
            "favorites" => gettext(locale, "Favorite chats").into_owned(),
            "stars" => gettext(locale, "Starred messages").into_owned(),
            "pins" => gettext(locale, "Pinned messages").into_owned(),
            "polls" => gettext(locale, "Polls").into_owned(),
            "call history" => gettext(locale, "Call history").into_owned(),
            "scheduled messages" => gettext(locale, "Scheduled message text").into_owned(),
            "sticker metadata" => gettext(locale, "Sticker metadata").into_owned(),
            "the searchable text index" => {
                gettext(locale, "The searchable text index").into_owned()
            }
            "attachments and downloaded media" => {
                gettext(locale, "Downloaded attachments and media").into_owned()
            }
            "profile pictures" => gettext(locale, "Profile pictures").into_owned(),
            "scheduled attachment files" => {
                gettext(locale, "Copies of scheduled attachments").into_owned()
            }
            "cached data" => gettext(locale, "Cached data").into_owned(),
            "the linked device session" => {
                gettext(locale, "Session keys and the linked device").into_owned()
            }
            "the archive keyring key" => gettext(locale, "The archive keyring key").into_owned(),
            "settings" => gettext(locale, "App and per-number settings").into_owned(),
            other => other.to_owned(),
        })
        .collect()
}

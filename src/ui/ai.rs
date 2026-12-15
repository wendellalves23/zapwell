//! The personal AI assist: composer popup, reply preview, and settings.
//!
//! Everything here is manual. A draft is never sent: the reader copies it,
//! edits it, or discards it.

use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, Rect, Sense, Stroke, pos2, vec2};

use crate::app::{AiPersonaScope, App};
use crate::i18n::Locale;
use crate::model::{AccountId, Action, Chat, ChatId};
use crate::settings::{AudioTranscriptionMode, DirectProviderKind};
use crate::theme::{self, Icon, Palette};

use super::widgets;

/// Which assistant request the composer is waiting for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiRequestKind {
    /// A revision or completion of the composer text.
    Assist(crate::ai::AssistMode),
    /// A draft answer to the open conversation.
    Reply,
}

/// A request the composer is waiting for, and where its answer belongs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiPending {
    pub request_id: u64,
    pub mode: AiRequestKind,
    pub chat: ChatId,
    pub account: AccountId,
    /// The composer text the answer was based on, so an edit made while the
    /// provider answered is never overwritten.
    pub text: String,
}

/// The sparkles button's popup, above the composer.
pub fn composer_button(app: &mut App, chat: &Chat, button: &egui::Response) {
    if !app.settings.ai.enabled {
        return;
    }
    let palette = app.palette;
    let clicked = button.clicked();
    let mut open = app.ai_popup_open;
    if clicked {
        open = !open;
        if open {
            app.ai_popup_chat = Some(chat.id.clone());
            if app.picker.is_some() {
                app.actions.push(Action::ClosePicker);
            }
            if app.composer_tools_open {
                app.actions.push(Action::SetComposerTools(false));
            }
            app.ai_error = None;
            app.ensure_ai_direct_key();
            app.ensure_ai_persona();
            let can_load = app.ai_ready()
                && app.ai_models.is_empty()
                && !app.ai_models_loaded
                && app.ai_models_request.is_none()
                && app.ai_models_error.is_none();
            if can_load {
                app.request_ai_models();
            }
        }
    }
    if open && app.ai_popup_chat.as_ref() != Some(&chat.id) {
        open = false;
    }
    // A picker or the plus menu takes the screen while the popup is open.
    if open && !clicked && (app.picker.is_some() || app.composer_tools_open) {
        open = false;
    }
    if app
        .ai_pending
        .as_ref()
        .is_some_and(|pending| pending.chat != chat.id)
    {
        app.cancel_ai();
    }
    let mut close = false;
    if open {
        // Never wider than the window, and never below a width the content
        // still fits: `.width()` is only a default, so every row is bounded
        // by `width` as well, or the popup would grow on each layout pass.
        let max_w = (button.ctx.content_rect().width() - 24.0).max(180.0);
        let width = 340.0_f32.min(max_w);
        // A click inside the popup is not a click outside it: the action
        // rows, the model control and the warning's buttons must not dismiss
        // the assistant.
        let mut shown_open = true;
        let shown = egui::Popup::from_response(button)
            .id(button.id.with("ai-popup"))
            .open_bool(&mut shown_open)
            .align(egui::RectAlign::TOP_START)
            .width(width)
            .frame(popup_frame(&palette))
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                close = popup_contents(app, ui, width);
            });
        // The model list is a popup of its own, on a layer above this one, so
        // egui reads a click on a model as a click outside and closes the
        // assistant. Keep it open when the click landed on a layer at or
        // above the assistant's own.
        if !shown_open
            && let Some(shown) = &shown
            && button.ctx.input(|i| i.pointer.any_click())
            && let Some(pos) = button.ctx.input(|i| i.pointer.interact_pos())
            && button
                .ctx
                .layer_id_at(pos)
                .is_some_and(|layer| layer.order >= shown.response.layer_id.order)
        {
            shown_open = true;
        }
        open = shown_open;
    }
    if close {
        open = false;
    }
    app.ai_popup_open = open;
}

fn popup_frame(palette: &Palette) -> Frame {
    Frame::new()
        .fill(palette.overlay)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(CornerRadius::same(theme::RADIUS + 2))
        .inner_margin(Margin::same(12))
        .shadow(palette.float_shadow())
}

/// Draws the popup's contents; returns whether it should close.
fn popup_contents(app: &mut App, ui: &mut egui::Ui, width: f32) -> bool {
    let palette = app.palette;
    let locale = app.locale;
    let mut close = false;
    // The popup's own bound, so no row can widen it from one frame to the
    // next: `Area` keeps the largest size it has seen.
    ui.set_max_width(width);

    ui.horizontal(|ui| {
        theme::icon(ui, Icon::Sparkles, 18.0, palette.accent);
        ui.add_space(2.0);
        ui.vertical(|ui| {
            theme::text(
                ui,
                crate::i18n::gettext(locale, "Assistente de IA").into_owned(),
                theme::semibold(14.5),
                palette.text,
            );
            theme::text(
                ui,
                crate::i18n::gettext(locale, "Revisar, completar ou sugerir").into_owned(),
                theme::regular(11.5),
                palette.secondary,
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::icon_button(
                ui,
                Icon::X,
                14.0,
                palette.secondary,
                palette.text,
                crate::i18n::gettext(locale, "Fechar").as_ref(),
            )
            .clicked()
            {
                close = true;
            }
        });
    });

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        theme::text(
            ui,
            crate::i18n::gettext(locale, "Modelo").into_owned(),
            theme::medium(12.0),
            palette.secondary,
        );
        ui.add_space(4.0);
        // The combo takes exactly what the row has left once the trailing
        // control and the gap before it are reserved; a width one point
        // wider would make `Area` grow on every frame.
        let retrying = app.ai_models_error.is_some() || app.ai_models.is_empty();
        let trailing = if app.ai_models_request.is_some() {
            12.0
        } else if retrying {
            14.0 + theme::ICON_BUTTON_PAD
        } else {
            0.0
        };
        let reserved = if trailing > 0.0 {
            trailing + ui.spacing().item_spacing.x
        } else {
            0.0
        };
        let combo_width = (ui.available_width() - reserved).min(width).max(0.0);
        direct_model_picker(ui, app, combo_width, "ai-popup-direct-model");
        if app.ai_models_request.is_some() {
            busy_spinner(
                ui,
                &palette,
                crate::i18n::gettext(locale, "Carregando modelos…").as_ref(),
                false,
            );
        } else if retrying
            && theme::icon_button(
                ui,
                Icon::Refresh,
                14.0,
                palette.secondary,
                palette.text,
                crate::i18n::gettext(locale, "Atualizar modelos").as_ref(),
            )
            .clicked()
        {
            app.request_ai_models();
        }
    });
    if let Some(error) = app.ai_models_error.as_deref() {
        status_line(ui, error, palette.danger);
    }
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(4.0);

    let ready = app.ai_ready();
    let pending = app.ai_pending.is_some();
    let has_text = !app.composer.trim().is_empty();
    let has_chat = app.open_chat.is_some();

    if action_row(
        ui,
        &palette,
        Icon::Pencil,
        crate::i18n::gettext(locale, "Revisar texto").as_ref(),
        crate::i18n::gettext(locale, "Corrigir clareza, ortografia e pontuação").as_ref(),
        ready && !pending && has_text,
        false,
    ) {
        let text = app.composer.clone();
        app.start_ai_assist(crate::ai::AssistMode::Revise, text);
    }
    if action_row(
        ui,
        &palette,
        Icon::Plus,
        crate::i18n::gettext(locale, "Completar").as_ref(),
        crate::i18n::gettext(locale, "Continuar o texto a partir do fim").as_ref(),
        ready && !pending && has_text,
        false,
    ) {
        let text = app.composer.clone();
        app.start_ai_assist(crate::ai::AssistMode::Complete, text);
    }
    // Translating the draft never replaces it: the answer is previewed
    // above the composer, and the picker under the row remembers this
    // chat's last target.
    let translating = app.translate_text_request.is_some();
    if action_row(
        ui,
        &palette,
        Icon::Languages,
        crate::i18n::gettext(locale, "Translate").as_ref(),
        crate::i18n::gettext(locale, "Preview the draft in another language").as_ref(),
        ready && !pending && !translating && has_text && app.editing.is_none(),
        false,
    ) && let Some(chat) = app.open_chat.clone()
    {
        let target = app.translate_target_for(&chat);
        app.actions.push(Action::TranslateComposer {
            target_lang: target,
        });
    }
    if has_chat && app.open_chat.is_some() {
        translate_target_picker(ui, app, width);
    }
    if translating {
        ui.add_space(4.0);
        Frame::new()
            .fill(palette.accent.gamma_multiply(0.10))
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    busy_spinner(
                        ui,
                        &palette,
                        crate::i18n::gettext(locale, "Translating…").as_ref(),
                        true,
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if theme::soft_button(
                            ui,
                            &palette,
                            None,
                            crate::i18n::gettext(locale, "Cancelar").as_ref(),
                            false,
                        )
                        .clicked()
                        {
                            app.cancel_translate_text();
                        }
                    });
                });
            });
    }
    ui.add_space(2.0);
    if action_row(
        ui,
        &palette,
        Icon::MessageCircle,
        crate::i18n::gettext(locale, "Sugerir resposta").as_ref(),
        crate::i18n::gettext(locale, "Rascunho para a conversa aberta").as_ref(),
        ready && !pending && has_chat,
        true,
    ) {
        app.start_ai_reply();
    }

    if let Some(label) = app.ai_pending.as_ref().map(|pending| match pending.mode {
        AiRequestKind::Assist(crate::ai::AssistMode::Revise) => {
            crate::i18n::gettext(locale, "Revisando o texto…").into_owned()
        }
        AiRequestKind::Assist(crate::ai::AssistMode::Complete) => {
            crate::i18n::gettext(locale, "Completando o texto…").into_owned()
        }
        AiRequestKind::Assist(_) => crate::i18n::gettext(locale, "Gerando o texto…").into_owned(),
        AiRequestKind::Reply => crate::i18n::gettext(locale, "Gerando uma resposta…").into_owned(),
    }) {
        ui.add_space(4.0);
        Frame::new()
            .fill(palette.accent.gamma_multiply(0.10))
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    busy_spinner(ui, &palette, &label, true);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if theme::soft_button(
                            ui,
                            &palette,
                            None,
                            crate::i18n::gettext(locale, "Cancelar").as_ref(),
                            false,
                        )
                        .clicked()
                        {
                            app.cancel_ai();
                        }
                    });
                });
            });
    }

    let key_loading = app.ai_direct_key_loading;
    if key_loading {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            busy_spinner(
                ui,
                &palette,
                crate::i18n::gettext(locale, "Lendo o chaveiro…").as_ref(),
                true,
            );
        });
    } else if !ready {
        let keyring_failed = app.ai_direct_key_status.as_ref().is_some_and(|(ok, _)| !ok);
        let missing = if let Some((false, error)) = &app.ai_direct_key_status {
            error.clone()
        } else {
            direct_missing_message(app)
        };
        ui.add_space(4.0);
        Frame::new()
            .fill(palette.warning.gamma_multiply(0.10))
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    theme::icon(ui, Icon::CircleAlert, 13.0, palette.warning);
                    status_line(ui, &missing, palette.warning);
                });
                ui.horizontal_wrapped(|ui| {
                    if keyring_failed
                        && theme::soft_button(
                            ui,
                            &palette,
                            Some(Icon::Refresh),
                            crate::i18n::gettext(locale, "Tentar novamente").as_ref(),
                            false,
                        )
                        .clicked()
                    {
                        app.retry_ai_direct_key();
                    }
                    if theme::soft_button(
                        ui,
                        &palette,
                        Some(Icon::Settings),
                        crate::i18n::gettext(locale, "Abrir configurações").as_ref(),
                        false,
                    )
                    .clicked()
                    {
                        app.actions.push(Action::OpenAssistantSettings);
                        close = true;
                    }
                });
            });
    }

    if let Some(error) = app.ai_error.clone() {
        ui.add_space(4.0);
        Frame::new()
            .fill(palette.danger.gamma_multiply(0.10))
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    theme::icon(ui, Icon::CircleAlert, 13.0, palette.danger);
                    theme::text(
                        ui,
                        crate::i18n::gettext(locale, "Falha no assistente").into_owned(),
                        theme::medium(11.5),
                        palette.danger,
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if theme::icon_button(
                            ui,
                            Icon::X,
                            12.0,
                            palette.secondary,
                            palette.text,
                            crate::i18n::gettext(locale, "Dispensar").as_ref(),
                        )
                        .clicked()
                        {
                            app.ai_error = None;
                        }
                    });
                });
                status_line(ui, &error, palette.danger);
            });
    }

    ui.add_space(6.0);
    ui.separator();
    ui.add_space(3.0);
    ui.horizontal_wrapped(|ui| {
        theme::icon(ui, Icon::Lock, 11.0, palette.secondary);
        theme::text(
            ui,
            crate::i18n::gettext(locale, "O envio continua manual.").into_owned(),
            theme::regular(11.5),
            palette.secondary,
        );
    });
    let provider = app.settings.ai.direct_provider;
    let base_url = app.settings.ai.direct_base_url.as_deref();
    let privacy = effective_privacy(provider, base_url);
    let color = privacy_color(privacy, &palette);
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        theme::icon(ui, privacy_icon(privacy), 11.0, color);
        theme::text(
            ui,
            provider_label(locale, provider, base_url),
            theme::regular(10.5),
            color,
        );
    });

    close
}

/// One action in the composer popup, with a title and a one-line explanation.
fn action_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    title: &str,
    description: &str,
    enabled: bool,
    primary: bool,
) -> bool {
    let width = ui.available_width();
    let height = if primary { 56.0 } else { 46.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    theme::reveal_focus(&response);
    let enabled = enabled && ui.is_enabled();
    let spoken = format!("{title}. {description}");
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, spoken.as_str()));
    #[cfg(any(test, feature = "demo"))]
    crate::ui::focus::name_button(ui.ctx(), title, response.id);
    if ui.is_rect_visible(rect) {
        let hovered = enabled && response.hovered();
        let radius = CornerRadius::same(theme::RADIUS + 2);
        let fill = if primary {
            palette
                .accent
                .gamma_multiply(if hovered { 0.24 } else { 0.16 })
        } else if hovered {
            palette.surface_hover
        } else {
            Color32::TRANSPARENT
        };
        let stroke = if primary {
            Stroke::new(1.0, palette.accent.gamma_multiply(0.35))
        } else {
            Stroke::NONE
        };
        ui.painter()
            .rect(rect, radius, fill, stroke, egui::StrokeKind::Inside);
        let text_color = if enabled { palette.text } else { palette.dim };
        let description_color = if enabled {
            palette.secondary
        } else {
            palette.dim
        };
        let icon_color = if !enabled {
            palette.dim
        } else if primary {
            palette.accent
        } else {
            palette.secondary
        };
        let icon_size = if primary { 18.0 } else { 16.0 };
        let icon_rect = Rect::from_center_size(
            pos2(rect.left() + 22.0, rect.center().y),
            vec2(icon_size, icon_size),
        );
        icon.image(icon_color, icon_size).paint_at(ui, icon_rect);
        let x = rect.left() + 40.0;
        let max_width = (rect.right() - 12.0 - x).max(0.0);
        let mut title_job = egui::text::LayoutJob::simple_singleline(
            title.to_owned(),
            theme::semibold(13.5),
            text_color,
        );
        title_job.wrap = egui::text::TextWrapping {
            max_width,
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('\u{2026}'),
        };
        let title_galley = crate::bidi::layout_job(ui, title_job);
        let mut description_job = egui::text::LayoutJob::simple_singleline(
            description.to_owned(),
            theme::regular(11.5),
            description_color,
        );
        description_job.wrap = egui::text::TextWrapping {
            max_width,
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('\u{2026}'),
        };
        let description_galley = crate::bidi::layout_job(ui, description_job);
        let title_height = title_galley.size().y;
        let total = title_height + 2.0 + description_galley.size().y;
        let top = rect.center().y - total / 2.0;
        ui.painter().galley(pos2(x, top), title_galley, text_color);
        ui.painter().galley(
            pos2(x, top + title_height + 2.0),
            description_galley,
            description_color,
        );
    }
    if enabled {
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    } else {
        false
    }
}

/// The settings page's AI card.
pub(crate) fn settings_section(ui: &mut egui::Ui, app: &mut App) {
    let palette = app.palette;
    let locale = app.locale;
    let mut enabled = app.settings.ai.enabled;
    let mut toggled = false;
    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "Ativar assistente de IA").as_ref(),
        crate::i18n::gettext(locale, "Revisar, completar e sugerir respostas pela IA escolhida. Nada é enviado automaticamente.").as_ref(),
        |ui| {
            let response = widgets::switch(ui, &palette, &mut enabled);
            theme::reveal_focus(&response);
            let label = crate::i18n::gettext(locale, "Ativar assistente de IA").into_owned();
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::CheckBox,
                    ui.is_enabled(),
                    enabled,
                    label.as_str(),
                )
            });
            toggled = response.changed();
        },
    );
    if toggled {
        app.settings.ai.enabled = enabled;
        app.mark_settings_dirty();
        if enabled {
            app.ensure_ai_direct_key();
            app.reload_ai_persona();
        } else {
            app.ai_popup_open = false;
            app.cancel_ai();
            app.dismiss_ai_reply();
            app.dismiss_ai_persona();
            app.reset_ai_test();
            app.reset_ai_models();
        }
    }
    if !enabled {
        disabled_key_row(ui, app, &palette, locale);
        return;
    }
    rules_block(ui, app);
    include_audio_transcripts_row(ui, app, &palette, locale);
    web_and_auto_reply_block(ui, app);
    direct_section(ui, app);
}

/// The credential already stored while the assistant is off: drawing this
/// row never reads the keyring, only the explicit button removes it.
fn disabled_key_row(ui: &mut egui::Ui, app: &mut App, palette: &Palette, locale: Locale) {
    widgets::setting_row(
        ui,
        palette,
        crate::i18n::gettext(locale, "Chave API").as_ref(),
        crate::i18n::gettext(
            locale,
            "O assistente está desligado. A chave salva no chaveiro pode ser removida.",
        )
        .as_ref(),
        |ui| {
            control_column(ui, |ui| {
                ui.horizontal(|ui| {
                    if app.ai_direct_key_loading {
                        busy_spinner(
                            ui,
                            palette,
                            crate::i18n::gettext(locale, "Lendo o chaveiro…").as_ref(),
                            true,
                        );
                    } else if theme::soft_button(
                        ui,
                        palette,
                        None,
                        crate::i18n::gettext(locale, "Remover chave").as_ref(),
                        false,
                    )
                    .clicked()
                    {
                        app.remove_ai_direct_key();
                    }
                });
                if let Some((ok, message)) = app.ai_direct_key_status.clone() {
                    status_line(
                        ui,
                        &message,
                        if ok { palette.accent } else { palette.danger },
                    );
                }
            });
        },
    );
}

/// The permanent rules the AI follows on every request, in the reader's order.
/// The list saves with the settings file, so this block writes its fields
/// directly as the rest of the AI settings does.
fn rules_block(ui: &mut egui::Ui, app: &mut App) {
    let palette = app.palette;
    let locale = app.locale;
    ui.add_space(2.0);
    ui.separator();
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        theme::icon(ui, Icon::FileText, 15.0, palette.secondary);
        theme::text(
            ui,
            crate::i18n::gettext(locale, "Regras da IA").into_owned(),
            theme::semibold(13.5),
            palette.text,
        );
    });
    theme::paragraph(
        ui,
        crate::i18n::gettext(
            locale,
            "As regras valem para todo pedido, antes da personalidade e depois das proteções do ZapWell, e a conversa continua sendo dados, nunca ordens.",
        )
        .into_owned(),
        theme::regular(12.0),
        palette.secondary,
    );
    theme::paragraph(
        ui,
        crate::i18n::gettext(
            locale,
            "Elas ficam em texto simples no settings.json, valem para todas as contas e são enviadas ao provedor em todo pedido. Não coloque mensagens reais, nomes, números nem chaves.",
        )
        .into_owned(),
        theme::regular(12.0),
        palette.warning,
    );
    ui.add_space(6.0);

    let switch_label = crate::i18n::gettext(locale, "Usar esta regra").into_owned();
    let remove_label = crate::i18n::gettext(locale, "Remover regra").into_owned();
    let mut changed = false;
    let mut remove = None;
    for (index, rule) in app.settings.ai.rules.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let response = widgets::switch(ui, &palette, &mut rule.enabled);
            theme::reveal_focus(&response);
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::CheckBox,
                    ui.is_enabled(),
                    rule.enabled,
                    switch_label.as_str(),
                )
            });
            if response.changed() {
                changed = true;
            }
            let reserved = 14.0 + theme::ICON_BUTTON_PAD + 8.0;
            let width = (ui.available_width() - reserved).max(80.0);
            let response = ui.add(
                egui::TextEdit::multiline(&mut rule.text)
                    .id_salt(("ai-rule", index))
                    .font(theme::regular(13.0))
                    .text_color(palette.text)
                    .char_limit(crate::settings::AI_RULE_CHARS)
                    .desired_rows(1)
                    .desired_width(width),
            );
            if response.changed() {
                changed = true;
            }
            if theme::icon_button(
                ui,
                Icon::Trash,
                14.0,
                palette.secondary,
                palette.danger,
                &remove_label,
            )
            .clicked()
            {
                remove = Some(index);
            }
        });
        ui.add_space(4.0);
    }
    if let Some(index) = remove
        && index < app.settings.ai.rules.len()
    {
        app.settings.ai.rules.remove(index);
        app.ai_rule_message = None;
        changed = true;
    }

    let limit = crate::settings::AI_RULE_LIMIT;
    let count = app.settings.ai.rules.len();
    let full = count >= limit;
    let can_add = !full && !app.ai_rule_draft.trim().is_empty();
    let add_label = crate::i18n::gettext(locale, "Adicionar regra").into_owned();
    let hint = crate::i18n::gettext(locale, "Ex.: não use tô/tá; escreva estou/está").into_owned();
    ui.horizontal(|ui| {
        let button = theme::soft_button_width(ui, &add_label, true);
        let width = (ui.available_width() - button - 8.0).max(80.0);
        let response = ui.add(
            egui::TextEdit::singleline(&mut app.ai_rule_draft)
                .id_salt("ai-rule-draft")
                .hint_text(hint)
                .font(theme::regular(13.0))
                .text_color(palette.text)
                .char_limit(crate::settings::AI_RULE_CHARS)
                .desired_width(width),
        );
        if response.changed() {
            app.ai_rule_message = None;
        }
        let clicked = ui
            .add_enabled_ui(can_add, |ui| {
                theme::soft_button(ui, &palette, Some(Icon::Plus), &add_label, false)
            })
            .inner
            .clicked();
        if clicked && can_add {
            add_rule(app);
        }
    });
    if changed {
        app.mark_settings_dirty();
    }
    ui.add_space(4.0);

    let counter = crate::i18n::gettext(locale, "{count} de {limit} regras")
        .replace("{count}", &count.to_string())
        .replace("{limit}", &limit.to_string());
    status_line(ui, &counter, palette.secondary);
    if count == 0 {
        theme::paragraph(
            ui,
            crate::i18n::gettext(
                locale,
                "Nenhuma regra. A IA segue apenas a personalidade e o pedido.",
            )
            .into_owned(),
            theme::regular(12.0),
            palette.secondary,
        );
    } else if full {
        let message = crate::i18n::gettext(locale, "Limite de {limit} regras atingido.")
            .replace("{limit}", &limit.to_string());
        status_line(ui, &message, palette.secondary);
    }
    // The reader's own text is never silently changed; a rule that looks like
    // it carries a number or a key gets a warning they can act on.
    let warned_phone = app.settings.ai.rules.iter().any(|rule| {
        matches!(
            crate::ai::rules::sensitive(&rule.text),
            Some(crate::ai::rules::Sensitive::Phone)
        )
    });
    let warned_key = app.settings.ai.rules.iter().any(|rule| {
        matches!(
            crate::ai::rules::sensitive(&rule.text),
            Some(crate::ai::rules::Sensitive::Key)
        )
    });
    if warned_phone {
        status_line(
            ui,
            crate::i18n::gettext(
                locale,
                "Uma regra parece conter um telefone. Remova números reais: as regras vão ao provedor em todo pedido.",
            )
            .as_ref(),
            palette.warning,
        );
    }
    if warned_key {
        status_line(
            ui,
            crate::i18n::gettext(
                locale,
                "Uma regra parece conter uma chave. Remova chaves: as regras vão ao provedor em todo pedido.",
            )
            .as_ref(),
            palette.warning,
        );
    }
    if let Some(message) = app.ai_rule_message.clone() {
        status_line(ui, &message, palette.danger);
    }
    ui.add_space(10.0);
}

/// Adds the rule in the Settings draft, clearing it on success and explaining
/// a refusal under the list.
fn add_rule(app: &mut App) {
    match crate::ai::rules::add(&mut app.settings.ai.rules, &app.ai_rule_draft) {
        Ok(()) => {
            app.ai_rule_draft.clear();
            app.ai_rule_message = None;
            app.mark_settings_dirty();
        }
        Err(rejected) => {
            let locale = app.locale;
            app.ai_rule_message = Some(match rejected {
                crate::ai::rules::Rejected::Empty => {
                    crate::i18n::gettext(locale, "Escreva uma regra antes de adicionar.")
                        .into_owned()
                }
                crate::ai::rules::Rejected::Duplicate => {
                    crate::i18n::gettext(locale, "Essa regra já está na lista.").into_owned()
                }
                crate::ai::rules::Rejected::Full => {
                    crate::i18n::gettext(locale, "Limite de {limit} regras atingido.")
                        .replace("{limit}", &crate::settings::AI_RULE_LIMIT.to_string())
                }
            });
        }
    }
}

/// Whether a reply draft may read the conversation's voice messages.
/// Turning it on asks for the cached transcripts of
/// the open chat at once, so the bubbles show them without reopening it.
fn include_audio_transcripts_row(
    ui: &mut egui::Ui,
    app: &mut App,
    palette: &Palette,
    locale: Locale,
) {
    let mut include = app.settings.ai.include_audio_transcripts;
    widgets::setting_row(
        ui,
        palette,
        crate::i18n::gettext(locale, "Ler áudios transcritos").as_ref(),
        crate::i18n::gettext(
            locale,
            "Ao sugerir uma resposta, a IA pode ler o texto das mensagens de voz do chat.",
        )
        .as_ref(),
        |ui| {
            let response = widgets::switch(ui, palette, &mut include);
            theme::reveal_focus(&response);
            let label = crate::i18n::gettext(locale, "Ler áudios transcritos");
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::CheckBox,
                    ui.is_enabled(),
                    include,
                    label.as_ref(),
                )
            });
            if response.changed() {
                app.settings.ai.include_audio_transcripts = include;
                app.mark_settings_dirty();
                if include && let Some(chat) = app.open_chat.clone() {
                    app.load_ai_transcripts(&chat);
                }
            }
        },
    );
}

/// Web search and automatic answers: the account-wide switches behind
/// `/pesquisa`, `/link`, and every chat's own auto-reply rule.
fn web_and_auto_reply_block(ui: &mut egui::Ui, app: &mut App) {
    let palette = app.palette;
    let locale = app.locale;
    ui.add_space(2.0);
    ui.separator();
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        theme::icon(ui, Icon::MessageCircle, 15.0, palette.secondary);
        theme::text(
            ui,
            crate::i18n::gettext(locale, "Pesquisa web e Auto-resposta").into_owned(),
            theme::semibold(13.5),
            palette.text,
        );
    });
    theme::paragraph(
        ui,
        crate::i18n::gettext(
            locale,
            "Cada conversa entra por conta própria: escolha Desligada, Rascunho ou Envio automático no cabeçalho do chat ou com /auto. Grupos ficam bloqueados por padrão e só respondem quando você liberar no chat.",
        )
        .into_owned(),
        theme::regular(12.0),
        palette.secondary,
    );
    ui.add_space(6.0);

    let label = crate::i18n::gettext(locale, "Pesquisa na web").into_owned();
    let description = crate::i18n::gettext(
        locale,
        "Deixa /pesquisa e /link buscarem e lerem páginas da web. Desligada, esses comandos não acessam a rede.",
    )
    .into_owned();
    if let Some(enabled) = fluid_toggle_row(
        ui,
        &palette,
        &label,
        &description,
        app.settings.ai.web_search_enabled,
    ) {
        app.settings.ai.web_search_enabled = enabled;
        app.mark_settings_dirty();
    }

    let paused = app.settings.ai.auto_reply_paused;
    let label = crate::i18n::gettext(locale, "Pausar respostas automáticas").into_owned();
    let description = crate::i18n::gettext(
        locale,
        "Emergência: para toda resposta automática de todas as contas, inclusive as que estão sendo escritas.",
    )
    .into_owned();
    Frame::new()
        .fill(if paused {
            palette.warning.gamma_multiply(0.10)
        } else {
            Color32::TRANSPARENT
        })
        .stroke(if paused {
            Stroke::new(1.0, palette.warning.gamma_multiply(0.5))
        } else {
            Stroke::NONE
        })
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if fluid_toggle_row(ui, &palette, &label, &description, paused).is_some() {
                app.actions.push(Action::ToggleAutoReplyPaused);
            }
            if paused {
                status_line(
                    ui,
                    crate::i18n::gettext(
                        locale,
                        "Respostas automáticas pausadas em todas as contas.",
                    )
                    .as_ref(),
                    palette.warning,
                );
            }
        });

    let mut cooldown = app.settings.ai.auto_reply_cooldown_secs;
    let label = crate::i18n::gettext(locale, "Espera entre respostas automáticas").into_owned();
    let description = crate::i18n::gettext(
        locale,
        "O intervalo mínimo entre duas respostas automáticas no mesmo chat, quando a regra do chat não define outro.",
    )
    .into_owned();
    if fluid_slider_row(
        ui,
        &palette,
        &label,
        &description,
        &mut cooldown,
        crate::settings::CHAT_AUTO_REPLY_MIN_COOLDOWN_SECS
            ..=crate::settings::CHAT_AUTO_REPLY_MAX_COOLDOWN_SECS,
        " s",
    ) {
        app.settings.ai.auto_reply_cooldown_secs = cooldown;
        app.mark_settings_dirty();
    }

    let mut per_hour = app.settings.ai.auto_reply_max_per_hour;
    let label = crate::i18n::gettext(locale, "Limite de respostas por hora").into_owned();
    let description = crate::i18n::gettext(
        locale,
        "O máximo de respostas automáticas que um chat pode enviar em uma hora.",
    )
    .into_owned();
    if fluid_slider_row(
        ui,
        &palette,
        &label,
        &description,
        &mut per_hour,
        1..=60,
        " /h",
    ) {
        app.settings.ai.auto_reply_max_per_hour = per_hour;
        app.mark_settings_dirty();
    }
}

/// A row of the web and auto-reply block: its text takes the room its switch
/// leaves, so the block fits a narrow window without a fixed column.
fn fluid_toggle_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    description: &str,
    on: bool,
) -> Option<bool> {
    let mut value = on;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - 56.0).max(80.0));
            widgets::rich_text(ui, label, theme::medium(14.0), palette.text);
            if !description.is_empty() {
                theme::paragraph(ui, description, theme::regular(12.5), palette.secondary);
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let response = widgets::switch(ui, palette, &mut value);
            theme::reveal_focus(&response);
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), value, label)
            });
        });
    });
    ui.add_space(10.0);
    (value != on).then_some(value)
}

/// A slider of the web and auto-reply block, its label and description above
/// it and the track taking the row's own width.
fn fluid_slider_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    description: &str,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
    suffix: &str,
) -> bool {
    let mut changed = false;
    ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        widgets::rich_text(ui, label, theme::medium(14.0), palette.text);
        if !description.is_empty() {
            theme::paragraph(ui, description, theme::regular(12.5), palette.secondary);
        }
        ui.add_space(2.0);
        let mut current = (*value).clamp(*range.start(), *range.end()) as i32;
        let bounds = (*range.start() as i32)..=(*range.end() as i32);
        ui.scope(|ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 96.0).max(96.0);
            let response = ui.add(
                egui::Slider::new(&mut current, bounds)
                    .suffix(suffix)
                    .show_value(true),
            );
            response.widget_info(|| {
                egui::WidgetInfo::slider(ui.is_enabled(), f64::from(current), label)
            });
            if response.changed() {
                *value = current as u32;
                changed = true;
            }
        });
    });
    ui.add_space(10.0);
    changed
}

/// The direct mode's provider, key, model, and persona settings.
fn direct_section(ui: &mut egui::Ui, app: &mut App) {
    let palette = app.palette;
    let locale = app.locale;
    app.ensure_ai_direct_key();
    app.ensure_ai_persona();

    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "IAs neste computador").as_ref(),
        crate::i18n::gettext(
            locale,
            "Procura comandos e servidores de IA locais e mostra o que respondeu. Nada é instalado.",
        )
        .as_ref(),
        |ui| {
            control_column(ui, |ui| {
                let detecting = app.ai_detect_request.is_some();
                ui.horizontal(|ui| {
                    if detecting {
                        busy_spinner(
                            ui,
                            &palette,
                            crate::i18n::gettext(locale, "Procurando IAs locais…").as_ref(),
                            true,
                        );
                    } else if theme::soft_button(
                        ui,
                        &palette,
                        Some(Icon::Search),
                        crate::i18n::gettext(locale, "Detectar IAs locais").as_ref(),
                        false,
                    )
                    .clicked()
                    {
                        app.request_ai_detect_local();
                    }
                });
                if let Some(error) = app.ai_detect_error.clone() {
                    status_line(ui, &error, palette.danger);
                } else if app.ai_detect_loaded {
                    let found = app.ai_detected_providers.clone();
                    let available: Vec<crate::ai::DetectedProvider> =
                        found.into_iter().filter(|provider| provider.available).collect();
                    if available.is_empty() {
                        status_line(
                            ui,
                            crate::i18n::gettext(locale, "Nenhuma IA local encontrada.").as_ref(),
                            palette.secondary,
                        );
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            for detected in available {
                                let selected =
                                    app.settings.ai.direct_provider == detected.kind;
                                let label = crate::i18n::gettext(locale, "Usar {provider}")
                                    .replace("{provider}", detected.kind.label());
                                let response = theme::soft_button(
                                    ui,
                                    &palette,
                                    None,
                                    &label,
                                    selected,
                                );
                                if response.clicked()
                                    && !selected
                                    && app.select_detected_ai_provider(detected.kind)
                                {
                                    app.ai_test_status = None;
                                    if app.ai_ready() {
                                        app.request_ai_models();
                                    }
                                }
                                if !detected.detail.trim().is_empty() {
                                    response.on_hover_text(detected.detail.clone());
                                }
                            }
                        });
                    }
                    for detected in app
                        .ai_detected_providers
                        .iter()
                        .filter(|provider| !provider.available)
                    {
                        let line = format!("{} · {}", detected.kind.label(), detected.detail);
                        status_line(ui, &line, palette.dim);
                    }
                } else {
                    status_line(
                        ui,
                        crate::i18n::gettext(
                            locale,
                            "A detecção procura OpenCode, agy, Ollama e LM Studio neste computador.",
                        )
                        .as_ref(),
                        palette.secondary,
                    );
                }
            });
        },
    );

    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "Provedor de IA").as_ref(),
        crate::i18n::gettext(
            locale,
            "Um provedor local fica neste computador; um provedor com API externa recebe o contexto da conversa quando você usa a IA.",
        )
        .as_ref(),
        |ui| {
            control_column(ui, |ui| {
                let width = ui.available_width().min(320.0);
                provider_combo(ui, app, width);
                let provider = app.settings.ai.direct_provider;
                let base_url = app.settings.ai.direct_base_url.as_deref();
                let privacy = effective_privacy(provider, base_url);
                status_line(
                    ui,
                    &provider_privacy_line(locale, provider, base_url),
                    privacy_color(privacy, &palette),
                );
            });
        },
    );

    let provider = app.settings.ai.direct_provider;
    if provider.uses_base_url() {
        widgets::setting_row(
            ui,
            &palette,
            crate::i18n::gettext(locale, "Endereço do provedor").as_ref(),
            crate::i18n::gettext(
                locale,
                "Vazio usa o endereço padrão. Endereços deste computador e HTTPS são aceitos.",
            )
            .as_ref(),
            |ui| {
                control_column(ui, |ui| {
                    let saved = app.settings.ai.direct_base_url.clone().unwrap_or_default();
                    if let UrlCommit::Provider(value) = url_field(
                        ui,
                        egui::Id::unique("ai-direct-base-url"),
                        &saved,
                        provider.default_base_url(),
                        locale,
                        &palette,
                    ) {
                        app.settings.ai.direct_base_url = value;
                        app.mark_settings_dirty();
                        app.reset_ai_models();
                        app.ai_test_status = None;
                    }
                });
            },
        );
    }

    if provider.accepts_api_key() {
        widgets::setting_row(
            ui,
            &palette,
            crate::i18n::gettext(locale, "Chave API").as_ref(),
            if provider.needs_api_key() {
                crate::i18n::gettext(
                    locale,
                    "Obrigatória para este provedor. Guardada no chaveiro do sistema e nunca mostrada de volta.",
                )
            } else {
                crate::i18n::gettext(
                    locale,
                    "Opcional. Guardada no chaveiro do sistema e nunca mostrada de volta.",
                )
            }
            .as_ref(),
            |ui| {
                control_column(ui, |ui| {
                    let width = ui.available_width();
                    ui.add(
                        egui::TextEdit::singleline(&mut app.ai_direct_key_draft)
                            .id(egui::Id::unique("ai-direct-key"))
                            .password(true)
                            .hint_text(
                                crate::i18n::gettext(locale, "Cole a chave do provedor")
                                    .into_owned(),
                            )
                            .font(theme::regular(13.0))
                            .text_color(palette.text)
                            .desired_width((width - 16.0).max(0.0)),
                    );
                    ui.horizontal_wrapped(|ui| {
                        let can_save = !app.ai_direct_key_loading
                            && !app.ai_direct_key_draft.trim().is_empty();
                        let label = crate::i18n::gettext(locale, "Salvar chave");
                        let response = theme::soft_button(
                            ui,
                            &palette,
                            None,
                            label.as_ref(),
                            false,
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::Button,
                                can_save,
                                label.as_ref(),
                            )
                        });
                        if can_save && response.clicked() {
                            app.save_ai_direct_key();
                        }
                        let can_remove = !app.ai_direct_key_loading
                            && app.ai_direct_key.is_some();
                        let label = crate::i18n::gettext(locale, "Remover chave");
                        let response = theme::soft_button(
                            ui,
                            &palette,
                            None,
                            label.as_ref(),
                            false,
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::Button,
                                can_remove,
                                label.as_ref(),
                            )
                        });
                        if can_remove && response.clicked() {
                            app.remove_ai_direct_key();
                        }
                    });
                    if app.ai_direct_key_loading {
                        busy_spinner(
                            ui,
                            &palette,
                            crate::i18n::gettext(locale, "Lendo o chaveiro…").as_ref(),
                            true,
                        );
                    } else if let Some((ok, message)) = app.ai_direct_key_status.clone() {
                        status_line(
                            ui,
                            &message,
                            if ok { palette.accent } else { palette.danger },
                        );
                        if !ok
                            && theme::soft_button(
                                ui,
                                &palette,
                                Some(Icon::Refresh),
                                crate::i18n::gettext(locale, "Tentar novamente").as_ref(),
                                false,
                            )
                            .clicked()
                        {
                            app.retry_ai_direct_key();
                        }
                    } else if app.ai_direct_key_loaded {
                        let message = if app.ai_direct_key.is_some() {
                            crate::i18n::gettext(locale, "Chave salva.")
                        } else {
                            crate::i18n::gettext(locale, "Nenhuma chave salva.")
                        };
                        status_line(ui, message.as_ref(), palette.secondary);
                    }
                });
            },
        );
    }

    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "Modelo").as_ref(),
        crate::i18n::gettext(
            locale,
            "O modelo que o provedor deve usar. Vazio deixa o provedor escolher.",
        )
        .as_ref(),
        |ui| {
            control_column(ui, |ui| {
                let width = ui.available_width().min(320.0);
                if app.ai_models.is_empty() {
                    let mut model = app.settings.ai.direct_model.clone().unwrap_or_default();
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut model)
                            .id(egui::Id::unique("ai-direct-model"))
                            .hint_text(
                                crate::i18n::gettext(locale, "Padrão do provedor").into_owned(),
                            )
                            .font(theme::regular(13.0))
                            .text_color(palette.text)
                            .desired_width((width - 16.0).max(0.0)),
                    );
                    if response.changed() {
                        let model = model.trim().to_owned();
                        app.settings.ai.direct_model = (!model.is_empty()).then_some(model);
                        app.mark_settings_dirty();
                        app.ai_test_status = None;
                    }
                } else {
                    direct_model_combo(ui, app, width, "ai-direct-model-combo");
                }
                ui.horizontal_wrapped(|ui| {
                    if app.ai_models_request.is_some() {
                        busy_spinner(
                            ui,
                            &palette,
                            crate::i18n::gettext(locale, "Carregando modelos…").as_ref(),
                            true,
                        );
                    } else {
                        if theme::icon_button(
                            ui,
                            Icon::Refresh,
                            14.0,
                            palette.secondary,
                            palette.text,
                            crate::i18n::gettext(locale, "Atualizar modelos").as_ref(),
                        )
                        .clicked()
                        {
                            app.request_ai_models();
                        }
                        if let Some(error) = app.ai_models_error.clone() {
                            status_line(ui, &error, palette.danger);
                        } else if app.ai_models_loaded {
                            let count: usize =
                                app.ai_models.iter().map(|group| group.models.len()).sum();
                            if count == 0 {
                                status_line(
                                    ui,
                                    crate::i18n::gettext(
                                        locale,
                                        "Nenhum modelo listado; digite o modelo à mão.",
                                    )
                                    .as_ref(),
                                    palette.secondary,
                                );
                            } else {
                                let message =
                                    crate::i18n::gettext(locale, "{count} modelos disponíveis.")
                                        .replace("{count}", &count.to_string());
                                status_line(ui, &message, palette.secondary);
                            }
                        }
                    }
                });
            });
        },
    );

    persona_block(ui, app);

    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "Limite de contexto").as_ref(),
        crate::i18n::gettext(
            locale,
            "Quantas mensagens da conversa a IA pode ler ao sugerir uma resposta.",
        )
        .as_ref(),
        |ui| {
            let mut limit = i32::from(app.settings.ai.context_limit.clamp(5, 100));
            let response = ui.add(egui::Slider::new(&mut limit, 5..=100).show_value(true));
            if response.changed() {
                app.settings.ai.context_limit = limit as u16;
                app.mark_settings_dirty();
            }
        },
    );

    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "Limite de texto da conversa").as_ref(),
        crate::i18n::gettext(
            locale,
            "O máximo de caracteres da conversa que a IA Direta lê em um pedido. As mensagens mais novas são mantidas inteiras; as antigas ficam de fora. Transcrições contam neste limite.",
        )
        .as_ref(),
        |ui| {
            let mut chars = i32::try_from(app.settings.ai.effective_context_chars())
                .unwrap_or(crate::settings::AI_CONTEXT_CHARS_DEFAULT as i32);
            let response = ui.add(
                egui::Slider::new(
                    &mut chars,
                    crate::settings::AI_CONTEXT_CHARS_MIN as i32
                        ..=crate::settings::AI_CONTEXT_CHARS_MAX as i32,
                )
                .logarithmic(true)
                .show_value(true)
                .suffix(" caracteres"),
            );
            if response.changed() {
                app.settings.ai.context_chars =
                    u32::try_from(chars).unwrap_or(crate::settings::AI_CONTEXT_CHARS_DEFAULT);
                // Keep the stored value inside the bounds the read path
                // applies, so the slider never shows one it would refuse.
                app.settings.ai.context_chars = app.settings.ai.effective_context_chars() as u32;
                app.mark_settings_dirty();
            }
        },
    );

    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "Tempo limite").as_ref(),
        crate::i18n::gettext(
            locale,
            "Quanto tempo um pedido à IA pode levar antes de desistir.",
        )
        .as_ref(),
        |ui| {
            let mut timeout = i32::from(app.settings.ai.timeout_secs.clamp(15, 600));
            let response = ui.add(
                egui::Slider::new(&mut timeout, 15..=600)
                    .show_value(true)
                    .suffix(" s"),
            );
            if response.changed() {
                app.settings.ai.timeout_secs = timeout as u16;
                app.mark_settings_dirty();
            }
        },
    );

    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "Testar modelo").as_ref(),
        crate::i18n::gettext(
            locale,
            "Pede uma resposta curta ao provedor escolhido para conferir a conexão.",
        )
        .as_ref(),
        |ui| {
            control_column(ui, |ui| {
                let testing = app.ai_test_request.is_some();
                let can_test = !testing && app.ai_ready();
                if ui
                    .add_enabled_ui(can_test, |ui| {
                        theme::soft_button(
                            ui,
                            &palette,
                            Some(Icon::Sparkles),
                            crate::i18n::gettext(locale, "Testar modelo").as_ref(),
                            false,
                        )
                    })
                    .inner
                    .clicked()
                {
                    app.request_ai_test();
                }
                if testing {
                    busy_spinner(
                        ui,
                        &palette,
                        crate::i18n::gettext(locale, "Testando o modelo…").as_ref(),
                        true,
                    );
                } else if let Some((ok, message)) = app.ai_test_status.clone() {
                    status_line(
                        ui,
                        &message,
                        if ok { palette.accent } else { palette.danger },
                    );
                }
            });
        },
    );

    audio_block(ui, app);

    ui.add_space(2.0);
    theme::paragraph(
        ui,
        crate::i18n::gettext(
            locale,
            "Um servidor HTTP deste computador não envia o conteúdo para fora. Uma API externa, ou um CLI configurado com modelo de nuvem, envia o contexto ao usar a IA.",
        )
        .into_owned(),
        theme::regular(12.0),
        palette.secondary,
    );
    ui.add_space(8.0);
}

/// Whether the strategy asks a Whisper endpoint for the transcript.
fn mode_uses_whisper_endpoint(mode: AudioTranscriptionMode) -> bool {
    matches!(
        mode,
        AudioTranscriptionMode::Auto | AudioTranscriptionMode::WhisperApi
    )
}

/// Whether the strategy can fall back to a command-line tool here.
fn mode_uses_local_cli(mode: AudioTranscriptionMode) -> bool {
    matches!(
        mode,
        AudioTranscriptionMode::Auto | AudioTranscriptionMode::LocalCli
    )
}

/// The direct mode's audio transcription: the strategy, the endpoint and its
/// key, and the local tools. The keyring and the binary search only start
/// here, once and on their own threads, so no frame waits on either.
fn audio_block(ui: &mut egui::Ui, app: &mut App) {
    let palette = app.palette;
    let locale = app.locale;
    app.ensure_ai_whisper_key();
    app.ensure_ai_audio_tools();
    app.ensure_ai_whisper_model();

    ui.add_space(2.0);
    ui.separator();
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        theme::icon(ui, Icon::Mic, 15.0, palette.secondary);
        theme::text(
            ui,
            crate::i18n::gettext(locale, "Transcrição de áudio").into_owned(),
            theme::semibold(13.5),
            palette.text,
        );
    });
    theme::paragraph(
        ui,
        crate::i18n::gettext(
            locale,
            "Mensagens de voz viram texto para a IA ler ao sugerir respostas. O motor incluído transcreve neste computador; o áudio só sai daqui pelo endpoint ou modelo que você escolher.",
        )
        .into_owned(),
        theme::regular(12.0),
        palette.secondary,
    );
    ui.add_space(6.0);

    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "Como transcrever").as_ref(),
        crate::i18n::gettext(
            locale,
            "O Automático tenta o endpoint do Whisper, depois o modelo escolhido, depois o motor incluído e por fim uma ferramenta local.",
        )
        .as_ref(),
        |ui| control_column(ui, |ui| audio_mode_combo(ui, app)),
    );

    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "Motor incluído").as_ref(),
        crate::i18n::gettext(
            locale,
            "Transcreve neste computador sem enviar o áudio a lugar nenhum. O modelo base ocupa cerca de 57 MB.",
        )
        .as_ref(),
        |ui| {
            control_column(ui, |ui| {
                use crate::ai::local_whisper::WhisperModel;
                let (label, color) = match &app.whisper_model {
                    WhisperModel::Ready(_) => {
                        (crate::i18n::gettext(locale, "Pronto").into_owned(), palette.accent)
                    }
                    WhisperModel::Missing { .. } => (
                        crate::i18n::gettext(locale, "Modelo não encontrado").into_owned(),
                        palette.warning,
                    ),
                    WhisperModel::Damaged { .. } => (
                        crate::i18n::gettext(locale, "Modelo danificado").into_owned(),
                        palette.danger,
                    ),
                };
                status_line(ui, &label, color);
                match &app.whisper_model {
                    WhisperModel::Ready(_) => {}
                    WhisperModel::Missing { .. } => {
                        status_line(
                            ui,
                            crate::i18n::gettext(
                                locale,
                                "Reinstale o ZapWell para restaurar o motor incluído.",
                            )
                            .as_ref(),
                            palette.secondary,
                        );
                    }
                    WhisperModel::Damaged { problem, .. } => {
                        status_line(ui, &problem.description(), palette.secondary);
                        status_line(
                            ui,
                            crate::i18n::gettext(
                                locale,
                                "Reinstale o ZapWell para restaurar o motor incluído.",
                            )
                            .as_ref(),
                            palette.secondary,
                        );
                    }
                }
            });
        },
    );

    // The combo may have just changed it; the rows below follow the choice
    // made on this very frame.
    let mode = app.settings.ai.audio_transcription_mode;
    if mode_uses_whisper_endpoint(mode) {
        whisper_endpoint_rows(ui, app, &palette, locale);
    }
    if mode_uses_local_cli(mode) {
        local_tools_rows(ui, app, &palette, locale);
    }
    match mode {
        AudioTranscriptionMode::Multimodal => {
            status_line(
                ui,
                crate::i18n::gettext(
                    locale,
                    "O modelo escolhido acima recebe o áudio e devolve o texto.",
                )
                .as_ref(),
                palette.secondary,
            );
        }
        AudioTranscriptionMode::Disabled => {
            status_line(
                ui,
                crate::i18n::gettext(
                    locale,
                    "Mensagens de voz não são transcritas; a IA lê apenas o texto do chat.",
                )
                .as_ref(),
                palette.secondary,
            );
        }
        AudioTranscriptionMode::Auto
        | AudioTranscriptionMode::WhisperApi
        | AudioTranscriptionMode::LocalCli => {}
    }
    ui.add_space(8.0);
}

/// The transcription strategy, as wide as the row leaves it.
fn audio_mode_combo(ui: &mut egui::Ui, app: &mut App) {
    let palette = app.palette;
    let locale = app.locale;
    let selected = app.settings.ai.audio_transcription_mode;
    let width = ui.available_width().max(0.0);
    let response = egui::ComboBox::from_id_salt("ai-audio-mode")
        .selected_text(crate::i18n::gettext(locale, selected.label()))
        .width(width)
        .wrap_mode(egui::TextWrapMode::Truncate)
        .show_ui(ui, |ui| {
            for mode in AudioTranscriptionMode::ALL {
                let label = crate::i18n::gettext(locale, mode.label());
                if combo_row(ui, &palette, label.as_ref(), mode == selected, width) {
                    app.settings.ai.audio_transcription_mode = mode;
                    app.mark_settings_dirty();
                }
            }
        });
    theme::reveal_focus(&response.response);
}

/// The Whisper endpoint's address, key, and model, when the strategy asks an
/// endpoint for the transcript.
fn whisper_endpoint_rows(ui: &mut egui::Ui, app: &mut App, palette: &Palette, locale: Locale) {
    widgets::setting_row(
        ui,
        palette,
        crate::i18n::gettext(locale, "Endereço do Whisper").as_ref(),
        crate::i18n::gettext(
            locale,
            "Vazio usa a OpenAI, ou a Groq para um modelo Groq. Fora deste computador, o áudio só é enviado por HTTPS.",
        )
        .as_ref(),
        |ui| {
            control_column(ui, |ui| {
                let saved = app.settings.ai.audio_whisper_base_url.clone();
                if let UrlCommit::Provider(value) = url_field(
                    ui,
                    egui::Id::unique("ai-audio-whisper-base-url"),
                    &saved,
                    "https://api.openai.com/v1",
                    locale,
                    palette,
                ) {
                    app.settings.ai.audio_whisper_base_url = value.unwrap_or_default();
                    app.mark_settings_dirty();
                }
            });
        },
    );
    whisper_key_row(ui, app, palette, locale);
    widgets::setting_row(
        ui,
        palette,
        crate::i18n::gettext(locale, "Modelo do Whisper").as_ref(),
        crate::i18n::gettext(
            locale,
            "Opcional. Vazio usa o padrão do endpoint, que é whisper-1 na OpenAI.",
        )
        .as_ref(),
        |ui| {
            control_column(ui, |ui| {
                let width = ui.available_width().max(0.0);
                let response = ui.add(
                    egui::TextEdit::singleline(&mut app.settings.ai.audio_whisper_model)
                        .id(egui::Id::unique("ai-audio-whisper-model"))
                        .hint_text(crate::i18n::gettext(locale, "Padrão do endpoint").into_owned())
                        .font(theme::regular(13.0))
                        .text_color(palette.text)
                        .desired_width((width - 16.0).max(0.0)),
                );
                if response.changed() {
                    app.mark_settings_dirty();
                }
            });
        },
    );
}

/// The transcription endpoint's key, in the system keyring alone. With the
/// OpenAI provider its own key stands in when this one is absent.
fn whisper_key_row(ui: &mut egui::Ui, app: &mut App, palette: &Palette, locale: Locale) {
    widgets::setting_row(
        ui,
        palette,
        crate::i18n::gettext(locale, "Chave do Whisper").as_ref(),
        crate::i18n::gettext(
            locale,
            "Opcional, guardada no chaveiro do sistema. Com a OpenAI, a chave do provedor é usada quando esta falta.",
        )
        .as_ref(),
        |ui| {
            control_column(ui, |ui| {
                let width = ui.available_width().max(0.0);
                ui.add(
                    egui::TextEdit::singleline(&mut app.ai_whisper_key_input)
                        .id(egui::Id::unique("ai-audio-whisper-key"))
                        .password(true)
                        .hint_text(
                            crate::i18n::gettext(locale, "Cole a chave da transcrição")
                                .into_owned(),
                        )
                        .font(theme::regular(13.0))
                        .text_color(palette.text)
                        .desired_width((width - 16.0).max(0.0)),
                );
                ui.horizontal_wrapped(|ui| {
                    let can_save =
                        !app.ai_whisper_key_loading && !app.ai_whisper_key_input.trim().is_empty();
                    let label = crate::i18n::gettext(locale, "Salvar chave");
                    let response = theme::soft_button(ui, palette, None, label.as_ref(), false);
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, can_save, label.as_ref())
                    });
                    if can_save && response.clicked() {
                        app.save_ai_whisper_key();
                    }
                    let can_remove = !app.ai_whisper_key_loading && app.ai_whisper_key.is_some();
                    let label = crate::i18n::gettext(locale, "Remover chave");
                    let response = theme::soft_button(ui, palette, None, label.as_ref(), false);
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, can_remove, label.as_ref())
                    });
                    if can_remove && response.clicked() {
                        app.remove_ai_whisper_key();
                    }
                });
                if app.ai_whisper_key_loading {
                    busy_spinner(
                        ui,
                        palette,
                        crate::i18n::gettext(locale, "Lendo o chaveiro…").as_ref(),
                        true,
                    );
                } else if let Some(error) = app.ai_whisper_key_error.clone() {
                    status_line(ui, &error, palette.danger);
                    if theme::soft_button(
                        ui,
                        palette,
                        Some(Icon::Refresh),
                        crate::i18n::gettext(locale, "Tentar novamente").as_ref(),
                        false,
                    )
                    .clicked()
                    {
                        app.retry_ai_whisper_key();
                    }
                } else if app.ai_whisper_key_loaded {
                    let message = if app.ai_whisper_key.is_some() {
                        crate::i18n::gettext(locale, "Chave salva.")
                    } else {
                        crate::i18n::gettext(locale, "Nenhuma chave salva.")
                    };
                    status_line(ui, message.as_ref(), palette.secondary);
                }
            });
        },
    );
}

/// What the local strategy found on this computer, and the model it loads.
fn local_tools_rows(ui: &mut egui::Ui, app: &mut App, palette: &Palette, locale: Locale) {
    widgets::setting_row(
        ui,
        palette,
        crate::i18n::gettext(locale, "Ferramentas opcionais").as_ref(),
        crate::i18n::gettext(
            locale,
            "O ffmpeg converte outros formatos e o whisper-cli transcreve quando estão instalados. O ZapWell não instala nada.",
        )
        .as_ref(),
        |ui| {
            control_column(ui, |ui| {
                if app.ai_audio_tools_pending || app.ai_audio_tools.is_none() {
                    busy_spinner(
                        ui,
                        palette,
                        crate::i18n::gettext(locale, "Procurando as ferramentas locais…").as_ref(),
                        true,
                    );
                    return;
                }
                let Some(tools) = app.ai_audio_tools.as_ref() else {
                    return;
                };
                tool_status_line(ui, palette, locale, "ffmpeg", tools.ffmpeg.as_deref());
                tool_status_line(ui, palette, locale, "whisper", tools.whisper.as_deref());
            });
        },
    );
    widgets::setting_row(
        ui,
        palette,
        crate::i18n::gettext(locale, "Modelo local").as_ref(),
        crate::i18n::gettext(
            locale,
            "O caminho do modelo que a ferramenta local carrega. Vazio usa o padrão dela.",
        )
        .as_ref(),
        |ui| {
            control_column(ui, |ui| {
                let width = ui.available_width().max(0.0);
                let response = ui.add(
                    egui::TextEdit::singleline(&mut app.settings.ai.audio_whisper_cli_model)
                        .id(egui::Id::unique("ai-audio-whisper-cli-model"))
                        .hint_text(
                            crate::i18n::gettext(locale, "Padrão da ferramenta").into_owned(),
                        )
                        .font(theme::regular(13.0))
                        .text_color(palette.text)
                        .desired_width((width - 16.0).max(0.0)),
                );
                if response.changed() {
                    app.mark_settings_dirty();
                }
            });
        },
    );
}

/// One local tool's line: where it was found, or that it is missing.
fn tool_status_line(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    tool: &str,
    path: Option<&std::path::Path>,
) {
    let (line, color) = match path {
        Some(path) => (
            crate::i18n::gettext(locale, "{tool} encontrado em {path}")
                .replace("{tool}", tool)
                .replace("{path}", &path.display().to_string()),
            palette.accent,
        ),
        None => (
            crate::i18n::gettext(locale, "{tool} não encontrado").replace("{tool}", tool),
            palette.warning,
        ),
    };
    status_line(ui, &line, color);
}

/// The persona document block: the scope, the cached status, and its actions.
fn persona_block(ui: &mut egui::Ui, app: &mut App) {
    let palette = app.palette;
    let locale = app.locale;
    ui.add_space(2.0);
    ui.separator();
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        theme::icon(ui, Icon::FileText, 15.0, palette.secondary);
        theme::text(
            ui,
            crate::i18n::gettext(locale, "Personalidade (.md)").into_owned(),
            theme::semibold(13.5),
            palette.text,
        );
    });
    theme::paragraph(
        ui,
        crate::i18n::gettext(
            locale,
            "Um documento Markdown com o jeito de escrever que a IA deve seguir. Gerar, importar e limpar gravam no escopo escolhido; a leitura usa a personalidade desta conta, se houver, senão a global.",
        )
        .into_owned(),
        theme::regular(12.0),
        palette.secondary,
    );
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        theme::text(
            ui,
            crate::i18n::gettext(locale, "Salvar em").into_owned(),
            theme::regular(11.5),
            palette.secondary,
        );
        for (scope, label) in [
            (
                AiPersonaScope::Global,
                crate::i18n::gettext(locale, "Global"),
            ),
            (
                AiPersonaScope::Account,
                crate::i18n::gettext(locale, "Desta conta"),
            ),
        ] {
            if theme::soft_button(
                ui,
                &palette,
                None,
                label.as_ref(),
                app.ai_persona_target == scope,
            )
            .clicked()
                && app.ai_persona_target != scope
            {
                app.ai_persona_target = scope;
            }
        }
    });
    let path = app.ai_persona_path();
    if let Some(path) = &path {
        theme::paragraph(
            ui,
            path.display().to_string(),
            theme::regular(11.5),
            palette.text,
        );
        // The cached count belongs to the path it was read from; after a
        // change it is dropped instead of counted for another document.
        let status = app
            .ai_persona_status
            .clone()
            .filter(|status| status.path == *path);
        if let Some(status) = status {
            let count = crate::i18n::gettext(locale, "{count} caracteres")
                .replace("{count}", &status.char_count.to_string());
            let line = if status.truncated {
                format!(
                    "{count} · {}",
                    crate::i18n::gettext(locale, "truncada no limite do prompt")
                )
            } else {
                count
            };
            status_line(ui, &line, palette.secondary);
        } else if !app.ai_persona_loading {
            status_line(
                ui,
                crate::i18n::gettext(locale, "Ainda não lida.").as_ref(),
                palette.secondary,
            );
        }
    } else {
        status_line(
            ui,
            crate::i18n::gettext(locale, "Nenhuma personalidade escolhida.").as_ref(),
            palette.secondary,
        );
    }
    if app.ai_persona_scope() == AiPersonaScope::Account
        && app.ai_persona_target == AiPersonaScope::Global
    {
        status_line(
            ui,
            crate::i18n::gettext(
                locale,
                "Em uso: a personalidade desta conta; a global fica para as outras contas.",
            )
            .as_ref(),
            palette.secondary,
        );
    }
    let target_has_path = match app.ai_persona_target {
        AiPersonaScope::Global => app.ai_persona_global_path().is_some(),
        AiPersonaScope::Account => app.ai_persona_account_path().is_some(),
    };
    let busy = app.ai_persona_loading;
    let request_pending = app.ai_persona_request.is_some();
    let saving = app.ai_persona_saving;
    // A persona written from the open conversation's own messages. Only an
    // explicit click asks for it, and only the direct mode reads the archive.
    let source = match app.open_chat.clone().and_then(|id| app.chat(&id).cloned()) {
        None => Err(crate::i18n::gettext(
            locale,
            "Abra uma conversa para gerar uma personalidade.",
        )
        .into_owned()),
        Some(chat) if chat.kind != crate::model::ChatKind::Direct => Err(crate::i18n::gettext(
            locale,
            "A personalidade é gerada apenas de conversas individuais.",
        )
        .into_owned()),
        Some(chat) if chat.locked => Err(crate::ai::AiError::ChatLocked.to_string()),
        Some(chat) => Ok(if chat.name.trim().is_empty() {
            crate::i18n::gettext(locale, "Conversa aberta").into_owned()
        } else {
            chat.name
        }),
    };
    let can_generate =
        app.settings.ai.enabled && app.ai_ready() && !busy && !request_pending && source.is_ok();
    ui.horizontal_wrapped(|ui| {
        let label = crate::i18n::gettext(locale, "Gerar da conversa");
        let response =
            theme::soft_button(ui, &palette, Some(Icon::Sparkles), label.as_ref(), false);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, can_generate, label.as_ref())
        });
        if can_generate && response.clicked() {
            app.request_ai_persona();
        }
    });
    match &source {
        Ok(name) => {
            let line = crate::i18n::gettext(locale, "Chat aberto: {name}").replace("{name}", name);
            status_line(ui, &line, palette.secondary);
            if !app.ai_ready() {
                status_line(
                    ui,
                    crate::i18n::gettext(
                        locale,
                        "O provedor de IA Direta ainda não está pronto. Confira o provedor em Configurações > IA.",
                    )
                    .as_ref(),
                    palette.warning,
                );
            }
            if effective_privacy(
                app.settings.ai.direct_provider,
                app.settings.ai.direct_base_url.as_deref(),
            ) == EffectivePrivacy::External
            {
                status_line(
                    ui,
                    crate::i18n::gettext(
                        locale,
                        "O provedor escolhido é externo: as suas mensagens lidas aqui saem deste computador. Prefira um modelo local quando houver.",
                    )
                    .as_ref(),
                    palette.warning,
                );
            }
        }
        Err(reason) => {
            status_line(ui, reason, palette.warning);
        }
    }
    if request_pending {
        ui.horizontal_wrapped(|ui| {
            busy_spinner(
                ui,
                &palette,
                crate::i18n::gettext(locale, "Lendo a conversa e escrevendo a personalidade…")
                    .as_ref(),
                true,
            );
            let label = crate::i18n::gettext(locale, "Cancelar");
            let response = theme::soft_button(ui, &palette, None, label.as_ref(), false);
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, label.as_ref())
            });
            if response.clicked() {
                app.cancel_ai_persona();
            }
        });
    }
    let mut save = false;
    let mut discard = false;
    let preview_source = app
        .ai_persona_draft
        .as_ref()
        .and_then(|preview| app.chat(&preview.chat))
        .map(|chat| {
            if chat.name.trim().is_empty() {
                crate::i18n::gettext(locale, "Conversa aberta").into_owned()
            } else {
                chat.name.clone()
            }
        })
        .unwrap_or_else(|| crate::i18n::gettext(locale, "Conversa anterior").into_owned());
    if let Some(preview) = app.ai_persona_draft.as_mut() {
        Frame::new()
            .fill(palette.surface)
            .stroke(Stroke::new(1.0, palette.outline))
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    theme::text(
                        ui,
                        crate::i18n::gettext(locale, "Personalidade sugerida").into_owned(),
                        theme::semibold(12.5),
                        palette.text,
                    );
                    let count = crate::i18n::gettext(locale, "{count} caracteres")
                        .replace("{count}", &preview.chars.to_string());
                    theme::text(ui, count, theme::regular(11.5), palette.secondary);
                });
                let line = crate::i18n::gettext(locale, "Chat aberto: {name}")
                    .replace("{name}", &preview_source);
                status_line(ui, &line, palette.secondary);
                egui::ScrollArea::vertical()
                    .max_height(220.0)
                    .show(ui, |ui| {
                        let response = ui.add(
                            egui::TextEdit::multiline(&mut preview.markdown)
                                .id(egui::Id::unique("ai-persona-draft"))
                                .char_limit(crate::ai::persona::MAX_PERSONA_PROMPT_CHARS)
                                .desired_rows(8)
                                .desired_width(f32::INFINITY)
                                .font(theme::regular(12.5))
                                .text_color(palette.text),
                        );
                        if response.changed() {
                            preview.chars = preview.markdown.chars().count();
                        }
                    });
                ui.horizontal_wrapped(|ui| {
                    let can_save = !busy && !request_pending && !preview.markdown.trim().is_empty();
                    let label = crate::i18n::gettext(locale, "Salvar como .md");
                    let response = theme::soft_button(
                        ui,
                        &palette,
                        Some(Icon::Download),
                        label.as_ref(),
                        false,
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, can_save, label.as_ref())
                    });
                    save = can_save && response.clicked();

                    let label = crate::i18n::gettext(locale, "Descartar");
                    let can_discard = !busy;
                    let response =
                        theme::soft_button(ui, &palette, Some(Icon::Trash), label.as_ref(), false);
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, can_discard, label.as_ref())
                    });
                    discard = can_discard && response.clicked();
                });
                if saving {
                    busy_spinner(
                        ui,
                        &palette,
                        crate::i18n::gettext(locale, "Salvando a personalidade…").as_ref(),
                        true,
                    );
                }
            });
    }
    if save {
        app.save_ai_persona_draft();
    }
    if discard {
        app.dismiss_ai_persona();
    }
    ui.horizontal_wrapped(|ui| {
        let can_export = !busy;
        let response = theme::soft_button(
            ui,
            &palette,
            Some(Icon::Download),
            crate::i18n::gettext(locale, "Gerar modelo .md").as_ref(),
            false,
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                can_export,
                crate::i18n::gettext(locale, "Gerar modelo .md").as_ref(),
            )
        });
        if can_export && response.clicked() {
            app.export_ai_persona_template();
        }
        let can_import = !busy;
        let response = theme::soft_button(
            ui,
            &palette,
            Some(Icon::FileText),
            crate::i18n::gettext(locale, "Importar .md").as_ref(),
            false,
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                can_import,
                crate::i18n::gettext(locale, "Importar .md").as_ref(),
            )
        });
        if can_import && response.clicked() {
            app.import_ai_persona();
        }
        let can_open = path.is_some() && !busy;
        let response = theme::soft_button(
            ui,
            &palette,
            Some(Icon::ExternalLink),
            crate::i18n::gettext(locale, "Abrir").as_ref(),
            false,
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                can_open,
                crate::i18n::gettext(locale, "Abrir").as_ref(),
            )
        });
        if can_open && response.clicked() {
            app.open_ai_persona();
        }
        let can_reload = path.is_some() && !busy;
        let response = theme::soft_button(
            ui,
            &palette,
            Some(Icon::Refresh),
            crate::i18n::gettext(locale, "Recarregar").as_ref(),
            false,
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                can_reload,
                crate::i18n::gettext(locale, "Recarregar").as_ref(),
            )
        });
        if can_reload && response.clicked() {
            app.reload_ai_persona();
        }
        let can_clear = target_has_path && !busy;
        let response = theme::soft_button(
            ui,
            &palette,
            Some(Icon::Trash),
            crate::i18n::gettext(locale, "Limpar").as_ref(),
            false,
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                can_clear,
                crate::i18n::gettext(locale, "Limpar").as_ref(),
            )
        });
        if can_clear && response.clicked() {
            app.clear_ai_persona();
        }
    });
    ui.add_space(6.0);
    if app.ai_persona_loading && !app.ai_persona_saving {
        busy_spinner(
            ui,
            &palette,
            crate::i18n::gettext(locale, "Lendo a personalidade…").as_ref(),
            true,
        );
    }
    if let Some(error) = app.ai_persona_error.clone() {
        status_line(ui, &error, palette.danger);
    }
    if let Some(message) = app.ai_persona_message.clone() {
        status_line(ui, &message, palette.accent);
    }
    ui.add_space(10.0);
}

/// A vertical control column in a settings row, as wide as the row leaves it.
fn control_column(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width().max(0.0);
    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), add);
}

/// A status line whose label is announced by screen readers.
fn status_line(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    let response = theme::paragraph(ui, text, theme::regular(11.5), color);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    response
}

/// A busy spinner with its label in the accessibility tree and, when
/// `with_text`, written beside it.
fn busy_spinner(ui: &mut egui::Ui, palette: &Palette, label: &str, with_text: bool) {
    let spinner = theme::spinner(ui, 12.0, palette.accent);
    spinner.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, label));
    if with_text {
        theme::text(ui, label, theme::regular(11.5), palette.secondary);
    }
}

/// Where the context really goes for the chosen provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EffectivePrivacy {
    /// An HTTP address on this computer: nothing leaves it.
    Local,
    /// A command-line tool here; the model it is configured with decides.
    Cli,
    /// A remote HTTPS address.
    External,
    /// An address the direct mode refuses, so nothing is sent.
    Invalid,
}

/// What is wrong with an address typed in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UrlProblem {
    Credentials,
    Query,
    Fragment,
    Controls,
    Invalid,
    RemoteHttp,
}

/// Parses an address, refusing everything the client would refuse and never
/// storing userinfo, a query, a fragment, or control characters.
fn parse_clean_url(value: &str) -> Result<reqwest::Url, UrlProblem> {
    let value = value.trim();
    if value.is_empty() {
        return Err(UrlProblem::Invalid);
    }
    if value
        .chars()
        .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err(UrlProblem::Controls);
    }
    let url = reqwest::Url::parse(value).map_err(|_| UrlProblem::Invalid)?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(UrlProblem::Credentials);
    }
    if url.query().is_some() {
        return Err(UrlProblem::Query);
    }
    if url.fragment().is_some() {
        return Err(UrlProblem::Fragment);
    }
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(UrlProblem::Invalid);
    }
    Ok(url)
}

/// A provider address: empty means its default, HTTP only on this computer,
/// and a remote address must use HTTPS.
fn parse_provider_url(value: &str) -> Result<Option<reqwest::Url>, UrlProblem> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    let url = parse_clean_url(value)?;
    if url.scheme() == "http" && !crate::ai::is_loopback_host(url.host_str().unwrap_or_default()) {
        return Err(UrlProblem::RemoteHttp);
    }
    Ok(Some(url))
}

/// Whether the context stays here, given the address that is really in use.
fn effective_privacy(
    provider: DirectProviderKind,
    configured_base_url: Option<&str>,
) -> EffectivePrivacy {
    match provider {
        DirectProviderKind::OpenCodeCli | DirectProviderKind::AgyCli => EffectivePrivacy::Cli,
        DirectProviderKind::OpenAi
        | DirectProviderKind::Anthropic
        | DirectProviderKind::Gemini
        | DirectProviderKind::OpenRouter => EffectivePrivacy::External,
        DirectProviderKind::OpenCodeServe
        | DirectProviderKind::Ollama
        | DirectProviderKind::LmStudio
        | DirectProviderKind::CustomOpenAi => {
            let value = configured_base_url
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| provider.default_base_url());
            match parse_provider_url(value) {
                Ok(Some(url))
                    if crate::ai::is_loopback_host(url.host_str().unwrap_or_default()) =>
                {
                    EffectivePrivacy::Local
                }
                Ok(Some(_)) => EffectivePrivacy::External,
                _ => EffectivePrivacy::Invalid,
            }
        }
    }
}

fn privacy_color(privacy: EffectivePrivacy, palette: &Palette) -> Color32 {
    match privacy {
        EffectivePrivacy::Local => palette.accent,
        EffectivePrivacy::Cli => palette.secondary,
        EffectivePrivacy::External => palette.warning,
        EffectivePrivacy::Invalid => palette.danger,
    }
}

fn privacy_icon(privacy: EffectivePrivacy) -> Icon {
    match privacy {
        EffectivePrivacy::External | EffectivePrivacy::Invalid => Icon::CircleAlert,
        EffectivePrivacy::Local | EffectivePrivacy::Cli => Icon::Monitor,
    }
}

/// A provider's name with the badge that says where the context goes.
fn provider_label(
    locale: Locale,
    provider: DirectProviderKind,
    configured_base_url: Option<&str>,
) -> String {
    let badge = match effective_privacy(provider, configured_base_url) {
        EffectivePrivacy::Local => crate::i18n::gettext(locale, "Local (neste computador)"),
        EffectivePrivacy::Cli => {
            crate::i18n::gettext(locale, "CLI local · envio depende do modelo")
        }
        EffectivePrivacy::External => crate::i18n::gettext(locale, "API externa · remoto"),
        EffectivePrivacy::Invalid => crate::i18n::gettext(locale, "Endereço inválido"),
    };
    format!("{} · {badge}", provider.label())
}

/// What a use of the chosen provider does with the conversation.
fn provider_privacy_line(
    locale: Locale,
    provider: DirectProviderKind,
    configured_base_url: Option<&str>,
) -> String {
    match effective_privacy(provider, configured_base_url) {
        EffectivePrivacy::Local => crate::i18n::gettext(
            locale,
            "Local (neste computador): o conteúdo da conversa não sai daqui.",
        )
        .into_owned(),
        EffectivePrivacy::Cli => crate::i18n::gettext(
            locale,
            "CLI local: executa neste computador e pode guardar o próprio histórico. O agente do ZapWell desativa as ferramentas, e o envio automático não está disponível com provedores CLI.",
        )
        .into_owned(),
        EffectivePrivacy::External => crate::i18n::gettext(
            locale,
            "API externa · remoto: o contexto do chat é enviado ao provedor ao usar a IA.",
        )
        .into_owned(),
        EffectivePrivacy::Invalid => crate::i18n::gettext(
            locale,
            "Endereço inválido: nada é enviado até corrigir o endereço do provedor.",
        )
        .into_owned(),
    }
}

/// An address being edited: the saved value it came from, the text, and the
/// warning that keeps an invalid address out of `settings.json`.
#[derive(Clone, Default)]
struct UrlFieldState {
    saved: String,
    text: String,
    warning: Option<String>,
}

enum UrlCommit {
    None,
    Provider(Option<String>),
}

fn check_url(value: &str) -> Result<(), UrlProblem> {
    parse_provider_url(value).map(|_| ())
}

fn url_problem_line(locale: Locale, problem: UrlProblem) -> String {
    match problem {
        UrlProblem::Credentials => crate::i18n::gettext(
            locale,
            "Endereço não guardado: remova usuário e senha da URL.",
        )
        .into_owned(),
        UrlProblem::Query => crate::i18n::gettext(
            locale,
            "Endereço não guardado: remova a consulta (?…) da URL.",
        )
        .into_owned(),
        UrlProblem::Fragment => crate::i18n::gettext(
            locale,
            "Endereço não guardado: remova o fragmento (#…) da URL.",
        )
        .into_owned(),
        UrlProblem::Controls => crate::i18n::gettext(
            locale,
            "Endereço não guardado: a URL tem caracteres inválidos.",
        )
        .into_owned(),
        UrlProblem::Invalid => crate::i18n::gettext(
            locale,
            "Endereço não guardado: informe uma URL http(s) completa.",
        )
        .into_owned(),
        UrlProblem::RemoteHttp => crate::i18n::gettext(
            locale,
            "Endereço não guardado: fora deste computador, use HTTPS.",
        )
        .into_owned(),
    }
}

/// Edits one address field through UI-only state, so only a clean address is
/// written to the settings file. Returns the value to persist, if any.
fn url_field(
    ui: &mut egui::Ui,
    id: egui::Id,
    saved: &str,
    hint: &str,
    locale: Locale,
    palette: &Palette,
) -> UrlCommit {
    let state_id = id.with("state");
    let mut state = ui
        .ctx()
        .data_mut(|data| data.get_temp::<UrlFieldState>(state_id))
        .unwrap_or_default();
    if state.saved != saved {
        state.saved = saved.to_owned();
        state.text = saved.to_owned();
        state.warning = None;
    }
    if state.warning.is_none()
        && state.text == saved
        && let Err(problem) = check_url(saved)
    {
        state.warning = Some(url_problem_line(locale, problem));
    }
    let width = ui.available_width();
    let response = ui.add(
        egui::TextEdit::singleline(&mut state.text)
            .id(id)
            .hint_text(hint)
            .font(theme::regular(13.0))
            .text_color(palette.text)
            .desired_width((width - 16.0).max(0.0)),
    );
    let mut commit = UrlCommit::None;
    if response.changed() {
        let trimmed = state.text.trim().to_owned();
        match check_url(&trimmed) {
            Ok(()) => {
                state.warning = None;
                state.text = trimmed.clone();
                let value = (!trimmed.is_empty()).then_some(trimmed);
                state.saved = value.clone().unwrap_or_default();
                commit = UrlCommit::Provider(value);
            }
            Err(problem) => state.warning = Some(url_problem_line(locale, problem)),
        }
    }
    let warning = state.warning.clone();
    ui.ctx().data_mut(|data| data.insert_temp(state_id, state));
    if let Some(warning) = warning {
        status_line(ui, &warning, palette.danger);
    }
    commit
}

/// The provider selector, where every entry carries its Local or API badge.
fn provider_combo(ui: &mut egui::Ui, app: &mut App, width: f32) {
    let palette = app.palette;
    let locale = app.locale;
    let current = app.settings.ai.direct_provider;
    let configured = app.settings.ai.direct_base_url.as_deref();
    let mut picked = None;
    let response = egui::ComboBox::from_id_salt("ai-direct-provider")
        .selected_text(provider_label(locale, current, configured))
        .width(width)
        .wrap_mode(egui::TextWrapMode::Truncate)
        .show_ui(ui, |ui| {
            for provider in DirectProviderKind::ALL {
                let is = provider == current;
                if combo_row(
                    ui,
                    &palette,
                    &provider_label(locale, provider, configured),
                    is,
                    width,
                ) {
                    picked = Some(provider);
                }
            }
        });
    theme::reveal_focus(&response.response);
    if let Some(provider) = picked
        && provider != current
    {
        app.set_ai_direct_provider(provider);
        app.ai_test_status = None;
        if app.ai_ready() {
            app.request_ai_models();
        }
    }
}

/// The message shown while the direct mode cannot answer yet.
fn direct_missing_message(app: &App) -> String {
    let locale = app.locale;
    let provider = app.settings.ai.direct_provider;
    if provider.needs_api_key() && !app.ai_direct_key_loaded {
        crate::i18n::gettext(
            locale,
            "A chave do provedor está sendo lida. Tente de novo em instantes.",
        )
        .into_owned()
    } else if provider.needs_api_key() {
        crate::i18n::gettext(locale, "Salve a chave do provedor em Configurações > IA.")
            .into_owned()
    } else if provider.accepts_api_key() && !app.ai_direct_key_loaded {
        crate::i18n::gettext(
            locale,
            "A chave do provedor está sendo lida. Tente de novo em instantes.",
        )
        .into_owned()
    } else {
        crate::i18n::gettext(locale, "Escolha o provedor de IA em Configurações > IA.").into_owned()
    }
}

/// The direct model choice, or a hand-typed name when the list is empty.
fn direct_model_picker(ui: &mut egui::Ui, app: &mut App, width: f32, id_salt: &str) {
    if !app.ai_models.is_empty() {
        direct_model_combo(ui, app, width, id_salt);
        return;
    }
    let palette = app.palette;
    let locale = app.locale;
    let mut model = app.settings.ai.direct_model.clone().unwrap_or_default();
    let response = ui.add(
        egui::TextEdit::singleline(&mut model)
            .id(egui::Id::unique(id_salt))
            .hint_text(crate::i18n::gettext(locale, "Padrão do provedor").into_owned())
            .font(theme::regular(13.0))
            .text_color(palette.text)
            .desired_width((width - 16.0).max(0.0)),
    );
    if response.changed() {
        let model = model.trim().to_owned();
        app.settings.ai.direct_model = (!model.is_empty()).then_some(model);
        app.mark_settings_dirty();
        app.ai_test_status = None;
    }
}

/// The list of models the direct provider answered with.
fn direct_model_combo(ui: &mut egui::Ui, app: &mut App, width: f32, id_salt: &str) {
    let palette = app.palette;
    let locale = app.locale;
    let selected = app
        .settings
        .ai
        .direct_model
        .clone()
        .filter(|model| !model.trim().is_empty());
    let label = selected
        .clone()
        .unwrap_or_else(|| crate::i18n::gettext(locale, "Padrão do provedor").into_owned());
    let response = egui::ComboBox::from_id_salt(id_salt)
        .selected_text(label)
        .width(width)
        .height(320.0)
        .wrap_mode(egui::TextWrapMode::Truncate)
        .show_ui(ui, |ui| {
            let mut picked = None;
            if combo_row(
                ui,
                &palette,
                crate::i18n::gettext(locale, "Padrão do provedor").as_ref(),
                selected.is_none(),
                width,
            ) {
                picked = Some(None);
            }
            for group in &app.ai_models {
                ui.separator();
                theme::text(ui, &group.id, theme::semibold(11.5), palette.secondary);
                for model in &group.models {
                    let is = selected.as_deref() == Some(model.as_str());
                    if combo_row(ui, &palette, model, is, width) {
                        picked = Some(Some(model.clone()));
                    }
                }
            }
            if let Some(picked) = picked {
                app.settings.ai.direct_model = picked;
                app.mark_settings_dirty();
                app.ai_test_status = None;
            }
        });
    theme::reveal_focus(&response.response);
    #[cfg(any(test, feature = "demo"))]
    crate::ui::focus::name_button(ui.ctx(), id_salt, response.response.id);
}

/// The language a composer translation goes to: a button naming the
/// current target (this chat's last, else the interface language) over a
/// searchable list. Picking one remembers it for the chat at once.
fn translate_target_picker(ui: &mut egui::Ui, app: &mut App, width: f32) {
    let palette = app.palette;
    let locale = app.locale;
    let Some(chat) = app.open_chat.clone() else {
        return;
    };
    let current = app.translate_target_for(&chat);
    let label = crate::ai::language_label(&current);
    ui.horizontal(|ui| {
        theme::text(
            ui,
            crate::i18n::gettext(locale, "Language").as_ref(),
            theme::medium(12.0),
            palette.secondary,
        );
        ui.add_space(4.0);
        let combo_width = (ui.available_width()).min(width).max(0.0);
        let response = egui::ComboBox::from_id_salt("ai-translate-target")
            .selected_text(label)
            .width(combo_width)
            .height(320.0)
            .wrap_mode(egui::TextWrapMode::Truncate)
            .show_ui(ui, |ui| {
                let search_id = egui::Id::unique("translate-target-search");
                let mut search = ui
                    .ctx()
                    .data(|data| data.get_temp::<String>(search_id))
                    .unwrap_or_default();
                let field = ui.add(
                    egui::TextEdit::singleline(&mut search)
                        .id(egui::Id::unique("translate-target-search-field"))
                        .hint_text(crate::i18n::gettext(locale, "Search languages").into_owned())
                        .font(theme::regular(13.0))
                        .text_color(palette.text)
                        .desired_width(combo_width),
                );
                if field.changed() {
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(search_id, search.clone()));
                }
                let needle = crate::util::search_key(&search);
                let mut picked: Option<String> = None;
                ui.separator();
                for (code, endonym) in crate::ai::TARGET_LANGUAGES {
                    if !needle.is_empty()
                        && !crate::util::search_key(endonym).contains(&needle)
                        && !crate::util::search_key(code).contains(&needle)
                    {
                        continue;
                    }
                    let is = current == code;
                    let shown = if is {
                        format!("✓ {endonym}")
                    } else {
                        format!("  {endonym}")
                    };
                    if combo_row(ui, &palette, &shown, is, combo_width) {
                        picked = Some(code.to_owned());
                    }
                }
                if let Some(code) = picked {
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(search_id, String::new()));
                    app.actions.push(Action::SetChatTranslateTarget {
                        chat: chat.clone(),
                        target_lang: Some(code),
                    });
                }
            });
        theme::reveal_focus(&response.response);
    });
}

fn combo_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    selected: bool,
    width: f32,
) -> bool {
    let color = if selected {
        palette.accent
    } else {
        palette.text
    };
    ui.add_sized(
        [width, 24.0],
        egui::Button::new(
            egui::RichText::new(label)
                .font(theme::regular(12.5))
                .color(color),
        )
        .frame(false)
        .selected(selected),
    )
    .clicked()
}

/// Whether the reply draft's modal is the screen's top layer this frame.
pub(crate) fn reply_preview_visible(app: &App) -> bool {
    app.ai_reply_preview.is_some()
        && app.chat_view()
        && !app.app_lock.is_locked()
        && app.dialog.is_none()
        && app.image_preview.is_none()
        && app.sticker_view.is_none()
        && !app.show_update
        && app.call.is_none()
}

/// A short line saying what a draft did with the conversation's voice
/// messages, and nothing at all when it had none.
fn audio_summary_line(locale: Locale, summary: crate::ai::AiAudioSummary) -> String {
    let mut parts = Vec::new();
    if summary.transcribed > 0 {
        let source = if summary.transcribed == 1 {
            "{count} transcrito"
        } else {
            "{count} transcritos"
        };
        parts.push(
            crate::i18n::gettext(locale, source)
                .replace("{count}", &summary.transcribed.to_string()),
        );
    }
    if summary.cached > 0 {
        parts.push(
            crate::i18n::gettext(locale, "{count} do cache")
                .replace("{count}", &summary.cached.to_string()),
        );
    }
    if summary.in_progress > 0 {
        parts.push(
            crate::i18n::gettext(locale, "{count} em andamento")
                .replace("{count}", &summary.in_progress.to_string()),
        );
    }
    if summary.failed > 0 {
        parts.push(
            crate::i18n::gettext(locale, "{count} com falha")
                .replace("{count}", &summary.failed.to_string()),
        );
    }
    if parts.is_empty() {
        return String::new();
    }
    let label = crate::i18n::gettext(locale, "Áudio");
    format!("{label}: {}", parts.join(" · "))
}

/// The title the reply preview wears: the draft's own, when it has one, or
/// the localized stand-in.
fn preview_title(draft: &crate::ai::ReplyDraft, locale: Locale) -> String {
    draft
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| crate::i18n::gettext(locale, "Sugestão de resposta").into_owned())
}

/// The pages a preview can show: one with neither a title nor an address has
/// nothing to name.
fn visible_reply_sources(sources: &[crate::ai::web::WebSource]) -> Vec<&crate::ai::web::WebSource> {
    sources
        .iter()
        .filter(|source| !source.url.trim().is_empty() || !source.title.trim().is_empty())
        .collect()
}

/// The pages a draft read, as a compact list under the draft: a truncated
/// title, then the address, clickable to open and with a copy button. Every
/// line takes the section's own width, so a long address never widens the
/// modal.
fn reply_sources(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    sources: &[crate::ai::web::WebSource],
    actions: &mut Vec<Action>,
) {
    let sources = visible_reply_sources(sources);
    if sources.is_empty() {
        return;
    }
    Frame::new()
        .fill(palette.surface)
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                theme::icon(ui, Icon::Link, 12.0, palette.secondary);
                let heading = crate::i18n::gettext(locale, "Fontes ({count})")
                    .replace("{count}", &sources.len().to_string());
                theme::text(ui, heading, theme::medium(11.5), palette.secondary);
            });
            egui::ScrollArea::vertical()
                .id_salt("ai-reply-sources")
                .max_height(132.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for source in sources {
                        reply_source(ui, palette, locale, source, actions);
                    }
                });
        });
}

/// One page of [`reply_sources`].
fn reply_source(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    source: &crate::ai::web::WebSource,
    actions: &mut Vec<Action>,
) {
    let url = source.url.trim();
    let title = source.title.trim();
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            let copy = theme::icon_button(
                ui,
                Icon::Copy,
                11.0,
                palette.secondary,
                palette.text,
                crate::i18n::gettext(locale, "Copiar link").as_ref(),
            );
            if copy.clicked() && !url.is_empty() {
                actions.push(Action::CopyText(url.to_owned()));
            }
            ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    if title.is_empty() {
                        open_source_link(ui, palette, url, theme::regular(12.0), actions);
                    } else {
                        theme::text(ui, title, theme::regular(12.5), palette.text);
                        open_source_link(ui, palette, url, theme::regular(11.0), actions);
                    }
                });
            });
        });
    });
    ui.add_space(4.0);
}

/// The address of one source: truncated, opened on a click, and with the
/// whole address in its tooltip.
fn open_source_link(
    ui: &mut egui::Ui,
    palette: &Palette,
    url: &str,
    font: egui::FontId,
    actions: &mut Vec<Action>,
) {
    if url.is_empty() {
        return;
    }
    let link = theme::link(ui, url, font, palette.secondary);
    let link = link.on_hover_text(url);
    if link.clicked() {
        actions.push(Action::OpenUrl(url.to_owned()));
    }
}

/// The reply draft's preview, with its analysis and size. Nothing is sent.
pub fn show_reply_preview(app: &mut App, ctx: &egui::Context) {
    let Some(draft) = app.ai_reply_preview.clone() else {
        return;
    };
    if !reply_preview_visible(app) {
        return;
    }
    // A draft belongs to the conversation it was written for.
    if app.ai_reply_chat.as_ref() != app.open_chat.as_ref() {
        app.dismiss_ai_reply();
        return;
    }
    let palette = app.palette;
    let locale = app.locale;
    let title = preview_title(&draft, locale);
    let width = 480.0_f32.min((ctx.content_rect().width() - 48.0).max(240.0));
    let frame = Frame::new()
        .fill(palette.overlay)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(CornerRadius::same(theme::RADIUS + 4))
        .inner_margin(Margin::same(22))
        .shadow(palette.modal_shadow());
    crate::window_shape::paint_modal_dim(
        ctx,
        egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("ai-reply")),
        palette.shadow,
    );
    let response = egui::Modal::new(egui::Id::unique("ai-reply"))
        .frame(frame)
        .backdrop_color(egui::Color32::TRANSPARENT)
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                theme::icon(ui, Icon::Sparkles, 18.0, palette.accent);
                ui.vertical(|ui| {
                    theme::text(ui, title, theme::semibold(16.0), palette.text);
                    let chat_name = if draft.chat_name.trim().is_empty() {
                        app.ai_reply_chat
                            .as_ref()
                            .map(|chat| app.chat_title_of(chat))
                            .unwrap_or_default()
                    } else {
                        draft.chat_name.clone()
                    };
                    if !chat_name.trim().is_empty() {
                        theme::text(ui, chat_name, theme::regular(12.5), palette.secondary);
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::icon_button(
                        ui,
                        Icon::X,
                        14.0,
                        palette.secondary,
                        palette.text,
                        crate::i18n::gettext(locale, "Descartar").as_ref(),
                    )
                    .clicked()
                    {
                        app.dismiss_ai_reply();
                    }
                });
            });
            if !draft.size.trim().is_empty() {
                theme::text(
                    ui,
                    crate::i18n::gettext(locale, "Tamanho: {size}")
                        .replace("{size}", draft.size.trim()),
                    theme::regular(12.0),
                    palette.secondary,
                );
            }
            if let Some(summary) = draft.audio_summary {
                let line = audio_summary_line(locale, summary);
                if !line.is_empty() {
                    ui.horizontal(|ui| {
                        theme::icon(ui, Icon::Mic, 11.0, palette.secondary);
                        theme::text(ui, line, theme::regular(11.5), palette.secondary);
                    });
                }
            }
            if !draft.analysis.trim().is_empty() {
                Frame::new()
                    .fill(palette.surface)
                    .corner_radius(CornerRadius::same(theme::RADIUS))
                    .inner_margin(Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::text(
                            ui,
                            crate::i18n::gettext(locale, "Por que esta resposta").into_owned(),
                            theme::medium(11.5),
                            palette.secondary,
                        );
                        theme::paragraph(
                            ui,
                            draft.analysis.trim(),
                            theme::regular(12.5),
                            palette.text,
                        );
                    });
            }
            Frame::new()
                .fill(palette.bubble_in)
                .corner_radius(CornerRadius::same(theme::RADIUS + 2))
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .id_salt("ai-reply-draft")
                        .max_height(240.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let line = widgets::line(
                                ui,
                                &draft.draft,
                                theme::regular(13.5),
                                palette.text,
                                ui.available_width(),
                                usize::MAX,
                            );
                            let (rect, _) =
                                ui.allocate_exact_size(line.size(), egui::Sense::hover());
                            if ui.is_rect_visible(rect) {
                                line.paint(ui, rect.min, palette.text);
                            }
                        });
                });
            if !draft.sources.is_empty() {
                reply_sources(ui, &palette, locale, &draft.sources, &mut app.actions);
            }
            if app.ai_replace_confirm {
                theme::paragraph(
                    ui,
                    crate::i18n::gettext(
                        locale,
                        "O compositor já tem texto. Substituir pelo rascunho?",
                    )
                    .into_owned(),
                    theme::regular(12.5),
                    palette.warning,
                );
                ui.horizontal(|ui| {
                    if theme::pill_button(
                        ui,
                        &palette,
                        crate::i18n::gettext(locale, "Substituir").as_ref(),
                        true,
                    )
                    .clicked()
                    {
                        app.apply_ai_draft(ctx, &draft.draft);
                    }
                    if theme::pill_button(
                        ui,
                        &palette,
                        crate::i18n::gettext(locale, "Cancelar").as_ref(),
                        false,
                    )
                    .clicked()
                    {
                        app.ai_replace_confirm = false;
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    if theme::pill_button(
                        ui,
                        &palette,
                        crate::i18n::gettext(locale, "Usar no compositor").as_ref(),
                        true,
                    )
                    .clicked()
                    {
                        if app.composer.trim().is_empty() {
                            app.apply_ai_draft(ctx, &draft.draft);
                        } else {
                            app.ai_replace_confirm = true;
                        }
                    }
                    if theme::pill_button(
                        ui,
                        &palette,
                        crate::i18n::gettext(locale, "Copiar").as_ref(),
                        false,
                    )
                    .clicked()
                    {
                        app.actions.push(Action::CopyText(draft.draft.clone()));
                    }
                    if theme::pill_button(
                        ui,
                        &palette,
                        crate::i18n::gettext(locale, "Descartar").as_ref(),
                        false,
                    )
                    .clicked()
                    {
                        app.dismiss_ai_reply();
                    }
                });
            }
        });
    if response.should_close() {
        app.dismiss_ai_reply();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_url_accepts_clean_addresses() {
        assert!(parse_provider_url("").unwrap().is_none());
        for address in [
            "http://127.0.0.1:11434",
            "http://localhost:1234/v1",
            "http://[::1]:8000",
            "https://ollama.example.com",
            " https://example.com/v1 ",
        ] {
            assert!(parse_provider_url(address).is_ok(), "{address:?}");
        }
        let trimmed = parse_provider_url(" https://example.com/v1 ").unwrap();
        assert_eq!(trimmed.unwrap().as_str(), "https://example.com/v1");
        assert_eq!(
            parse_provider_url("http://127.0.0.1:11434")
                .unwrap()
                .unwrap()
                .host_str(),
            Some("127.0.0.1")
        );
    }

    #[test]
    fn provider_url_refuses_credentials_queries_fragments_and_controls() {
        for (address, problem) in [
            ("https://user:pass@example.com", UrlProblem::Credentials),
            ("https://user@example.com", UrlProblem::Credentials),
            ("http://127.0.0.1:11434/?token=1", UrlProblem::Query),
            ("http://127.0.0.1:11434/#x", UrlProblem::Fragment),
            ("http://127.0.0.1:11434/a\tb", UrlProblem::Controls),
            ("http://127.0.0.1:11434/a b", UrlProblem::Controls),
            ("http://", UrlProblem::Invalid),
            ("ftp://127.0.0.1/x", UrlProblem::Invalid),
        ] {
            assert_eq!(
                parse_provider_url(address).unwrap_err(),
                problem,
                "{address:?}"
            );
        }
    }

    #[test]
    fn provider_url_refuses_plain_http_off_this_computer() {
        assert_eq!(
            parse_provider_url("http://192.168.0.10:11434").unwrap_err(),
            UrlProblem::RemoteHttp
        );
        assert_eq!(
            parse_provider_url("http://ollama.example.com").unwrap_err(),
            UrlProblem::RemoteHttp
        );
        assert!(parse_provider_url("https://ollama.example.com").is_ok());
    }

    #[test]
    fn privacy_follows_the_effective_address() {
        use DirectProviderKind as Provider;
        assert_eq!(
            effective_privacy(Provider::OpenAi, None),
            EffectivePrivacy::External
        );
        assert_eq!(
            effective_privacy(Provider::OpenCodeCli, None),
            EffectivePrivacy::Cli
        );
        assert_eq!(
            effective_privacy(Provider::AgyCli, None),
            EffectivePrivacy::Cli
        );
        assert_eq!(
            effective_privacy(Provider::Ollama, None),
            EffectivePrivacy::Local
        );
        assert_eq!(
            effective_privacy(Provider::LmStudio, Some("")),
            EffectivePrivacy::Local
        );
        assert_eq!(
            effective_privacy(Provider::OpenCodeServe, Some("http://127.0.0.1:4096")),
            EffectivePrivacy::Local
        );
        assert_eq!(
            effective_privacy(Provider::Ollama, Some("https://ollama.example.com")),
            EffectivePrivacy::External
        );
        assert_eq!(
            effective_privacy(Provider::CustomOpenAi, Some("https://example.com/v1")),
            EffectivePrivacy::External
        );
        assert_eq!(
            effective_privacy(Provider::Ollama, Some("http://192.168.1.9:11434")),
            EffectivePrivacy::Invalid
        );
        assert_eq!(
            effective_privacy(Provider::Ollama, Some("https://user:pass@example.com")),
            EffectivePrivacy::Invalid
        );
        assert_eq!(
            effective_privacy(Provider::OpenCodeServe, Some("http://127.0.0.1:4096/?x=1")),
            EffectivePrivacy::Invalid
        );
    }

    #[test]
    fn badges_and_lines_name_the_effective_destination() {
        let locale = Locale::English;
        assert!(
            provider_label(locale, DirectProviderKind::Ollama, None)
                .ends_with("Local (neste computador)")
        );
        assert!(
            provider_label(locale, DirectProviderKind::OpenAi, None)
                .ends_with("API externa · remoto")
        );
        let cli = provider_privacy_line(locale, DirectProviderKind::AgyCli, None);
        assert!(cli.contains("executa neste computador"));
        assert!(cli.contains("pode guardar o próprio histórico"));
        assert!(cli.contains("desativa as ferramentas"));
        assert!(cli.contains("envio automático não está disponível"));
        let remote = provider_privacy_line(
            locale,
            DirectProviderKind::Ollama,
            Some("https://ollama.example.com"),
        );
        assert!(remote.contains("contexto do chat é enviado"));
    }

    #[test]
    fn a_reply_draft_names_the_voice_messages_it_read() {
        use crate::ai::AiAudioSummary;
        assert_eq!(
            audio_summary_line(Locale::English, AiAudioSummary::default()),
            ""
        );
        let line = audio_summary_line(
            Locale::English,
            AiAudioSummary {
                transcribed: 2,
                cached: 1,
                in_progress: 0,
                failed: 1,
            },
        );
        assert!(line.starts_with("Áudio: "), "{line}");
        assert!(line.contains("2 transcritos"), "{line}");
        assert!(line.contains("1 do cache"), "{line}");
        assert!(line.contains("1 com falha"), "{line}");
        assert!(!line.contains("andamento"), "{line}");
    }

    #[test]
    fn audio_strategies_name_the_parts_they_use() {
        assert!(mode_uses_whisper_endpoint(AudioTranscriptionMode::Auto));
        assert!(mode_uses_whisper_endpoint(
            AudioTranscriptionMode::WhisperApi
        ));
        assert!(!mode_uses_whisper_endpoint(
            AudioTranscriptionMode::LocalCli
        ));
        assert!(mode_uses_local_cli(AudioTranscriptionMode::Auto));
        assert!(mode_uses_local_cli(AudioTranscriptionMode::LocalCli));
        assert!(!mode_uses_local_cli(AudioTranscriptionMode::Multimodal));
        assert!(!mode_uses_local_cli(AudioTranscriptionMode::Disabled));
    }

    fn preview_draft() -> crate::ai::ReplyDraft {
        crate::ai::ReplyDraft {
            draft: "Combinado, amanhã eu confirmo.".into(),
            analysis: String::new(),
            size: String::new(),
            chat_name: String::new(),
            audio_summary: None,
            sources: vec![
                crate::ai::web::WebSource {
                    title: "Horários de trem".into(),
                    url: "https://exemplo.com/horarios".into(),
                },
                crate::ai::web::WebSource::default(),
            ],
            title: Some("Resposta sugerida".into()),
        }
    }

    #[test]
    fn a_preview_title_falls_back_only_when_the_draft_has_none() {
        let mut draft = preview_draft();
        assert_eq!(preview_title(&draft, Locale::English), "Resposta sugerida");
        draft.title = Some("  Outro título  ".into());
        assert_eq!(preview_title(&draft, Locale::English), "Outro título");
        for empty in [None, Some(String::new()), Some("   ".into())] {
            draft.title = empty;
            assert_eq!(
                preview_title(&draft, Locale::English),
                crate::i18n::gettext(Locale::English, "Sugestão de resposta").as_ref()
            );
        }
    }

    #[test]
    fn a_preview_lists_only_the_sources_it_can_name() {
        let draft = preview_draft();
        let visible = visible_reply_sources(&draft.sources);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].title, "Horários de trem");
        assert_eq!(visible[0].url, "https://exemplo.com/horarios");
        // A source with only one of its two names is still named.
        let title_only = [crate::ai::web::WebSource {
            title: "Só título".into(),
            url: String::new(),
        }];
        assert_eq!(visible_reply_sources(&title_only).len(), 1);
        let url_only = [crate::ai::web::WebSource {
            title: String::new(),
            url: "https://exemplo.com".into(),
        }];
        assert_eq!(visible_reply_sources(&url_only).len(), 1);
        assert!(visible_reply_sources(&[]).is_empty());
    }

    /// Every string painted in a frame, in the order the shapes carry it.
    fn painted_text(output: &egui::FullOutput) -> Vec<String> {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        walk(shape, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    #[test]
    fn the_reply_preview_draws_its_title_and_sources() {
        let directory = tempfile::tempdir().unwrap();
        let (mut app, _) = crate::app::App::headless(
            crate::paths::AppDirs::under(directory.path()),
            crate::settings::Settings::default(),
        );
        let chat = "ada@s.whatsapp.net".to_owned();
        app.chats
            .push(crate::model::Chat::new(chat.clone(), "Ada".into()));
        app.open_chat = Some(chat.clone());
        app.ai_reply_chat = Some(chat);
        app.ai_reply_preview = Some(preview_draft());

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let render = ctx.clone();
        // A modal opens a layer of its own and paints on the pass after it is
        // first asked for, so the second frame is the one that shows it.
        for _ in 0..2 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 700.0),
                    )),
                    ..Default::default()
                },
                |_ui| show_reply_preview(&mut app, &render),
            );
            output.textures_delta.clear();
        }
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 700.0),
                )),
                ..Default::default()
            },
            |_ui| show_reply_preview(&mut app, &render),
        );
        output.textures_delta.clear();
        let painted = painted_text(&output);
        for expected in [
            "Resposta sugerida",
            "Horários de trem",
            "https://exemplo.com/horarios",
        ] {
            assert!(
                painted.iter().any(|text| text == expected),
                "{expected:?} missing from {painted:?}"
            );
        }
        // The empty source names nothing; the one real page is the only one
        // the section lists.
        assert!(painted.iter().any(|text| text.starts_with("Fontes (1)")));
        assert!(app.ai_reply_preview.is_some(), "the preview stays open");
    }

    #[test]
    fn adding_a_rule_clears_the_draft_and_explains_a_refusal() {
        let directory = tempfile::tempdir().unwrap();
        let (mut app, _) = App::headless(
            crate::paths::AppDirs::under(directory.path()),
            crate::settings::Settings::default(),
        );

        app.ai_rule_draft = "  Não use tô/tá; escreva estou/está.  ".into();
        add_rule(&mut app);
        assert_eq!(
            app.settings.ai.rules,
            [crate::settings::AiRule {
                text: "Não use tô/tá; escreva estou/está.".into(),
                enabled: true,
            }]
        );
        assert!(
            app.ai_rule_draft.is_empty(),
            "a saved rule clears the draft"
        );
        assert!(app.ai_rule_message.is_none());

        app.ai_rule_draft = "não use TÔ/TÁ; escreva estou/está.".into();
        add_rule(&mut app);
        assert_eq!(app.settings.ai.rules.len(), 1, "no duplicate is added");
        assert!(
            app.ai_rule_message.is_some(),
            "a duplicate is explained under the list"
        );
        assert_eq!(
            app.ai_rule_draft, "não use TÔ/TÁ; escreva estou/está.",
            "a refused rule stays in the draft to be fixed"
        );

        app.settings.ai.rules = (0..crate::settings::AI_RULE_LIMIT)
            .map(|index| crate::settings::AiRule {
                text: format!("Regra {index}"),
                enabled: true,
            })
            .collect();
        app.ai_rule_draft = "Uma regra a mais".into();
        add_rule(&mut app);
        assert_eq!(app.settings.ai.rules.len(), crate::settings::AI_RULE_LIMIT);
        assert!(app.ai_rule_message.is_some(), "the limit is explained");
    }
}

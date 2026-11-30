//! The personal AI assist: composer popup, reply preview, and settings.
//!
//! Everything here is manual. A draft is never sent: the reader copies it,
//! edits it, or discards it.

use std::sync::mpsc::{self, Receiver};

use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, Rect, Sense, Stroke, pos2, vec2};

use crate::app::App;
use crate::model::{AccountId, Action, Chat, ChatId, Page};
use crate::theme::{self, Icon, Palette};

use super::widgets;

/// Which panel request the composer is waiting for.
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
    /// panel answered is never overwritten.
    pub text: String,
}

/// What a keyring job found or saved.
pub enum TokenOutcome {
    Loaded(Option<crate::ai::PanelToken>),
    Saved(crate::ai::PanelToken),
    Removed,
    Failed(String),
}

/// Reads the panel token without blocking the window.
pub fn spawn_token_load(waker: crate::backend::Waker) -> Receiver<TokenOutcome> {
    spawn_keyring(
        move || match crate::ai::read_panel_token() {
            Ok(token) => TokenOutcome::Loaded(token),
            Err(error) => TokenOutcome::Failed(format!("{error}")),
        },
        waker,
    )
}

/// Saves the panel token without blocking the window.
pub fn spawn_token_save(token: String, waker: crate::backend::Waker) -> Receiver<TokenOutcome> {
    spawn_keyring(
        move || match crate::ai::write_panel_token(&token) {
            Ok(()) => TokenOutcome::Saved(crate::ai::PanelToken::new(token)),
            Err(error) => TokenOutcome::Failed(format!("{error}")),
        },
        waker,
    )
}

/// Forgets the panel token without blocking the window.
pub fn spawn_token_remove(waker: crate::backend::Waker) -> Receiver<TokenOutcome> {
    spawn_keyring(
        move || match crate::ai::delete_panel_token() {
            Ok(()) => TokenOutcome::Removed,
            Err(error) => TokenOutcome::Failed(format!("{error}")),
        },
        waker,
    )
}

fn spawn_keyring(
    job: impl FnOnce() -> TokenOutcome + Send + 'static,
    waker: crate::backend::Waker,
) -> Receiver<TokenOutcome> {
    let (sender, receiver) = mpsc::channel();
    let fallback = sender.clone();
    let failed_waker = waker.clone();
    let spawned = std::thread::Builder::new()
        .name("ai-keyring".into())
        .spawn(move || {
            let outcome = job();
            let _ = sender.send(outcome);
            waker.wake();
        });
    if spawned.is_err() {
        let _ = fallback.send(TokenOutcome::Failed(
            "Não foi possível iniciar a tarefa do chaveiro.".into(),
        ));
        failed_waker.wake();
    }
    receiver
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
            app.ensure_ai_token();
            let can_load = app.ai_config().is_some()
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
        let width = 340.0_f32
            .min(button.ctx.content_rect().width() - 24.0)
            .max(260.0);
        egui::Popup::from_response(button)
            .id(button.id.with("ai-popup"))
            .open_bool(&mut open)
            .align(egui::RectAlign::TOP_START)
            .width(width)
            .frame(popup_frame(&palette))
            .show(|ui| {
                close = popup_contents(app, ui);
            });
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
fn popup_contents(app: &mut App, ui: &mut egui::Ui) -> bool {
    let palette = app.palette;
    let locale = app.locale;
    let mut close = false;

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
        let combo_width = (ui.available_width() - 30.0).max(140.0);
        model_combo(ui, app, combo_width, "ai-popup-model");
        if app.ai_models_request.is_some() {
            theme::spinner(ui, 12.0, palette.accent);
        } else if theme::icon_button(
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
        theme::paragraph(ui, error, theme::regular(11.0), palette.danger);
    }

    ui.add_space(6.0);
    ui.separator();
    ui.add_space(4.0);

    let ready = app.ai_config().is_some();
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
        AiRequestKind::Reply => crate::i18n::gettext(locale, "Gerando uma resposta…").into_owned(),
    }) {
        ui.add_space(4.0);
        Frame::new()
            .fill(palette.accent.gamma_multiply(0.10))
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    theme::spinner(ui, 14.0, palette.accent);
                    theme::text(ui, &label, theme::regular(12.0), palette.text);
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

    if app.ai_token_loading {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            theme::spinner(ui, 12.0, palette.accent);
            theme::text(
                ui,
                crate::i18n::gettext(locale, "Lendo o chaveiro…").into_owned(),
                theme::regular(11.5),
                palette.secondary,
            );
        });
    } else if !ready {
        let missing = if let Some((false, error)) = &app.ai_token_status {
            error.clone()
        } else if app.ai_token_loaded && app.ai_token.is_none() {
            crate::i18n::gettext(locale, "Salve o token do painel para usar o assistente.")
                .into_owned()
        } else if app
            .settings
            .ai
            .account_slug
            .as_deref()
            .is_none_or(|slug| slug.trim().is_empty())
        {
            crate::i18n::gettext(locale, "Escolha a conta do painel em Configurações > IA.")
                .into_owned()
        } else {
            crate::i18n::gettext(
                locale,
                "Complete a conexão com o painel em Configurações > IA.",
            )
            .into_owned()
        };
        ui.add_space(4.0);
        Frame::new()
            .fill(palette.warning.gamma_multiply(0.10))
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    theme::icon(ui, Icon::CircleAlert, 13.0, palette.warning);
                    theme::paragraph(ui, &missing, theme::regular(11.5), palette.warning);
                });
                if theme::soft_button(
                    ui,
                    &palette,
                    Some(Icon::Settings),
                    crate::i18n::gettext(locale, "Abrir configurações").as_ref(),
                    false,
                )
                .clicked()
                {
                    app.actions.push(Action::Open(Page::Settings));
                    close = true;
                }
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
                theme::paragraph(ui, &error, theme::regular(11.5), palette.danger);
            });
    }

    ui.add_space(6.0);
    ui.separator();
    ui.add_space(3.0);
    ui.horizontal(|ui| {
        theme::icon(ui, Icon::Lock, 11.0, palette.secondary);
        theme::text(
            ui,
            crate::i18n::gettext(locale, "O envio continua manual.").into_owned(),
            theme::regular(11.5),
            palette.secondary,
        );
        let slug = app
            .settings
            .ai
            .account_slug
            .as_deref()
            .map(str::trim)
            .filter(|slug| !slug.is_empty());
        if let Some(slug) = slug {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                theme::text(ui, slug, theme::regular(10.5), palette.dim);
            });
        }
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
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, title));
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
        crate::i18n::gettext(locale, "Revisar, completar e sugerir respostas pelo painel local do OpenCode. Nada é enviado automaticamente.").as_ref(),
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
            app.ai_token_remove_after = false;
            app.ensure_ai_token();
        } else {
            app.ai_popup_open = false;
            app.cancel_ai();
            app.dismiss_ai_reply();
            app.ai_models_error = None;
            app.ai_models_loaded = false;
            app.ai_models_request = None;
        }
    }
    if !enabled {
        // The saved token stays in the keyring, but drawing this row must not
        // read or prompt for it; only the explicit button does.
        widgets::setting_row(
            ui,
            &palette,
            crate::i18n::gettext(locale, "Token do painel").as_ref(),
            crate::i18n::gettext(
                locale,
                "O assistente está desligado. O token salvo pode ser removido.",
            )
            .as_ref(),
            |ui| {
                ui.horizontal(|ui| {
                    if app.ai_token_loading {
                        theme::spinner(ui, 12.0, palette.accent);
                    } else if theme::soft_button(
                        ui,
                        &palette,
                        None,
                        crate::i18n::gettext(locale, "Remover token").as_ref(),
                        false,
                    )
                    .clicked()
                    {
                        app.remove_ai_token();
                    }
                    if let Some((ok, message)) = &app.ai_token_status {
                        theme::paragraph(
                            ui,
                            message.as_str(),
                            theme::regular(11.5),
                            if *ok { palette.accent } else { palette.danger },
                        );
                    }
                });
            },
        );
        return;
    }
    app.ensure_ai_token();

    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "Endereço do painel").as_ref(),
        crate::i18n::gettext(
            locale,
            "O painel local do OpenCode. Só endereços HTTP deste computador são aceitos.",
        )
        .as_ref(),
        |ui| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut app.settings.ai.base_url)
                    .font(theme::regular(13.0))
                    .text_color(palette.text)
                    .desired_width(240.0)
                    .hint_text(crate::ai::DEFAULT_BASE_URL),
            );
            if response.changed() {
                app.mark_settings_dirty();
                app.ai_models.clear();
                app.ai_models_loaded = false;
                app.ai_models_error = None;
                app.ai_models_request = None;
            }
        },
    );

    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "Token do painel").as_ref(),
        crate::i18n::gettext(
            locale,
            "Guardado no chaveiro do sistema e nunca mostrado de volta.",
        )
        .as_ref(),
        |ui| {
            ui.allocate_ui_with_layout(vec2(260.0, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut app.ai_token_draft)
                        .id(egui::Id::unique("ai-panel-token"))
                        .password(true)
                        .hint_text(
                            crate::i18n::gettext(locale, "Cole o token do painel").into_owned(),
                        )
                        .font(theme::regular(13.0))
                        .text_color(palette.text)
                        .desired_width(260.0),
                );
                ui.horizontal(|ui| {
                    let can_save = !app.ai_token_loading && !app.ai_token_draft.trim().is_empty();
                    if can_save
                        && ui
                            .add_enabled_ui(can_save, |ui| {
                                theme::soft_button(
                                    ui,
                                    &palette,
                                    None,
                                    crate::i18n::gettext(locale, "Salvar token").as_ref(),
                                    false,
                                )
                            })
                            .inner
                            .clicked()
                    {
                        app.save_ai_token();
                    }
                    let can_remove = !app.ai_token_loading && app.ai_token.is_some();
                    if can_remove
                        && ui
                            .add_enabled_ui(can_remove, |ui| {
                                theme::soft_button(
                                    ui,
                                    &palette,
                                    None,
                                    crate::i18n::gettext(locale, "Remover token").as_ref(),
                                    false,
                                )
                            })
                            .inner
                            .clicked()
                    {
                        app.remove_ai_token();
                    }
                });
                if app.ai_token_loading {
                    ui.horizontal(|ui| {
                        theme::spinner(ui, 12.0, palette.accent);
                        theme::text(
                            ui,
                            crate::i18n::gettext(locale, "Lendo o chaveiro…").into_owned(),
                            theme::regular(11.5),
                            palette.secondary,
                        );
                    });
                } else if let Some((ok, message)) = &app.ai_token_status {
                    theme::paragraph(
                        ui,
                        message.as_str(),
                        theme::regular(11.5),
                        if *ok { palette.accent } else { palette.danger },
                    );
                } else if app.ai_token_loaded {
                    theme::text(
                        ui,
                        if app.ai_token.is_some() {
                            crate::i18n::gettext(locale, "Token salvo.").into_owned()
                        } else {
                            crate::i18n::gettext(locale, "Nenhum token salvo.").into_owned()
                        },
                        theme::regular(11.5),
                        palette.secondary,
                    );
                }
            });
        },
    );

    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "Conta no painel").as_ref(),
        crate::i18n::gettext(locale, "O identificador da conta no painel do OpenCode.").as_ref(),
        |ui| {
            ui.allocate_ui_with_layout(
                vec2(260.0, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.horizontal(|ui| {
                        let mut slug =
                            app.settings.ai.account_slug.clone().unwrap_or_default();
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut slug)
                                .id(egui::Id::unique("ai-account-slug"))
                                .hint_text(crate::i18n::gettext(locale, "ex.: casa").into_owned())
                                .font(theme::regular(13.0))
                                .text_color(palette.text)
                                .desired_width(160.0),
                        );
                        if response.changed() {
                            let trimmed = slug.trim().to_owned();
                            app.settings.ai.account_slug =
                                (!trimmed.is_empty()).then_some(trimmed);
                            app.mark_settings_dirty();
                            app.ai_models.clear();
                            app.ai_models_loaded = false;
                            app.ai_models_error = None;
                            app.ai_models_request = None;
                        }
                        if theme::soft_button(
                            ui,
                            &palette,
                            Some(Icon::Search),
                            crate::i18n::gettext(locale, "Como encontrar").as_ref(),
                            false,
                        )
                        .clicked()
                        {
                            app.ai_slug_hint = !app.ai_slug_hint;
                        }
                    });
                    if app.ai_slug_hint {
                        theme::paragraph(
                            ui,
                            crate::i18n::gettext(locale, "O identificador fica no painel da persona, em Contas. Copie-o para o campo acima.").into_owned(),
                            theme::regular(11.5),
                            palette.secondary,
                        );
                    }
                },
            );
        },
    );

    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "Limite de contexto").as_ref(),
        crate::i18n::gettext(
            locale,
            "Quantas mensagens da conversa o painel pode ler ao sugerir uma resposta.",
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
        crate::i18n::gettext(locale, "Modelo padrão").as_ref(),
        crate::i18n::gettext(
            locale,
            "O modelo que o painel deve usar. O padrão segue o OpenCode.",
        )
        .as_ref(),
        |ui| {
            ui.allocate_ui_with_layout(vec2(260.0, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.horizontal(|ui| {
                    model_combo(ui, app, 190.0, "ai-default-model");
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
                });
                if app.ai_models_request.is_some() {
                    ui.horizontal(|ui| {
                        theme::spinner(ui, 12.0, palette.accent);
                        theme::text(
                            ui,
                            crate::i18n::gettext(locale, "Carregando modelos…").into_owned(),
                            theme::regular(11.5),
                            palette.secondary,
                        );
                    });
                } else if let Some(error) = app.ai_models_error.as_deref() {
                    theme::paragraph(ui, error, theme::regular(11.5), palette.danger);
                } else if app.ai_models_loaded {
                    if app.ai_models.is_empty() {
                        theme::text(
                            ui,
                            crate::i18n::gettext(locale, "Nenhum modelo disponível.").into_owned(),
                            theme::regular(11.5),
                            palette.secondary,
                        );
                    } else {
                        let count: usize = app
                            .ai_models
                            .iter()
                            .map(|provider| provider.models.len())
                            .sum();
                        theme::text(
                            ui,
                            crate::i18n::gettext(locale, "{count} modelos disponíveis.")
                                .replace("{count}", &count.to_string()),
                            theme::regular(11.5),
                            palette.secondary,
                        );
                    }
                }
            });
        },
    );

    widgets::setting_row(
        ui,
        &palette,
        crate::i18n::gettext(locale, "Testar conexão").as_ref(),
        crate::i18n::gettext(locale, "Pede ao painel a lista de modelos.").as_ref(),
        |ui| {
            ui.horizontal(|ui| {
                if theme::soft_button(
                    ui,
                    &palette,
                    Some(Icon::Refresh),
                    crate::i18n::gettext(locale, "Testar conexão").as_ref(),
                    false,
                )
                .clicked()
                {
                    app.request_ai_models();
                }
                if app.ai_models_request.is_some() {
                    theme::spinner(ui, 14.0, palette.accent);
                    theme::text(
                        ui,
                        crate::i18n::gettext(locale, "Conectando…").into_owned(),
                        theme::regular(11.5),
                        palette.secondary,
                    );
                } else if let Some(error) = app.ai_models_error.as_deref() {
                    theme::paragraph(ui, error, theme::regular(11.5), palette.danger);
                } else if app.ai_models_loaded {
                    theme::text(
                        ui,
                        crate::i18n::gettext(locale, "Conexão OK.").into_owned(),
                        theme::regular(11.5),
                        palette.accent,
                    );
                }
            });
        },
    );

    ui.add_space(2.0);
    theme::paragraph(
        ui,
        crate::i18n::gettext(
            locale,
            "O modelo é o configurado no OpenCode. Se for de nuvem, o conteúdo sai da máquina.",
        )
        .into_owned(),
        theme::regular(12.0),
        palette.secondary,
    );
    ui.add_space(8.0);
}

fn model_combo(ui: &mut egui::Ui, app: &mut App, width: f32, id_salt: &str) {
    let palette = app.palette;
    let locale = app.locale;
    let selected = app
        .settings
        .ai
        .model
        .clone()
        .filter(|model| !model.trim().is_empty());
    let label = match selected.as_deref() {
        Some(model) => model.to_owned(),
        None => crate::i18n::gettext(locale, "Padrão do OpenCode").into_owned(),
    };
    let response = egui::ComboBox::from_id_salt(id_salt)
        .selected_text(label)
        .width(width)
        .height(320.0)
        .show_ui(ui, |ui| {
            let mut picked = None;
            if combo_row(
                ui,
                &palette,
                crate::i18n::gettext(locale, "Padrão do OpenCode").as_ref(),
                selected.is_none(),
                width,
            ) {
                picked = Some(None);
            }
            for provider in &app.ai_models {
                ui.separator();
                theme::text(ui, &provider.id, theme::semibold(11.5), palette.secondary);
                for model in &provider.models {
                    let is = selected.as_deref() == Some(model.as_str());
                    if combo_row(ui, &palette, model, is, width) {
                        picked = Some(Some(model.clone()));
                    }
                }
            }
            if let Some(picked) = picked {
                app.settings.ai.model = picked;
                app.mark_settings_dirty();
            }
        });
    theme::reveal_focus(&response.response);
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
    let width = 480.0_f32.min((ctx.content_rect().width() - 48.0).max(240.0));
    let frame = Frame::new()
        .fill(palette.overlay)
        .stroke(Stroke::new(1.0, palette.outline))
        .corner_radius(CornerRadius::same(theme::RADIUS + 4))
        .inner_margin(Margin::same(22))
        .shadow(palette.modal_shadow());
    let response = egui::Modal::new(egui::Id::unique("ai-reply"))
        .frame(frame)
        .backdrop_color(palette.shadow)
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                theme::icon(ui, Icon::Sparkles, 18.0, palette.accent);
                ui.vertical(|ui| {
                    theme::text(
                        ui,
                        crate::i18n::gettext(locale, "Sugestão de resposta").into_owned(),
                        theme::semibold(16.0),
                        palette.text,
                    );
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

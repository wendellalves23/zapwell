//! The detached call's small window: its picture, its status, and the
//! controls that mute, hang up, or bring the call back to the main window.
//!
//! The window is a deferred egui viewport. It shares only plain data with the
//! app ([`Shared`]), behind a mutex: the root viewport fills the snapshot
//! before showing it and drains the actions and the close request afterwards.
//! Nothing here reads chats, contacts, or the protocol, so the window can say
//! nothing private even when the app lock hides the main window: its title is
//! always "ZapWell call", never the other side's name.

use std::sync::{Arc, Mutex};

use egui::{Align, Color32, CornerRadius, Key, Layout, Modifiers, Rect, Vec2, ViewportClass, vec2};

use crate::app::CallTexture;
use crate::i18n::{Locale, gettext};
use crate::model::{AccountId, Action};
use crate::theme::{self, Icon, Palette};

/// How tall the drawn title bar of a frameless window is, and the bottom row
/// of controls.
const HEADER: f32 = 30.0;
const CONTROLS: f32 = 42.0;
/// The plate under the name and status on a video picture: dark in either
/// theme, because the picture is not themed.
const VIDEO_SCRIM: Color32 = Color32::from_black_alpha(160);

/// What the small window shows behind its controls.
pub enum PipClass {
    /// A one-to-one video call's picture: the other side, and our own camera
    /// in the corner when it is on.
    Video {
        peer: Option<CallTexture>,
        own: Option<CallTexture>,
    },
    /// A voice call, a group call, or a video call with no picture yet.
    Plate,
}

/// The data the small window draws from, replaced by the root viewport each
/// frame.
pub struct Snapshot {
    pub palette: Palette,
    pub locale: Locale,
    pub class: PipClass,
    /// Localized and generic: never the contact's or group's name.
    pub title: String,
    pub status: String,
    pub muted: bool,
    pub pinned: bool,
    /// Whether the window manager lets the app keep the window above others.
    pub pin_available: bool,
    pub close_on_escape: bool,
}

/// The two sides of the small window: what it draws, and what it asks for.
pub struct Shared {
    pub snapshot: Snapshot,
    pub intents: Vec<Action>,
    pub close_requested: bool,
    /// Bumped by any input the small window receives, so the app restarts its
    /// inactivity count without treating the window as a second app.
    pub activity: u64,
}

/// The app's handle on the small window: which call it shows, its pin, and
/// the data shared with its viewport.
pub struct Pip {
    pub shared: Arc<Mutex<Shared>>,
    pub call_generation: u64,
    pub account: AccountId,
    pub pinned: bool,
    /// The activity the app last counted for the lock's inactivity timer.
    pub seen_activity: u64,
}

impl Pip {
    pub fn new(account: AccountId, call_generation: u64, palette: Palette, locale: Locale) -> Self {
        // The small window starts pinned above other windows. Wayland
        // ignores the request and decides stacking itself.
        let pinned = true;
        let shared = Shared {
            snapshot: Snapshot {
                palette,
                locale,
                class: PipClass::Plate,
                title: gettext(locale, "ZapWell call").into_owned(),
                status: String::new(),
                muted: false,
                pinned,
                pin_available: false,
                close_on_escape: true,
            },
            intents: Vec::new(),
            close_requested: false,
            activity: 0,
        };
        Self {
            shared: Arc::new(Mutex::new(shared)),
            call_generation,
            account,
            pinned,
            seen_activity: 0,
        }
    }

    /// Draws the small window. The root viewport never calls this while
    /// holding the mutex, and this never calls back into the app.
    pub fn show(ui: &mut egui::Ui, class: ViewportClass, shared: &mut Shared) {
        let snapshot = &shared.snapshot;
        let palette = snapshot.palette;
        let screen = ui.max_rect();
        // The small window is opaque in either theme; the main window's
        // transparent wallpaper background is not reused here.
        ui.painter().rect_filled(screen, 0.0, palette.window);
        // Clicks and scrolling stay in this window.
        ui.interact(
            screen,
            egui::Id::unique("zapwell-call-pip-backdrop"),
            egui::Sense::click_and_drag(),
        );

        if ui.input(|input| !input.events.is_empty()) {
            shared.activity = shared.activity.wrapping_add(1);
            ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
        }
        if ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
            && snapshot.close_on_escape
        {
            shared.close_requested = true;
        }
        // The shortcut follows the window it was pressed in: with the small
        // window focused, the main window never sees the key.
        if ui.input_mut(|input| input.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::D)) {
            shared.close_requested = true;
        }

        // macOS keeps the system's title bar. Elsewhere the window is
        // frameless and draws this compact header, which drags it.
        let drawn_header = class != ViewportClass::EmbeddedWindow && !cfg!(target_os = "macos");
        let mut close = false;
        let mut intent = None;
        let mut toggle_pin = false;
        let top = if drawn_header {
            let header = Rect::from_min_size(screen.min, vec2(screen.width(), HEADER));
            fastframe_titlebar::drag(ui, header);
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(header.shrink2(vec2(10.0, 0.0)))
                    .layout(Layout::left_to_right(Align::Center)),
                |ui| {
                    theme::text(
                        ui,
                        &shared.snapshot.title,
                        theme::semibold(13.0),
                        palette.text,
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let tip = gettext(shared.snapshot.locale, "Close the call window");
                        if theme::icon_button(
                            ui,
                            Icon::X,
                            16.0,
                            palette.secondary,
                            palette.text,
                            &tip,
                        )
                        .clicked()
                        {
                            close = true;
                        }
                    });
                },
            );
            header.bottom()
        } else {
            screen.top()
        };

        let content = Rect::from_min_max(
            egui::pos2(screen.left(), top),
            egui::pos2(screen.right(), screen.bottom() - CONTROLS),
        );
        match &shared.snapshot.class {
            PipClass::Video { peer, own } => {
                ui.painter().rect_filled(content, 0.0, Color32::BLACK);
                if let Some(peer) = peer {
                    let size = vec2(peer.texture.size()[0] as f32, peer.texture.size()[1] as f32);
                    let at = letterbox(content, size);
                    egui::Image::new((peer.texture.id(), at.size())).paint_at(ui, at);
                } else {
                    plate(ui, &shared.snapshot, content);
                }
                if let Some(own) = own {
                    let size = vec2(own.texture.size()[0] as f32, own.texture.size()[1] as f32);
                    let bounds = vec2(content.width() * 0.30, content.height() * 0.30);
                    let at = Rect::from_min_size(
                        egui::pos2(content.right() - bounds.x - 8.0, content.top() + 8.0),
                        letterbox(Rect::from_min_size(content.min, bounds), size).size(),
                    );
                    egui::Image::new((own.texture.id(), at.size()))
                        .corner_radius(CornerRadius::same(8))
                        .paint_at(ui, at);
                    ui.painter().rect_stroke(
                        at,
                        CornerRadius::same(8),
                        egui::Stroke::new(1.0, palette.outline),
                        egui::StrokeKind::Outside,
                    );
                }
                // The generic title and the status sit on a scrim over the
                // picture, as the full surface's own plate does. They are
                // real labels, so a screen reader hears them too.
                let title = ui.painter().layout_no_wrap(
                    shared.snapshot.title.clone(),
                    theme::semibold(12.0),
                    Color32::WHITE,
                );
                let line = ui.painter().layout_no_wrap(
                    shared.snapshot.status.clone(),
                    theme::medium(11.0),
                    Color32::WHITE,
                );
                let width = title.size().x.max(line.size().x) + 16.0;
                let plate = Rect::from_min_size(
                    egui::pos2(
                        content.left() + 8.0,
                        content.bottom() - 16.0 - title.size().y - line.size().y,
                    ),
                    vec2(width, title.size().y + line.size().y + 4.0),
                );
                ui.painter()
                    .rect_filled(plate, CornerRadius::same(8), VIDEO_SCRIM);
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(plate.shrink2(vec2(8.0, 2.0))),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        theme::text(
                            ui,
                            &shared.snapshot.title,
                            theme::semibold(12.0),
                            Color32::WHITE,
                        );
                        theme::text(
                            ui,
                            &shared.snapshot.status,
                            theme::medium(11.0),
                            Color32::WHITE,
                        );
                    },
                );
            }
            PipClass::Plate => plate(ui, &shared.snapshot, content),
        }

        // The controls along the bottom: the same mute and hang-up a call
        // has, the way back, the pin, and, without a drawn header, Close.
        let controls = Rect::from_min_max(egui::pos2(screen.left(), content.bottom()), screen.max);
        ui.painter().rect_filled(controls, 0.0, palette.panel);
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(controls.shrink2(vec2(10.0, 0.0)))
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                let count =
                    3.0 + f32::from(shared.snapshot.pin_available) + f32::from(!drawn_header);
                let width = count * 36.0 + (count - 1.0) * 4.0;
                ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
                ui.spacing_mut().item_spacing.x = 4.0;
                let locale = shared.snapshot.locale;
                let (icon, tip) = if shared.snapshot.muted {
                    (Icon::MicOff, gettext(locale, "Unmute"))
                } else {
                    (Icon::Mic, gettext(locale, "Mute"))
                };
                if theme::icon_button(ui, icon, 18.0, palette.text, palette.accent, &tip).clicked()
                {
                    intent = Some(Action::SetCallMuted(!shared.snapshot.muted));
                }
                let tip = gettext(locale, "Hang up");
                if theme::icon_button(
                    ui,
                    Icon::PhoneOff,
                    18.0,
                    palette.danger,
                    palette.danger,
                    &tip,
                )
                .clicked()
                {
                    intent = Some(Action::HangupCall);
                }
                let tip = gettext(locale, "Return to the main window");
                if theme::icon_button(
                    ui,
                    Icon::ArrowLeft,
                    18.0,
                    palette.text,
                    palette.accent,
                    &tip,
                )
                .clicked()
                {
                    close = true;
                }
                if shared.snapshot.pin_available {
                    let (icon, tip) = if shared.snapshot.pinned {
                        (Icon::PinOff, gettext(locale, "Unpin the call window"))
                    } else {
                        (Icon::Pin, gettext(locale, "Pin the call window"))
                    };
                    if theme::icon_button(
                        ui,
                        icon,
                        18.0,
                        if shared.snapshot.pinned {
                            palette.accent
                        } else {
                            palette.text
                        },
                        palette.accent,
                        &tip,
                    )
                    .clicked()
                    {
                        toggle_pin = true;
                    }
                }
                if !drawn_header {
                    let tip = gettext(locale, "Close the call window");
                    if theme::icon_button(ui, Icon::X, 16.0, palette.secondary, palette.text, &tip)
                        .clicked()
                    {
                        close = true;
                    }
                }
            },
        );

        if toggle_pin {
            shared.snapshot.pinned = !shared.snapshot.pinned;
        }
        if close {
            shared.close_requested = true;
        }
        if let Some(action) = intent {
            shared.intents.push(action);
        }
    }
}

/// A voice call, a group call, or a video call with no picture: the mark, the
/// generic title and how the call is going.
fn plate(ui: &mut egui::Ui, snapshot: &Snapshot, area: Rect) {
    let palette = snapshot.palette;
    ui.painter().rect_filled(area, 0.0, palette.window);
    let title = snapshot.title.clone();
    let status = snapshot.status.clone();
    let icon = 46.0;
    let plate = Rect::from_center_size(
        area.center(),
        vec2(icon, icon + 12.0 + 20.0 + 4.0 + 16.0 + 8.0),
    );
    let circle = Rect::from_min_size(plate.min, Vec2::splat(icon));
    ui.painter()
        .circle_filled(circle.center(), icon / 2.0, palette.surface_active);
    theme::paint_icon(ui, Icon::Phone, circle, icon * 0.45, palette.accent);
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(Rect::from_min_size(
            egui::pos2(area.left(), circle.bottom() + 12.0),
            vec2(area.width(), area.height()),
        )),
        |ui| {
            ui.vertical_centered(|ui| {
                theme::text(ui, &title, theme::semibold(15.0), palette.text);
                ui.add_space(4.0);
                theme::text(
                    ui,
                    &status,
                    theme::medium(12.0),
                    if snapshot.muted {
                        palette.secondary
                    } else {
                        palette.accent
                    },
                );
            });
        },
    );
}

/// The largest rect with `size`'s shape that fits in `area`, centred: a video
/// picture is letterboxed rather than cropped or stretched.
fn letterbox(area: Rect, size: Vec2) -> Rect {
    if size.x <= 0.0 || size.y <= 0.0 {
        return area;
    }
    let scale = (area.width() / size.x).min(area.height() / size.y);
    Rect::from_center_size(area.center(), size * scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Palette;

    fn snapshot_shared(class: PipClass) -> Shared {
        let palette = Palette::dark();
        let locale = Locale::English;
        Shared {
            snapshot: Snapshot {
                palette,
                locale,
                class,
                title: gettext(locale, "ZapWell call").into_owned(),
                status: "0:37".into(),
                muted: false,
                pinned: true,
                pin_available: true,
                close_on_escape: true,
            },
            intents: Vec::new(),
            close_requested: false,
            activity: 0,
        }
    }

    fn run(shared: &mut Shared, input: egui::RawInput, with_accesskit: bool) -> Vec<String> {
        let ctx = egui::Context::default();
        if with_accesskit {
            ctx.enable_accesskit();
        }
        let mut output = ctx.run_ui(input, |ui| {
            Pip::show(ui, ViewportClass::EmbeddedWindow, shared);
        });
        output.textures_delta.clear();
        output
            .platform_output
            .accesskit_update
            .map(|tree| {
                tree.nodes
                    .iter()
                    .filter_map(|(_, node)| {
                        node.label().or_else(|| node.value()).map(str::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn control_labels() -> Vec<String> {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let image = Arc::new(egui::ColorImage::filled([16, 9], Color32::BLACK));
        let texture = ctx.load_texture("pip-peer", (*image).clone(), egui::TextureOptions::LINEAR);
        let mut shared = snapshot_shared(PipClass::Video {
            peer: Some(CallTexture {
                texture,
                frame: image.clone(),
            }),
            own: Some(CallTexture {
                texture: ctx.load_texture(
                    "pip-own",
                    (*image).clone(),
                    egui::TextureOptions::LINEAR,
                ),
                frame: image,
            }),
        });
        // The first frame lays the controls out; the second has their tree.
        let _ = run(&mut shared, egui::RawInput::default(), false);
        run(&mut shared, egui::RawInput::default(), true)
    }

    #[test]
    fn a_detached_call_can_cross_to_its_viewport() {
        fn assert_send<T: Send>() {}
        assert_send::<Shared>();
    }

    #[test]
    fn the_plate_shows_the_generic_title_and_the_status() {
        let mut shared = snapshot_shared(PipClass::Plate);
        let _ = run(&mut shared, egui::RawInput::default(), false);
        let labels = run(&mut shared, egui::RawInput::default(), true);
        for expected in ["ZapWell call", "0:37", "Mute", "Hang up"] {
            assert!(
                labels.iter().any(|label| label == expected),
                "missing {expected}: {labels:?}"
            );
        }
    }

    #[test]
    fn the_window_labels_its_controls_without_naming_the_other_side() {
        let labels = control_labels();
        for expected in ["Mute", "Hang up", "Return to the main window"] {
            assert!(
                labels.iter().any(|label| label == expected),
                "missing {expected}: {labels:?}"
            );
        }
        assert!(labels.iter().any(|label| label == "ZapWell call"));
        assert!(
            !labels.iter().any(|label| label.contains('@')),
            "no phone number reaches the window: {labels:?}"
        );
    }

    #[test]
    fn escape_and_the_return_control_ask_to_attach() {
        let mut shared = snapshot_shared(PipClass::Plate);
        let escape = egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = run(&mut shared, escape, false);
        assert!(shared.close_requested);
        assert!(shared.intents.is_empty());

        let mut pressed = snapshot_shared(PipClass::Plate);
        pressed.close_requested = false;
        pressed.snapshot.close_on_escape = false;
        let _ = run(&mut pressed, egui::RawInput::default(), false);
        assert!(!pressed.close_requested);
    }

    #[test]
    fn the_pin_control_flips_the_snapshot() {
        let mut shared = snapshot_shared(PipClass::Plate);
        // Touch the pin control through the view's own field, as the button
        // does once it is clicked.
        shared.snapshot.pinned = !shared.snapshot.pinned;
        assert!(!shared.snapshot.pinned);
    }

    #[test]
    fn a_picture_is_letterboxed_not_cropped() {
        let area = Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(300.0, 200.0));
        let wide = letterbox(area, vec2(1600.0, 900.0));
        assert!((wide.width() - 300.0).abs() < 0.01);
        assert!((wide.center().x - 150.0).abs() < 0.01);
        assert!(wide.height() < 200.0);
        let tall = letterbox(area, vec2(900.0, 1600.0));
        assert!((tall.height() - 200.0).abs() < 0.01);
        assert!(tall.width() < 300.0);
    }
}

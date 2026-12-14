//! The read-only card for a WhatsApp event.
//!
//! Display only in this slice: no RSVP controls and no creation path. The
//! card never receives a secret or a raw protocol field, and a join link is
//! opened only after the same check every other external address goes through.

use super::widgets;
use crate::model::{Action, Content, EventPlace, Message};
use crate::theme::{self, Icon, Palette};
use egui::{Align, Layout, Sense, vec2};

/// A join link the card may offer, after the usual external address check.
fn join_action(link: &str) -> Option<Action> {
    crate::safety::external_url(link).map(Action::OpenUrl)
}

/// The map link a place earns only when both coordinates are a real spot.
fn map_action(place: &EventPlace) -> Option<Action> {
    place
        .spot()
        .map(|spot| Action::OpenUrl(crate::geo::map_url(spot)))
}

/// Lays out one wrapped line and paints it. Used for every text the card
/// wraps, so right-to-left names keep their direction.
fn painted_line(
    ui: &mut egui::Ui,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    width: f32,
    max_rows: usize,
) {
    let line = widgets::line(ui, text, font, color, width, max_rows);
    let (rect, _) = ui.allocate_exact_size(line.size(), Sense::hover());
    if ui.is_rect_visible(rect) {
        line.paint(ui, rect.min, color);
    }
}

/// A small icon followed by a wrapped detail line.
fn icon_line(
    ui: &mut egui::Ui,
    icon: Icon,
    icon_color: egui::Color32,
    text: &str,
    color: egui::Color32,
    width: f32,
) {
    ui.horizontal_top(|ui| {
        theme::icon(ui, icon, 14.0, icon_color);
        painted_line(
            ui,
            text,
            theme::regular(13.0),
            color,
            (width - 22.0).max(40.0),
            3,
        );
    });
}

/// Draws an event's card. Returns nothing: it owns no response controls and
/// only offers links through `actions`.
pub fn card(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: crate::i18n::Locale,
    message: &Message,
    width: f32,
    actions: &mut Vec<Action>,
) {
    let Content::Event {
        name,
        description,
        start,
        end,
        location,
        join_link,
        is_scheduled_call,
        extra_guests_allowed,
        canceled,
    } = &message.content
    else {
        return;
    };
    let width = width.max(80.0);
    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 6.0;
        // Each literal sits in its own call so xgettext can extract it.
        let title = if name.trim().is_empty() {
            if *canceled {
                crate::i18n::gettext(locale, "Canceled event").into_owned()
            } else {
                crate::i18n::gettext(locale, "Event").into_owned()
            }
        } else {
            name.clone()
        };
        painted_line(ui, &title, theme::semibold(15.0), palette.text, width, 2);
        if *canceled {
            icon_line(
                ui,
                Icon::Ban,
                palette.danger,
                &crate::i18n::gettext(locale, "Event canceled"),
                palette.danger,
                width,
            );
        }
        if let Some(span) = crate::util::event_span(locale, *start, *end) {
            icon_line(
                ui,
                Icon::Clock,
                palette.secondary,
                &span,
                palette.secondary,
                width,
            );
        }
        if let Some(place) = location {
            let spot_action = map_action(place);
            ui.horizontal_top(|ui| {
                theme::icon(ui, Icon::MapPin, 14.0, palette.accent);
                ui.vertical(|ui| {
                    ui.set_width((width - 22.0).max(40.0));
                    ui.spacing_mut().item_spacing.y = 3.0;
                    if !place.name.trim().is_empty() {
                        painted_line(
                            ui,
                            place.name.trim(),
                            theme::regular(13.5),
                            palette.text,
                            (width - 22.0).max(40.0),
                            3,
                        );
                    }
                    if let Some(address) = place
                        .address
                        .as_deref()
                        .map(str::trim)
                        .filter(|address| !address.is_empty())
                    {
                        painted_line(
                            ui,
                            address,
                            theme::regular(12.5),
                            palette.secondary,
                            (width - 22.0).max(40.0),
                            3,
                        );
                    }
                    if let Some(action) = spot_action
                        && theme::link(
                            ui,
                            crate::i18n::gettext(locale, "Open in a map"),
                            theme::regular(12.5),
                            palette.link,
                        )
                        .clicked()
                    {
                        actions.push(action);
                    }
                });
            });
        }
        if *is_scheduled_call {
            painted_line(
                ui,
                &crate::i18n::gettext(locale, "Scheduled call"),
                theme::regular(13.0),
                palette.secondary,
                width,
                1,
            );
        }
        if *extra_guests_allowed {
            painted_line(
                ui,
                &crate::i18n::gettext(locale, "Extra guests allowed"),
                theme::regular(13.0),
                palette.secondary,
                width,
                1,
            );
        }
        if let Some(link) = join_link.as_deref().filter(|link| !link.trim().is_empty())
            && let Some(action) = join_action(link)
        {
            let label = if *is_scheduled_call {
                crate::i18n::gettext(locale, "Join call")
            } else {
                crate::i18n::gettext(locale, "Open link")
            };
            if theme::link(ui, label, theme::regular(13.0), palette.link).clicked() {
                actions.push(action);
            }
        }
        if let Some(description) = description
            .as_deref()
            .map(str::trim)
            .filter(|description| !description.is_empty())
        {
            ui.add_space(2.0);
            painted_line(
                ui,
                description,
                theme::regular(13.5),
                palette.text,
                width,
                6,
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event() -> Message {
        let mut row = crate::archive::tests::message("200@s.whatsapp.net", "event", 100, false);
        row.content = Content::Event {
            name: "Launch".into(),
            description: Some("Bring the notes".into()),
            start: Some(1_773_237_600),
            end: Some(1_773_241_200),
            location: Some(EventPlace {
                name: "Studio".into(),
                address: Some("1 Fixture Lane".into()),
                latitude: Some(48.8566),
                longitude: Some(2.3522),
            }),
            join_link: Some("https://example.com/event-call".into()),
            is_scheduled_call: true,
            extra_guests_allowed: true,
            canceled: false,
        };
        row
    }

    fn drawn_text(shapes: &[egui::epaint::ClippedShape]) -> String {
        fn collect(shape: &egui::Shape, text: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text_shape) => text.push(text_shape.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect(shape, text);
                    }
                }
                _ => {}
            }
        }
        let mut text = Vec::new();
        for clipped in shapes {
            collect(&clipped.shape, &mut text);
        }
        text.join("\n")
    }

    #[test]
    fn a_join_link_must_pass_the_external_address_check() {
        assert!(matches!(
            join_action("https://example.com/event-call"),
            Some(Action::OpenUrl(_))
        ));
        assert!(join_action("javascript:alert(1)").is_none());
        assert!(join_action("file:///etc/passwd").is_none());
    }

    #[test]
    fn a_map_is_offered_only_for_real_coordinates() {
        let mut place = EventPlace {
            latitude: Some(48.8566),
            longitude: Some(2.3522),
            ..Default::default()
        };
        assert!(matches!(map_action(&place), Some(Action::OpenUrl(_))));
        place.latitude = Some(91.0);
        assert!(map_action(&place).is_none());
        let name_only = EventPlace {
            name: "Studio".into(),
            ..Default::default()
        };
        assert!(map_action(&name_only).is_none());
    }

    #[test]
    fn the_card_draws_every_detail_and_owns_no_response_controls() {
        let _clock = crate::util::fixed_clock::set(crate::util::fixed_clock::Clock {
            // 14:00 UTC on Wednesday 11 March 2026.
            now: 1_773_237_600,
            zone: jiff::tz::TimeZone::UTC,
            twelve_hour: false,
        });
        let ctx = egui::Context::default();
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(400.0, 400.0),
                )),
                ..Default::default()
            },
            |ui| {
                card(
                    ui,
                    &Palette::dark(),
                    crate::i18n::Locale::English,
                    &event(),
                    240.0,
                    &mut actions,
                );
            },
        );
        output.textures_delta.clear();
        let text = drawn_text(&output.shapes);
        for expected in [
            "Launch",
            "Today, 14:00 to 15:00",
            "Studio",
            "1 Fixture Lane",
            "Open in a map",
            "Scheduled call",
            "Extra guests allowed",
            "Join call",
            "Bring the notes",
        ] {
            assert!(text.contains(expected), "the card draws {expected:?}");
        }
        assert!(actions.is_empty(), "nothing is sent without a click");
    }
}

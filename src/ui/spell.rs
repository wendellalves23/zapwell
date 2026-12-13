//! The composer's spell-check underline and its correction menu.
//!
//! Marks are drawn from the same galley egui laid the draft out with, so they
//! follow wrapped lines and right-to-left text without changing the field's
//! layout. A right-click resolves the word under the pointer from the
//! galley's character offsets; nothing is read from the protocol.

use std::ops::Range;

use egui::epaint::text::Galley;
use egui::{Color32, Pos2, Stroke};

use crate::spell::{self, Dictionary};

/// A misspelled word the context menu is offering to replace.
#[derive(Clone, Debug)]
pub struct SpellTarget {
    pub range: Range<usize>,
    pub word: String,
    pub suggestions: Vec<String>,
    /// The dictionary the suggestions came from; a reload drops them.
    pub generation: u64,
}

/// The target remembered under a popup, so every frame of the menu shows the
/// word the right-click chose.
pub fn target_id(menu: egui::Id) -> egui::Id {
    menu.with("spell-target")
}

/// Resolves the word at a character offset into a replacement menu entry.
pub fn target_for(
    dictionary: &Dictionary,
    generation: u64,
    text: &str,
    mentions: &[String],
    index: usize,
) -> Option<SpellTarget> {
    let range = spell::word_at(text, index, mentions)?;
    let word: String = text
        .chars()
        .skip(range.start)
        .take(range.end - range.start)
        .collect();
    if spell::is_correct(dictionary, &word) {
        return None;
    }
    let suggestions = spell::suggestions(dictionary, &word);
    if suggestions.is_empty() {
        return None;
    }
    Some(SpellTarget {
        range,
        word,
        suggestions,
        generation,
    })
}

/// Paints a squiggle under each mark and records the rects for layout tests.
///
/// The path stays under the glyphs' descenders, with a one-pixel wave, and
/// never changes the galley or the text field's size.
pub fn paint_marks(
    ui: &egui::Ui,
    galley: &Galley,
    origin: Pos2,
    marks: &[Range<usize>],
    color: Color32,
) {
    let stroke = Stroke::new(1.0, color);
    let offset = origin.to_vec2();
    let mut painted = Vec::new();
    for range in marks {
        for (_, rect) in crate::bidi::char_bounds_by_row(galley, range.start, range.end) {
            let bottom = rect.bottom() - 1.0;
            let mut points = Vec::new();
            let mut x = rect.left();
            let mut up = true;
            while x <= rect.right() {
                points.push(Pos2::new(
                    origin.x + x,
                    origin.y + if up { bottom - 0.75 } else { bottom + 0.75 },
                ));
                x += 2.0;
                up = !up;
            }
            if points.len() >= 2 {
                ui.painter().add(egui::Shape::line(points, stroke));
            }
            painted.push((range.clone(), rect.translate(offset)));
        }
    }
    ui.ctx()
        .data_mut(|data| data.insert_temp(marks_id(), painted));
}

/// Where the last frame painted its spell marks, for layout tests.
pub(crate) fn marks_id() -> egui::Id {
    egui::Id::unique("composer-spell-marks")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dictionary() -> Dictionary {
        Dictionary::new(spell::DEMO_AFF, spell::DEMO_DIC).expect("the synthetic dictionary parses")
    }

    #[test]
    fn a_typo_offers_corrections_and_a_valid_word_does_not() {
        let dictionary = dictionary();
        let mentions = Vec::new();
        let target = target_for(&dictionary, 3, "the reportt is ready", &mentions, 5)
            .expect("the typo has a menu");
        assert_eq!(target.range, 4..11);
        assert_eq!(target.word, "reportt");
        assert!(target.suggestions.contains(&"report".to_owned()));
        assert_eq!(target.generation, 3);
        assert!(
            target_for(&dictionary, 3, "the report is ready", &mentions, 5).is_none(),
            "a valid word keeps only formatting"
        );
    }

    #[test]
    fn a_mention_has_no_menu() {
        let dictionary = dictionary();
        let mentions = vec!["Maria Silva".to_owned()];
        assert!(
            target_for(&dictionary, 0, "@Maria Silva hello", &mentions, 3).is_none(),
            "the selected name is not checked"
        );
    }

    #[test]
    fn paint_marks_records_the_rect_under_the_word() {
        let ctx = egui::Context::default();
        let mut painted = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let galley = ui.painter().layout_no_wrap(
                "the reportt is ready".to_owned(),
                egui::FontId::proportional(14.0),
                Color32::WHITE,
            );
            let mark = 4..11;
            paint_marks(
                ui,
                &galley,
                Pos2::new(10.0, 20.0),
                std::slice::from_ref(&mark),
                Color32::from_rgb(255, 0, 0),
            );
            painted = ctx
                .data(|data| data.get_temp::<Vec<(Range<usize>, egui::Rect)>>(marks_id()))
                .unwrap_or_default();
        });
        let on_screen = output.shapes.iter().any(|clipped| {
            let egui::Shape::Path(path) = &clipped.shape else {
                return false;
            };
            path.points
                .iter()
                .all(|point| point.x >= 10.0 && point.y >= 20.0)
        });
        output.textures_delta.clear();
        assert_eq!(painted.len(), 1);
        assert_eq!(painted[0].0, 4..11);
        assert!(painted[0].1.width() > 0.0 && painted[0].1.height() > 0.0);
        assert!(on_screen, "the squiggle is painted at the galley's origin");
    }
}

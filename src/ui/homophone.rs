//! The homophone chooser balloon and its dotted marks in the composer.
//!
//! Marks are painted from the same galley the draft was laid out with, as
//! the spell squiggle is, with short dashes instead of a wave. The balloon
//! is a popup anchored at the word: it lists the ranked spellings, never
//! applies one by itself, and only a deliberate opening (a click on the
//! dotted word, or Shift+F10) takes the arrow and Enter keys.

use std::ops::Range;

use egui::epaint::text::Galley;
use egui::{Color32, Pos2, Sense, Stroke, vec2};

use crate::app::App;
use crate::homophones::{self, Gloss, Reason};
use crate::model::{AccountId, Action, ChatId};

/// A word whose spellings the balloon is offering.
#[derive(Clone, Debug)]
pub struct HomophoneTarget {
    pub account: AccountId,
    pub chat: ChatId,
    pub start: usize,
    pub end: usize,
    pub typed: String,
    pub pair: &'static str,
    pub prev_word: String,
    pub context_hash: String,
    /// Ranked `(cased, canonical, gloss)` options, best first.
    pub options: Vec<(String, &'static str, Gloss)>,
    pub reason: Option<Reason>,
    pub selected: usize,
    pub deliberate: bool,
}

impl HomophoneTarget {
    /// The session-ignore key for this target.
    pub fn session_key(&self) -> (AccountId, String, String, String) {
        (
            self.account.clone(),
            self.pair.to_owned(),
            self.prev_word.clone(),
            self.typed.to_lowercase(),
        )
    }
}

/// The target remembered under a popup, following the spell menu's precedent.
pub fn target_id(menu: egui::Id) -> egui::Id {
    menu.with("homophone-target")
}

/// The balloon popup's id.
pub fn balloon_id() -> egui::Id {
    egui::Id::unique("composer-homophone-balloon")
}

/// Closes the balloon popup in egui memory.
pub fn close(ctx: &egui::Context) {
    egui::Popup::close_id(ctx, balloon_id());
}

/// Where the last frame painted its dotted marks, for layout tests.
pub(crate) fn marks_id() -> egui::Id {
    egui::Id::unique("composer-homophone-marks")
}

/// Where the balloon was drawn last frame, for layout tests.
pub(crate) fn balloon_rect_id() -> egui::Id {
    egui::Id::unique("composer-homophone-balloon-rect")
}

/// Builds the balloon target for a hit, casing each ranked option as the
/// word was typed. Mixed case offers nothing.
pub fn target_for_hit(
    account: AccountId,
    chat: ChatId,
    draft: &str,
    hit: &homophones::HomophoneHit,
    stats: &[homophones::Stat],
    deliberate: bool,
) -> Option<HomophoneTarget> {
    let typed: String = draft
        .chars()
        .skip(hit.start)
        .take(hit.end - hit.start)
        .collect();
    if typed.to_lowercase() != hit.typed_lower {
        return None;
    }
    let ranked = homophones::rank(hit, stats);
    if ranked.is_empty() {
        return None;
    }
    let mut options = Vec::with_capacity(ranked.len());
    for entry in &ranked {
        let cased = homophones::cased(&typed, entry.option)?;
        options.push((
            cased,
            entry.option,
            homophones::gloss_for(hit.pair, entry.option),
        ));
    }
    Some(HomophoneTarget {
        account,
        chat,
        start: hit.start,
        end: hit.end,
        typed,
        pair: hit.pair,
        prev_word: hit.context.prev.clone().unwrap_or_default(),
        context_hash: hit.context_hash.clone(),
        options,
        reason: ranked.first().and_then(|top| top.reason),
        selected: 0,
        deliberate,
    })
}

/// Paints a dotted line under each mark: two points on, two off, just above
/// the bottom of the glyphs. Records the rects for layout tests.
pub fn paint_dotted_marks(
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
            let bottom = origin.y + rect.bottom() - 1.0;
            let mut x = rect.left();
            while x < rect.right() {
                let dash_end = (x + 2.0).min(rect.right());
                ui.painter().line_segment(
                    [
                        Pos2::new(origin.x + x, bottom),
                        Pos2::new(origin.x + dash_end, bottom),
                    ],
                    stroke,
                );
                x += 4.0;
            }
            painted.push((range.clone(), rect.translate(offset)));
        }
    }
    ui.ctx()
        .data_mut(|data| data.insert_temp(marks_id(), painted));
}

/// The reason line in the interface language.
fn reason_text(locale: crate::i18n::Locale, reason: Reason) -> String {
    match reason {
        Reason::AfterSubject => crate::i18n::gettext(locale, "after a subject").into_owned(),
        Reason::BetweenPeers => crate::i18n::gettext(locale, "between matching words").into_owned(),
        Reason::PluralSubject => {
            crate::i18n::gettext(locale, "after a plural subject").into_owned()
        }
        Reason::SingularSubject => {
            crate::i18n::gettext(locale, "after a singular subject").into_owned()
        }
        Reason::BeforeGovernedWord => {
            crate::i18n::gettext(locale, "before the word it governs").into_owned()
        }
        Reason::AskingWhy => crate::i18n::gettext(locale, "asking why").into_owned(),
        Reason::WhyAtEndOfQuestion => {
            crate::i18n::gettext(locale, "why, at the end of a question").into_owned()
        }
        Reason::ExplainingWhy => crate::i18n::gettext(locale, "explaining why").into_owned(),
        Reason::ReasonAsNoun => crate::i18n::gettext(locale, "the reason, as a noun").into_owned(),
        Reason::FixedPhrase => crate::i18n::gettext(locale, "in a fixed phrase").into_owned(),
        Reason::YourUsualChoiceHere => {
            crate::i18n::gettext(locale, "your usual choice here").into_owned()
        }
    }
}

/// The gloss of one option in the interface language.
fn gloss_text(locale: crate::i18n::Locale, gloss: Gloss) -> String {
    match gloss {
        Gloss::Conjunction => crate::i18n::gettext(locale, "conjunction").into_owned(),
        Gloss::VerbSer => crate::i18n::gettext(locale, "verb ser").into_owned(),
        Gloss::Preposition => crate::i18n::gettext(locale, "preposition").into_owned(),
        Gloss::Crase => crate::i18n::gettext(locale, "crase (a + a)").into_owned(),
        Gloss::Demonstrative => crate::i18n::gettext(locale, "demonstrative").into_owned(),
        Gloss::VerbEstar => crate::i18n::gettext(locale, "verb estar").into_owned(),
        Gloss::VerbTer => crate::i18n::gettext(locale, "verb ter").into_owned(),
        Gloss::VerbTerPlural => crate::i18n::gettext(locale, "verb ter, plural").into_owned(),
        Gloss::VerbVir => crate::i18n::gettext(locale, "verb vir").into_owned(),
        Gloss::VerbVirPlural => crate::i18n::gettext(locale, "verb vir, plural").into_owned(),
        Gloss::Wrongly => crate::i18n::gettext(locale, "wrongly").into_owned(),
        Gloss::Bad => crate::i18n::gettext(locale, "bad").into_owned(),
        Gloss::Because => crate::i18n::gettext(locale, "because").into_owned(),
        Gloss::Why => crate::i18n::gettext(locale, "why").into_owned(),
        Gloss::ForBy => crate::i18n::gettext(locale, "for, by").into_owned(),
        Gloss::Concert => crate::i18n::gettext(locale, "concert").into_owned(),
        Gloss::Repair => crate::i18n::gettext(locale, "repair").into_owned(),
        Gloss::Session => crate::i18n::gettext(locale, "session").into_owned(),
        Gloss::Section => crate::i18n::gettext(locale, "section").into_owned(),
    }
}

/// Draws the balloon for the current target, anchored at its word. A target
/// whose word moved, changed account or chat, or whose pair no longer sits
/// at its range is dropped instead.
pub fn draw_balloon(app: &mut App, ui: &egui::Ui, galley: &Galley, galley_pos: Pos2) {
    let Some(target) = app.homophone.clone() else {
        return;
    };
    let valid = app.settings.autocorrect
        && target.account == app.account().id
        && app.open_chat.as_deref() == Some(target.chat.as_str())
        && homophones::at(&app.composer, target.start, &app.composer_mention_names())
            .is_some_and(|hit| hit.start == target.start && hit.end == target.end);
    if !valid {
        app.homophone = None;
        close(ui.ctx());
        return;
    }
    let Some((_, word_rect)) = crate::bidi::char_bounds_by_row(galley, target.start, target.end)
        .into_iter()
        .next()
    else {
        return;
    };
    let rect = word_rect.translate(galley_pos.to_vec2());
    let palette = app.palette;
    let locale = app.locale;
    let deliberate = target.deliberate;
    let selected = target.selected.min(target.options.len().saturating_sub(1));
    let top_cased = target
        .options
        .first()
        .map_or_else(String::new, |(cased, _, _)| cased.clone());
    let header =
        crate::i18n::gettext(locale, "Did you mean {option}:").replace("{option}", &top_cased);
    let anchor = ui.interact(rect, balloon_id().with("anchor"), Sense::click());
    anchor.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, header.as_str()));
    // Clicking the word itself reopens a balloon egui closed at the press
    // (a click outside the popup area), so deliberate-by-click survives its
    // own release. The reopen is deferred to the first click-free frame:
    // egui counts the release as a click, which would close the popup again
    // at the end of that frame's show no matter when it is reopened in it.
    let reopen_id = balloon_id().with("reopen");
    let reopen_pending = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(reopen_id))
        .unwrap_or(false);
    if reopen_pending {
        if ui.input(|input| input.pointer.any_click()) {
            return;
        }
        egui::Popup::open_id(ui.ctx(), balloon_id());
        ui.ctx().data_mut(|data| data.remove::<bool>(reopen_id));
    } else if anchor.clicked() {
        ui.ctx().data_mut(|data| data.insert_temp(reopen_id, true));
        return;
    }
    let reason = target.reason.map(|reason| reason_text(locale, reason));
    let mut chosen: Option<usize> = None;
    // The popup is opened by the call sites that create the target
    // (`Popup::open_id`) and kept open here; nothing forces it back open, so
    // egui's own close (Escape elsewhere, an outside click, another popup)
    // sticks and the target is dropped below instead of reopening.
    let mut popup = egui::Popup::menu(&anchor)
        .id(balloon_id())
        .open_memory(None::<egui::SetOpenCommand>)
        .gap(2.0)
        .width(210.0);
    if crate::bidi::base_rtl(&app.composer) {
        popup = popup.align(egui::RectAlign::BOTTOM_END);
    }
    let shown = popup
        .frame(super::widgets::menu_frame(&palette))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_max_width(196.0);
            crate::theme::text(ui, &header, crate::theme::medium(13.0), palette.text);
            if let Some(reason) = &reason {
                crate::theme::text(ui, reason, crate::theme::regular(12.0), palette.secondary);
            }
            ui.separator();
            for (index, (cased, _canonical, gloss)) in target.options.iter().enumerate() {
                let gloss = gloss_text(locale, *gloss);
                let label = format!("{cased}, {gloss}");
                let row_height = 30.0;
                let (row_rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), row_height), Sense::click());
                if deliberate && index == selected {
                    ui.painter().rect_filled(
                        row_rect,
                        crate::theme::RADIUS_SMALL,
                        palette.accent.gamma_multiply(0.18),
                    );
                    ui.painter().rect_stroke(
                        row_rect,
                        crate::theme::RADIUS_SMALL,
                        Stroke::new(1.0, palette.accent),
                        egui::StrokeKind::Inside,
                    );
                } else if response.hovered() {
                    ui.painter().rect_filled(
                        row_rect,
                        crate::theme::RADIUS_SMALL,
                        palette.surface_hover,
                    );
                }
                let word_line = super::widgets::line(
                    ui,
                    cased,
                    crate::theme::medium(13.5),
                    palette.text,
                    (row_rect.width() * 0.45).max(40.0),
                    1,
                );
                word_line.paint(
                    ui,
                    egui::pos2(
                        row_rect.left() + 8.0,
                        row_rect.center().y - word_line.size().y / 2.0,
                    ),
                    palette.text,
                );
                let gloss_x = row_rect.left() + 16.0 + word_line.size().x;
                if gloss_x < row_rect.right() - 8.0 {
                    let gloss_line = super::widgets::line(
                        ui,
                        &gloss,
                        crate::theme::regular(12.0),
                        palette.dim,
                        (row_rect.right() - gloss_x - 8.0).max(0.0),
                        1,
                    );
                    gloss_line.paint(
                        ui,
                        egui::pos2(gloss_x, row_rect.center().y - gloss_line.size().y / 2.0),
                        palette.dim,
                    );
                }
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, true, label.as_str())
                });
                if response.clicked() {
                    chosen = Some(index);
                }
            }
        });
    if let Some(shown) = &shown {
        ui.ctx()
            .data_mut(|data| data.insert_temp(balloon_rect_id(), shown.response.rect));
    } else {
        // Egui closed the popup (an outside click, Escape taken elsewhere,
        // or another popup taking its place). Drop the target with it: a
        // passive dismissal is session-only, a deliberate one counts nothing
        // here (its counted dismissal is the Escape path in keys).
        if !target.deliberate {
            app.homophone_ignored.insert(target.session_key());
        }
        app.homophone = None;
        close(ui.ctx());
        return;
    }
    if let Some(index) = chosen
        && let Some((cased, canonical, _)) = target.options.get(index)
    {
        app.homophone = None;
        close(ui.ctx());
        app.actions.push(Action::ChooseHomophone {
            start: target.start,
            end: target.end,
            typed: target.typed.clone(),
            replacement: cased.clone(),
            pair: target.pair.to_owned(),
            context: target.context_hash.clone(),
            option: (*canonical).to_owned(),
        });
    }
}

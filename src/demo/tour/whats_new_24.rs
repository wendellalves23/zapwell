//! "What's new in 0.24": a message scheduled from the composer, then the
//! queue it joins.
//!
//! Every step is real pointer and keyboard input. The offline backend stores
//! the scheduled rows in memory, in the same shape the worker uses.
//!
//! | Seconds     | What happens                                                   |
//! |-------------|----------------------------------------------------------------|
//! | 0.8 - 3.0   | Ada's chat: the composer focused, a line typed                 |
//! | 3.4 - 5.4   | The clock opens Schedule message, In 15 minutes, Schedule      |
//! | 6.6 - 8.1   | The chat menu opens Scheduled messages                         |
//! | 8.1 - 9.4   | The queue shows the new submission beside the waiting samples  |
//! | 10.4        | Closed, back to the chat                                       |

use super::{Cue, Gesture, Target};
use crate::{
    app::App,
    model::{Page, ScheduledStatus},
    ui::focus::Stop as Control,
};
use egui::PointerButton;
use std::time::Duration;

/// Length of the tour, excluding its optional start delay.
pub const DURATION: Duration = Duration::from_secs(11);

/// The line typed into the composer before it is scheduled.
pub(super) const BODY: &str = "Running 10 minutes late, start without me.";

/// Sets up the opening shot: Ada's chat in English and the dark theme, with
/// the sample queue already waiting.
pub fn prepare(app: &mut App) {
    super::common_setup(app);
    app.settings.interface_language = Some(crate::i18n::Locale::English);
    app.locale = crate::i18n::Locale::English;
    app.page = Page::Chats;
    app.dialog = None;
    app.toasts.clear();
    app.composer.clear();
    app.pending.clear();
    app.focus_composer = false;
    app.account_mut().scheduled = super::super::scheduled_sample(super::super::SAMPLES[0].id)
        .into_iter()
        .filter(|row| row.status == ScheduledStatus::Queued)
        .collect();
    app.account_mut().schedule_sequence = 0;
    // The queue sits over a chat with its media loaded.
    super::show_photos(app, super::super::stock::LAUNCH, super::PHOTO_CAPTION);
    app.video.silence();
}

/// The typed line, the clock, In 15 minutes, Schedule, then the queue.
pub(super) fn script() -> Vec<Cue> {
    use Gesture::*;
    use Target::*;
    let mut cues = Vec::new();
    let mut add = |at, gesture| cues.push(Cue { at, gesture });
    let left = PointerButton::Primary;

    add(0.6, Move(Stop(Control::Composer)));
    add(1.0, Click(left));
    for (index, character) in BODY.chars().enumerate() {
        add(1.2 + index as f32 * 0.03, Text(character));
    }

    // Schedule from the clock beside Send.
    add(3.2, Move(Stop(Control::Schedule)));
    add(3.6, Click(left));
    add(4.2, Move(Label("In 15 minutes")));
    add(4.6, Click(left));
    add(5.2, Move(Label("Schedule")));
    add(5.6, Click(left));

    // The queue, from the chat's own menu.
    add(6.8, Move(Button("More")));
    add(7.2, Click(left));
    add(7.9, Move(Label("Scheduled messages")));
    add(8.3, Click(left));
    add(9.0, Move(Label("Close")));
    add(9.4, Click(left));

    // Back in the composer, ready for the next message.
    add(10.0, Move(Stop(Control::Composer)));
    add(10.4, Click(left));
    cues.sort_by(|a, b| a.at.total_cmp(&b.at));
    cues
}

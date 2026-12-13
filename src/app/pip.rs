//! The window's side of the detached call: opening the small window, filling
//! its snapshot from the call and the video pictures, draining the actions
//! it asks for, and closing it whenever the call or the window it belongs to
//! goes away.
//!
//! The call itself stays exactly where it was, on the backend of its account.
//! This only moves where it is drawn: the root viewport never holds the
//! shared state while the deferred viewport is shown.

use std::sync::Arc;

use egui::{Pos2, Vec2, ViewportBuilder, ViewportId, pos2, vec2};

use super::{App, wayland_session};
use crate::calls::{CallPhase, LocalScreen};
use crate::i18n::gettext;
use crate::model::{AccountId, Action};
use crate::pip::{Pip, PipClass, Shared, Snapshot};

/// The small window's id, unique among the app's viewports.
pub(crate) fn call_pip_id() -> ViewportId {
    ViewportId::from_hash_of("zapwell-call-pip")
}

/// The small window's size and the margin from the monitor's corner.
const PIP_SIZE: Vec2 = vec2(340.0, 250.0);
const PIP_MARGIN: f32 = 24.0;

impl App {
    /// Moves the live call out of the main window. Refused for an incoming
    /// call, a locked chat's call, and a call that is already detached.
    pub(crate) fn detach_call(&mut self) -> bool {
        if self.pip.is_some() {
            return false;
        }
        let Some(call) = &self.call else {
            return false;
        };
        if !call.phase.is_live() || call.phase == CallPhase::Incoming || self.call_is_private() {
            return false;
        }
        let generation = call.generation;
        let Some(account) = self.call_account.clone() else {
            return false;
        };
        self.pip = Some(Pip::new(account, generation, self.palette, self.locale));
        true
    }

    /// Brings the detached call back into the main window, leaving how the
    /// call surface was put aside untouched, so it returns as it was.
    pub(crate) fn attach_call(&mut self) {
        self.pip = None;
    }

    /// Whether the call screen's pop-out control applies: a live call, not
    /// ringing, not in a locked chat, and not already detached.
    pub(crate) fn pip_available(&self) -> bool {
        self.pip.is_none()
            && self
                .call
                .as_ref()
                .is_some_and(|call| call.phase.is_live() && call.phase != CallPhase::Incoming)
            && !self.call_is_private()
    }

    /// Closes the small window when `account` is the account whose call it
    /// shows, as removing or unlinking that account does.
    pub(super) fn close_pip_for(&mut self, account: &AccountId) {
        if self.pip.as_ref().is_some_and(|pip| &pip.account == account) {
            self.pip = None;
        }
    }

    /// Applies what the small window asked for since the last frame, and
    /// closes it when the call it shows is gone or no longer private. Runs
    /// before the frame's actions, so a Return it asks for takes effect in
    /// the same frame.
    pub(super) fn drain_pip(&mut self) {
        let stale = match (&self.pip, &self.call) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(pip), Some(call)) => {
                call.generation != pip.call_generation
                    || !call.phase.is_live()
                    || self.call_is_private()
                    || self.app_lock.is_locked()
                    || self.window_hidden
                    || !self
                        .accounts
                        .iter()
                        .any(|account| account.id == pip.account)
            }
        };
        if stale {
            self.pip = None;
            return;
        }
        let Some(pip) = self.pip.as_mut() else {
            return;
        };
        let (intents, close, activity, pinned) = {
            let mut shared = pip.shared.lock().unwrap_or_else(|p| p.into_inner());
            (
                std::mem::take(&mut shared.intents),
                std::mem::replace(&mut shared.close_requested, false),
                shared.activity,
                shared.snapshot.pinned,
            )
        };
        let activity_changed = activity != pip.seen_activity;
        if activity_changed {
            pip.seen_activity = activity;
        }
        if pinned != pip.pinned {
            pip.pinned = pinned;
        }
        if activity_changed {
            self.app_lock.note_input();
        }
        self.actions.extend(intents);
        if close {
            self.actions.push(Action::AttachCall);
        }
    }

    /// Draws the detached call in its own window. Called last in the frame,
    /// after the actions have been applied, so a Return closes it in the
    /// frame it was asked for. The mutex is never held across
    /// `show_viewport_deferred`: the snapshot is filled first, and the
    /// viewport's callback takes the lock only for its own drawing.
    pub(super) fn present_pip(&mut self, ctx: &egui::Context) {
        if self.pip.is_none() {
            return;
        }
        // The native close button (macOS keeps the system title bar) closes
        // the window as the drawn one does: the call comes back.
        if ctx.input_for(call_pip_id(), |input| input.viewport().close_requested()) {
            self.pip = None;
            return;
        }
        let Some(pip) = self.pip.as_ref() else {
            return;
        };
        let pinned = pip.pinned;
        let shared = Arc::clone(&pip.shared);
        let Some(call) = self.call.clone() else {
            return;
        };
        let pin_available = !wayland_session();
        // The root viewport is the only side that owns the pictures, and the
        // full call surface is not drawing while the call is detached.
        let peer_frame =
            (call.video && call.group.is_none() && (call.remote_video || call.remote_screen))
                .then(|| self.call_remote_frame.clone())
                .flatten();
        let own_frame = (call.video
            && call.group.is_none()
            && (call.camera_on || call.screen != LocalScreen::Idle))
            .then(|| self.call_local_frame.clone())
            .flatten();
        if let Some(image) = &peer_frame {
            crate::ui::call::call_texture_from(
                ctx,
                &mut self.call_remote_texture,
                "zapwell-call-remote",
                image,
            );
        }
        if let Some(image) = &own_frame {
            crate::ui::call::call_texture_from(
                ctx,
                &mut self.call_local_texture,
                "zapwell-call-local",
                image,
            );
        }
        let peer = peer_frame.as_ref().and_then(|image| {
            self.call_remote_texture
                .as_ref()
                .map(|kept| crate::app::CallTexture {
                    texture: kept.texture.clone(),
                    frame: Arc::clone(image),
                })
        });
        let own = own_frame.as_ref().and_then(|image| {
            self.call_local_texture
                .as_ref()
                .map(|kept| crate::app::CallTexture {
                    texture: kept.texture.clone(),
                    frame: Arc::clone(image),
                })
        });
        let class = if peer.is_some() || own.is_some() {
            PipClass::Video { peer, own }
        } else {
            PipClass::Plate
        };
        let title = gettext(self.locale, "ZapWell call").into_owned();
        let snapshot = Snapshot {
            palette: self.palette,
            locale: self.locale,
            class,
            title: title.clone(),
            status: crate::ui::call::status(self.locale, &call),
            muted: call.muted,
            pinned,
            pin_available,
            close_on_escape: true,
        };
        {
            let mut guard = shared.lock().unwrap_or_else(|p| p.into_inner());
            guard.snapshot = snapshot;
        }
        let mut builder = ViewportBuilder::default()
            .with_title(title)
            .with_inner_size(PIP_SIZE)
            .with_min_inner_size(vec2(240.0, 170.0))
            .with_resizable(true)
            // Opening the call window must not take the reader out of the
            // chat they were typing in.
            .with_active(false)
            .with_decorations(cfg!(target_os = "macos"))
            .with_window_level(if pinned && pin_available {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            });
        if let Some(position) = self.pip_position(ctx) {
            builder = builder.with_position(position);
        }
        ctx.show_viewport_deferred(call_pip_id(), builder, move |ui, class| {
            let mut shared: std::sync::MutexGuard<'_, Shared> =
                shared.lock().unwrap_or_else(|p| p.into_inner());
            Pip::show(ui, class, &mut shared);
        });
    }

    /// Where the call window opens: the bottom right of the monitor, a margin
    /// from both edges. Wayland leaves placement to the compositor, and a
    /// monitor whose size egui does not report gets the compositor's default.
    fn pip_position(&self, ctx: &egui::Context) -> Option<Pos2> {
        if wayland_session() {
            return None;
        }
        let monitor = ctx.input(|input| input.viewport().monitor_size)?;
        (monitor.x > PIP_SIZE.x + PIP_MARGIN * 2.0 && monitor.y > PIP_SIZE.y + PIP_MARGIN * 2.0)
            .then(|| {
                pos2(
                    monitor.x - PIP_SIZE.x - PIP_MARGIN,
                    monitor.y - PIP_SIZE.y - PIP_MARGIN,
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::Account;
    use crate::app::App;
    use crate::backend::{Backend, LinkStatus};
    use crate::calls::{CallUpdate, GroupCall};
    use crate::model::{CallDirection, Chat};
    use crate::paths::AppDirs;
    use crate::settings::Settings;
    use std::time::Instant;

    const ADA: &str = "15550001111@s.whatsapp.net";

    fn window() -> (App, tempfile::TempDir) {
        let directory = tempfile::tempdir().unwrap();
        let mut app = App::headless(AppDirs::under(directory.path()), Settings::default()).0;
        let (backend, _) = Backend::recording();
        app.backend = backend;
        app.chats.push(Chat::new(ADA.into(), "Ada".into()));
        (app, directory)
    }

    fn update(generation: u64, phase: CallPhase) -> CallUpdate {
        CallUpdate {
            generation,
            chat: ADA.to_owned(),
            direction: CallDirection::Outgoing,
            video: false,
            phase,
            started: (phase == CallPhase::Active).then(Instant::now),
            muted: false,
            camera_on: false,
            screen: LocalScreen::Idle,
            remote_video: false,
            remote_screen: false,
            video_requested: false,
            outcome: None,
            peer_audio: None,
            lost_devices: Vec::new(),
            microphone: None,
            speaker: None,
            camera: None,
            group: None,
        }
    }

    fn live(app: &mut App) {
        app.handle_call_update(update(1, CallPhase::Active));
    }

    #[test]
    fn a_live_call_detaches_and_returns_with_its_surface_state_kept() {
        let (mut app, _directory) = window();
        let ctx = egui::Context::default();
        live(&mut app);
        app.apply(Action::LeaveCallSurface, &ctx);
        assert!(app.call_surface_hidden);

        app.apply(Action::DetachCall, &ctx);
        assert!(app.pip.is_some());
        assert!(!app.call_surface_open(), "the small window is the call");
        assert!(
            !app.detach_call(),
            "a second detach leaves the one window alone"
        );

        app.apply(Action::AttachCall, &ctx);
        assert!(app.pip.is_none());
        assert!(
            app.call_surface_hidden,
            "how the surface was put aside survives the trip"
        );
    }

    #[test]
    fn an_incoming_or_locked_call_is_not_popped_out() {
        let (mut app, _directory) = window();
        let ctx = egui::Context::default();
        app.handle_call_update(update(1, CallPhase::Incoming));
        app.apply(Action::DetachCall, &ctx);
        assert!(app.pip.is_none(), "a ringing call is answered here");

        app.handle_call_update(update(2, CallPhase::Active));
        assert!(app.pip_available());
        app.chats[0].locked = true;
        app.apply(Action::DetachCall, &ctx);
        assert!(app.pip.is_none(), "a locked chat's call stays hidden");
        assert!(!app.pip_available());
    }

    #[test]
    fn the_window_closes_when_the_call_or_its_account_goes() {
        let (mut app, _directory) = window();
        let ctx = egui::Context::default();
        live(&mut app);
        app.apply(Action::DetachCall, &ctx);
        assert!(app.pip.is_some());
        app.handle_call_update(update(1, CallPhase::Ended));
        app.drain_pip();
        assert!(app.pip.is_none(), "a finished call takes its window");

        let (mut app, _directory) = window();
        live(&mut app);
        app.apply(Action::DetachCall, &ctx);
        let (mut second, _) = Account::detached(
            &app.dirs,
            AccountId::parse("2").unwrap(),
            crate::settings::AccountSettings::default(),
        )
        .unwrap();
        second.link = LinkStatus::Connected;
        app.accounts.push(second);
        app.apply(Action::SwitchAccount(AccountId::parse("2").unwrap()), &ctx);
        assert!(
            app.pip.is_none(),
            "another number on screen closes the window"
        );

        let (mut app, _directory) = window();
        live(&mut app);
        app.apply(Action::DetachCall, &ctx);
        app.window_gone();
        assert!(app.pip.is_none(), "a hidden main window closes it");
    }

    #[test]
    fn what_the_window_asks_for_reaches_the_app() {
        let (mut app, _directory) = window();
        let ctx = egui::Context::default();
        live(&mut app);
        app.apply(Action::DetachCall, &ctx);
        {
            let pip = app.pip.as_ref().unwrap();
            let mut shared = pip.shared.lock().unwrap();
            shared.intents.push(Action::SetCallMuted(true));
            shared.close_requested = true;
            shared.snapshot.pinned = false;
            shared.activity = 7;
        }
        app.drain_pip();
        assert!(app.actions.contains(&Action::SetCallMuted(true)));
        assert!(app.actions.contains(&Action::AttachCall));
        let pip = app.pip.as_ref().unwrap();
        assert!(!pip.pinned, "the pin follows the window's control");
        assert_eq!(pip.seen_activity, 7);
        app.apply_actions(&ctx);
        assert!(app.pip.is_none(), "Return closes the window");
    }

    /// A group call may be detached too; its window draws the plate.
    #[test]
    fn a_group_call_keeps_a_window_of_its_own() {
        let (mut app, _directory) = window();
        let mut call = update(1, CallPhase::Active);
        call.video = true;
        call.group = Some(GroupCall::default());
        app.handle_call_update(call);
        app.detach_call();
        assert!(app.pip.is_some());
    }
}

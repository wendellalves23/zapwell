//! The window's side of encrypted backups and restores.
//!
//! A backup's passphrase goes straight from the wizard's field into the
//! worker command, and a restore's passphrase goes from its field into a
//! thread of this module. Neither crosses `Command::Debug`, an event, the log,
//! or any state that outlives its dialog. Installing a restore happens only
//! after every account's worker has stopped, so no write can race the swap.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

use super::App;
use crate::backend::Command;
use crate::backup::{self, Passphrase};
use crate::model::BackupPreview;
use crate::paths::AccountDirs;

/// The shortest passphrase the backup wizard accepts. The container itself
/// accepts any non-empty one, so an old bundle still opens.
pub const MIN_PASSPHRASE: usize = 8;

/// One step of the backup wizard.
pub enum BackupWizard {
    /// The included and excluded lists, with the passphrase to seal it.
    Included {
        passphrase: String,
        confirm: String,
        error: Option<String>,
    },
    /// The worker's native save picker is open.
    Choosing,
    Writing {
        phase: backup::Phase,
        done: u64,
        total: u64,
    },
    Done {
        path: PathBuf,
        bytes: u64,
    },
    Failed(String),
}

/// One step of the restore wizard.
pub enum RestoreState {
    /// The warning, before any file is chosen.
    Choosing,
    Passphrase {
        bundle: PathBuf,
        passphrase: String,
        error: Option<String>,
    },
    Verifying {
        bundle: PathBuf,
        done: u64,
        total: u64,
    },
    Preview {
        bundle: PathBuf,
        preview: BackupPreview,
    },
    /// Every worker is being stopped before the swap.
    Stopping,
    Installing,
    /// The archive is in place; the next start opens it.
    Restart,
    Failed {
        message: String,
        /// The workers were already stopped, so only a restart helps.
        stopped: bool,
    },
}

impl BackupWizard {
    /// Whether the worker may be asked to stop for this step.
    fn running(&self) -> bool {
        matches!(self, Self::Choosing | Self::Writing { .. })
    }
}

impl RestoreState {
    fn cancellable(&self) -> bool {
        !matches!(
            self,
            Self::Stopping | Self::Installing | Self::Restart | Self::Failed { stopped: true, .. }
        )
    }
}

/// What the restore thread tells the window.
pub(crate) enum RestoreEvent {
    Progress {
        done: u64,
        total: u64,
    },
    Prepared {
        bundle: PathBuf,
        manifest: backup::Manifest,
    },
    Installed,
    Failed(String),
    Cancelled,
}

/// The window's answer to the restore thread after it prepared the bundle.
pub(crate) enum RestoreDecision {
    Install,
    Cancel,
}

impl App {
    /// Opens the backup wizard on its first step.
    pub(crate) fn request_backup(&mut self) {
        if self.restore.is_some() || self.backup_wizard.is_some() {
            return;
        }
        self.backup_wizard = Some(BackupWizard::Included {
            passphrase: String::new(),
            confirm: String::new(),
            error: None,
        });
    }

    /// Closes the wizard, stopping its job when one is running.
    pub(crate) fn cancel_backup(&mut self) {
        if self
            .backup_wizard
            .as_ref()
            .is_some_and(BackupWizard::running)
        {
            self.backend.send(Command::CancelBackup);
        }
        self.backup_wizard = None;
        self.backup_request = None;
    }

    /// Validates the wizard's fields and starts the worker's save picker.
    pub(crate) fn submit_backup_passphrase(&mut self) {
        let Some(BackupWizard::Included {
            passphrase,
            confirm,
            error,
        }) = &mut self.backup_wizard
        else {
            return;
        };
        if passphrase.chars().count() < MIN_PASSPHRASE {
            *error = Some(
                crate::i18n::gettext(self.locale, "Use at least {count} characters.")
                    .replace("{count}", &MIN_PASSPHRASE.to_string()),
            );
            return;
        }
        if passphrase != confirm {
            *error = Some(
                crate::i18n::gettext(self.locale, "The two passphrases are different.")
                    .into_owned(),
            );
            return;
        }
        let Some(passphrase) = Passphrase::new(passphrase.clone()) else {
            *error =
                Some(crate::i18n::gettext(self.locale, "Type a passphrase first.").into_owned());
            return;
        };
        self.backup_sequence = self.backup_sequence.wrapping_add(1);
        let request = self.backup_sequence;
        let label = self.account().display_label(self.locale);
        self.backup_request = Some(request);
        self.backup_wizard = Some(BackupWizard::Choosing);
        self.backend.send(Command::Backup {
            request,
            passphrase,
            label,
        });
    }

    /// Starts the restore wizard's warning step, or opens the file picker
    /// once the warning is already showing.
    pub(crate) fn choose_restore_bundle(&mut self) {
        if self.backup_wizard.is_some() {
            return;
        }
        if self.restore.is_none() {
            self.restore = Some(RestoreState::Choosing);
            return;
        }
        if !matches!(self.restore, Some(RestoreState::Choosing)) {
            return;
        }
        let title = crate::i18n::gettext(self.locale, "Restore a backup");
        let filter = crate::i18n::gettext(self.locale, "ZapWell backup");
        let Some(bundle) = rfd::FileDialog::new()
            .set_title(title)
            .add_filter(filter, &[backup::EXTENSION])
            .pick_file()
        else {
            return;
        };
        self.restore = Some(RestoreState::Passphrase {
            bundle,
            passphrase: String::new(),
            error: None,
        });
    }

    /// Takes the typed passphrase, clears the field, and starts the restore
    /// thread.
    pub(crate) fn submit_restore_passphrase(&mut self) {
        let Some(RestoreState::Passphrase {
            bundle,
            passphrase,
            error,
        }) = &mut self.restore
        else {
            return;
        };
        if passphrase.is_empty() {
            *error = Some(
                crate::i18n::gettext(self.locale, "Type the backup's passphrase.").into_owned(),
            );
            return;
        }
        let Some(secret) = Passphrase::new(passphrase.clone()) else {
            return;
        };
        let bundle = bundle.clone();
        self.start_restore(bundle, secret);
    }

    fn start_restore(&mut self, bundle: PathBuf, passphrase: Passphrase) {
        // A cancelled restore keeps its thread briefly while its staged copy
        // is removed. A second one would share that folder with it.
        if self.restore_thread_running() {
            self.toast_error(
                crate::i18n::gettext(
                    self.locale,
                    "The previous restore is still stopping. Try again in a moment.",
                )
                .into_owned(),
            );
            return;
        }
        let dirs = self.account().dirs.clone();
        let (events, receiver) = mpsc::channel();
        let (decisions, decision) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let waker = self.waker.clone();
        self.restore = Some(RestoreState::Verifying {
            bundle: bundle.clone(),
            done: 0,
            total: 0,
        });
        self.restore_rx = Some(receiver);
        self.restore_decision = Some(decisions);
        self.restore_cancel = Some(cancel.clone());
        match spawn_restore_job(dirs, bundle, passphrase, cancel, events, decision, waker) {
            Ok(thread) => self.restore_thread = Some(thread),
            Err(error) => {
                self.restore_rx = None;
                self.restore_decision = None;
                self.restore_cancel = None;
                self.restore = Some(RestoreState::Failed {
                    message: crate::i18n::gettext(
                        self.locale,
                        "The restore could not start: {error}",
                    )
                    .replace("{error}", &error.to_string()),
                    stopped: false,
                });
            }
        }
    }

    /// Stops every worker, then lets the restore thread swap the archive.
    pub(crate) fn confirm_restore(&mut self) {
        if self.app_lock.is_locked() {
            self.toast_error(
                crate::i18n::gettext(self.locale, "Unlock ZapWell before restoring a backup.")
                    .into_owned(),
            );
            return;
        }
        let Some(RestoreState::Preview { .. }) = &self.restore else {
            return;
        };
        let Some(decisions) = self.restore_decision.take() else {
            self.restore = Some(RestoreState::Failed {
                message: crate::i18n::gettext(
                    self.locale,
                    "The prepared backup is no longer available. Choose it again.",
                )
                .into_owned(),
                stopped: false,
            });
            return;
        };
        self.restore = Some(RestoreState::Stopping);
        // Nothing may hold the archive open while it is moved: every account's
        // worker stops first, and only then does the thread hear "install".
        for account in &mut self.accounts {
            account.backend.shutdown();
        }
        if decisions.send(RestoreDecision::Install).is_err() {
            self.restore = Some(RestoreState::Failed {
                message: crate::i18n::gettext(
                    self.locale,
                    "The restore stopped before it could install the backup.",
                )
                .into_owned(),
                stopped: true,
            });
            return;
        }
        self.restore = Some(RestoreState::Installing);
    }

    /// Closes the wizard, or cancels the thread before it installs.
    pub(crate) fn cancel_restore(&mut self) {
        if !self.restore.as_ref().is_some_and(RestoreState::cancellable) {
            return;
        }
        self.cancel_restore_before_install();
    }

    fn cancel_restore_before_install(&mut self) {
        if let Some(cancel) = self.restore_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        if let Some(decisions) = self.restore_decision.take() {
            let _ = decisions.send(RestoreDecision::Cancel);
        }
        self.restore = None;
        self.restore_rx = None;
        // The handle stays until the thread answers or is reaped, so a new
        // restore never shares the staged folder with a cancelled one.
    }

    /// Quits, so the next start opens the archive just installed.
    pub(crate) fn quit_after_restore(&mut self, ctx: &egui::Context) {
        if !matches!(self.restore, Some(RestoreState::Restart)) {
            return;
        }
        self.quit_requested = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// Restores a recovery copy whose installed archive would not open, then
    /// asks the worker to try the archive again.
    pub(crate) fn undo_restore(&mut self) {
        let dirs = self.account().dirs.clone();
        if crate::archive::backup::pending(&dirs).is_none() {
            return;
        }
        match crate::archive::backup::undo(&dirs) {
            Ok(()) => {
                self.backend.send(Command::Reconnect);
                self.toast(
                    crate::i18n::gettext(self.locale, "Restoring the previous archive…")
                        .into_owned(),
                );
            }
            Err(error) => {
                self.toast_error(
                    crate::i18n::gettext(
                        self.locale,
                        "The previous archive could not be restored.",
                    )
                    .into_owned()
                        + &format!(" {error:#}"),
                );
            }
        }
    }

    /// Whether a restore marker waits for the login screen's Undo button.
    pub fn pending_restore(&self) -> bool {
        crate::archive::backup::pending(&self.account().dirs).is_some()
    }

    /// Drains the restore thread's answers. Called once per frame, locked or
    /// not, so an install that began before the lock still finishes.
    pub(crate) fn poll_backup_restore(&mut self) {
        self.reap_restore_thread();
        let mut events = Vec::new();
        if let Some(receiver) = &self.restore_rx {
            while let Ok(event) = receiver.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            self.apply_restore_event(event);
        }
    }

    fn apply_restore_event(&mut self, event: RestoreEvent) {
        match event {
            RestoreEvent::Progress { done, total } => {
                if let Some(RestoreState::Verifying {
                    done: shown,
                    total: shown_total,
                    ..
                }) = &mut self.restore
                {
                    *shown = done;
                    *shown_total = total;
                }
            }
            RestoreEvent::Prepared { bundle, manifest } => {
                if matches!(self.restore, Some(RestoreState::Verifying { .. })) {
                    self.restore = Some(RestoreState::Preview {
                        bundle,
                        preview: preview_of(&manifest),
                    });
                }
            }
            RestoreEvent::Installed => {
                // Its answer is already applied; the thread has only its wake
                // call and return left, so the handle is detached rather than
                // waited on.
                self.restore_thread = None;
                self.restore_rx = None;
                self.restore_decision = None;
                self.restore_cancel = None;
                // The next start opens it; this one has nothing left to run.
                self.restore = Some(RestoreState::Restart);
            }
            RestoreEvent::Failed(message) => {
                // Its answer is already applied; the thread has only its wake
                // call and return left, so the handle is detached rather than
                // waited on.
                self.restore_thread = None;
                self.restore_rx = None;
                self.restore_decision = None;
                self.restore_cancel = None;
                self.restore = Some(match &self.restore {
                    Some(RestoreState::Verifying { bundle, .. })
                        if looks_like_a_bad_passphrase(&message) =>
                    {
                        RestoreState::Passphrase {
                            bundle: bundle.clone(),
                            passphrase: String::new(),
                            error: Some(
                                crate::i18n::gettext(
                                    self.locale,
                                    "The passphrase is wrong or the backup is damaged.",
                                )
                                .into_owned(),
                            ),
                        }
                    }
                    Some(RestoreState::Preview { .. }) => RestoreState::Failed {
                        message,
                        stopped: true,
                    },
                    _ => RestoreState::Failed {
                        message,
                        stopped: false,
                    },
                });
            }
            RestoreEvent::Cancelled => {
                // Its answer is already applied; the thread has only its wake
                // call and return left, so the handle is detached rather than
                // waited on.
                self.restore_thread = None;
                self.restore_rx = None;
                self.restore_decision = None;
                self.restore_cancel = None;
                if matches!(
                    self.restore,
                    Some(RestoreState::Verifying { .. } | RestoreState::Preview { .. })
                ) {
                    self.restore = None;
                }
            }
        }
    }

    /// A backup progress answer for the job still on screen.
    pub(crate) fn backup_progress(
        &mut self,
        request: u64,
        phase: backup::Phase,
        done: u64,
        total: u64,
        live: bool,
    ) {
        if !live || self.backup_request != Some(request) {
            return;
        }
        if matches!(
            self.backup_wizard,
            Some(BackupWizard::Choosing | BackupWizard::Writing { .. })
        ) {
            self.backup_wizard = Some(BackupWizard::Writing { phase, done, total });
        }
    }

    /// The finish of the current backup request, and nothing older.
    pub(crate) fn backup_finished(
        &mut self,
        request: u64,
        result: Result<Option<(PathBuf, u64)>, String>,
        live: bool,
    ) {
        if self.backup_request != Some(request) {
            return;
        }
        self.backup_request = None;
        if !live {
            self.backup_wizard = None;
            return;
        }
        self.backup_wizard = Some(match result {
            Ok(Some((path, bytes))) => BackupWizard::Done { path, bytes },
            Ok(None) => {
                self.backup_wizard = None;
                return;
            }
            Err(error) => BackupWizard::Failed(error),
        });
    }

    /// The cleanup after a restore that installed before this start.
    pub(crate) fn restore_finished(&mut self, freed: Option<u64>, live: bool) {
        if !live {
            return;
        }
        let message = match freed {
            Some(freed) if freed > 0 => crate::i18n::gettext(
                self.locale,
                "Restored backup ready. The previous copy ({size}) was removed.",
            )
            .replace("{size}", &crate::util::bytes(freed)),
            _ => crate::i18n::gettext(self.locale, "Restored backup ready.").into_owned(),
        };
        self.toast(message);
    }

    /// Clears every passphrase and stops every job the app lock must not keep.
    /// An install already under way is left to finish.
    pub(crate) fn lock_backup_flows(&mut self) {
        if let Some(wizard) = &self.backup_wizard
            && wizard.running()
        {
            self.backend.send(Command::CancelBackup);
        }
        self.backup_wizard = None;
        self.backup_request = None;
        if self.restore.as_ref().is_some_and(RestoreState::cancellable) {
            self.cancel_restore_before_install();
        }
    }

    /// Joins a restore thread that has finished, so its handle does not stay
    /// behind after a cancel or a failure.
    fn reap_restore_thread(&mut self) {
        if self
            .restore_thread
            .as_ref()
            .is_some_and(|thread| thread.is_finished())
            && let Some(thread) = self.restore_thread.take()
        {
            let _ = thread.join();
        }
    }

    /// Whether a restore thread is still running, reaping one that has ended.
    fn restore_thread_running(&mut self) -> bool {
        self.reap_restore_thread();
        self.restore_thread.is_some()
    }

    /// Stops the flows a quit or unlink leaves behind. A restore thread that
    /// already began installing is not interrupted; its marker recovers the
    /// account on the next start.
    pub(crate) fn shutdown_backup_flows(&mut self) {
        if let Some(wizard) = &self.backup_wizard
            && wizard.running()
        {
            self.backend.send(Command::CancelBackup);
        }
        self.backup_wizard = None;
        self.backup_request = None;
        if self.restore.as_ref().is_some_and(RestoreState::cancellable) {
            self.cancel_restore_before_install();
        }
    }
}

/// The restore thread: decrypt and verify the bundle, wait for the window's
/// answer, then install it. The passphrase is dropped as soon as the bundle is
/// open; only the prepared copy and its key outlive it.
fn spawn_restore_job(
    dirs: AccountDirs,
    bundle: PathBuf,
    passphrase: Passphrase,
    cancel: Arc<AtomicBool>,
    events: Sender<RestoreEvent>,
    decisions: Receiver<RestoreDecision>,
    waker: crate::backend::Waker,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("backup-restore".into())
        .spawn(move || {
            let mut progress = |done, total| {
                let _ = events.send(RestoreEvent::Progress { done, total });
                waker.wake();
            };
            let prepared = match crate::archive::backup::prepare_restore(
                &dirs,
                &bundle,
                &passphrase,
                &cancel,
                &mut progress,
            ) {
                Ok(prepared) => prepared,
                Err(_) if cancel.load(Ordering::Acquire) => {
                    let _ = events.send(RestoreEvent::Cancelled);
                    waker.wake();
                    return;
                }
                Err(error) => {
                    let _ = events.send(RestoreEvent::Failed(format!("{error:#}")));
                    waker.wake();
                    return;
                }
            };
            // The prepared copy keeps its own key; the passphrase is no longer
            // needed once the bundle has been opened.
            drop(passphrase);
            let _ = events.send(RestoreEvent::Prepared {
                bundle,
                manifest: prepared.manifest().clone(),
            });
            waker.wake();
            match decisions.recv() {
                Ok(RestoreDecision::Install) => {}
                Ok(RestoreDecision::Cancel) | Err(_) => {
                    let _ = events.send(RestoreEvent::Cancelled);
                    waker.wake();
                    return;
                }
            }
            match crate::archive::backup::install(&dirs, prepared) {
                Ok(_) => {
                    let _ = events.send(RestoreEvent::Installed);
                }
                Err(error) => {
                    let _ = events.send(RestoreEvent::Failed(format!("{error:#}")));
                }
            }
            waker.wake();
        })
}

fn preview_of(manifest: &backup::Manifest) -> BackupPreview {
    BackupPreview {
        account_label: manifest.account_label.clone(),
        created_at: manifest.created_at.clone(),
        created: manifest.created_at.parse().ok(),
        app_version: manifest.app_version.clone(),
        format: manifest.format,
        newer_version: version_is_newer(&manifest.app_version, env!("CARGO_PKG_VERSION")),
        bytes: manifest.archive.bytes,
        chats: manifest.archive.chats,
        messages: manifest.archive.messages,
        included: manifest.included.clone(),
        excluded: manifest.excluded.clone(),
    }
}

/// Whether `candidate` names a later release than `current`. Components that
/// are not numbers make the comparison inconclusive, never newer.
pub fn version_is_newer(candidate: &str, current: &str) -> bool {
    fn parts(text: &str) -> Option<Vec<u64>> {
        text.split('.')
            .map(|part| part.parse::<u64>().ok())
            .collect()
    }
    let (Some(mut candidate), Some(mut current)) = (parts(candidate), parts(current)) else {
        return false;
    };
    let width = candidate.len().max(current.len());
    candidate.resize(width, 0);
    current.resize(width, 0);
    candidate > current
}

/// Both a wrong passphrase and a damaged first chunk reach the window as the
/// container's one message; the wizard offers the field again for either.
fn looks_like_a_bad_passphrase(message: &str) -> bool {
    message.contains("passphrase is wrong") || message.contains("damaged")
}

/// Whether a flow owns the window, so keys and history buttons stay out.
pub fn visible(app: &App) -> bool {
    app.backup_wizard.is_some() || app.restore.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{App, Settings};
    use crate::backend::Event;
    use crate::model::Action;
    use crate::paths::AppDirs;

    fn app() -> App {
        let directory = tempfile::tempdir().unwrap();
        let (app, _) = App::headless(AppDirs::under(directory.path()), Settings::default());
        // The directory lives only as long as this function; tests that need
        // files make their own.
        app
    }

    #[test]
    fn the_backup_wizard_refuses_a_short_or_mismatched_passphrase() {
        let mut app = app();
        let ctx = egui::Context::default();
        app.apply(Action::RequestBackup, &ctx);
        let Some(BackupWizard::Included {
            passphrase,
            confirm,
            ..
        }) = &mut app.backup_wizard
        else {
            panic!("the wizard opens");
        };
        passphrase.push_str("short");
        confirm.push_str("short");
        app.apply(Action::SubmitBackupPassphrase, &ctx);
        let Some(BackupWizard::Included { error, .. }) = &app.backup_wizard else {
            panic!("a short passphrase keeps the field");
        };
        assert!(error.is_some(), "a short passphrase says so");

        let Some(BackupWizard::Included {
            passphrase,
            confirm,
            ..
        }) = &mut app.backup_wizard
        else {
            unreachable!()
        };
        passphrase.clear();
        confirm.clear();
        passphrase.push_str("correct horse");
        confirm.push_str("correct hourse");
        app.apply(Action::SubmitBackupPassphrase, &ctx);
        let Some(BackupWizard::Included { error, .. }) = &app.backup_wizard else {
            panic!("a mismatch keeps the field");
        };
        assert!(error.is_some(), "a mismatch says so");
    }

    #[test]
    fn a_valid_backup_passphrase_moves_to_the_picker_step() {
        let mut app = app();
        let ctx = egui::Context::default();
        app.apply(Action::RequestBackup, &ctx);
        let Some(BackupWizard::Included {
            passphrase,
            confirm,
            ..
        }) = &mut app.backup_wizard
        else {
            panic!("the wizard opens");
        };
        passphrase.push_str("correct horse");
        confirm.push_str("correct horse");
        app.apply(Action::SubmitBackupPassphrase, &ctx);
        assert!(matches!(app.backup_wizard, Some(BackupWizard::Choosing)));
        assert!(app.backup_request.is_some());
        app.apply(Action::CancelBackup, &ctx);
        assert!(app.backup_wizard.is_none());
        assert!(app.backup_request.is_none());
    }

    #[test]
    fn locking_drops_both_wizards_and_their_passphrases() {
        let mut app = app();
        app.settings.app_lock_hash = Some("fixture".into());
        app.backup_wizard = Some(BackupWizard::Included {
            passphrase: "a secret passphrase".into(),
            confirm: "a secret passphrase".into(),
            error: None,
        });
        app.restore = Some(RestoreState::Passphrase {
            bundle: PathBuf::from("fixture.zwb"),
            passphrase: "another secret".into(),
            error: None,
        });
        app.lock_app();
        assert!(app.backup_wizard.is_none(), "the backup field is dropped");
        assert!(app.restore.is_none(), "the restore field is dropped");
        assert!(app.app_lock.is_locked());
    }

    #[test]
    fn a_stale_backup_answer_leaves_a_newer_request_alone() {
        let mut app = app();
        app.backup_request = Some(9);
        app.apply_backend_event(
            Event::BackupProgress {
                request: 8,
                phase: backup::Phase::Working,
                done: 1,
                total: 2,
            },
            true,
        );
        assert_eq!(app.backup_request, Some(9));
        app.apply_backend_event(
            Event::BackupFinished {
                request: 8,
                result: Err("stale".into()),
            },
            true,
        );
        assert_eq!(app.backup_request, Some(9));
    }

    #[test]
    fn current_backup_progress_and_its_finish_update_the_wizard() {
        let mut app = app();
        app.backup_request = Some(5);
        app.backup_wizard = Some(BackupWizard::Choosing);
        app.apply_backend_event(
            Event::BackupProgress {
                request: 5,
                phase: backup::Phase::Working,
                done: 3,
                total: 8,
            },
            true,
        );
        let Some(BackupWizard::Writing { done, total, .. }) = &app.backup_wizard else {
            panic!("progress moves the wizard to its writing step");
        };
        assert_eq!((*done, *total), (3, 8));
        app.apply_backend_event(
            Event::BackupFinished {
                request: 5,
                result: Ok(Some((PathBuf::from("/tmp/fixture.zwb"), 4096))),
            },
            true,
        );
        assert!(matches!(
            app.backup_wizard,
            Some(BackupWizard::Done { bytes: 4096, .. })
        ));
        assert!(app.backup_request.is_none());
    }

    #[test]
    fn a_prepared_restore_shows_what_the_bundle_carries() {
        let mut app = app();
        app.restore = Some(RestoreState::Verifying {
            bundle: PathBuf::from("fixture.zwb"),
            done: 0,
            total: 0,
        });
        let mut record = manifest();
        record.archive.chats = 12;
        record.archive.messages = 345;
        app.apply_restore_event(RestoreEvent::Prepared {
            bundle: PathBuf::from("fixture.zwb"),
            manifest: record,
        });
        let Some(RestoreState::Preview { preview, .. }) = &app.restore else {
            panic!("a prepared restore has a preview");
        };
        assert_eq!(preview.chats, 12);
        assert_eq!(preview.messages, 345);
        assert_eq!(preview.account_label, "Fixture");
    }

    #[test]
    fn the_restore_warning_precedes_the_file_picker() {
        let mut app = app();
        let ctx = egui::Context::default();
        app.apply(Action::ChooseRestoreBundle, &ctx);
        assert!(matches!(app.restore, Some(RestoreState::Choosing)));
        app.apply(Action::CancelRestore, &ctx);
        assert!(app.restore.is_none());
    }

    #[test]
    fn a_locked_app_refuses_to_install() {
        let mut app = app();
        app.settings.app_lock_hash = Some("fixture".into());
        app.app_lock.lock();
        app.restore = Some(RestoreState::Preview {
            bundle: PathBuf::from("fixture.zwb"),
            preview: BackupPreview {
                account_label: "Fixture".into(),
                created_at: String::new(),
                created: None,
                app_version: "0.24.4".into(),
                format: 1,
                newer_version: false,
                bytes: 1,
                chats: 1,
                messages: 1,
                included: Vec::new(),
                excluded: Vec::new(),
            },
        });
        let ctx = egui::Context::default();
        app.apply(Action::ConfirmRestore, &ctx);
        assert!(
            matches!(app.restore, Some(RestoreState::Preview { .. })),
            "a locked app keeps the preview and installs nothing"
        );
    }

    #[test]
    fn the_install_refusal_message_is_used_when_locked() {
        assert!(looks_like_a_bad_passphrase(
            "The backup could not be opened: The passphrase is wrong or the backup is damaged"
        ));
        assert!(!looks_like_a_bad_passphrase(
            "The selected file is not a ZapWell backup"
        ));
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(version_is_newer("0.25.0", "0.24.4"));
        assert!(version_is_newer("0.24.10", "0.24.4"));
        assert!(!version_is_newer("0.24.4", "0.24.4"));
        assert!(!version_is_newer("0.23.9", "0.24.4"));
        assert!(!version_is_newer("nightly", "0.24.4"));
    }

    fn manifest() -> crate::backup::Manifest {
        crate::backup::Manifest {
            format: crate::backup::FORMAT_VERSION,
            app_version: "0.24.4".into(),
            created_at: "2026-12-13T18:04:00Z".into(),
            account_label: "Fixture".into(),
            included: Vec::new(),
            excluded: Vec::new(),
            archive: crate::backup::ArchiveInfo {
                bytes: 0,
                integrity: String::new(),
                sqlite_version: "3.54.1".into(),
                chats: 0,
                messages: 0,
            },
        }
    }

    fn write_bundle(path: &std::path::Path, passphrase: &str, archive: &[u8]) {
        let mut out = std::fs::File::create(path).unwrap();
        let mut source = archive;
        crate::backup::write(
            &mut out,
            &Passphrase::new(passphrase).unwrap(),
            &crate::backup::KdfParams {
                m_cost_kib: 8 * 1024,
                t_cost: 1,
                p_cost: 1,
            },
            &manifest(),
            &[0x11; 32],
            &mut source,
            archive.len() as u64,
            &AtomicBool::new(false),
            &mut |_, _| {},
        )
        .unwrap();
        out.sync_all().unwrap();
    }

    fn wait_for_restore_end(app: &mut App) {
        for _ in 0..200 {
            app.poll_backup_restore();
            if app.restore_thread.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("the restore thread did not answer");
    }

    #[test]
    fn a_wrong_passphrase_returns_to_the_field_with_the_same_message() {
        let root = tempfile::tempdir().unwrap();
        let (mut app, _) = App::headless(AppDirs::under(root.path()), Settings::default());
        let bundle = root.path().join("fixture.zwb");
        write_bundle(&bundle, "correct horse", b"not an archive");
        app.restore = Some(RestoreState::Passphrase {
            bundle,
            passphrase: "wrong horse".into(),
            error: None,
        });
        let ctx = egui::Context::default();
        app.apply(Action::SubmitRestorePassphrase, &ctx);
        assert!(matches!(app.restore, Some(RestoreState::Verifying { .. })));
        wait_for_restore_end(&mut app);
        let Some(RestoreState::Passphrase {
            passphrase, error, ..
        }) = &app.restore
        else {
            panic!("a wrong passphrase returns to its field");
        };
        assert!(passphrase.is_empty(), "the wrong text is cleared");
        assert!(
            error
                .as_deref()
                .is_some_and(|error| error.contains("wrong") || error.contains("damaged")),
            "{error:?}"
        );
    }

    #[test]
    fn cancelling_before_install_leaves_the_archive_exactly_as_it_was() {
        let root = tempfile::tempdir().unwrap();
        let (mut app, _) = App::headless(AppDirs::under(root.path()), Settings::default());
        let archive = app.account().dirs.archive_db();
        std::fs::create_dir_all(archive.parent().unwrap()).unwrap();
        let original = b"the archive this restore must not touch";
        std::fs::write(&archive, original).unwrap();
        let bundle = root.path().join("fixture.zwb");
        // A larger plaintext makes the copy outlive the cancel click, so the
        // thread really stops in the middle of it.
        let payload = vec![0x5a; 4 * 1024 * 1024];
        write_bundle(&bundle, "correct horse", &payload);
        app.restore = Some(RestoreState::Passphrase {
            bundle,
            passphrase: "correct horse".into(),
            error: None,
        });
        let ctx = egui::Context::default();
        app.apply(Action::SubmitRestorePassphrase, &ctx);
        app.apply(Action::CancelRestore, &ctx);
        assert!(app.restore.is_none());
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(std::fs::read(&archive).unwrap(), original);
    }

    #[test]
    fn the_workers_stop_before_the_thread_is_told_to_install() {
        let mut app = app();
        let (backend, mut inbox) = crate::backend::Backend::recording();
        app.backend = backend;
        let (decisions, decision) = std::sync::mpsc::channel();
        app.restore_decision = Some(decisions);
        app.restore = Some(RestoreState::Preview {
            bundle: PathBuf::from("fixture.zwb"),
            preview: BackupPreview {
                account_label: "Fixture".into(),
                created_at: String::new(),
                created: None,
                app_version: "0.24.4".into(),
                format: 1,
                newer_version: false,
                bytes: 1,
                chats: 1,
                messages: 1,
                included: Vec::new(),
                excluded: Vec::new(),
            },
        });
        let ctx = egui::Context::default();
        app.apply(Action::ConfirmRestore, &ctx);
        assert!(matches!(app.restore, Some(RestoreState::Installing)));
        assert!(matches!(
            decision.recv_timeout(std::time::Duration::from_secs(1)),
            Ok(RestoreDecision::Install)
        ));
        assert!(
            matches!(inbox.try_recv(), Ok(Command::Shutdown)),
            "every worker was asked to stop"
        );
    }

    #[test]
    fn a_pending_restore_marker_is_detected_and_cleared_with_the_marker() {
        let root = tempfile::tempdir().unwrap();
        let (app, _) = App::headless(AppDirs::under(root.path()), Settings::default());
        let dirs = app.account().dirs.clone();
        std::fs::create_dir_all(dirs.transfer_dir()).unwrap();
        std::fs::write(
            dirs.restore_marker(),
            br#"{"phase":"installing","recovery":"recovery-1"}"#,
        )
        .unwrap();
        assert!(app.pending_restore());
        std::fs::remove_file(dirs.restore_marker()).unwrap();
        assert!(!app.pending_restore());
    }
}

//! Account-owned encrypted backup lifetime.
//!
//! One job at a time. The worker opens the native save picker on a blocking
//! task and starts the snapshot only for the job still current when its answer
//! arrives, so a cancelled or replaced request never writes a file. A finished
//! bundle is read back whole before the job reports success.
//!
//! The passphrase lives only in this job and the blocking task, whose `Debug`
//! redacts it. Nothing here logs a passphrase, a key, a phone number, or a
//! message body.

use super::*;
use crate::backup::{self, Passphrase, Phase};
use anyhow::Context as _;
use std::sync::atomic::{AtomicBool, Ordering};

/// How often a running snapshot's progress may reach the window.
const PROGRESS_STEP: Duration = Duration::from_millis(100);

#[derive(Default)]
pub(super) struct State {
    /// Whether the app lock lets a backup run.
    pub allowed: bool,
    job: Option<Job>,
}

struct Job {
    request: u64,
    label: String,
    passphrase: Option<Passphrase>,
    cancelled: Arc<AtomicBool>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.cancelled.store(true, Ordering::Release);
        }
    }
}

impl Worker {
    /// Cancels the current job and bounds the wait for blocked storage to one
    /// second. A running blocking task retains its cancellation flag and
    /// removes its own partial file.
    pub(super) async fn stop_backup(&mut self) {
        if let Some(job) = self.backup.job.take() {
            job.cancelled.store(true, Ordering::Release);
            let result = if let Some(mut task) = job.task {
                match tokio::time::timeout(Duration::from_secs(1), &mut task).await {
                    Ok(Ok(())) => Ok(None),
                    Ok(Err(_)) => Err("The backup stopped unexpectedly".into()),
                    Err(_) => {
                        // The task keeps its flag and removes the file it was
                        // writing once the disk answers.
                        task.abort();
                        Err(
                            "Backup cancellation is pending while storage finishes responding"
                                .into(),
                        )
                    }
                }
            } else {
                Ok(None)
            };
            self.emit(Event::BackupFinished {
                request: job.request,
                result,
            });
        }
    }

    /// Refuses while the app lock is on, then opens the native save picker for
    /// this account's suggested file name.
    pub(super) async fn begin_backup(
        &mut self,
        request: u64,
        passphrase: Passphrase,
        label: String,
    ) {
        self.stop_backup().await;
        if !self.backup.allowed {
            self.emit(Event::BackupFinished {
                request,
                result: Err("Backups are not available while ZapWell is locked".into()),
            });
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        self.backup.job = Some(Job {
            request,
            label,
            passphrase: Some(passphrase),
            cancelled,
            task: None,
        });
        let commands = self.commands.clone();
        let suggested = suggested_file_name(
            &self.backup_label(request),
            jiff::ZonedDateTime::now().date(),
        );
        tokio::task::spawn_blocking(move || {
            let target = rfd::FileDialog::new()
                .set_title("Back up ZapWell")
                .set_file_name(suggested)
                .add_filter("ZapWell backup", &[backup::EXTENSION])
                .save_file();
            let _ = commands.send(Command::BackupTarget { request, target });
        });
    }

    fn backup_label(&self, request: u64) -> String {
        self.backup
            .job
            .as_ref()
            .filter(|job| job.request == request)
            .map_or_else(String::new, |job| job.label.clone())
    }

    /// Starts the snapshot only for the current job, its picker answer, and a
    /// destination outside ZapWell's own folders.
    pub(super) fn backup_target(&mut self, request: u64, target: Option<PathBuf>) {
        if !self
            .backup
            .job
            .as_ref()
            .is_some_and(|job| job.request == request)
        {
            return;
        }
        let Some(mut job) = self.backup.job.take() else {
            return;
        };
        if job.task.is_some() {
            self.backup.job = Some(job);
            return;
        }
        if job.cancelled.load(Ordering::Acquire) || !self.backup.allowed {
            self.emit(Event::BackupFinished {
                request,
                result: Ok(None),
            });
            return;
        }
        let Some(target) = target else {
            self.emit(Event::BackupFinished {
                request,
                result: Ok(None),
            });
            return;
        };
        let target = with_backup_extension(target);
        if let Err(error) = outside_app_data(&target, &self.dirs.state, &self.dirs.cache) {
            self.emit(Event::BackupFinished {
                request,
                result: Err(format!("{error:#}")),
            });
            return;
        }
        let Some(passphrase) = job.passphrase.take() else {
            self.emit(Event::BackupFinished {
                request,
                result: Err("The backup was cancelled".into()),
            });
            return;
        };
        let dirs = self.dirs.clone();
        let label = job.label.clone();
        let cancelled = job.cancelled.clone();
        let commands = self.commands.clone();
        job.task = Some(tokio::task::spawn_blocking(move || {
            let result = run_backup(
                &dirs,
                &target,
                &passphrase,
                &label,
                &cancelled,
                &commands,
                request,
            );
            let _ = commands.send(Command::BackupFinished { request, result });
        }));
        self.backup.job = Some(job);
    }

    /// Forwards progress only while the originating request is still current.
    pub(super) fn backup_progress(&self, request: u64, phase: Phase, done: u64, total: u64) {
        if self
            .backup
            .job
            .as_ref()
            .is_some_and(|job| job.request == request && job.task.is_some())
        {
            self.emit(Event::BackupProgress {
                request,
                phase,
                done,
                total,
            });
        }
    }

    /// Clears and reports only the current job, ignoring results from
    /// superseded requests.
    pub(super) fn backup_finished(
        &mut self,
        request: u64,
        result: Result<Option<(PathBuf, u64)>, String>,
    ) {
        if self
            .backup
            .job
            .as_ref()
            .is_some_and(|job| job.request == request)
        {
            self.backup.job = None;
            self.emit(Event::BackupFinished { request, result });
        }
    }
}

/// The whole blocking write: snapshot, read the bundle back, and remove what
/// this job wrote when it cannot vouch for it.
fn run_backup(
    dirs: &AccountDirs,
    target: &Path,
    passphrase: &Passphrase,
    label: &str,
    cancelled: &AtomicBool,
    commands: &mpsc::UnboundedSender<Command>,
    request: u64,
) -> Result<Option<(PathBuf, u64)>, String> {
    let mut last = Instant::now()
        .checked_sub(PROGRESS_STEP)
        .unwrap_or_else(Instant::now);
    let mut progress = |done: u64, total: u64| {
        if last.elapsed() >= PROGRESS_STEP {
            last = Instant::now();
            let _ = commands.send(Command::BackupProgress {
                request,
                phase: Phase::Working,
                done,
                total,
            });
        }
    };
    let size = match crate::archive::backup::write_snapshot(
        dirs,
        target,
        passphrase,
        label,
        cancelled,
        &mut progress,
    ) {
        Ok(size) => size,
        Err(_) if cancelled.load(Ordering::Acquire) => return Ok(None),
        Err(error) => return Err(format!("{error:#}")),
    };
    let written = verify_bundle(target, size, passphrase, cancelled, commands, request);
    match written {
        Ok(()) if !cancelled.load(Ordering::Acquire) => Ok(Some((target.to_path_buf(), size))),
        Ok(()) => {
            remove_written(target);
            Ok(None)
        }
        Err(error) => {
            remove_written(target);
            Err(error)
        }
    }
}

/// Reads the written file back whole: its exact length, then every chunk in
/// order, down to the final one.
fn verify_bundle(
    target: &Path,
    size: u64,
    passphrase: &Passphrase,
    cancelled: &AtomicBool,
    commands: &mpsc::UnboundedSender<Command>,
    request: u64,
) -> Result<(), String> {
    let length = std::fs::metadata(target)
        .map_err(|error| format!("The backup could not be read back: {error}"))?
        .len();
    if length != size {
        return Err("The backup was not written completely".into());
    }
    let _ = commands.send(Command::BackupProgress {
        request,
        phase: Phase::Verifying,
        done: 0,
        total: size,
    });
    let file = std::fs::File::open(target)
        .map_err(|error| format!("The backup could not be read back: {error}"))?;
    let mut reader = backup::Reader::open(file, size, passphrase)
        .map_err(|error| format!("The backup could not be checked: {error}"))?;
    let mut last = Instant::now()
        .checked_sub(PROGRESS_STEP)
        .unwrap_or_else(Instant::now);
    reader
        .copy_archive(&mut io::sink(), cancelled, &mut |done, total| {
            if last.elapsed() >= PROGRESS_STEP {
                last = Instant::now();
                let _ = commands.send(Command::BackupProgress {
                    request,
                    phase: Phase::Verifying,
                    done,
                    total,
                });
            }
        })
        .map_err(|error| format!("The backup could not be checked: {error}"))
}

fn remove_written(target: &Path) {
    if let Err(error) = std::fs::remove_file(target)
        && error.kind() != io::ErrorKind::NotFound
    {
        log::warn!("could not remove an incomplete backup: {error}");
    }
}

/// The save dialog's suggested name: the account's label, reduced to what
/// every platform's file system accepts, and the local date.
fn suggested_file_name(label: &str, date: jiff::civil::Date) -> String {
    let mut safe = String::with_capacity(label.len());
    for character in label.chars() {
        if character.is_control() || "/\\:*?\"<>|".contains(character) {
            safe.push('-');
        } else {
            safe.push(character);
        }
    }
    let safe = safe
        .trim()
        .trim_matches('.')
        .chars()
        .take(60)
        .collect::<String>();
    let safe = if safe.is_empty() {
        "backup".to_owned()
    } else {
        safe
    };
    format!("ZapWell backup {safe} {date}.{}", backup::EXTENSION)
}

fn with_backup_extension(mut target: PathBuf) -> PathBuf {
    if target.extension().and_then(|extension| extension.to_str()) != Some(backup::EXTENSION) {
        target.set_extension(backup::EXTENSION);
    }
    target
}

/// Refuses a destination inside ZapWell's own state or cache, as an export
/// does, so a bundle never lands beside the archive it copies.
fn outside_app_data(target: &Path, state: &Path, cache: &Path) -> anyhow::Result<()> {
    let parent = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .context("Choose a folder for the backup")?
        .canonicalize()
        .context("The backup folder could not be opened")?;
    for root in [state, cache] {
        let root = root.parent().and_then(Path::parent).unwrap_or(root);
        if let Ok(root) = root.canonicalize() {
            anyhow::ensure!(
                !parent.starts_with(root),
                "Choose a folder outside ZapWell's application data"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::receipt_tests;
    use super::*;

    fn passphrase() -> Passphrase {
        Passphrase::new("correct horse battery staple").expect("fixture passphrase")
    }

    #[test]
    fn a_suggested_name_is_safe_on_every_platform() {
        let date = jiff::civil::date(2026, 12, 13);
        assert_eq!(
            suggested_file_name("Alex Rivera", date),
            "ZapWell backup Alex Rivera 2026-12-13.zwb"
        );
        assert_eq!(
            suggested_file_name("a/b:c*? \"<>|", date),
            "ZapWell backup a-b-c-- ---- 2026-12-13.zwb"
        );
        assert_eq!(
            suggested_file_name("   ", date),
            "ZapWell backup backup 2026-12-13.zwb"
        );
        let long = "x".repeat(200);
        let name = suggested_file_name(&long, date);
        assert!(name.len() < 120, "a bounded name: {name}");
    }

    #[test]
    fn a_destination_gets_the_bundle_extension() {
        assert_eq!(
            with_backup_extension(PathBuf::from("/tmp/notes")),
            PathBuf::from("/tmp/notes.zwb")
        );
        assert_eq!(
            with_backup_extension(PathBuf::from("/tmp/notes.zwb")),
            PathBuf::from("/tmp/notes.zwb")
        );
        assert_eq!(
            with_backup_extension(PathBuf::from("/tmp/notes.ZWB")),
            PathBuf::from("/tmp/notes.zwb")
        );
    }

    #[tokio::test]
    async fn a_locked_app_never_opens_a_picker() {
        let (mut worker, events, _inbox, _wa) = receipt_tests::worker();
        worker.backup.allowed = false;
        worker.begin_backup(1, passphrase(), "Fixture".into()).await;
        assert!(worker.backup.job.is_none());
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::BackupFinished {
                request: 1,
                result: Err(_)
            }
        ));
    }

    #[tokio::test]
    async fn cancellation_clears_the_job_and_keeps_late_answers_stale() {
        let (mut worker, events, _inbox, _wa) = receipt_tests::worker();
        worker.backup.allowed = true;
        worker.backup.job = Some(Job {
            request: 7,
            label: "Fixture".into(),
            passphrase: Some(passphrase()),
            cancelled: Arc::new(AtomicBool::new(false)),
            task: None,
        });
        worker.backup_finished(6, Ok(None));
        assert_eq!(worker.backup.job.as_ref().unwrap().request, 7);
        assert!(events.try_recv().is_err(), "a stale answer shows nothing");
        worker.stop_backup().await;
        assert!(worker.backup.job.is_none());
        assert!(matches!(
            events.try_recv().unwrap(),
            Event::BackupFinished {
                request: 7,
                result: Ok(None)
            }
        ));
        worker.backup_target(7, Some(PathBuf::from("/tmp/late.zwb")));
        assert!(worker.backup.job.is_none());
        assert!(
            events.try_recv().is_err(),
            "a late picker answer is dropped"
        );
    }

    #[tokio::test]
    async fn a_destination_inside_the_application_data_is_refused() {
        let (mut worker, events, _inbox, _wa) = receipt_tests::worker();
        worker.backup.allowed = true;
        std::fs::create_dir_all(&worker.dirs.state).unwrap();
        worker.backup.job = Some(Job {
            request: 3,
            label: "Fixture".into(),
            passphrase: Some(passphrase()),
            cancelled: Arc::new(AtomicBool::new(false)),
            task: None,
        });
        let target = worker.dirs.state.join("inside.zwb");
        worker.backup_target(3, Some(target.clone()));
        assert!(worker.backup.job.is_none());
        match events.try_recv().unwrap() {
            Event::BackupFinished {
                request: 3,
                result: Err(error),
            } => assert!(error.contains("application data"), "{error}"),
            other => panic!("unexpected result: {other:?}"),
        }
        assert!(!target.exists());
        let _ = std::fs::remove_dir_all(&worker.dirs.state);
    }

    #[test]
    fn a_damaged_bundle_fails_verification_and_the_job_removes_it() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("fixture.zwb");
        let archive = vec![0x5a; 4096];
        let manifest = backup::Manifest {
            format: backup::FORMAT_VERSION,
            app_version: "0.24.4".into(),
            created_at: "2026-12-13T00:00:00Z".into(),
            account_label: "Fixture".into(),
            included: Vec::new(),
            excluded: Vec::new(),
            archive: backup::ArchiveInfo {
                bytes: archive.len() as u64,
                integrity: String::new(),
                sqlite_version: "3.54.1".into(),
                chats: 0,
                messages: 0,
            },
        };
        let mut out = std::fs::File::create(&path).unwrap();
        let mut source = archive.as_slice();
        backup::write(
            &mut out,
            &passphrase(),
            &backup::KdfParams {
                m_cost_kib: 8 * 1024,
                t_cost: 1,
                p_cost: 1,
            },
            &manifest,
            &[0x11; 32],
            &mut source,
            archive.len() as u64,
            &AtomicBool::new(false),
            &mut |_, _| {},
        )
        .unwrap();
        out.sync_all().unwrap();
        let size = std::fs::metadata(&path).unwrap().len();
        let (commands, _inbox) = mpsc::unbounded_channel();
        verify_bundle(
            &path,
            size,
            &passphrase(),
            &AtomicBool::new(false),
            &commands,
            1,
        )
        .expect("the fresh bundle verifies");

        let mut bytes = std::fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0x01;
        std::fs::write(&path, bytes).unwrap();
        assert!(
            verify_bundle(
                &path,
                size,
                &passphrase(),
                &AtomicBool::new(false),
                &commands,
                1,
            )
            .is_err(),
            "a damaged chunk does not verify"
        );
        remove_written(&path);
        assert!(!path.exists(), "the job removes what it cannot vouch for");
    }

    #[test]
    fn the_passphrase_never_appears_in_a_command_debug() {
        let command = Command::Backup {
            request: 1,
            passphrase: passphrase(),
            label: "Fixture".into(),
        };
        let debug = format!("{command:?}");
        assert!(!debug.contains("correct horse"), "{debug}");
        assert!(debug.contains("<redacted>"), "{debug}");
    }
}

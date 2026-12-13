//! Snapshot and restore of one account's encrypted archive.
//!
//! A snapshot copies the archive's committed pages through SQLite's online
//! backup API while a read transaction pins a single WAL snapshot, verifies
//! the copy, and seals it with the container in [`crate::backup`]. A restore
//! decrypts the bundle into the account's transfer folder, migrates and
//! inspects that copy, and only then swaps it into place.
//!
//! The swap is recorded in `transfers/restore.json` before any file moves:
//! `installing` while the old archive sits in `recovery-<unix>/`, and
//! `installed` once the new archive is in place. Every state is recoverable
//! from the files left behind, so a crash or closed app never leaves an
//! account without an archive and a key that opens it.
//!
//! No function here logs a passphrase, a key, a phone number, or a message
//! body.

#![allow(
    dead_code,
    reason = "phase 2b wires the snapshot and restore job into the worker and interface"
)]

use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use keyring_core::api::CredentialStoreApi;
use rusqlite::{Connection, backup::StepResult};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::{Archive, encryption};
use crate::{backup, paths::AccountDirs};

/// Pages copied between cancellation and progress checks. Small enough that a
/// cancel is noticed promptly on a large archive.
const BACKUP_PAGES: i32 = 256;
const SIDECARS: [&str; 3] = ["-wal", "-shm", "-journal"];
/// SQLite's own file header, which no backup container starts with.
const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";

const SNAPSHOT_STAGING: &str = "snapshot.db";
const RESTORE_FOLDER: &str = "restore";
const RESTORE_STAGING: &str = "archive.db";

/// What a bundle says it carries. Kept fixed so a manifest written by any
/// build describes the same archive.
const INCLUDED: &[&str] = &[
    "chats",
    "messages",
    "contacts",
    "drafts",
    "labels",
    "favorites",
    "stars",
    "pins",
    "polls",
    "call history",
    "scheduled messages",
    "sticker metadata",
    "the searchable text index",
];
const EXCLUDED: &[&str] = &[
    "attachments and downloaded media",
    "profile pictures",
    "scheduled attachment files",
    "cached data",
    "the linked device session",
    "the archive keyring key",
    "settings",
];

/// Writes an encrypted snapshot of `dirs`'s archive to `target`.
///
/// The archive is read through a read-only connection whose deferred
/// transaction pins one WAL snapshot, so pages committed after it started are
/// not part of the copy. The copy is verified before it is sealed, and the
/// bundle is written to a temporary file beside `target` and renamed only once
/// it is complete. A cancelled or failed attempt leaves no staging copy and no
/// partial bundle.
///
/// Returns the bundle's size in bytes.
pub(crate) fn write_snapshot(
    dirs: &AccountDirs,
    target: &Path,
    passphrase: &backup::Passphrase,
    label: &str,
    cancelled: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<u64> {
    let store = encryption::platform_store()?;
    write_snapshot_with_store(
        dirs, target, passphrase, label, cancelled, progress, &*store,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "each argument is a distinct input of one snapshot"
)]
fn write_snapshot_with_store(
    dirs: &AccountDirs,
    target: &Path,
    passphrase: &backup::Passphrase,
    label: &str,
    cancelled: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    store: &dyn CredentialStoreApi,
) -> Result<u64> {
    let archive = dirs.archive_db();
    ensure!(
        archive.is_file(),
        "There is no archive to back up in this account"
    );
    ensure!(
        fs::metadata(&archive)?.len() > 0,
        "This account's archive is empty"
    );
    ensure!(
        !encryption::plaintext(&archive)?,
        "This account's archive is not encrypted"
    );

    let key = encryption::key_for_in(&archive, store)
        .context("The archive key could not be read from the OS keyring")?;
    create_dir_private(&dirs.transfer_dir())?;
    let staging = dirs.transfer_dir().join(SNAPSHOT_STAGING);
    remove_sqlite_files(&staging)?;
    let parent = match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    fs::create_dir_all(parent)?;
    let temp = temporary_path(target)?;
    remove_file_if_present(&temp)?;

    let outcome = (|| -> Result<u64> {
        let source = encryption::read_only(&archive, &key)
            .context("The archive could not be unlocked with its OS keyring key")?;
        // One read pins the WAL snapshot the backup then copies. Without it,
        // pages committed by the worker while the copy runs could be read on
        // one step and not the next.
        source.execute_batch("BEGIN DEFERRED")?;
        let _: i64 =
            source.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))?;
        copy_snapshot(&source, &staging, &key, cancelled, progress)?;
        source.execute_batch("COMMIT")?;
        drop(source);

        let facts = inspect_archive(&staging, &key, true)?;
        log::debug!(
            "snapshot schema: user_version={}, application_id={}",
            facts.user_version,
            facts.application_id
        );
        let manifest = backup::Manifest {
            format: backup::FORMAT_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            created_at: jiff::Timestamp::now().to_string(),
            account_label: label.to_owned(),
            included: INCLUDED.iter().map(|item| (*item).to_owned()).collect(),
            excluded: EXCLUDED.iter().map(|item| (*item).to_owned()).collect(),
            archive: backup::ArchiveInfo {
                bytes: facts.bytes,
                integrity: facts.integrity,
                sqlite_version: facts.sqlite_version,
                chats: facts.chats,
                messages: facts.messages,
            },
        };

        encryption::private_file(&temp)?;
        {
            let mut output = OpenOptions::new().write(true).open(&temp)?;
            let mut input = File::open(&staging)?;
            backup::write(
                &mut output,
                passphrase,
                &kdf_params(),
                &manifest,
                &key,
                &mut input,
                facts.bytes,
                cancelled,
                progress,
            )
            .context("The backup bundle could not be written")?;
            output.sync_all()?;
        }
        replace_file(&temp, target).context("The backup bundle could not be saved")?;
        fsync_dir(parent)?;
        let size = fs::metadata(target)?.len();
        let _ = remove_sqlite_files(&staging);
        Ok(size)
    })();

    if outcome.is_err() {
        let _ = remove_file_if_present(&temp);
        let _ = remove_sqlite_files(&staging);
        let _ = fsync_dir(parent);
    }
    outcome
}

/// Formats used by the container in tests, where a production Argon2 cost
/// would only slow the suite. The container's own tests pin the real defaults.
fn kdf_params() -> backup::KdfParams {
    #[cfg(test)]
    {
        backup::KdfParams {
            m_cost_kib: 8 * 1024,
            t_cost: 1,
            p_cost: 1,
        }
    }
    #[cfg(not(test))]
    {
        backup::KdfParams::default()
    }
}

/// Copies `source`, which must already be inside a read transaction, into a
/// new SQLCipher file at `staging`.
fn copy_snapshot(
    source: &Connection,
    staging: &Path,
    key: &[u8; 32],
    cancelled: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let mut destination = encryption::create_keyed(staging, key)?;
    let page_size = pragma_integer(source, "page_size")?;
    let page_count = pragma_integer(source, "page_count")?;
    let total = u64::try_from(page_size.saturating_mul(page_count)).unwrap_or(0);
    progress(0, total);
    {
        let backup = rusqlite::backup::Backup::new(source, &mut destination)?;
        loop {
            ensure!(
                !cancelled.load(Ordering::Relaxed),
                "The backup was cancelled"
            );
            let step = backup.step(BACKUP_PAGES)?;
            let state = backup.progress();
            let done = u64::try_from((state.pagecount - state.remaining).max(0))
                .unwrap_or(0)
                .saturating_mul(u64::try_from(page_size).unwrap_or(0))
                .min(total);
            progress(done, total);
            match step {
                StepResult::Done => break,
                StepResult::More | StepResult::Busy | StepResult::Locked => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }
    // Fold the copy into one file, with no WAL sidecar beside it.
    destination.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_row| Ok(()))?;
    destination.query_row("PRAGMA journal_mode = DELETE", [], |_row| Ok(()))?;
    drop(destination);
    sync_file(staging)?;
    Ok(())
}

/// One integer pragma. SQLCipher answers `PRAGMA page_size` through its
/// `cipher_page_size` column as text, so both storage classes are accepted.
fn pragma_integer(connection: &Connection, name: &str) -> Result<i64> {
    use rusqlite::types::Value;

    let value: Value = connection.query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))?;
    match value {
        Value::Integer(value) => Ok(value),
        Value::Text(value) => value
            .parse()
            .with_context(|| format!("PRAGMA {name} was not a number")),
        _ => bail!("PRAGMA {name} was not a number"),
    }
}

/// What verification learned about an archive file.
struct Facts {
    bytes: u64,
    integrity: String,
    sqlite_version: String,
    user_version: i64,
    application_id: i64,
    chats: u64,
    messages: u64,
}

/// Opens `path` read-only with `key` and checks that it is a sound ZapWell
/// archive. `core_tables` requires the two tables every restore needs.
fn inspect_archive(path: &Path, key: &[u8; 32], core_tables: bool) -> Result<Facts> {
    let connection = encryption::read_only(path, key)
        .context("The archive could not be unlocked with its key")?;
    let sqlite_version: String =
        connection.query_row("SELECT sqlite_version()", [], |row| row.get(0))?;
    if core_tables {
        let found: i64 = connection.query_row(
            "SELECT count(*) FROM sqlite_master
             WHERE type = 'table' AND name IN ('chats', 'messages')",
            [],
            |row| row.get(0),
        )?;
        ensure!(found == 2, "The backup does not contain a ZapWell archive");
    }
    let integrity: String = connection.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    ensure!(integrity == "ok", "The archive failed its integrity check");
    let user_version: i64 =
        connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let application_id: i64 =
        connection.pragma_query_value(None, "application_id", |row| row.get(0))?;
    let chats: i64 = connection
        .query_row("SELECT count(*) FROM chats", [], |row| row.get(0))
        .context("The archive does not contain ZapWell's chats")?;
    let messages: i64 = connection
        .query_row("SELECT count(*) FROM messages", [], |row| row.get(0))
        .context("The archive does not contain ZapWell's messages")?;
    let bytes = fs::metadata(path)?.len();
    drop(connection);
    let integrity = format!("sha256:{}", sha256_file(path)?);
    Ok(Facts {
        bytes,
        integrity,
        sqlite_version,
        user_version,
        application_id,
        chats: u64::try_from(chats).unwrap_or(0),
        messages: u64::try_from(messages).unwrap_or(0),
    })
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let mut text = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(text, "{byte:02x}");
    }
    Ok(text)
}

/// A restore decrypted and verified in the transfer folder, waiting to be
/// swapped in. Only [`prepare_restore`] can build one.
pub(crate) struct PreparedRestore {
    manifest: backup::Manifest,
    key: Zeroizing<[u8; 32]>,
    staging: PathBuf,
    bytes: u64,
}

impl PreparedRestore {
    /// What the bundle says about its archive.
    pub(crate) fn manifest(&self) -> &backup::Manifest {
        &self.manifest
    }
}

/// Decrypts `bundle` into the account's transfer folder and prepares it for
/// installation: it must be an encrypted ZapWell archive with the core
/// tables, must pass its integrity check, is migrated to this build's schema,
/// has its scheduled sends suspended, and is folded into one file.
///
/// A wrong passphrase, damaged ciphertext, a plaintext archive, or a missing
/// core table removes the decrypted copy before returning.
pub(crate) fn prepare_restore(
    dirs: &AccountDirs,
    bundle: &Path,
    passphrase: &backup::Passphrase,
    cancelled: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PreparedRestore> {
    let restore_dir = dirs.transfer_dir().join(RESTORE_FOLDER);
    let staging = restore_dir.join(RESTORE_STAGING);
    remove_sqlite_files(&staging)?;
    let length = fs::metadata(bundle)
        .context("The backup file could not be opened")?
        .len();
    ensure!(length > 0, "The backup file is empty");
    ensure!(
        !looks_like_sqlite(bundle)?,
        "The selected file is not a ZapWell backup"
    );
    let mut reader = backup::Reader::open(File::open(bundle)?, length, passphrase)
        .context("The backup could not be opened")?;
    let manifest = reader.manifest().clone();
    let key = reader.archive_key();

    let outcome = (|| -> Result<PreparedRestore> {
        create_dir_private(&restore_dir)?;
        encryption::private_file(&staging)?;
        {
            let mut output = OpenOptions::new().write(true).open(&staging)?;
            reader
                .copy_archive(&mut output, cancelled, progress)
                .context("The backup could not be decrypted")?;
            output.sync_all()?;
        }
        ensure!(
            !encryption::plaintext(&staging)?,
            "The backup did not contain an encrypted archive"
        );
        inspect_archive(&staging, &key, true)?;
        Archive::validate_for_restore(&staging, &key)?;
        let facts = inspect_archive(&staging, &key, true)?;
        Ok(PreparedRestore {
            manifest,
            key,
            staging: staging.clone(),
            bytes: facts.bytes,
        })
    })();

    if outcome.is_err() {
        let _ = remove_sqlite_files(&staging);
        let _ = fs::remove_dir(&restore_dir);
    }
    outcome
}

/// Swaps a prepared restore into the account, moving the current archive and
/// its scheduled attachments into a recovery folder first.
///
/// The keyring entry moves to the bundle's key only after the old archive is
/// safely in the recovery folder, and the new archive is renamed into place
/// only after that key is read back. A failure before the new archive lands
/// rolls every move and the key back; a failure late enough to leave a marker
/// is finished or undone by [`resume_before_open`] and [`undo`].
///
/// Returns the size of the installed archive.
pub(crate) fn install(dirs: &AccountDirs, prepared: PreparedRestore) -> Result<u64> {
    let store = encryption::platform_store()?;
    install_with_store(dirs, prepared, &*store)
}

fn install_with_store(
    dirs: &AccountDirs,
    prepared: PreparedRestore,
    store: &dyn CredentialStoreApi,
) -> Result<u64> {
    let archive = dirs.archive_db();
    ensure!(
        prepared.staging.is_file(),
        "The prepared restore is missing"
    );
    // Fail before touching anything when the staged copy is not usable.
    inspect_archive(&prepared.staging, &prepared.key, true)?;

    let had_archive = archive.try_exists()?;
    let old_key = if had_archive {
        ensure!(
            fs::metadata(&archive)?.len() > 0,
            "This account's archive is empty"
        );
        ensure!(
            !encryption::plaintext(&archive)?,
            "This account's archive is not encrypted"
        );
        Some(
            encryption::key_for_in(&archive, store)
                .context("The current archive key could not be read")?,
        )
    } else {
        None
    };
    let name = free_recovery_name(dirs)?;
    let recovery = dirs
        .recovery_dir(&name)
        .context("The recovery folder name was refused")?;
    let mut marker = Marker {
        phase: Phase::Installing,
        recovery: name,
        recovery_identity: None,
    };
    write_marker(dirs, &marker)?;
    let outcome = (|| -> Result<()> {
        create_dir_private(&recovery)?;
        let recovery_archive = recovery.join("archive.db");
        marker.recovery_identity = Some(encryption::archive_key_identity(&recovery_archive)?);
        write_marker(dirs, &marker)?;
        let mut moved = Moved::default();
        let steps = install_steps(
            dirs,
            &prepared,
            &mut marker,
            &recovery,
            &archive,
            old_key.as_deref(),
            had_archive,
            store,
            &mut moved,
        );
        match steps {
            Ok(()) => Ok(()),
            Err(error) => match rollback_install(
                dirs,
                store,
                &marker,
                &moved,
                old_key.as_deref(),
                &archive,
                &recovery,
            ) {
                Ok(()) => Err(error),
                Err(rollback) => Err(error.context(format!(
                    "The restore could not be rolled back; the next start will recover it: {rollback:#}"
                ))),
            },
        }
    })();

    match outcome {
        Ok(()) => Ok(prepared.bytes),
        Err(error) => Err(error),
    }
}

/// What a partially failed installation already moved, so a rollback touches
/// only those files.
#[derive(Default)]
struct Moved {
    key_copied: bool,
    key_written: bool,
    archive: bool,
    scheduled: bool,
    new_installed: bool,
}

#[allow(
    clippy::too_many_arguments,
    reason = "one installation's files, marker and keyring"
)]
fn install_steps(
    dirs: &AccountDirs,
    prepared: &PreparedRestore,
    marker: &mut Marker,
    recovery: &Path,
    archive: &Path,
    old_key: Option<&[u8; 32]>,
    had_archive: bool,
    store: &dyn CredentialStoreApi,
    moved: &mut Moved,
) -> Result<()> {
    let recovery_archive = recovery.join("archive.db");
    if old_key.is_some() {
        moved.key_copied = true;
        encryption::copy_archive_key_in(archive, &recovery_archive, store)
            .context("The current archive key could not be copied into the recovery folder")?;
    }
    for suffix in SIDECARS {
        move_if_present(
            &sidecar(archive, suffix),
            &sidecar(&recovery_archive, suffix),
        )?;
    }
    if had_archive {
        fs::rename(archive, &recovery_archive)
            .context("The current archive could not be moved into the recovery folder")?;
        moved.archive = true;
        fsync_dir(&dirs.state)?;
    }
    if dirs.scheduled_dir().try_exists()? {
        let destination = recovery.join("scheduled");
        fs::rename(dirs.scheduled_dir(), &destination).context(
            "The scheduled attachment files could not be moved into the recovery folder",
        )?;
        moved.scheduled = true;
        fsync_dir(&dirs.state)?;
    }
    moved.key_written = true;
    encryption::set_key_for_in(archive, &prepared.key, store)
        .context("The restored archive key could not be saved in the OS keyring")?;
    fs::rename(&prepared.staging, archive)
        .context("The restored archive could not be installed")?;
    moved.new_installed = true;
    sync_file(archive)?;
    fsync_dir(&dirs.state)?;
    marker.phase = Phase::Installed;
    write_marker(dirs, marker)?;
    let _ = fs::remove_dir(dirs.transfer_dir().join(RESTORE_FOLDER));
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "one installation's files, marker and keyring"
)]
fn rollback_install(
    dirs: &AccountDirs,
    store: &dyn CredentialStoreApi,
    marker: &Marker,
    moved: &Moved,
    old_key: Option<&[u8; 32]>,
    archive: &Path,
    recovery: &Path,
) -> Result<()> {
    let recovery_archive = recovery.join("archive.db");
    let mut first = None;
    if let Some(key) = old_key {
        remember(&mut first, encryption::set_key_for_in(archive, key, store));
    } else if moved.key_written
        && let Ok(identity) = encryption::archive_key_identity(archive)
    {
        remember(
            &mut first,
            encryption::forget_archive_key_in(&identity, store),
        );
    }
    if moved.new_installed {
        remember(&mut first, remove_sqlite_files(archive));
    }
    for suffix in SIDECARS {
        remember(
            &mut first,
            move_if_present(
                &sidecar(&recovery_archive, suffix),
                &sidecar(archive, suffix),
            ),
        );
    }
    if moved.archive {
        remember(
            &mut first,
            fs::rename(&recovery_archive, archive)
                .context("The old archive could not be moved back"),
        );
    }
    if moved.scheduled {
        let scheduled = recovery.join("scheduled");
        if scheduled.try_exists()? && !dirs.scheduled_dir().try_exists()? {
            remember(
                &mut first,
                fs::rename(&scheduled, dirs.scheduled_dir())
                    .context("The scheduled attachment files could not be moved back"),
            );
        }
    }
    if moved.key_copied
        && let Some(identity) = marker.recovery_identity.as_deref()
    {
        remember(
            &mut first,
            encryption::forget_archive_key_in(identity, store),
        );
    }
    if first.is_none() && recovery.try_exists()? {
        remember(
            &mut first,
            fs::remove_dir_all(recovery).context("The recovery folder could not be removed"),
        );
    }
    let _ = fsync_dir(&dirs.state);
    if first.is_none() {
        remember(&mut first, remove_marker(dirs));
    }
    match first {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn remember(first: &mut Option<anyhow::Error>, result: Result<()>) {
    if let (Err(error), None) = (result, first.as_ref()) {
        *first = Some(error);
    }
}

/// Finishes or undoes an interrupted installation before the archive is
/// opened. With no marker, a stale staging folder is removed.
///
/// An `installing` marker whose archive is present and opens with the current
/// key is marked `installed`; anything else is undone.
pub(crate) fn resume_before_open(dirs: &AccountDirs) -> Result<()> {
    let store = encryption::platform_store()?;
    resume_before_open_with_store(dirs, &*store)
}

fn resume_before_open_with_store(dirs: &AccountDirs, store: &dyn CredentialStoreApi) -> Result<()> {
    let Some(marker) = read_marker(dirs)? else {
        let restore = dirs.transfer_dir().join(RESTORE_FOLDER);
        if restore.try_exists()? {
            fs::remove_dir_all(&restore)
                .context("The leftover restore staging could not be removed")?;
        }
        let stale = dirs.transfer_dir().join(SNAPSHOT_STAGING);
        remove_sqlite_files(&stale)?;
        return Ok(());
    };
    match marker.phase {
        Phase::Installed => Ok(()),
        Phase::Installing => {
            let archive = dirs.archive_db();
            let recovery = dirs.recovery_dir(&marker.recovery);
            let sidecars_are_stranded = recovery.is_some_and(|recovery| {
                is_real_dir(&recovery)
                    && !recovery.join("archive.db").exists()
                    && SIDECARS
                        .iter()
                        .any(|suffix| sidecar(&recovery.join("archive.db"), suffix).exists())
            });
            if archive.is_file() && !sidecars_are_stranded && archive_opens(&archive, store) {
                let mut installed = marker;
                installed.phase = Phase::Installed;
                write_marker(dirs, &installed)
            } else {
                undo_with_store(dirs, &marker, store)
            }
        }
    }
}

fn archive_opens(path: &Path, store: &dyn CredentialStoreApi) -> bool {
    let Ok(key) = encryption::key_for_in(path, store) else {
        return false;
    };
    inspect_archive(path, &key, true).is_ok()
}

/// Removes what an installed restore no longer needs, after the archive has
/// been opened and prepared: the recovery copy, its keyring entry, and the
/// marker. Returns the bytes removed.
///
/// A failure keeps the marker so the next start can try again; the recovery
/// identity is in the marker, so a removed folder does not prevent forgetting
/// its key.
pub(crate) fn finish(dirs: &AccountDirs) -> Result<Option<u64>> {
    let store = encryption::platform_store()?;
    finish_with_store(dirs, &*store)
}

fn finish_with_store(dirs: &AccountDirs, store: &dyn CredentialStoreApi) -> Result<Option<u64>> {
    let Some(marker) = read_marker(dirs)? else {
        return Ok(None);
    };
    if marker.phase != Phase::Installed {
        return Ok(None);
    }
    let archive = dirs.archive_db();
    ensure!(
        archive.is_file(),
        "The restored archive is missing from this account"
    );
    let key = encryption::key_for_in(&archive, store)
        .context("The restored archive key could not be read")?;
    inspect_archive(&archive, &key, true)?;
    let recovery = dirs
        .recovery_dir(&marker.recovery)
        .context("The recovery folder name was refused")?;
    let identity = match marker.recovery_identity.clone() {
        Some(identity) => Some(identity),
        None if is_real_dir(&recovery) => Some(encryption::archive_key_identity(
            &recovery.join("archive.db"),
        )?),
        None => None,
    };
    let bytes = if is_real_dir(&recovery) {
        directory_size(&recovery)?
    } else {
        0
    };
    if recovery.try_exists()? {
        fs::remove_dir_all(&recovery).context("The recovery folder could not be removed")?;
        fsync_dir(&dirs.state)?;
    }
    if let Some(identity) = identity {
        encryption::forget_archive_key_in(&identity, store)
            .context("The recovery folder's archive key could not be forgotten")?;
    }
    remove_marker(dirs)?;
    Ok(Some(bytes))
}

/// Restores the recovery copy and its key, keeping a failed new archive in the
/// transfer folder for inspection. Used when an interrupted installation
/// cannot be completed.
pub(crate) fn undo(dirs: &AccountDirs) -> Result<()> {
    let store = encryption::platform_store()?;
    let Some(marker) = read_marker(dirs)? else {
        return Ok(());
    };
    undo_with_store(dirs, &marker, &*store)
}

fn undo_with_store(
    dirs: &AccountDirs,
    marker: &Marker,
    store: &dyn CredentialStoreApi,
) -> Result<()> {
    let recovery = dirs
        .recovery_dir(&marker.recovery)
        .context("The recovery folder name was refused")?;
    let archive = dirs.archive_db();
    let recovery_archive = recovery.join("archive.db");
    let recovery_key = if is_real_dir(&recovery) {
        encryption::existing_key_for_in(&recovery_archive, store)
            .context("The recovery archive key could not be read")?
    } else {
        None
    };
    if recovery_archive.is_file() {
        ensure!(
            recovery_key.is_some(),
            "The recovery archive key is missing"
        );
    }
    if let Some(key) = &recovery_key {
        encryption::set_key_for_in(&archive, key, store)
            .context("The recovery archive key could not be restored")?;
    }
    if recovery_archive.is_file() {
        let failed_archive_is_present = archive.try_exists()?;
        if failed_archive_is_present {
            move_failed_archive(dirs, &archive)?;
        }
    }
    for suffix in SIDECARS {
        move_if_present(
            &sidecar(&recovery_archive, suffix),
            &sidecar(&archive, suffix),
        )?;
    }
    if recovery_archive.is_file() {
        fs::rename(&recovery_archive, &archive)
            .context("The recovery archive could not be moved back")?;
        fsync_dir(&dirs.state)?;
    }
    let scheduled = recovery.join("scheduled");
    if is_real_dir(&scheduled) && !dirs.scheduled_dir().try_exists()? {
        fs::rename(&scheduled, dirs.scheduled_dir())
            .context("The scheduled attachment files could not be moved back")?;
        fsync_dir(&dirs.state)?;
    }
    if let Some(identity) = marker.recovery_identity.as_deref() {
        encryption::forget_archive_key_in(identity, store)
            .context("The recovery folder's archive key could not be forgotten")?;
    } else if is_real_dir(&recovery) {
        let identity = encryption::archive_key_identity(&recovery_archive)?;
        encryption::forget_archive_key_in(&identity, store)
            .context("The recovery folder's archive key could not be forgotten")?;
    }
    if recovery.try_exists()? {
        fs::remove_dir_all(&recovery).context("The recovery folder could not be removed")?;
    }
    remove_marker(dirs)?;
    Ok(())
}

/// The marker a login screen may show, read without changing any file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pending {
    pub phase: PendingPhase,
    pub recovery: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PendingPhase {
    Installing,
    Installed,
}

/// A restore the app has not finished or undone, if one is recorded.
pub(crate) fn pending(dirs: &AccountDirs) -> Option<Pending> {
    let marker = read_marker(dirs).ok().flatten()?;
    Some(Pending {
        phase: match marker.phase {
            Phase::Installing => PendingPhase::Installing,
            Phase::Installed => PendingPhase::Installed,
        },
        recovery: marker.recovery,
    })
}

/// Removes every recovery copy, its keyring entry, and the marker. An unlink
/// or a removed account must never leave a recovery archive or its key behind.
pub(crate) fn forget_recovery(dirs: &AccountDirs) -> Result<()> {
    let store = encryption::platform_store()?;
    forget_recovery_with_store(dirs, Some(&*store))
}

/// The same cleanup without touching the keyring, for a worker test build
/// whose keyring is not available.
pub(crate) fn forget_recovery_files(dirs: &AccountDirs) -> Result<()> {
    forget_recovery_with_store(dirs, None)
}

fn forget_recovery_with_store(
    dirs: &AccountDirs,
    store: Option<&dyn CredentialStoreApi>,
) -> Result<()> {
    let marker = read_marker(dirs).ok().flatten();
    let mut names: BTreeSet<String> = dirs
        .recovery_dirs()?
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    if let Some(marker) = &marker {
        names.insert(marker.recovery.clone());
    }
    let mut first = None;
    for name in names {
        let Some(recovery) = dirs.recovery_dir(&name) else {
            continue;
        };
        let identity = marker
            .as_ref()
            .filter(|marker| marker.recovery == name)
            .and_then(|marker| marker.recovery_identity.clone())
            .or_else(|| {
                if is_real_dir(&recovery) {
                    encryption::archive_key_identity(&recovery.join("archive.db")).ok()
                } else {
                    None
                }
            });
        if let (Some(store), Some(identity)) = (store, identity) {
            remember(
                &mut first,
                encryption::forget_archive_key_in(&identity, store),
            );
        }
        if recovery.try_exists()? {
            remember(
                &mut first,
                fs::remove_dir_all(&recovery).context("A recovery folder could not be removed"),
            );
        }
    }
    if let (Some(store), Some(identity)) = (
        store,
        marker
            .as_ref()
            .and_then(|marker| marker.recovery_identity.as_deref()),
    ) {
        remember(
            &mut first,
            encryption::forget_archive_key_in(identity, store),
        );
    }
    let restore = dirs.transfer_dir().join(RESTORE_FOLDER);
    if restore.try_exists()? {
        remember(
            &mut first,
            fs::remove_dir_all(&restore).context("The restore staging could not be removed"),
        );
    }
    let snapshot = dirs.transfer_dir().join(SNAPSHOT_STAGING);
    remember(&mut first, remove_sqlite_files(&snapshot));
    if first.is_none() && dirs.restore_marker().try_exists()? {
        remember(&mut first, remove_marker(dirs));
    }
    match first {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// The marker on disk. Its fields are enough to finish or undo an
/// installation without guessing a folder name.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct Marker {
    phase: Phase,
    recovery: String,
    #[serde(default)]
    recovery_identity: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Installing,
    Installed,
}

fn read_marker(dirs: &AccountDirs) -> Result<Option<Marker>> {
    match fs::read(dirs.restore_marker()) {
        Ok(bytes) => Ok(Some(
            serde_json::from_slice(&bytes).context("The restore marker could not be read")?,
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("The restore marker could not be read"),
    }
}

fn write_marker(dirs: &AccountDirs, marker: &Marker) -> Result<()> {
    create_dir_private(&dirs.transfer_dir())?;
    let path = dirs.restore_marker();
    let temp = path.with_extension("json.tmp");
    remove_file_if_present(&temp)?;
    let bytes = serde_json::to_vec(marker)?;
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    {
        let mut file = options.open(&temp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    replace_file(&temp, &path).context("The restore marker could not be saved")?;
    fsync_dir(&dirs.transfer_dir())?;
    Ok(())
}

fn remove_marker(dirs: &AccountDirs) -> Result<()> {
    match fs::remove_file(dirs.restore_marker()) {
        Ok(()) => {
            fsync_dir(&dirs.transfer_dir())?;
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).context("The restore marker could not be removed"),
    }
}

fn free_recovery_name(dirs: &AccountDirs) -> Result<String> {
    let mut second = jiff::Timestamp::now().as_second();
    for _ in 0..1000 {
        let name = format!("recovery-{second}");
        if let Some(path) = dirs.recovery_dir(&name)
            && !path.try_exists()?
        {
            return Ok(name);
        }
        second = second.saturating_add(1);
    }
    bail!("There is no free recovery folder name")
}

fn move_failed_archive(dirs: &AccountDirs, archive: &Path) -> Result<()> {
    let second = jiff::Timestamp::now().as_second();
    let mut destination = dirs.transfer_dir().join(format!("failed-{second}"));
    let mut attempt = 1;
    while destination.try_exists()? {
        destination = dirs
            .transfer_dir()
            .join(format!("failed-{second}-{attempt}"));
        attempt += 1;
    }
    create_dir_private(&destination)?;
    let failed_archive = destination.join("archive.db");
    for suffix in SIDECARS {
        move_if_present(&sidecar(archive, suffix), &sidecar(&failed_archive, suffix))?;
    }
    fs::rename(archive, &failed_archive).context("The failed archive could not be kept")?;
    fsync_dir(&destination)?;
    fsync_dir(&dirs.state)?;
    Ok(())
}

fn directory_size(path: &Path) -> Result<u64> {
    let mut total = 0u64;
    let mut pending = vec![path.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                pending.push(entry.path());
            } else if file_type.is_file() {
                total = total.saturating_add(entry.metadata()?.len());
            }
        }
    }
    Ok(total)
}

fn looks_like_sqlite(path: &Path) -> Result<bool> {
    let mut file = File::open(path)?;
    let mut header = [0u8; 16];
    let mut read = 0usize;
    while read < header.len() {
        match file.read(&mut header[read..])? {
            0 => break,
            count => read += count,
        }
    }
    Ok(read == header.len() && &header == SQLITE_HEADER)
}

fn remove_sqlite_files(path: &Path) -> Result<()> {
    remove_file_if_present(path)?;
    for suffix in SIDECARS {
        remove_file_if_present(&sidecar(path, suffix))?;
    }
    Ok(())
}

fn remove_file_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).context("A restore file could not be removed"),
    }
}

fn move_if_present(from: &Path, to: &Path) -> Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).context("A restore file could not be moved"),
    }
}

/// Replaces `to` with `from`. Unix renames over an existing file atomically;
/// Windows refuses, so the old file is removed first there.
fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    if to.try_exists()? {
        fs::remove_file(to)?;
    }
    fs::rename(from, to)
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut side = path.as_os_str().to_owned();
    side.push(suffix);
    PathBuf::from(side)
}

fn temporary_path(target: &Path) -> Result<PathBuf> {
    let name = target
        .file_name()
        .context("The backup file has no name")?
        .to_owned();
    let mut temporary = name;
    temporary.push(".part");
    Ok(target.with_file_name(temporary))
}

/// Whether `path` is a directory and not a symbolic link, so a recovery copy
/// can never point at another folder whose key would then be forgotten.
fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

fn create_dir_private(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn sync_file(path: &Path) -> Result<()> {
    OpenOptions::new().write(true).open(path)?.sync_all()?;
    Ok(())
}

#[cfg(unix)]
fn fsync_dir(path: &Path) -> Result<()> {
    File::open(path)?.sync_all()?;
    Ok(())
}

#[cfg(not(unix))]
fn fsync_dir(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    use crate::{
        model::{AccountId, Content, NewScheduled},
        paths::AppDirs,
    };

    const KEY_A: [u8; 32] = [0x11; 32];
    const KEY_B: [u8; 32] = [0x22; 32];
    const PASSPHRASE: &str = "correct horse battery staple";
    const SERVICE: &str = "app.zapwell.ZapWell";

    fn passphrase() -> backup::Passphrase {
        backup::Passphrase::new(PASSPHRASE).expect("the fixture passphrase is not empty")
    }

    fn mock() -> std::sync::Arc<keyring_core::mock::Store> {
        keyring_core::mock::Store::new().expect("the mock keyring opens")
    }

    fn account(root: &Path) -> AccountDirs {
        AppDirs::under(root).account(&AccountId::first())
    }

    fn seed(dirs: &AccountDirs, store: &dyn CredentialStoreApi, key: [u8; 32]) {
        dirs.ensure().unwrap();
        encryption::set_key_for_in(&dirs.archive_db(), &key, store).unwrap();
        let archive = Archive::open_encrypted_for_test(&dirs.archive_db(), &key).unwrap();
        for chat in 0..3 {
            let id = format!("{chat}@s.whatsapp.net");
            archive
                .ensure_chat(&id, &format!("Fixture {chat}"))
                .unwrap();
            for message in 0..4 {
                archive
                    .connection
                    .execute(
                        "INSERT INTO messages (chat, id, sender, from_me, timestamp, content)
                         VALUES (?1, ?2, ?3, 0, ?4, ?5)",
                        params![
                            id,
                            format!("m-{chat}-{message}"),
                            id,
                            message as i64 + 1,
                            serde_json::to_string(&Content::text("fixture")).unwrap()
                        ],
                    )
                    .unwrap();
            }
        }
    }

    fn secret(store: &dyn CredentialStoreApi, identity: &str) -> Option<Vec<u8>> {
        store
            .build(SERVICE, identity, None)
            .unwrap()
            .get_secret()
            .ok()
    }

    fn identity(path: &Path) -> String {
        encryption::archive_key_identity(path).unwrap()
    }

    fn schedule(dirs: &AccountDirs, key: &[u8; 32]) {
        let archive = Archive::open_encrypted_for_test(&dirs.archive_db(), key).unwrap();
        let chat = "0@s.whatsapp.net";
        archive.ensure_chat(chat, "Fixture 0").unwrap();
        archive
            .insert_scheduled(
                &[NewScheduled {
                    batch: "aaaaaaaaaaaaaaaa".into(),
                    position: 0,
                    chat: chat.into(),
                    created_at: 100,
                    due_at: 200,
                    body: Some("later".into()),
                    display: Some("later".into()),
                    mentions: Vec::new(),
                    quoting: None,
                    view_once: false,
                    attachments: Vec::new(),
                    dir: None,
                }],
                100,
            )
            .unwrap();
    }

    fn bundle_archive(root: &Path, key: [u8; 32], bytes: &[u8]) -> PathBuf {
        let path = root.join("fixture.zwb");
        let manifest = backup::Manifest {
            format: backup::FORMAT_VERSION,
            app_version: "0.24.4".into(),
            created_at: "2026-12-13T00:00:00Z".into(),
            account_label: "Fixture".into(),
            included: INCLUDED.iter().map(|item| (*item).to_owned()).collect(),
            excluded: EXCLUDED.iter().map(|item| (*item).to_owned()).collect(),
            archive: backup::ArchiveInfo {
                bytes: bytes.len() as u64,
                integrity: format!("sha256:{}", sha256_file_bytes(bytes)),
                sqlite_version: "3.54.1".into(),
                chats: 0,
                messages: 0,
            },
        };
        let mut out = Vec::new();
        let mut source = bytes;
        backup::write(
            &mut out,
            &passphrase(),
            &kdf_params(),
            &manifest,
            &key,
            &mut source,
            bytes.len() as u64,
            &AtomicBool::new(false),
            &mut |_, _| {},
        )
        .unwrap();
        fs::write(&path, out).unwrap();
        path
    }

    fn sha256_file_bytes(bytes: &[u8]) -> String {
        let digest = Sha256::digest(bytes);
        let mut text = String::new();
        for byte in digest {
            use std::fmt::Write as _;
            let _ = write!(text, "{byte:02x}");
        }
        text
    }

    fn prepare(dirs: &AccountDirs, bundle: &Path) -> Result<PreparedRestore> {
        prepare_restore(
            dirs,
            bundle,
            &passphrase(),
            &AtomicBool::new(false),
            &mut |_, _| {},
        )
    }

    fn with_mock_store<T>(test: impl FnOnce(&dyn CredentialStoreApi) -> T) -> T {
        let store = mock();
        test(store.as_ref())
    }

    #[test]
    fn a_snapshot_round_trips_into_the_archive_it_came_from() {
        let root = tempfile::tempdir().unwrap();
        with_mock_store(|store| {
            let dirs = account(root.path());
            seed(&dirs, store, KEY_A);
            let facts = inspect_archive(&dirs.archive_db(), &KEY_A, true).unwrap();
            let target = root.path().join("fixture.zwb");

            let written = write_snapshot_with_store(
                &dirs,
                &target,
                &passphrase(),
                "Fixture account",
                &AtomicBool::new(false),
                &mut |_, _| {},
                store,
            )
            .unwrap();
            assert_eq!(written, fs::metadata(&target).unwrap().len());
            assert!(!dirs.transfer_dir().join(SNAPSHOT_STAGING).exists());

            let prepared = prepare(&dirs, &target).unwrap();
            assert_eq!(prepared.manifest().account_label, "Fixture account");
            assert_eq!(prepared.manifest().archive.chats, facts.chats);
            assert_eq!(prepared.manifest().archive.messages, facts.messages);
            assert_eq!(prepared.manifest().format, backup::FORMAT_VERSION);
            assert!(prepared.staging.is_file());

            let destination = account(&root.path().join("destination"));
            let installed = install_with_store(&destination, prepared, store).unwrap();
            assert!(installed > 0);
            assert!(destination.archive_db().is_file());
            assert_eq!(
                secret(store, &identity(&destination.archive_db())),
                Some(KEY_A.to_vec())
            );
            let restored = inspect_archive(&destination.archive_db(), &KEY_A, true).unwrap();
            assert_eq!(restored.chats, facts.chats);
            assert_eq!(restored.messages, facts.messages);

            let marker = read_marker(&destination).unwrap().unwrap();
            assert_eq!(marker.phase, Phase::Installed);
            let recovery = destination.recovery_dir(&marker.recovery).unwrap();
            assert!(recovery.is_dir());
            let recovery_identity = marker.recovery_identity.clone().unwrap();

            // Opening the installed archive is what phase 2b does before finish.
            let _ = Archive::open_encrypted_for_test(&destination.archive_db(), &KEY_A).unwrap();
            assert!(finish_with_store(&destination, store).unwrap().is_some());
            assert!(!recovery.exists());
            assert!(read_marker(&destination).unwrap().is_none());
            assert!(secret(store, &recovery_identity).is_none());
        });
    }

    #[test]
    fn a_snapshot_pins_the_wal_it_started_from() {
        let root = tempfile::tempdir().unwrap();
        with_mock_store(|store| {
            let dirs = account(root.path());
            seed(&dirs, store, KEY_A);
            let writer = Archive::open_encrypted_for_test(&dirs.archive_db(), &KEY_A).unwrap();
            writer
                .connection
                .execute_batch("PRAGMA wal_autocheckpoint = 0;")
                .unwrap();
            let before: i64 = writer
                .connection
                .query_row("SELECT count(*) FROM messages", [], |row| row.get(0))
                .unwrap();

            let reader = encryption::read_only(&dirs.archive_db(), &KEY_A).unwrap();
            reader.execute_batch("BEGIN DEFERRED").unwrap();
            let pinned: i64 = reader
                .query_row("SELECT count(*) FROM messages", [], |row| row.get(0))
                .unwrap();
            assert_eq!(pinned, before);
            writer
                .connection
                .execute(
                    "INSERT INTO messages (chat, id, sender, from_me, timestamp, content)
                     VALUES ('0@s.whatsapp.net', 'late', '0@s.whatsapp.net', 0, 99, ?1)",
                    params![serde_json::to_string(&Content::text("late")).unwrap()],
                )
                .unwrap();
            assert!(dirs.archive_db().with_extension("db-wal").exists());

            let staging = dirs.transfer_dir().join(SNAPSHOT_STAGING);
            remove_sqlite_files(&staging).unwrap();
            create_dir_private(&dirs.transfer_dir()).unwrap();
            copy_snapshot(
                &reader,
                &staging,
                &KEY_A,
                &AtomicBool::new(false),
                &mut |_, _| {},
            )
            .unwrap();
            let facts = inspect_archive(&staging, &KEY_A, true).unwrap();
            assert_eq!(facts.messages, u64::try_from(pinned).unwrap());
            assert!(!staging.with_extension("db-wal").exists());
        });
    }

    #[test]
    fn a_wal_archive_snapshots_without_its_wal() {
        let root = tempfile::tempdir().unwrap();
        with_mock_store(|store| {
            let dirs = account(root.path());
            seed(&dirs, store, KEY_A);
            let writer = Archive::open_encrypted_for_test(&dirs.archive_db(), &KEY_A).unwrap();
            writer
                .connection
                .execute_batch("PRAGMA wal_autocheckpoint = 0;")
                .unwrap();
            for index in 0..20 {
                writer
                    .connection
                    .execute(
                        "INSERT INTO messages (chat, id, sender, from_me, timestamp, content)
                         VALUES ('0@s.whatsapp.net', ?1, '0@s.whatsapp.net', 0, ?2, ?3)",
                        params![
                            format!("wal-{index}"),
                            100 + index,
                            serde_json::to_string(&Content::text("wal")).unwrap()
                        ],
                    )
                    .unwrap();
            }
            assert!(dirs.archive_db().with_extension("db-wal").exists());
            let target = root.path().join("wal.zwb");
            write_snapshot_with_store(
                &dirs,
                &target,
                &passphrase(),
                "WAL",
                &AtomicBool::new(false),
                &mut |_, _| {},
                store,
            )
            .unwrap();
            let prepared = prepare(&dirs, &target).unwrap();
            let facts = inspect_archive(&prepared.staging, &prepared.key, true).unwrap();
            assert_eq!(facts.messages, 32);
            assert!(!prepared.staging.with_extension("db-wal").exists());
        });
    }

    #[test]
    fn an_unusable_archive_is_refused_without_leaving_staging() {
        let root = tempfile::tempdir().unwrap();
        with_mock_store(|store| {
            let dirs = account(root.path());
            dirs.ensure().unwrap();
            let target = root.path().join("fixture.zwb");
            let attempt = |dirs: &AccountDirs| {
                write_snapshot_with_store(
                    dirs,
                    &target,
                    &passphrase(),
                    "Fixture",
                    &AtomicBool::new(false),
                    &mut |_, _| {},
                    store,
                )
            };
            assert!(attempt(&dirs).is_err(), "a missing archive was accepted");
            assert!(!target.exists());
            assert!(!dirs.transfer_dir().join(SNAPSHOT_STAGING).exists());

            fs::write(dirs.archive_db(), b"").unwrap();
            assert!(attempt(&dirs).is_err(), "an empty archive was accepted");

            let plain = Connection::open(dirs.archive_db()).unwrap();
            plain
                .execute_batch("CREATE TABLE chats (id TEXT);")
                .unwrap();
            drop(plain);
            assert!(attempt(&dirs).is_err(), "a plaintext archive was accepted");

            let damaged = root.path().join("damaged.db");
            seed(&account(&root.path().join("damaged")), store, KEY_A);
            fs::copy(account(&root.path().join("damaged")).archive_db(), &damaged).unwrap();
            let mut bytes = fs::read(&damaged).unwrap();
            let last = bytes.len() - 1;
            bytes[last] ^= 0xff;
            fs::write(&damaged, bytes).unwrap();
            let damaged_dirs = AccountDirs {
                id: AccountId::first(),
                state: root.path().join("damaged-state"),
                cache: root.path().join("damaged-cache"),
            };
            damaged_dirs.ensure().unwrap();
            fs::rename(&damaged, damaged_dirs.archive_db()).unwrap();
            encryption::set_key_for_in(&damaged_dirs.archive_db(), &KEY_A, store).unwrap();
            assert!(
                attempt(&damaged_dirs).is_err(),
                "a damaged archive was accepted"
            );
            assert!(!damaged_dirs.transfer_dir().join(SNAPSHOT_STAGING).exists());
            assert!(!target.exists());

            // A keyring entry that does not match the archive is a wrong key.
            let wrong = account(&root.path().join("wrong"));
            seed(&wrong, store, KEY_A);
            encryption::set_key_for_in(&wrong.archive_db(), &KEY_B, store).unwrap();
            assert!(attempt(&wrong).is_err(), "a wrong key was accepted");
            assert!(!wrong.transfer_dir().join(SNAPSHOT_STAGING).exists());
        });
    }

    #[test]
    fn a_cancelled_snapshot_leaves_no_partial_bundle() {
        let root = tempfile::tempdir().unwrap();
        with_mock_store(|store| {
            let dirs = account(root.path());
            seed(&dirs, store, KEY_A);
            let target = root.path().join("fixture.zwb");
            let cancelled = AtomicBool::new(true);
            let result = write_snapshot_with_store(
                &dirs,
                &target,
                &passphrase(),
                "Fixture",
                &cancelled,
                &mut |_, _| {},
                store,
            );
            assert!(result.is_err());
            assert!(!target.exists());
            assert!(!dirs.transfer_dir().join(SNAPSHOT_STAGING).exists());
            assert!(!root.path().join("fixture.zwb.part").exists());
        });
    }

    #[test]
    fn a_wrong_passphrase_or_damaged_bundle_leaves_no_staging() {
        let root = tempfile::tempdir().unwrap();
        with_mock_store(|store| {
            let source = account(&root.path().join("source"));
            seed(&source, store, KEY_A);
            let target = root.path().join("fixture.zwb");
            write_snapshot_with_store(
                &source,
                &target,
                &passphrase(),
                "Fixture",
                &AtomicBool::new(false),
                &mut |_, _| {},
                store,
            )
            .unwrap();
            let destination = account(&root.path().join("destination"));
            destination.ensure().unwrap();

            let wrong = backup::Passphrase::new("wrong passphrase").unwrap();
            let result = prepare_restore(
                &destination,
                &target,
                &wrong,
                &AtomicBool::new(false),
                &mut |_, _| {},
            );
            assert!(result.is_err());
            assert!(!destination.transfer_dir().join(RESTORE_FOLDER).exists());

            let mut bytes = fs::read(&target).unwrap();
            let last = bytes.len() - 1;
            bytes[last] ^= 0x01;
            let damaged = root.path().join("damaged.zwb");
            fs::write(&damaged, bytes).unwrap();
            let result = prepare(&destination, &damaged);
            assert!(result.is_err());
            assert!(!destination.transfer_dir().join(RESTORE_FOLDER).exists());
        });
    }

    #[test]
    fn a_bundle_without_the_core_tables_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let foreign = root.path().join("foreign.db");
        let connection = encryption::create_keyed(&foreign, &KEY_A).unwrap();
        connection
            .execute_batch("CREATE TABLE notes (value TEXT);")
            .unwrap();
        drop(connection);
        let bundle = bundle_archive(root.path(), KEY_A, &fs::read(&foreign).unwrap());

        let dirs = account(&root.path().join("destination"));
        dirs.ensure().unwrap();
        assert!(prepare(&dirs, &bundle).is_err());
        assert!(!dirs.transfer_dir().join(RESTORE_FOLDER).exists());
    }

    #[test]
    fn a_plaintext_archive_bundle_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let plain = root.path().join("plain.db");
        let connection = Connection::open(&plain).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE chats (id TEXT); CREATE TABLE messages (chat TEXT, id TEXT);",
            )
            .unwrap();
        drop(connection);
        let bundle = bundle_archive(root.path(), KEY_A, &fs::read(&plain).unwrap());
        let dirs = account(&root.path().join("destination"));
        dirs.ensure().unwrap();
        let error = match prepare(&dirs, &bundle) {
            Ok(_) => panic!("a plaintext archive bundle was accepted"),
            Err(error) => error,
        };
        assert!(
            format!("{error:#}").contains("encrypted archive"),
            "{error:#}"
        );
        assert!(!dirs.transfer_dir().join(RESTORE_FOLDER).exists());
    }

    #[test]
    fn preparing_suspends_due_scheduled_sends_in_the_staged_copy() {
        let root = tempfile::tempdir().unwrap();
        with_mock_store(|store| {
            let source = account(&root.path().join("source"));
            seed(&source, store, KEY_A);
            schedule(&source, &KEY_A);
            let target = root.path().join("fixture.zwb");
            write_snapshot_with_store(
                &source,
                &target,
                &passphrase(),
                "Fixture",
                &AtomicBool::new(false),
                &mut |_, _| {},
                store,
            )
            .unwrap();
            let prepared = prepare(&source, &target).unwrap();
            // The staged copy is in DELETE mode, so opening it for a read is
            // enough to inspect the suspended rows.
            let connection = encryption::read_only(&prepared.staging, &prepared.key).unwrap();
            let (status, error, next): (String, Option<String>, i64) = connection
                .query_row(
                    "SELECT status, error, next_attempt_at FROM scheduled_messages",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!(status, "failed");
            assert_eq!(error.as_deref(), Some("interrupted"));
            assert!(next > 0);
            assert!(!prepared.staging.with_extension("db-wal").exists());
        });
    }

    #[test]
    fn install_keeps_the_old_archive_and_key_in_recovery() {
        let root = tempfile::tempdir().unwrap();
        with_mock_store(|store| {
            let source = account(&root.path().join("source"));
            seed(&source, store, KEY_B);
            let target = root.path().join("fixture.zwb");
            write_snapshot_with_store(
                &source,
                &target,
                &passphrase(),
                "Source",
                &AtomicBool::new(false),
                &mut |_, _| {},
                store,
            )
            .unwrap();

            let destination = account(&root.path().join("destination"));
            seed(&destination, store, KEY_A);
            fs::create_dir_all(destination.scheduled_dir().join("aaaaaaaaaaaaaaaa-0")).unwrap();
            fs::write(
                destination
                    .scheduled_dir()
                    .join("aaaaaaaaaaaaaaaa-0/photo.jpg"),
                b"fixture",
            )
            .unwrap();

            let prepared = prepare(&destination, &target).unwrap();
            let installed = install_with_store(&destination, prepared, store).unwrap();
            assert!(installed > 0);

            let marker = read_marker(&destination).unwrap().unwrap();
            assert_eq!(marker.phase, Phase::Installed);
            assert_eq!(
                secret(store, &identity(&destination.archive_db())),
                Some(KEY_B.to_vec())
            );
            let recovery = destination.recovery_dir(&marker.recovery).unwrap();
            assert!(recovery.join("archive.db").is_file());
            assert!(
                recovery
                    .join("scheduled/aaaaaaaaaaaaaaaa-0/photo.jpg")
                    .is_file()
            );
            let recovery_identity = identity(&recovery.join("archive.db"));
            assert_eq!(secret(store, &recovery_identity), Some(KEY_A.to_vec()));
            assert!(inspect_archive(&recovery.join("archive.db"), &KEY_A, true).is_ok());

            let facts = inspect_archive(&destination.archive_db(), &KEY_B, true).unwrap();
            assert_eq!(facts.messages, 12);
            let _ = Archive::open_encrypted_for_test(&destination.archive_db(), &KEY_B).unwrap();
            assert!(finish_with_store(&destination, store).unwrap().unwrap() > 0);
            assert!(!recovery.exists());
            assert!(read_marker(&destination).unwrap().is_none());
            assert!(secret(store, &recovery_identity).is_none());
        });
    }

    #[test]
    fn resume_marks_an_installed_swap_ready_when_the_new_archive_opens() {
        let root = tempfile::tempdir().unwrap();
        with_mock_store(|store| {
            let dirs = account(root.path());
            seed(&dirs, store, KEY_B);
            let recovery = dirs.recovery_dir("recovery-1").unwrap();
            fs::create_dir_all(&recovery).unwrap();
            fs::write(recovery.join("archive.db"), b"old").unwrap();
            encryption::set_key_for_in(&recovery.join("archive.db"), &KEY_A, store).unwrap();
            let marker = Marker {
                phase: Phase::Installing,
                recovery: "recovery-1".into(),
                recovery_identity: Some(identity(&recovery.join("archive.db"))),
            };
            write_marker(&dirs, &marker).unwrap();

            resume_before_open_with_store(&dirs, store).unwrap();
            let marker = read_marker(&dirs).unwrap().unwrap();
            assert_eq!(marker.phase, Phase::Installed);
            assert!(dirs.archive_db().is_file());
            assert!(recovery.join("archive.db").is_file());
        });
    }

    #[test]
    fn resume_undoes_an_installation_with_no_archive_in_place() {
        let root = tempfile::tempdir().unwrap();
        with_mock_store(|store| {
            let dirs = account(root.path());
            dirs.ensure().unwrap();
            let old = account(&root.path().join("old"));
            seed(&old, store, KEY_A);
            fs::create_dir_all(dirs.scheduled_dir().join("aaaaaaaaaaaaaaaa-0")).unwrap();
            fs::write(
                dirs.scheduled_dir().join("aaaaaaaaaaaaaaaa-0/photo.jpg"),
                b"fixture",
            )
            .unwrap();
            let recovery = dirs.recovery_dir("recovery-2").unwrap();
            fs::create_dir_all(&recovery).unwrap();
            fs::rename(old.archive_db(), recovery.join("archive.db")).unwrap();
            fs::rename(dirs.scheduled_dir(), recovery.join("scheduled")).unwrap();
            encryption::set_key_for_in(&recovery.join("archive.db"), &KEY_A, store).unwrap();
            let marker = Marker {
                phase: Phase::Installing,
                recovery: "recovery-2".into(),
                recovery_identity: Some(identity(&recovery.join("archive.db"))),
            };
            write_marker(&dirs, &marker).unwrap();
            encryption::set_key_for_in(&dirs.archive_db(), &KEY_B, store).unwrap();

            resume_before_open_with_store(&dirs, store).unwrap();
            assert!(read_marker(&dirs).unwrap().is_none());
            assert!(!recovery.exists());
            assert!(dirs.archive_db().is_file());
            assert!(inspect_archive(&dirs.archive_db(), &KEY_A, true).is_ok());
            assert_eq!(
                secret(store, &identity(&dirs.archive_db())),
                Some(KEY_A.to_vec())
            );
            assert!(
                dirs.scheduled_dir()
                    .join("aaaaaaaaaaaaaaaa-0/photo.jpg")
                    .is_file()
            );
        });
    }

    #[test]
    fn resume_undoes_when_the_current_key_does_not_open_the_archive() {
        let root = tempfile::tempdir().unwrap();
        with_mock_store(|store| {
            let dirs = account(root.path());
            seed(&dirs, store, KEY_B);
            let old = account(&root.path().join("old"));
            seed(&old, store, KEY_A);
            let old_bytes = fs::read(old.archive_db()).unwrap();
            let recovery = dirs.recovery_dir("recovery-3").unwrap();
            fs::create_dir_all(&recovery).unwrap();
            fs::write(recovery.join("archive.db"), &old_bytes).unwrap();
            encryption::set_key_for_in(&recovery.join("archive.db"), &KEY_A, store).unwrap();
            // The destination still says KEY_A even though its archive is
            // KEY_B, so it cannot be opened as it stands.
            encryption::set_key_for_in(&dirs.archive_db(), &KEY_A, store).unwrap();
            let marker = Marker {
                phase: Phase::Installing,
                recovery: "recovery-3".into(),
                recovery_identity: Some(identity(&recovery.join("archive.db"))),
            };
            write_marker(&dirs, &marker).unwrap();

            resume_before_open_with_store(&dirs, store).unwrap();
            assert!(read_marker(&dirs).unwrap().is_none());
            assert!(!recovery.exists());
            assert_eq!(fs::read(dirs.archive_db()).unwrap(), old_bytes);
            assert_eq!(
                secret(store, &identity(&dirs.archive_db())),
                Some(KEY_A.to_vec())
            );
            assert!(inspect_archive(&dirs.archive_db(), &KEY_A, true).is_ok());
            let failed: Vec<PathBuf> = fs::read_dir(dirs.transfer_dir())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with("failed-"))
                })
                .collect();
            assert_eq!(failed.len(), 1);
            assert!(failed[0].join("archive.db").is_file());
        });
    }

    #[test]
    fn resume_undoes_sidecars_stranded_before_the_archive_moved() {
        let root = tempfile::tempdir().unwrap();
        with_mock_store(|store| {
            let dirs = account(root.path());
            seed(&dirs, store, KEY_A);
            let recovery = dirs.recovery_dir("recovery-5").unwrap();
            fs::create_dir_all(&recovery).unwrap();
            fs::write(recovery.join("archive.db-wal"), b"pending pages").unwrap();
            encryption::set_key_for_in(&recovery.join("archive.db"), &KEY_A, store).unwrap();
            let marker = Marker {
                phase: Phase::Installing,
                recovery: "recovery-5".into(),
                recovery_identity: Some(identity(&recovery.join("archive.db"))),
            };
            write_marker(&dirs, &marker).unwrap();

            resume_before_open_with_store(&dirs, store).unwrap();
            assert!(read_marker(&dirs).unwrap().is_none());
            assert!(!recovery.exists());
            assert_eq!(
                fs::read(dirs.archive_db().with_extension("db-wal")).unwrap(),
                b"pending pages"
            );
            assert!(inspect_archive(&dirs.archive_db(), &KEY_A, true).is_ok());
        });
    }

    #[test]
    fn undo_restores_the_archive_and_its_key() {
        let root = tempfile::tempdir().unwrap();
        with_mock_store(|store| {
            let dirs = account(root.path());
            seed(&dirs, store, KEY_B);
            let old = account(&root.path().join("old"));
            seed(&old, store, KEY_A);
            let old_bytes = fs::read(old.archive_db()).unwrap();
            let recovery = dirs.recovery_dir("recovery-4").unwrap();
            fs::create_dir_all(&recovery).unwrap();
            fs::write(recovery.join("archive.db"), &old_bytes).unwrap();
            encryption::set_key_for_in(&recovery.join("archive.db"), &KEY_A, store).unwrap();
            let recovery_identity = identity(&recovery.join("archive.db"));
            let marker = Marker {
                phase: Phase::Installing,
                recovery: "recovery-4".into(),
                recovery_identity: Some(recovery_identity.clone()),
            };
            write_marker(&dirs, &marker).unwrap();

            undo_with_store(&dirs, &marker, store).unwrap();
            assert!(read_marker(&dirs).unwrap().is_none());
            assert!(!recovery.exists());
            assert_eq!(fs::read(dirs.archive_db()).unwrap(), old_bytes);
            assert!(
                inspect_archive(&dirs.archive_db(), &KEY_A, true).is_ok(),
                "the old key opens the restored archive"
            );
            assert!(secret(store, &recovery_identity).is_none());
        });
    }

    #[test]
    fn forgetting_a_recovery_clears_directories_keys_and_marker() {
        let root = tempfile::tempdir().unwrap();
        with_mock_store(|store| {
            let dirs = account(root.path());
            dirs.ensure().unwrap();
            let mut identities = Vec::new();
            for name in ["recovery-1", "recovery-2"] {
                let recovery = dirs.recovery_dir(name).unwrap();
                fs::create_dir_all(recovery.join("scheduled")).unwrap();
                fs::write(recovery.join("archive.db"), b"old").unwrap();
                fs::write(recovery.join("scheduled/item"), b"fixture").unwrap();
                encryption::set_key_for_in(&recovery.join("archive.db"), &KEY_A, store).unwrap();
                identities.push((name, identity(&recovery.join("archive.db"))));
            }
            let marker = Marker {
                phase: Phase::Installed,
                recovery: "recovery-1".into(),
                recovery_identity: Some(identities[0].1.clone()),
            };
            write_marker(&dirs, &marker).unwrap();
            let staging = dirs.transfer_dir().join(RESTORE_FOLDER);
            fs::create_dir_all(&staging).unwrap();
            fs::write(staging.join(RESTORE_STAGING), b"staged").unwrap();

            forget_recovery_with_store(&dirs, Some(store)).unwrap();
            assert!(read_marker(&dirs).unwrap().is_none());
            assert!(!staging.exists());
            for (name, identity) in identities {
                let recovery = dirs.recovery_dir(name).unwrap();
                assert!(!recovery.exists(), "{name} remains");
                assert!(secret(store, &identity).is_none(), "{name}'s key remains");
            }
        });
    }

    #[test]
    fn pending_reports_the_marker_without_changing_it() {
        let root = tempfile::tempdir().unwrap();
        let dirs = account(root.path());
        dirs.ensure().unwrap();
        assert_eq!(pending(&dirs), None);
        let marker = Marker {
            phase: Phase::Installing,
            recovery: "recovery-9".into(),
            recovery_identity: None,
        };
        write_marker(&dirs, &marker).unwrap();
        assert_eq!(
            pending(&dirs),
            Some(Pending {
                phase: PendingPhase::Installing,
                recovery: "recovery-9".into(),
            })
        );
        assert!(dirs.restore_marker().is_file());
    }
}

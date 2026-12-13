//! Where ZapWell keeps its files.
//!
//! Configuration, session state, and caches use separate standard platform
//! directories. Clearing a cache does not remove device keys.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;

use crate::model::AccountId;

/// Environment variables that replace one standard directory each, for setups
/// that keep data outside the home directory (#1147). They hold absolute
/// paths; a relative or empty value is ignored with a warning.
const ENV_CONFIG: &str = "ZAPWELL_CONFIG_DIR";
const ENV_STATE: &str = "ZAPWELL_STATE_DIR";
const ENV_CACHE: &str = "ZAPWELL_CACHE_DIR";
const ENV_RUNTIME: &str = "ZAPWELL_RUNTIME_DIR";

#[derive(Clone, Debug)]
pub struct AppDirs {
    pub config: PathBuf,
    pub state: PathBuf,
    pub cache: PathBuf,
    /// Shared data files, such as the bundled speech model.
    pub data: PathBuf,
    /// Per-user directory for the single-instance lock and control socket.
    pub runtime: PathBuf,
}

/// The `ZAPWELL_*_DIR` replacements that were usable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Overrides {
    config: Option<PathBuf>,
    state: Option<PathBuf>,
    cache: Option<PathBuf>,
    runtime: Option<PathBuf>,
}

impl Overrides {
    fn from_lookup(mut lookup: impl FnMut(&str) -> Option<OsString>) -> Self {
        let mut absolute = |key: &str| -> Option<PathBuf> {
            let value = lookup(key).filter(|value| !value.is_empty())?;
            let path = PathBuf::from(value);
            if path.is_absolute() {
                Some(path)
            } else {
                log::warn!("ignoring {key}={path:?}: the path must be absolute");
                None
            }
        };
        Self {
            config: absolute(ENV_CONFIG),
            state: absolute(ENV_STATE),
            cache: absolute(ENV_CACHE),
            runtime: absolute(ENV_RUNTIME),
        }
    }
}

impl AppDirs {
    pub fn discover() -> Self {
        // Read once: a variable set or cleared later must not move files an
        // already running copy has open.
        Self::discover_with(|key| std::env::var_os(key))
    }

    fn discover_with(lookup: impl FnMut(&str) -> Option<OsString>) -> Self {
        let overrides = Overrides::from_lookup(lookup);
        let platform = Self::of("zapwell");
        let fallback = std::env::current_dir().unwrap_or_default();
        let pick = |over: Option<PathBuf>, from: fn(&Self) -> &PathBuf, name: &str| {
            over.or_else(|| platform.as_ref().map(|dirs| from(dirs).clone()))
                .unwrap_or_else(|| fallback.join(name))
        };
        Self {
            config: pick(overrides.config, |dirs| &dirs.config, "zapwell-config"),
            state: pick(overrides.state, |dirs| &dirs.state, "zapwell-state"),
            cache: pick(overrides.cache, |dirs| &dirs.cache, "zapwell-cache"),
            data: platform
                .as_ref()
                .map(|dirs| dirs.data.clone())
                .unwrap_or_else(|| fallback.join("zapwell-data")),
            runtime: pick(overrides.runtime, |dirs| &dirs.runtime, "zapwell-run"),
        }
    }

    /// Standard platform directories for the app.
    fn of(name: &str) -> Option<Self> {
        Self::of_with("app", "zapwell", name)
    }

    /// Standard platform directories for one name under a given identifier.
    fn of_with(qualifier: &str, organization: &str, name: &str) -> Option<Self> {
        let project = ProjectDirs::from(qualifier, organization, name)?;
        let state = project
            .state_dir()
            .map(|path| path.to_path_buf())
            .unwrap_or_else(|| project.data_local_dir().to_path_buf());
        Some(Self {
            config: project.config_dir().to_path_buf(),
            data: project.data_dir().to_path_buf(),
            runtime: runtime_dir(&project, &state),
            state,
            cache: project.cache_dir().to_path_buf(),
        })
    }

    /// Adopts earlier names, newest first, without replacing existing data.
    /// Call only after acquiring the instance guard, and never for demo runs.
    pub fn adopt_previous_names(&self) -> std::io::Result<()> {
        // Every earlier name kept its files under the same author identifier.
        for name in ["zapfast", "fastsapp", "fastwhatsapp"] {
            if let Some(old) = Self::of_with("me", "paolino", name) {
                self.adopt(&old)?;
            }
            if let (Some(from), Some(to)) =
                (eframe::storage_dir(name), eframe::storage_dir("zapwell"))
            {
                adopt_directory(&from, &to)?;
            }
        }
        Ok(())
    }

    fn adopt(&self, old: &Self) -> std::io::Result<()> {
        for (from, to) in [
            (&old.config, &self.config),
            (&old.state, &self.state),
            (&old.cache, &self.cache),
        ] {
            adopt_directory(from, to)?;
        }
        Ok(())
    }

    /// Places all data under one directory for tests and temporary runs.
    pub fn under(root: &std::path::Path) -> Self {
        Self {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
            data: root.join("data"),
            runtime: root.join("run"),
        }
    }

    pub fn settings_file(&self) -> PathBuf {
        self.config.join("settings.json")
    }

    /// Ordered list of account ids and the active one.
    pub fn accounts_file(&self) -> PathBuf {
        self.config.join("accounts.json")
    }

    pub fn account(&self, id: &AccountId) -> AccountDirs {
        assert!(
            AccountId::is_safe(id.as_str()),
            "account id is not a safe folder name"
        );
        AccountDirs {
            id: id.clone(),
            state: self.state.join("accounts").join(id.as_str()),
            cache: self.cache.join("accounts").join(id.as_str()),
        }
    }

    /// Session files at the app root, used by tests that have not moved into
    /// `accounts/<id>/`.
    pub fn as_account(&self) -> AccountDirs {
        AccountDirs {
            id: AccountId::first(),
            state: self.state.clone(),
            cache: self.cache.clone(),
        }
    }

    /// Moves a single-account layout (databases at the root of the state
    /// directory) into `accounts/1/`.
    ///
    /// The archive is the only copy of the history, so nothing moves unless
    /// all of it can: a file already waiting at the destination stops the
    /// move before anything changes, and an encrypted archive moves only once
    /// its keyring key has been copied to the new folder's identity and read
    /// back. SQLite's side files move before their database, so an
    /// interrupted move is finished by the next start rather than leaving a
    /// write-ahead log behind.
    ///
    /// When the account folder already holds a linked session, the files at
    /// the root are not a setup waiting to move: nothing here writes there,
    /// so a build from before 0.19 made them after the move (#620). Both stay
    /// as they are and the account folder is the one used.
    pub fn adopt_single_account(&self) -> std::io::Result<()> {
        self.adopt_single_account_with(|from, to| {
            crate::archive::copy_archive_key(from, to)
                .map_err(|error| std::io::Error::other(format!("{error:#}")))
        })
    }

    fn adopt_single_account_with(
        &self,
        copy_key: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        // Side files first: a database is only moved after its log.
        const DATABASES: [&str; 8] = [
            "session.db-wal",
            "session.db-shm",
            "session.db-journal",
            "session.db",
            "archive.db-wal",
            "archive.db-shm",
            "archive.db-journal",
            "archive.db",
        ];
        let pending: Vec<&str> = DATABASES
            .into_iter()
            .filter(|name| self.state.join(name).exists())
            .collect();
        let dest = self.account(&AccountId::first());
        if !pending.is_empty() && dest.session_db().exists() {
            log::warn!(
                "single-account files beside a linked account folder are left alone: an older \
                 ZapWell may still be installed"
            );
            return Ok(());
        }
        if !pending.is_empty() {
            self.adopt_databases(&dest, &pending, copy_key)?;
        }
        // Caches and pictures carry no key; an interrupted move finishes here.
        adopt_directory(&self.state.join("stickers"), &dest.saved_sticker_dir())?;
        adopt_directory(&self.cache.join("media"), &dest.media_cache_dir())?;
        adopt_directory(&self.cache.join("avatars"), &dest.avatar_cache_dir())?;
        adopt_directory(&self.cache.join("stickers"), &dest.sticker_cache_dir())?;
        for extension in ["jpg", "png", "webp", "gif"] {
            move_file(
                &self.state.join(format!("wallpaper.{extension}")),
                &dest.wallpaper_file(extension),
            )?;
        }
        Ok(())
    }

    fn adopt_databases(
        &self,
        dest: &AccountDirs,
        pending: &[&str],
        copy_key: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        dest.ensure()?;
        // Refuse to mix two setups. Only an unrelated earlier file can be in
        // the way: a rename leaves nothing behind at its source.
        let mut blocked: Vec<PathBuf> = pending
            .iter()
            .map(|name| dest.state.join(name))
            .filter(|to| to.exists())
            .collect();
        if self.state.join("stickers").is_dir() && dest.saved_sticker_dir().exists() {
            blocked.push(dest.saved_sticker_dir());
        }
        if !blocked.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!(
                    "{} holds a single-account setup, but {} already exists. Nothing was moved; move one of them away and start ZapWell again",
                    self.state.display(),
                    blocked[0].display()
                ),
            ));
        }
        let legacy_archive = self.state.join("archive.db");
        if legacy_archive.exists() {
            copy_key(&legacy_archive, &dest.archive_db()).map_err(|error| {
                std::io::Error::other(format!(
                    "Could not move the archive's key to the new account folder, so the archive was left where it is: {error}"
                ))
            })?;
        }
        for name in pending {
            std::fs::rename(self.state.join(name), dest.state.join(name))?;
        }
        // Make the renames durable before anything opens the databases.
        #[cfg(unix)]
        for dir in [&self.state, &dest.state] {
            std::fs::File::open(dir)?.sync_all()?;
        }
        Ok(())
    }

    /// whatsapp-rust device identity, Signal sessions, and state keys.
    /// Deleting this database unlinks the computer.
    pub fn session_db(&self) -> PathBuf {
        self.state.join("session.db")
    }

    /// Local message archive.
    pub fn archive_db(&self) -> PathBuf {
        self.state.join("archive.db")
    }

    /// Current-run log, replaced at startup.
    pub fn log_file(&self) -> PathBuf {
        self.state.join("zapwell.log")
    }

    /// Panic log written before process exit.
    pub fn panic_log(&self) -> PathBuf {
        self.state.join("panic.log")
    }

    /// Downloaded attachments keyed by message id.
    pub fn media_cache_dir(&self) -> PathBuf {
        self.cache.join("media")
    }

    /// Profile pictures keyed by chat.
    pub fn avatar_cache_dir(&self) -> PathBuf {
        self.cache.join("avatars")
    }

    /// Recent phone stickers keyed by file hash.
    pub fn sticker_cache_dir(&self) -> PathBuf {
        self.cache.join("stickers")
    }

    /// Saved stickers keyed by content hash. These are user data, not cache.
    pub fn saved_sticker_dir(&self) -> PathBuf {
        self.state.join("stickers")
    }

    /// ZapWell's copy of the chosen chat wallpaper image. User data, so it
    /// sits beside saved stickers rather than in the cache.
    pub fn wallpaper_file(&self, extension: &str) -> PathBuf {
        self.state.join(format!("wallpaper.{extension}"))
    }

    /// Cached profile-picture path. `full` selects the info-dialog size.
    pub fn avatar_file(&self, id: &str, full: bool) -> PathBuf {
        let stem: String = id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        self.avatar_cache_dir()
            .join(format!("{stem}{}.jpg", if full { "-full" } else { "" }))
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        for dir in [&self.config, &self.state, &self.cache] {
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(true);
            // Create new directories privately, even with a permissive umask.
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(dir)?;
            restrict_directory(dir)?;
        }
        Ok(())
    }
}

/// Per-account session, archive, stickers, and caches.
#[derive(Clone, Debug)]
pub struct AccountDirs {
    pub id: AccountId,
    pub state: PathBuf,
    pub cache: PathBuf,
}

impl AccountDirs {
    pub fn ensure(&self) -> std::io::Result<()> {
        for dir in [&self.state, &self.cache] {
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(dir)?;
            restrict_directory(dir)?;
        }
        Ok(())
    }

    /// whatsapp-rust device identity. Deleting this database unlinks the account.
    pub fn session_db(&self) -> PathBuf {
        self.state.join("session.db")
    }

    pub fn archive_db(&self) -> PathBuf {
        self.state.join("archive.db")
    }

    pub fn settings_file(&self) -> PathBuf {
        self.state.join("settings.json")
    }

    pub fn media_cache_dir(&self) -> PathBuf {
        self.cache.join("media")
    }

    pub fn avatar_cache_dir(&self) -> PathBuf {
        self.cache.join("avatars")
    }

    pub fn sticker_cache_dir(&self) -> PathBuf {
        self.cache.join("stickers")
    }

    /// Transcripts of this account's voice messages, in the direct mode.
    pub fn ai_transcript_cache_dir(&self) -> PathBuf {
        self.cache.join("ai_transcripts")
    }

    /// Private per-run workspaces for a command-line AI tool. A run never
    /// reads a configuration planted in the shared temporary directory.
    pub fn ai_cli_dir(&self) -> PathBuf {
        self.cache.join("ai_cli")
    }

    pub fn saved_sticker_dir(&self) -> PathBuf {
        self.state.join("stickers")
    }

    /// Copies of attachments waiting for a scheduled send. They are message
    /// content, so they sit beside saved stickers in the state directory.
    pub fn scheduled_dir(&self) -> PathBuf {
        self.state.join("scheduled")
    }

    /// Scratch space for a backup snapshot or a restore being prepared. It
    /// never holds a key; every file written here is private.
    pub fn transfer_dir(&self) -> PathBuf {
        self.state.join("transfers")
    }

    /// The marker that records a restore in progress, inside the transfer
    /// folder.
    pub fn restore_marker(&self) -> PathBuf {
        self.transfer_dir().join("restore.json")
    }

    /// A recovery folder by its strict name, or `None` when the name is not
    /// exactly `recovery-<digits>` and could climb out of the state folder.
    pub fn recovery_dir(&self, name: &str) -> Option<PathBuf> {
        is_recovery_name(name).then(|| self.state.join(name))
    }

    /// Every recovery folder in the state folder, by name.
    pub fn recovery_dirs(&self) -> std::io::Result<Vec<(String, PathBuf)>> {
        let mut found = Vec::new();
        let entries = match std::fs::read_dir(&self.state) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(found),
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if is_recovery_name(&name) {
                found.push((name, entry.path()));
            }
        }
        found.sort();
        Ok(found)
    }

    /// One scheduled item's folder, which holds its attachments, or `None`
    /// when `name` is not exactly `<16 hex>-<1..3 digits>`. The check is
    /// strict so a stored name can never climb out of [`Self::scheduled_dir`].
    pub fn scheduled_item_dir(&self, name: &str) -> Option<PathBuf> {
        let bytes = name.as_bytes();
        if !(18..=20).contains(&bytes.len()) || bytes[16] != b'-' {
            return None;
        }
        if !bytes[..16]
            .iter()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
        {
            return None;
        }
        let position = &bytes[17..];
        if position.is_empty() || !position.iter().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        Some(self.scheduled_dir().join(name))
    }

    /// ZapWell's copy of the chosen chat wallpaper image for this account.
    pub fn wallpaper_file(&self, extension: &str) -> PathBuf {
        self.state.join(format!("wallpaper.{extension}"))
    }

    pub fn avatar_file(&self, id: &str, full: bool) -> PathBuf {
        let stem: String = id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        self.avatar_cache_dir()
            .join(format!("{stem}{}.jpg", if full { "-full" } else { "" }))
    }
}

fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.exists() && !to.try_exists()? {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(from, to)?;
    }
    Ok(())
}

/// Whether `name` is exactly `recovery-` and one or more ASCII digits. The
/// strict shape means a stored name can never leave the state folder.
fn is_recovery_name(name: &str) -> bool {
    let Some(digits) = name.strip_prefix("recovery-") else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(unix)]
fn restrict_directory(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn restrict_directory(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Creates the device store privately before SQLite opens it. The file holds
/// the Signal keys that keep this device linked, so anyone who can read it is
/// this device.
pub fn private_session_file(path: &Path) -> std::io::Result<()> {
    if !path.try_exists()? {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path)?;
    }
    restrict_file(path)
}

/// Restricts the session database and SQLite's side files to the owner. The
/// main file's mode makes SQLite create later side files with the same one;
/// existing side files are repaired here at every open.
pub fn restrict_session_files(path: &Path) -> std::io::Result<()> {
    restrict_file(path)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut side = path.to_path_buf().into_os_string();
        side.push(suffix);
        match restrict_file(Path::new(&side)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            result => result?,
        }
    }
    Ok(())
}

#[cfg(unix)]
fn restrict_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn restrict_file(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Private directory for the instance lock and control channel. Uses
/// `$XDG_RUNTIME_DIR` where there is one. Elsewhere the directory sits
/// beside the state directory rather than inside it, because the state
/// directory must not exist before an earlier name's data is adopted.
fn runtime_dir(project: &ProjectDirs, state: &Path) -> PathBuf {
    // Flatpak gives each sandbox a private runtime directory and shares only
    // this one between instances of the app.
    #[cfg(target_os = "linux")]
    if let (Some(runtime), Some(id)) = (
        project.runtime_dir().and_then(Path::parent),
        std::env::var_os("FLATPAK_ID"),
    ) {
        return runtime.join("app").join(id);
    }
    if let Some(runtime) = project.runtime_dir() {
        return runtime.to_path_buf();
    }
    let mut name = state.file_name().unwrap_or_default().to_os_string();
    name.push(".run");
    state.with_file_name(name)
}

/// Rename whole directories so SQLite databases travel with their WAL files.
/// A failed move stops startup before empty replacement directories are made.
fn adopt_directory(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() && !to.try_exists()? {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(from, to)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("zapwell-paths-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// A lookup over a fixed set of variables, as the process environment
    /// would answer.
    fn lookup(
        variables: &'static [(&'static str, &'static str)],
    ) -> impl FnMut(&str) -> Option<OsString> {
        move |key| {
            variables
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| OsString::from(value))
        }
    }

    #[test]
    fn environment_overrides_replace_each_directory() {
        let dirs = AppDirs::discover_with(lookup(&[
            (ENV_CONFIG, "/data/zapwell/config"),
            (ENV_STATE, "/data/zapwell/state"),
            (ENV_CACHE, "/data/zapwell/cache"),
            (ENV_RUNTIME, "/run/user/1000/zapwell"),
        ]));
        assert_eq!(dirs.config, PathBuf::from("/data/zapwell/config"));
        assert_eq!(dirs.state, PathBuf::from("/data/zapwell/state"));
        assert_eq!(dirs.cache, PathBuf::from("/data/zapwell/cache"));
        assert_eq!(dirs.runtime, PathBuf::from("/run/user/1000/zapwell"));
    }

    #[test]
    fn only_the_overridden_directory_moves() {
        let platform = AppDirs::of("zapwell").expect("the test platform has data directories");
        let dirs = AppDirs::discover_with(lookup(&[(ENV_STATE, "/data/zapwell/state")]));
        assert_eq!(dirs.state, PathBuf::from("/data/zapwell/state"));
        assert_eq!(dirs.config, platform.config);
        assert_eq!(dirs.cache, platform.cache);
        assert_eq!(dirs.runtime, platform.runtime);
    }

    #[test]
    fn a_relative_or_empty_override_is_ignored() {
        let platform = AppDirs::of("zapwell").expect("the test platform has data directories");
        let dirs = AppDirs::discover_with(lookup(&[
            (ENV_CONFIG, "relative/config"),
            (ENV_STATE, ""),
            (ENV_CACHE, "/data/zapwell/cache"),
        ]));
        assert_eq!(dirs.config, platform.config);
        assert_eq!(dirs.state, platform.state);
        assert_eq!(dirs.cache, PathBuf::from("/data/zapwell/cache"));
    }

    #[cfg(unix)]
    #[test]
    fn ensure_restricts_base_directories() {
        use std::os::unix::fs::PermissionsExt;

        let root = root("permissions");
        let dirs = AppDirs::under(&root);
        dirs.ensure().unwrap();
        for path in [&dirs.config, &dirs.state, &dirs.cache] {
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The device store is private from the moment it exists, and SQLite's
    /// side files are repaired at every open.
    #[cfg(unix)]
    #[test]
    fn session_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let root = root("session-permissions");
        let dirs = AppDirs::under(&root);
        dirs.ensure().unwrap();
        let session = dirs.session_db();
        private_session_file(&session).unwrap();
        assert_eq!(
            std::fs::metadata(&session).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // Missing side files are not an error at open.
        restrict_session_files(&session).unwrap();
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut side = session.clone().into_os_string();
            side.push(suffix);
            let side = PathBuf::from(side);
            std::fs::write(&side, b"fixture").unwrap();
            std::fs::set_permissions(&side, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        std::fs::set_permissions(&session, std::fs::Permissions::from_mode(0o644)).unwrap();
        restrict_session_files(&session).unwrap();
        for path in [
            session.clone(),
            PathBuf::from(format!("{}-wal", session.display())),
            PathBuf::from(format!("{}-shm", session.display())),
            PathBuf::from(format!("{}-journal", session.display())),
        ] {
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn scheduled_item_folders_stay_inside_the_account() {
        let root = root("scheduled-paths");
        let dirs = AppDirs::under(&root).as_account();
        assert_eq!(dirs.scheduled_dir(), root.join("state/scheduled"));
        for name in ["0123456789abcdef-0", "0123456789abcdef-999"] {
            assert_eq!(
                dirs.scheduled_item_dir(name),
                Some(dirs.scheduled_dir().join(name)),
                "{name}"
            );
        }
        for name in [
            "",
            "0123456789abcde-0",
            "0123456789abcdef",
            "0123456789abcdef-",
            "0123456789abcdef-0000",
            "0123456789ABCDEF-0",
            "0123456789abcdeg-0",
            "0123456789abcdef-1a",
            "0123456789abcdef-1/../x",
            "../0123456789abcdef-1",
            "0123456789abcdef-1/",
            "-0",
        ] {
            assert_eq!(dirs.scheduled_item_dir(name), None, "{name}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn ensure_repairs_existing_directory_permissions_without_changing_data() {
        use std::os::unix::fs::PermissionsExt;

        let root = root("existing-permissions");
        let dirs = AppDirs::under(&root);
        for path in [&dirs.config, &dirs.state, &dirs.cache] {
            std::fs::create_dir_all(path).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::write(path.join("fixture"), b"preserved").unwrap();
        }
        dirs.ensure().unwrap();
        for path in [&dirs.config, &dirs.state, &dirs.cache] {
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(std::fs::read(path.join("fixture")).unwrap(), b"preserved");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ensure_stops_when_an_application_directory_cannot_be_created() {
        let root = root("blocked-directory");
        let dirs = AppDirs::under(&root);
        std::fs::write(&dirs.state, b"existing file").unwrap();
        assert!(dirs.ensure().is_err());
        assert!(!dirs.cache.exists());
        assert_eq!(std::fs::read(&dirs.state).unwrap(), b"existing file");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rename_preserves_session_archive_settings_and_cached_files() {
        for name in ["fastsapp", "fastwhatsapp"] {
            let root = root(name);
            let old = AppDirs::under(&root.join(name));
            let new = AppDirs::under(&root.join("zapwell"));
            old.ensure().unwrap();
            for path in [
                old.settings_file(),
                old.session_db(),
                old.state.join("session.db-wal"),
                old.archive_db(),
                old.state.join("archive.db-wal"),
                old.saved_sticker_dir().join("pack/sticker.webp"),
                old.media_cache_dir().join("photo.jpg"),
            ] {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, b"preserved").unwrap();
            }
            new.adopt(&old).unwrap();
            new.adopt(&old).unwrap(); // A second launch is a no-op.
            for path in [
                new.settings_file(),
                new.session_db(),
                new.state.join("session.db-wal"),
                new.archive_db(),
                new.state.join("archive.db-wal"),
                new.saved_sticker_dir().join("pack/sticker.webp"),
                new.media_cache_dir().join("photo.jpg"),
            ] {
                assert_eq!(std::fs::read(path).unwrap(), b"preserved");
            }
            assert!(!old.config.exists());
            assert!(!old.state.exists());
            assert!(!old.cache.exists());
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn newest_data_wins_without_merging_archives() {
        let root = root("precedence");
        let new = AppDirs::under(&root.join("zapwell"));
        let recent = AppDirs::under(&root.join("fastsapp"));
        let oldest = AppDirs::under(&root.join("fastwhatsapp"));
        recent.ensure().unwrap();
        oldest.ensure().unwrap();
        std::fs::create_dir_all(&new.config).unwrap();
        std::fs::write(new.settings_file(), b"new settings").unwrap();
        std::fs::write(recent.settings_file(), b"old settings").unwrap();
        std::fs::write(recent.archive_db(), b"recent archive").unwrap();
        std::fs::write(oldest.archive_db(), b"oldest archive").unwrap();
        new.adopt(&recent).unwrap();
        new.adopt(&oldest).unwrap();
        assert_eq!(std::fs::read(new.settings_file()).unwrap(), b"new settings");
        assert_eq!(
            std::fs::read(recent.settings_file()).unwrap(),
            b"old settings"
        );
        assert_eq!(std::fs::read(new.archive_db()).unwrap(), b"recent archive");
        assert_eq!(
            std::fs::read(oldest.archive_db()).unwrap(),
            b"oldest archive"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn shared_config_and_state_directory_moves_once() {
        let root = root("shared");
        let old = AppDirs {
            config: root.join("old/data"),
            state: root.join("old/data"),
            cache: root.join("old/cache"),
            data: root.join("old/data"),
            runtime: root.join("old/run"),
        };
        let new = AppDirs {
            config: root.join("new/data"),
            state: root.join("new/data"),
            cache: root.join("new/cache"),
            data: root.join("new/data"),
            runtime: root.join("new/run"),
        };
        old.ensure().unwrap();
        std::fs::write(old.session_db(), b"session").unwrap();
        new.adopt(&old).unwrap();
        assert_eq!(std::fs::read(new.session_db()).unwrap(), b"session");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_migration_leaves_source_available_for_retry() {
        let root = root("failure");
        let old = AppDirs::under(&root.join("old"));
        let new = AppDirs::under(&root.join("blocked/new"));
        old.ensure().unwrap();
        std::fs::write(old.session_db(), b"session").unwrap();
        std::fs::write(root.join("blocked"), b"not a directory").unwrap();
        assert!(new.adopt(&old).is_err());
        assert_eq!(std::fs::read(old.session_db()).unwrap(), b"session");
        std::fs::remove_file(root.join("blocked")).unwrap();
        new.adopt(&old).unwrap();
        assert_eq!(std::fs::read(new.session_db()).unwrap(), b"session");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_legacy_session_moves_into_the_first_account_folder() {
        let root = root("single-account");
        let dirs = AppDirs::under(&root);
        dirs.ensure().unwrap();
        std::fs::write(dirs.session_db(), b"session").unwrap();
        std::fs::write(dirs.archive_db(), b"SQLite format 3\0").unwrap();
        std::fs::create_dir_all(dirs.media_cache_dir()).unwrap();
        std::fs::write(dirs.media_cache_dir().join("photo.jpg"), b"photo").unwrap();
        std::fs::write(dirs.state.join("wallpaper.png"), b"wall").unwrap();
        dirs.adopt_single_account().unwrap();
        let account = dirs.account(&AccountId::first());
        assert_eq!(std::fs::read(account.session_db()).unwrap(), b"session");
        assert_eq!(
            std::fs::read(account.archive_db()).unwrap(),
            b"SQLite format 3\0"
        );
        assert_eq!(
            std::fs::read(account.media_cache_dir().join("photo.jpg")).unwrap(),
            b"photo"
        );
        assert!(!dirs.session_db().exists());
        assert!(!dirs.archive_db().exists());
        assert_eq!(
            std::fs::read(account.wallpaper_file("png")).unwrap(),
            b"wall"
        );
        assert!(!dirs.state.join("wallpaper.png").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A single-account setup with an encrypted-looking archive and its log.
    fn legacy(name: &str) -> (PathBuf, AppDirs) {
        let root = root(name);
        let dirs = AppDirs::under(&root);
        dirs.ensure().unwrap();
        std::fs::write(dirs.session_db(), b"session").unwrap();
        std::fs::write(dirs.archive_db(), b"encrypted pages").unwrap();
        std::fs::write(dirs.state.join("archive.db-wal"), b"committed").unwrap();
        (root, dirs)
    }

    #[test]
    fn an_archive_whose_key_cannot_move_stays_where_it_is() {
        let (root, dirs) = legacy("key-refused");
        let error = dirs
            .adopt_single_account_with(|_, _| Err(std::io::Error::other("keyring locked")))
            .unwrap_err();
        assert!(error.to_string().contains("keyring locked"), "{error}");
        assert_eq!(
            std::fs::read(dirs.archive_db()).unwrap(),
            b"encrypted pages"
        );
        assert_eq!(
            std::fs::read(dirs.state.join("archive.db-wal")).unwrap(),
            b"committed"
        );
        assert_eq!(std::fs::read(dirs.session_db()).unwrap(), b"session");
        let account = dirs.account(&AccountId::first());
        assert!(!account.archive_db().exists());
        assert!(!account.session_db().exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_key_is_copied_before_the_archive_moves() {
        let (root, dirs) = legacy("key-first");
        let account = dirs.account(&AccountId::first());
        let mut seen = None;
        dirs.adopt_single_account_with(|from, to| {
            // The archive is still at its old place while its key is copied.
            assert!(from.exists() && !to.exists());
            seen = Some((from.to_path_buf(), to.to_path_buf()));
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, Some((dirs.archive_db(), account.archive_db())));
        assert_eq!(
            std::fs::read(account.archive_db()).unwrap(),
            b"encrypted pages"
        );
        assert_eq!(
            std::fs::read(account.state.join("archive.db-wal")).unwrap(),
            b"committed"
        );
        // A second start finds nothing left to move and asks for no key.
        dirs.adopt_single_account_with(|_, _| panic!("nothing to copy"))
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_interrupted_move_finishes_with_its_log() {
        let (root, dirs) = legacy("interrupted");
        let account = dirs.account(&AccountId::first());
        account.ensure().unwrap();
        // The log went first, then the process stopped.
        std::fs::rename(
            dirs.state.join("archive.db-wal"),
            account.state.join("archive.db-wal"),
        )
        .unwrap();
        dirs.adopt_single_account_with(|_, _| Ok(())).unwrap();
        assert_eq!(
            std::fs::read(account.archive_db()).unwrap(),
            b"encrypted pages"
        );
        assert_eq!(
            std::fs::read(account.state.join("archive.db-wal")).unwrap(),
            b"committed"
        );
        assert!(!dirs.archive_db().exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_linked_account_folder_wins_and_leaves_the_older_files_alone() {
        let (root, dirs) = legacy("linked-already");
        let account = dirs.account(&AccountId::first());
        account.ensure().unwrap();
        std::fs::write(account.session_db(), b"linked").unwrap();
        std::fs::write(account.archive_db(), b"another history").unwrap();
        dirs.adopt_single_account_with(|_, _| panic!("no key is copied"))
            .unwrap();
        assert_eq!(std::fs::read(dirs.session_db()).unwrap(), b"session");
        assert_eq!(
            std::fs::read(dirs.archive_db()).unwrap(),
            b"encrypted pages"
        );
        assert_eq!(std::fs::read(account.session_db()).unwrap(), b"linked");
        assert_eq!(
            std::fs::read(account.archive_db()).unwrap(),
            b"another history"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_account_folder_in_the_way_stops_the_move_before_anything_changes() {
        let (root, dirs) = legacy("in-the-way");
        let account = dirs.account(&AccountId::first());
        account.ensure().unwrap();
        std::fs::write(account.archive_db(), b"another history").unwrap();
        let error = dirs
            .adopt_single_account_with(|_, _| panic!("no key is copied"))
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(
            std::fs::read(dirs.archive_db()).unwrap(),
            b"encrypted pages"
        );
        assert_eq!(std::fs::read(dirs.session_db()).unwrap(), b"session");
        assert_eq!(
            std::fs::read(account.archive_db()).unwrap(),
            b"another history"
        );
        assert!(!account.session_db().exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recovery_folders_are_named_strictly() {
        let root = root("recovery-paths");
        let dirs = AppDirs::under(&root).account(&AccountId::first());
        for name in ["recovery-0", "recovery-1750000000"] {
            assert_eq!(
                dirs.recovery_dir(name),
                Some(dirs.state.join(name)),
                "{name}"
            );
        }
        for name in [
            "",
            "recovery-",
            "recovery--1",
            "recovery-1a",
            "recovery- 1",
            "recovery-1/..",
            "../recovery-1",
            "Recovery-1",
            "recovery-1/",
            "recovery-1/extra",
        ] {
            assert_eq!(dirs.recovery_dir(name), None, "{name}");
        }
        assert_eq!(dirs.transfer_dir(), root.join("state/accounts/1/transfers"));
        assert_eq!(
            dirs.restore_marker(),
            root.join("state/accounts/1/transfers/restore.json")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recovery_folder_listing_skips_other_names() {
        let root = root("recovery-listing");
        let dirs = AppDirs::under(&root).account(&AccountId::first());
        dirs.ensure().unwrap();
        for name in ["recovery-2", "recovery-10", "not-a-recovery"] {
            std::fs::create_dir(dirs.state.join(name)).unwrap();
        }
        std::fs::write(dirs.state.join("recovery-3"), b"a file, not a folder").unwrap();
        let names: Vec<String> = dirs
            .recovery_dirs()
            .unwrap()
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, ["recovery-10".to_owned(), "recovery-2".to_owned()]);
        std::fs::remove_dir_all(root).unwrap();
    }
}

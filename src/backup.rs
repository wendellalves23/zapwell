//! The encrypted container a backup bundle is saved in.
//!
//! A bundle starts with a 103-byte clear prologue (magic, format version,
//! Argon2id parameters, salt, bundle id, nonce prefix, chunking) and then the
//! sealed plaintext. The plaintext is a small frame carrying the archive key
//! and the manifest, followed by the archive bytes. The payload key is
//! Argon2id(passphrase, salt) stretched by HKDF-SHA256 under a domain-separated
//! info string, so the archive key is never derived from the passphrase
//! directly.
//!
//! Every 1 MiB plaintext chunk is sealed with AES-256-GCM under its own nonce
//! (`nonce_prefix || big-endian chunk index`). The associated data binds the
//! chunk to the format version, the header, the random bundle id, its index,
//! whether it is the final chunk, and its plaintext length. A moved, reordered
//! or spliced chunk therefore never authenticates, and a copy stops at it.
//!
//! The passphrase and every derived key are zeroized, and neither appears in
//! an error or a `Debug` rendering. Writing is streaming: only one plaintext
//! and one ciphertext chunk are held at a time.

use std::{
    fmt,
    io::{self, ErrorKind, Read, Write},
    sync::atomic::{AtomicBool, Ordering},
};

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use argon2::{Algorithm, Argon2, Params, Version};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// The file name extension a backup bundle is saved under.
pub const EXTENSION: &str = "zwb";

/// The container format this build reads and writes.
pub const FORMAT_VERSION: u16 = 1;

/// The plaintext bytes one authenticated chunk carries.
pub const CHUNK_SIZE: u32 = 1024 * 1024;

/// What a running backup job is doing, for the interface's progress line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Copying the archive, sealing it, and replacing the destination.
    Working,
    /// Reading the written file back to prove every chunk authenticates.
    Verifying,
}

/// The clear prologue's magic.
const MAGIC: &[u8; 4] = b"ZWB1";
/// The prologue bytes counted from the byte after the magic: everything the
/// chunks' associated data authenticates.
const HEADER_LEN: u32 = 93;
/// The whole clear prologue: magic, version, header length, and the header.
const PROLOGUE_LEN: usize = 103;
const HEADER_OFFSET: usize = 10;

/// The only key derivation function format version 1 defines.
const KDF_ARGON2ID: u8 = 1;

const SALT_LEN: usize = 16;
const BUNDLE_ID_LEN: usize = 32;
const NONCE_PREFIX_LEN: usize = 8;
const KEY_LEN: usize = 32;
const TAG_LEN: usize = 16;

/// Associated data: magic, version, header digest, bundle id, index, final
/// flag, and the chunk's plaintext length.
const AAD_LEN: usize = MAGIC.len() + 2 + 32 + BUNDLE_ID_LEN + 8 + 1 + 4;

/// The frame at the start of the plaintext: magic, version, key length, the
/// archive key, and the manifest length.
const FRAME_MAGIC: &[u8; 4] = b"ZMAN";
const FRAME_VERSION: u8 = 1;
const FRAME_HEADER_LEN: usize = 42;
/// A manifest larger than this is refused, which also keeps the frame inside
/// the first chunk.
const MAX_MANIFEST_LEN: usize = 64 * 1024;
/// HKDF info that separates the payload key from any other use of the
/// passphrase's Argon2 output.
const PAYLOAD_INFO: &[u8] = b"zwb1 payload";

const OFF_MAGIC: usize = 0;
const OFF_VERSION: usize = 4;
const OFF_HEADER_LEN: usize = 6;
const OFF_KDF: usize = 10;
const OFF_M_COST: usize = 11;
const OFF_T_COST: usize = 15;
const OFF_P_COST: usize = 19;
const OFF_SALT: usize = 23;
const OFF_BUNDLE_ID: usize = 39;
const OFF_NONCE_PREFIX: usize = 71;
const OFF_CHUNK_SIZE: usize = 79;
const OFF_CHUNK_COUNT: usize = 83;
const OFF_PLAINTEXT_LEN: usize = 91;
const OFF_FLAGS: usize = 99;

/// How hard deriving the payload key is, read from the header before the key
/// is derived. The default is RFC 9106's first Argon2id recommendation:
/// 64 MiB, 3 passes, one lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl KdfParams {
    pub const MIN_M_COST_KIB: u32 = 8 * 1024;
    pub const MAX_M_COST_KIB: u32 = 1024 * 1024;
    pub const MAX_T_COST: u32 = 16;
    pub const MAX_P_COST: u32 = 8;

    /// Whether a header's parameters are inside the range this build accepts.
    /// Checked before Argon2 runs, so a hostile header cannot ask for an
    /// unbounded allocation.
    pub fn within_bounds(&self) -> bool {
        (Self::MIN_M_COST_KIB..=Self::MAX_M_COST_KIB).contains(&self.m_cost_kib)
            && (1..=Self::MAX_T_COST).contains(&self.t_cost)
            && (1..=Self::MAX_P_COST).contains(&self.p_cost)
            && self.m_cost_kib >= 8 * self.p_cost
    }
}

impl Default for KdfParams {
    fn default() -> Self {
        Self {
            m_cost_kib: 64 * 1024,
            t_cost: 3,
            p_cost: 1,
        }
    }
}

/// The passphrase a bundle is sealed with. Its `Debug` never shows the text.
pub struct Passphrase(Zeroizing<String>);

impl Passphrase {
    /// Wraps a non-empty passphrase. An empty one is refused.
    pub fn new(value: impl Into<String>) -> Option<Self> {
        let value = Zeroizing::new(value.into());
        (!value.is_empty()).then_some(Self(value))
    }

    /// The passphrase text, for the key derivation only.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// What the bundle says about the archive inside it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Manifest {
    /// The container format version the writer used.
    pub format: u16,
    pub app_version: String,
    /// An ISO-8601 timestamp, so the reader needs no clock format of its own.
    pub created_at: String,
    pub account_label: String,
    pub included: Vec<String>,
    pub excluded: Vec<String>,
    pub archive: ArchiveInfo,
}

/// The archive's size and health, recorded before the bundle was written.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct ArchiveInfo {
    pub bytes: u64,
    /// The archive's own integrity check, such as a SHA-256 of its bytes.
    pub integrity: String,
    pub sqlite_version: String,
    pub chats: u64,
    pub messages: u64,
}

/// Why a bundle could not be written or read. No variant carries a
/// passphrase, key, or other secret.
#[derive(Debug)]
pub enum BackupError {
    /// The payload key did not open the first chunk, or a later chunk failed
    /// its authentication: the passphrase is wrong or the file is damaged.
    WrongPassphraseOrDamaged,
    /// A format or key derivation version this build does not know.
    UnsupportedFormat(u16),
    /// The header, its lengths, or the plaintext frame is malformed.
    BadHeader,
    /// The file ends before the lengths it declares.
    Truncated,
    /// The declared or actual data is larger than this format allows.
    TooLarge,
    /// The caller's cancel flag stopped the operation.
    Cancelled,
    /// The underlying stream failed.
    Io(io::Error),
}

impl fmt::Display for BackupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongPassphraseOrDamaged => {
                f.write_str("The passphrase is wrong or the backup is damaged")
            }
            Self::UnsupportedFormat(version) => {
                write!(f, "Backup format version {version} is not supported")
            }
            Self::BadHeader => f.write_str("The backup header is invalid"),
            Self::Truncated => f.write_str("The backup is incomplete"),
            Self::TooLarge => f.write_str("The backup is too large"),
            Self::Cancelled => f.write_str("The backup was cancelled"),
            Self::Io(error) => write!(f, "The backup could not be read or written: {error}"),
        }
    }
}

impl std::error::Error for BackupError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for BackupError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// The random header material, kept together so a test can pin it.
#[derive(Clone, Copy)]
struct Seed {
    salt: [u8; SALT_LEN],
    bundle_id: [u8; BUNDLE_ID_LEN],
    nonce_prefix: [u8; NONCE_PREFIX_LEN],
}

impl Seed {
    fn random() -> Result<Self, BackupError> {
        let mut seed = Self {
            salt: [0; SALT_LEN],
            bundle_id: [0; BUNDLE_ID_LEN],
            nonce_prefix: [0; NONCE_PREFIX_LEN],
        };
        getrandom::fill(&mut seed.salt).map_err(|error| BackupError::Io(error.into()))?;
        getrandom::fill(&mut seed.bundle_id).map_err(|error| BackupError::Io(error.into()))?;
        getrandom::fill(&mut seed.nonce_prefix).map_err(|error| BackupError::Io(error.into()))?;
        Ok(seed)
    }
}

/// The parsed header: the fields later chunks need. The version, header
/// length, KDF id, chunk size, and flags are validated on the way in and are
/// constants of the format.
struct Header {
    params: KdfParams,
    salt: [u8; SALT_LEN],
    bundle_id: [u8; BUNDLE_ID_LEN],
    nonce_prefix: [u8; NONCE_PREFIX_LEN],
    chunk_count: u64,
    plaintext_len: u64,
}

impl Header {
    fn encode(&self) -> [u8; PROLOGUE_LEN] {
        let mut bytes = [0; PROLOGUE_LEN];
        bytes[OFF_MAGIC..OFF_MAGIC + MAGIC.len()].copy_from_slice(MAGIC);
        bytes[OFF_VERSION..OFF_VERSION + 2].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
        bytes[OFF_HEADER_LEN..OFF_HEADER_LEN + 4].copy_from_slice(&HEADER_LEN.to_le_bytes());
        bytes[OFF_KDF] = KDF_ARGON2ID;
        bytes[OFF_M_COST..OFF_M_COST + 4].copy_from_slice(&self.params.m_cost_kib.to_le_bytes());
        bytes[OFF_T_COST..OFF_T_COST + 4].copy_from_slice(&self.params.t_cost.to_le_bytes());
        bytes[OFF_P_COST..OFF_P_COST + 4].copy_from_slice(&self.params.p_cost.to_le_bytes());
        bytes[OFF_SALT..OFF_SALT + SALT_LEN].copy_from_slice(&self.salt);
        bytes[OFF_BUNDLE_ID..OFF_BUNDLE_ID + BUNDLE_ID_LEN].copy_from_slice(&self.bundle_id);
        bytes[OFF_NONCE_PREFIX..OFF_NONCE_PREFIX + NONCE_PREFIX_LEN]
            .copy_from_slice(&self.nonce_prefix);
        bytes[OFF_CHUNK_SIZE..OFF_CHUNK_SIZE + 4].copy_from_slice(&CHUNK_SIZE.to_le_bytes());
        bytes[OFF_CHUNK_COUNT..OFF_CHUNK_COUNT + 8]
            .copy_from_slice(&self.chunk_count.to_le_bytes());
        bytes[OFF_PLAINTEXT_LEN..OFF_PLAINTEXT_LEN + 8]
            .copy_from_slice(&self.plaintext_len.to_le_bytes());
        bytes[OFF_FLAGS..OFF_FLAGS + 4].copy_from_slice(&0u32.to_le_bytes());
        bytes
    }

    fn parse(bytes: &[u8; PROLOGUE_LEN]) -> Result<Self, BackupError> {
        if &bytes[OFF_MAGIC..OFF_MAGIC + MAGIC.len()] != MAGIC {
            return Err(BackupError::BadHeader);
        }
        let version = le_u16(&bytes[OFF_VERSION..OFF_VERSION + 2]);
        if version != FORMAT_VERSION {
            return Err(BackupError::UnsupportedFormat(version));
        }
        if le_u32(&bytes[OFF_HEADER_LEN..OFF_HEADER_LEN + 4]) != HEADER_LEN {
            return Err(BackupError::BadHeader);
        }
        let kdf = bytes[OFF_KDF];
        if kdf != KDF_ARGON2ID {
            return Err(BackupError::UnsupportedFormat(u16::from(kdf)));
        }
        let params = KdfParams {
            m_cost_kib: le_u32(&bytes[OFF_M_COST..OFF_M_COST + 4]),
            t_cost: le_u32(&bytes[OFF_T_COST..OFF_T_COST + 4]),
            p_cost: le_u32(&bytes[OFF_P_COST..OFF_P_COST + 4]),
        };
        if !params.within_bounds() {
            return Err(BackupError::BadHeader);
        }
        if le_u32(&bytes[OFF_CHUNK_SIZE..OFF_CHUNK_SIZE + 4]) != CHUNK_SIZE {
            return Err(BackupError::BadHeader);
        }
        if le_u32(&bytes[OFF_FLAGS..OFF_FLAGS + 4]) != 0 {
            return Err(BackupError::BadHeader);
        }
        let chunk_count = le_u64(&bytes[OFF_CHUNK_COUNT..OFF_CHUNK_COUNT + 8]);
        let plaintext_len = le_u64(&bytes[OFF_PLAINTEXT_LEN..OFF_PLAINTEXT_LEN + 8]);
        if plaintext_len < FRAME_HEADER_LEN as u64 {
            return Err(BackupError::BadHeader);
        }
        if chunk_count != plaintext_chunk_count(plaintext_len) {
            return Err(BackupError::BadHeader);
        }
        if chunk_count > u64::from(u32::MAX) {
            return Err(BackupError::TooLarge);
        }
        let mut header = Self {
            params,
            salt: [0; SALT_LEN],
            bundle_id: [0; BUNDLE_ID_LEN],
            nonce_prefix: [0; NONCE_PREFIX_LEN],
            chunk_count,
            plaintext_len,
        };
        header
            .salt
            .copy_from_slice(&bytes[OFF_SALT..OFF_SALT + SALT_LEN]);
        header
            .bundle_id
            .copy_from_slice(&bytes[OFF_BUNDLE_ID..OFF_BUNDLE_ID + BUNDLE_ID_LEN]);
        header
            .nonce_prefix
            .copy_from_slice(&bytes[OFF_NONCE_PREFIX..OFF_NONCE_PREFIX + NONCE_PREFIX_LEN]);
        Ok(header)
    }

    /// The file's exact length in bytes: prologue, plaintext, and one tag per
    /// chunk.
    fn total_len(&self) -> Result<u64, BackupError> {
        let tags = self
            .chunk_count
            .checked_mul(TAG_LEN as u64)
            .ok_or(BackupError::TooLarge)?;
        (PROLOGUE_LEN as u64)
            .checked_add(self.plaintext_len)
            .and_then(|total| total.checked_add(tags))
            .ok_or(BackupError::TooLarge)
    }
}

/// Writes a bundle for `archive`, which must yield exactly `archive_len`
/// bytes.
///
/// The archive is streamed, never buffered whole. `progress` is called after
/// each chunk with the archive bytes written so far and `archive_len`. A
/// cancelled or failed write leaves whatever the caller's stream holds; the
/// caller removes that partial file.
///
/// # Errors
///
/// Returns [`BackupError::Truncated`] or [`BackupError::TooLarge`] when the
/// archive does not yield exactly `archive_len` bytes, and
/// [`BackupError::BadHeader`] for key derivation parameters outside the
/// supported range.
#[allow(
    clippy::too_many_arguments,
    reason = "each argument is a distinct input of one bundle write"
)]
pub fn write(
    out: &mut impl Write,
    passphrase: &Passphrase,
    params: &KdfParams,
    manifest: &Manifest,
    archive_key: &[u8; KEY_LEN],
    archive: &mut impl Read,
    archive_len: u64,
    cancelled: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), BackupError> {
    let seed = Seed::random()?;
    write_seeded(
        out,
        passphrase,
        params,
        manifest,
        archive_key,
        archive,
        archive_len,
        cancelled,
        progress,
        &seed,
    )
}

/// The writer under a pinned seed, so a test can check the exact bytes.
#[allow(
    clippy::too_many_arguments,
    reason = "each argument is a distinct input of one bundle write"
)]
fn write_seeded(
    out: &mut impl Write,
    passphrase: &Passphrase,
    params: &KdfParams,
    manifest: &Manifest,
    archive_key: &[u8; KEY_LEN],
    archive: &mut impl Read,
    archive_len: u64,
    cancelled: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    seed: &Seed,
) -> Result<(), BackupError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(BackupError::Cancelled);
    }
    if !params.within_bounds() {
        return Err(BackupError::BadHeader);
    }
    let manifest_json =
        serde_json::to_vec(manifest).map_err(|error| BackupError::Io(io::Error::other(error)))?;
    if manifest_json.len() > MAX_MANIFEST_LEN {
        return Err(BackupError::TooLarge);
    }
    let frame_len = FRAME_HEADER_LEN + manifest_json.len();
    if frame_len > CHUNK_SIZE as usize {
        return Err(BackupError::TooLarge);
    }
    let plaintext_len = (frame_len as u64)
        .checked_add(archive_len)
        .ok_or(BackupError::TooLarge)?;
    let chunk_count = plaintext_chunk_count(plaintext_len);
    if chunk_count > u64::from(u32::MAX) {
        return Err(BackupError::TooLarge);
    }

    let header = Header {
        params: *params,
        salt: seed.salt,
        bundle_id: seed.bundle_id,
        nonce_prefix: seed.nonce_prefix,
        chunk_count,
        plaintext_len,
    };
    let prologue = header.encode();
    let digest = sha256(&prologue[HEADER_OFFSET..]);
    let key = derive_payload_key(passphrase, params, &header.salt)?;
    let cipher = Aes256Gcm::new_from_slice(key.as_slice()).map_err(|_| BackupError::BadHeader)?;

    out.write_all(&prologue)?;

    let mut frame = Zeroizing::new(Vec::with_capacity(frame_len));
    frame.extend_from_slice(FRAME_MAGIC);
    frame.push(FRAME_VERSION);
    frame.push(KEY_LEN as u8);
    frame.extend_from_slice(archive_key);
    frame.extend_from_slice(&(manifest_json.len() as u32).to_le_bytes());
    frame.extend_from_slice(&manifest_json);
    debug_assert_eq!(frame.len(), frame_len);

    let mut frame_pos = 0usize;
    let mut archive_left = archive_len;
    let mut written = 0u64;
    for index in 0..chunk_count {
        if cancelled.load(Ordering::Relaxed) {
            return Err(BackupError::Cancelled);
        }
        let plain_len = chunk_len(plaintext_len, index);
        let mut chunk = Zeroizing::new(vec![0u8; plain_len as usize]);
        let take = (frame_len - frame_pos).min(chunk.len());
        chunk[..take].copy_from_slice(&frame[frame_pos..frame_pos + take]);
        frame_pos += take;
        let rest = chunk.len() - take;
        if rest > 0 {
            read_exact_into(archive, &mut chunk[take..])?;
            archive_left = archive_left
                .checked_sub(rest as u64)
                .ok_or(BackupError::Truncated)?;
        }
        let final_chunk = index + 1 == chunk_count;
        let sealed = seal(
            &cipher,
            &header,
            &digest,
            index,
            final_chunk,
            &chunk,
            plain_len,
        )?;
        out.write_all(&sealed)?;
        written += rest as u64;
        progress(written, archive_len);
    }
    debug_assert_eq!(frame_pos, frame_len);
    if archive_left != 0 {
        return Err(BackupError::Truncated);
    }
    let mut extra = [0u8; 1];
    if archive.read(&mut extra)? != 0 {
        return Err(BackupError::TooLarge);
    }
    out.flush()?;
    Ok(())
}

/// An opened bundle. Its manifest and archive key are available before the
/// archive is copied out; the copy is streaming and one-shot.
pub struct Reader<R> {
    source: R,
    manifest: Manifest,
    archive_key: Zeroizing<[u8; KEY_LEN]>,
    key: Zeroizing<[u8; KEY_LEN]>,
    header_digest: [u8; 32],
    bundle_id: [u8; BUNDLE_ID_LEN],
    nonce_prefix: [u8; NONCE_PREFIX_LEN],
    chunk_count: u64,
    plaintext_len: u64,
    archive_len: u64,
    /// The archive bytes that shared the first chunk with the frame.
    first_archive: Vec<u8>,
    finished: bool,
}

impl<R: Read> Reader<R> {
    /// Opens a bundle whose source is exactly `expected_len` bytes.
    ///
    /// The header's declared length is compared with `expected_len` before
    /// Argon2 runs (and before any chunk-sized allocation), so a truncated or
    /// oversized file fails fast. The first chunk is decrypted and parsed
    /// here; later chunks are read by [`Self::copy_archive`].
    ///
    /// # Errors
    ///
    /// [`BackupError::WrongPassphraseOrDamaged`] when the first chunk does not
    /// authenticate, [`BackupError::UnsupportedFormat`] for an unknown format
    /// or KDF version, [`BackupError::BadHeader`] for inconsistent lengths,
    /// [`BackupError::Truncated`] when the source ends early, and
    /// [`BackupError::TooLarge`] when the declared size overflows.
    pub fn open(
        source: R,
        expected_len: u64,
        passphrase: &Passphrase,
    ) -> Result<Self, BackupError> {
        if expected_len < PROLOGUE_LEN as u64 {
            return Err(BackupError::Truncated);
        }
        let mut source = source;
        let mut prologue = [0u8; PROLOGUE_LEN];
        read_exact_into(&mut source, &mut prologue)?;
        let header = Header::parse(&prologue)?;
        let total = header.total_len()?;
        if expected_len < total {
            return Err(BackupError::Truncated);
        }
        if expected_len > total {
            return Err(BackupError::BadHeader);
        }

        let digest = sha256(&prologue[HEADER_OFFSET..]);
        let key = derive_payload_key(passphrase, &header.params, &header.salt)?;
        let cipher =
            Aes256Gcm::new_from_slice(key.as_slice()).map_err(|_| BackupError::BadHeader)?;

        let first_len = chunk_len(header.plaintext_len, 0);
        let mut sealed = vec![0u8; first_len as usize + TAG_LEN];
        read_exact_into(&mut source, &mut sealed)?;
        let first = open_chunk(
            &cipher,
            &header.nonce_prefix,
            &header.bundle_id,
            &digest,
            0,
            header.chunk_count == 1,
            &sealed,
            first_len,
        )?;
        let (manifest, archive_key, frame_len) = parse_frame(&first)?;
        if frame_len as u64 > header.plaintext_len {
            return Err(BackupError::BadHeader);
        }
        let archive_len = header.plaintext_len - frame_len as u64;
        let first_archive = first[frame_len..].to_vec();
        debug_assert!(first_archive.len() as u64 <= archive_len);

        Ok(Self {
            source,
            manifest,
            archive_key,
            key,
            header_digest: digest,
            bundle_id: header.bundle_id,
            nonce_prefix: header.nonce_prefix,
            chunk_count: header.chunk_count,
            plaintext_len: header.plaintext_len,
            archive_len,
            first_archive,
            finished: false,
        })
    }

    /// The manifest the bundle was written with.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// A copy of the archive key the frame carries. The caller owns its
    /// zeroization.
    pub fn archive_key(&self) -> Zeroizing<[u8; KEY_LEN]> {
        Zeroizing::new(*self.archive_key)
    }

    /// The archive's plaintext length.
    pub fn archive_len(&self) -> u64 {
        self.archive_len
    }

    /// Copies the archive out, decrypting and authenticating each remaining
    /// chunk as it goes.
    ///
    /// `progress` is called with the archive bytes copied so far and the
    /// archive's length. After the last chunk the source must be at its exact
    /// end, so a trailing byte is refused. One-shot: an attempt, successful or
    /// not, consumes the reader, so a second call fails with
    /// [`BackupError::BadHeader`].
    pub fn copy_archive(
        &mut self,
        out: &mut impl Write,
        cancelled: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), BackupError> {
        if self.finished {
            return Err(BackupError::BadHeader);
        }
        if cancelled.load(Ordering::Relaxed) {
            return Err(BackupError::Cancelled);
        }
        self.finished = true;
        out.write_all(&self.first_archive)?;
        let mut written = self.first_archive.len() as u64;
        progress(written, self.archive_len);

        let cipher =
            Aes256Gcm::new_from_slice(self.key.as_slice()).map_err(|_| BackupError::BadHeader)?;
        for index in 1..self.chunk_count {
            if cancelled.load(Ordering::Relaxed) {
                return Err(BackupError::Cancelled);
            }
            let plain_len = chunk_len(self.plaintext_len, index);
            let mut sealed = vec![0u8; plain_len as usize + TAG_LEN];
            read_exact_into(&mut self.source, &mut sealed)?;
            let plain = open_chunk(
                &cipher,
                &self.nonce_prefix,
                &self.bundle_id,
                &self.header_digest,
                index,
                index + 1 == self.chunk_count,
                &sealed,
                plain_len,
            )?;
            out.write_all(&plain)?;
            written += plain_len;
            progress(written, self.archive_len);
        }
        if written != self.archive_len {
            return Err(BackupError::BadHeader);
        }
        let mut extra = [0u8; 1];
        if self.source.read(&mut extra)? != 0 {
            return Err(BackupError::BadHeader);
        }
        out.flush()?;
        Ok(())
    }
}

fn seal(
    cipher: &Aes256Gcm,
    header: &Header,
    digest: &[u8; 32],
    index: u64,
    final_chunk: bool,
    plaintext: &[u8],
    plain_len: u64,
) -> Result<Vec<u8>, BackupError> {
    let nonce: Nonce<_> = nonce_bytes(&header.nonce_prefix, index).into();
    let aad = chunk_aad(
        digest,
        &header.bundle_id,
        index,
        final_chunk,
        plain_len as u32,
    );
    cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| BackupError::TooLarge)
}

#[allow(
    clippy::too_many_arguments,
    reason = "one chunk's binding fields and its sealed bytes"
)]
fn open_chunk(
    cipher: &Aes256Gcm,
    nonce_prefix: &[u8; NONCE_PREFIX_LEN],
    bundle_id: &[u8; BUNDLE_ID_LEN],
    digest: &[u8; 32],
    index: u64,
    final_chunk: bool,
    sealed: &[u8],
    plain_len: u64,
) -> Result<Zeroizing<Vec<u8>>, BackupError> {
    if sealed.len() != plain_len as usize + TAG_LEN {
        return Err(BackupError::WrongPassphraseOrDamaged);
    }
    let nonce: Nonce<_> = nonce_bytes(nonce_prefix, index).into();
    let aad = chunk_aad(digest, bundle_id, index, final_chunk, plain_len as u32);
    let plain = cipher
        .decrypt(
            &nonce,
            Payload {
                msg: sealed,
                aad: &aad,
            },
        )
        .map_err(|_| BackupError::WrongPassphraseOrDamaged)?;
    if plain.len() as u64 != plain_len {
        return Err(BackupError::WrongPassphraseOrDamaged);
    }
    Ok(Zeroizing::new(plain))
}

fn parse_frame(plain: &[u8]) -> Result<(Manifest, Zeroizing<[u8; KEY_LEN]>, usize), BackupError> {
    if plain.len() < FRAME_HEADER_LEN || &plain[..4] != FRAME_MAGIC {
        return Err(BackupError::BadHeader);
    }
    if plain[4] != FRAME_VERSION || plain[5] != KEY_LEN as u8 {
        return Err(BackupError::BadHeader);
    }
    let mut archive_key = Zeroizing::new([0u8; KEY_LEN]);
    archive_key.copy_from_slice(&plain[6..6 + KEY_LEN]);
    let manifest_len = le_u32(&plain[6 + KEY_LEN..FRAME_HEADER_LEN]) as usize;
    if manifest_len > MAX_MANIFEST_LEN {
        return Err(BackupError::TooLarge);
    }
    let frame_len = FRAME_HEADER_LEN + manifest_len;
    if frame_len > plain.len() {
        return Err(BackupError::BadHeader);
    }
    let manifest: Manifest = serde_json::from_slice(&plain[FRAME_HEADER_LEN..frame_len])
        .map_err(|_| BackupError::BadHeader)?;
    if manifest.format != FORMAT_VERSION {
        return Err(BackupError::UnsupportedFormat(manifest.format));
    }
    Ok((manifest, archive_key, frame_len))
}

#[cfg(test)]
thread_local! {
    /// Counts derivations on this test thread, so a test can prove a bad
    /// header is refused before Argon2 runs and allocates its memory.
    static DERIVATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn derivations() -> usize {
    DERIVATIONS.with(std::cell::Cell::get)
}

fn derive_payload_key(
    passphrase: &Passphrase,
    params: &KdfParams,
    salt: &[u8; SALT_LEN],
) -> Result<Zeroizing<[u8; KEY_LEN]>, BackupError> {
    #[cfg(test)]
    DERIVATIONS.with(|count| count.set(count.get() + 1));
    let argon_params = Params::new(
        params.m_cost_kib,
        params.t_cost,
        params.p_cost,
        Some(KEY_LEN),
    )
    .map_err(|_| BackupError::BadHeader)?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);
    let mut stretched = Zeroizing::new([0u8; KEY_LEN]);
    argon
        .hash_password_into(passphrase.expose().as_bytes(), salt, stretched.as_mut())
        .map_err(|_| BackupError::BadHeader)?;
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    Hkdf::<Sha256>::new(None, stretched.as_slice())
        .expand(PAYLOAD_INFO, key.as_mut())
        .map_err(|_| BackupError::BadHeader)?;
    Ok(key)
}

fn chunk_aad(
    digest: &[u8; 32],
    bundle_id: &[u8; BUNDLE_ID_LEN],
    index: u64,
    final_chunk: bool,
    plain_len: u32,
) -> [u8; AAD_LEN] {
    let mut aad = [0u8; AAD_LEN];
    let mut at = 0;
    aad[at..at + MAGIC.len()].copy_from_slice(MAGIC);
    at += MAGIC.len();
    aad[at..at + 2].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
    at += 2;
    aad[at..at + 32].copy_from_slice(digest);
    at += 32;
    aad[at..at + BUNDLE_ID_LEN].copy_from_slice(bundle_id);
    at += BUNDLE_ID_LEN;
    aad[at..at + 8].copy_from_slice(&index.to_be_bytes());
    at += 8;
    aad[at] = u8::from(final_chunk);
    at += 1;
    aad[at..at + 4].copy_from_slice(&plain_len.to_be_bytes());
    aad
}

fn nonce_bytes(prefix: &[u8; NONCE_PREFIX_LEN], index: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[..NONCE_PREFIX_LEN].copy_from_slice(prefix);
    nonce[NONCE_PREFIX_LEN..].copy_from_slice(&(index as u32).to_be_bytes());
    nonce
}

fn plaintext_chunk_count(plaintext_len: u64) -> u64 {
    plaintext_len.div_ceil(u64::from(CHUNK_SIZE))
}

fn chunk_len(plaintext_len: u64, index: u64) -> u64 {
    let start = index * u64::from(CHUNK_SIZE);
    (plaintext_len - start).min(u64::from(CHUNK_SIZE))
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

fn le_u16(bytes: &[u8]) -> u16 {
    u16::from_le_bytes(bytes[..2].try_into().expect("two bytes"))
}

fn le_u32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().expect("four bytes"))
}

fn le_u64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().expect("eight bytes"))
}

fn read_exact_into(reader: &mut impl Read, buffer: &mut [u8]) -> Result<(), BackupError> {
    reader.read_exact(buffer).map_err(|error| {
        if error.kind() == ErrorKind::UnexpectedEof {
            BackupError::Truncated
        } else {
            BackupError::Io(error)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_M_COST: u32 = 8 * 1024;
    const TEST_T_COST: u32 = 1;
    const TEST_P_COST: u32 = 1;
    const TEST_PASSPHRASE: &str = "correct horse battery staple";
    const ARCHIVE_KEY: [u8; KEY_LEN] = [0x5a; KEY_LEN];
    const GOLDEN_DIGEST: &str = "63c5901e092b3d633ba50c54a314818609b09b4f8682921050393788b9c72250";
    const TEST_SEED: Seed = Seed {
        salt: [0x11; SALT_LEN],
        bundle_id: [0x22; BUNDLE_ID_LEN],
        nonce_prefix: [0x33; NONCE_PREFIX_LEN],
    };

    fn test_params() -> KdfParams {
        KdfParams {
            m_cost_kib: TEST_M_COST,
            t_cost: TEST_T_COST,
            p_cost: TEST_P_COST,
        }
    }

    fn passphrase() -> Passphrase {
        Passphrase::new(TEST_PASSPHRASE).expect("the fixture passphrase is not empty")
    }

    fn manifest() -> Manifest {
        Manifest {
            format: FORMAT_VERSION,
            app_version: "0.24.4".to_owned(),
            created_at: "2026-12-13T00:00:00Z".to_owned(),
            account_label: "Demo account".to_owned(),
            included: vec!["chats".to_owned(), "messages".to_owned()],
            excluded: vec!["media".to_owned()],
            archive: ArchiveInfo {
                bytes: 4096,
                integrity:
                    "sha256:0000000000000000000000000000000000000000000000000000000000000000"
                        .to_owned(),
                sqlite_version: "3.54.1".to_owned(),
                chats: 12,
                messages: 345,
            },
        }
    }

    fn frame_len() -> usize {
        FRAME_HEADER_LEN
            + serde_json::to_vec(&manifest())
                .expect("the fixture manifest serializes")
                .len()
    }

    fn archive_bytes(len: usize) -> Vec<u8> {
        (0..len)
            .map(|index| (index.wrapping_mul(37) % 251) as u8)
            .collect()
    }

    fn bundle(archive: &[u8]) -> Vec<u8> {
        bundle_with(&TEST_SEED, archive)
    }

    fn bundle_with(seed: &Seed, archive: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut source = archive;
        write_seeded(
            &mut out,
            &passphrase(),
            &test_params(),
            &manifest(),
            &ARCHIVE_KEY,
            &mut source,
            archive.len() as u64,
            &AtomicBool::new(false),
            &mut |_, _| {},
            seed,
        )
        .expect("the fixture bundle writes");
        out
    }

    fn read_bundle(bytes: &[u8]) -> Result<(Reader<&[u8]>, Vec<u8>), BackupError> {
        let mut reader = Reader::open(bytes, bytes.len() as u64, &passphrase())?;
        let mut archive = Vec::new();
        reader.copy_archive(&mut archive, &AtomicBool::new(false), &mut |_, _| {})?;
        Ok((reader, archive))
    }

    fn open_error(bytes: &[u8]) -> BackupError {
        match Reader::open(bytes, bytes.len() as u64, &passphrase()) {
            Ok(_) => panic!("the corrupted bundle opened"),
            Err(error) => error,
        }
    }

    fn corrupt(bytes: &[u8], offset: usize, mask: u8) -> Vec<u8> {
        let mut bytes = bytes.to_vec();
        bytes[offset] ^= mask;
        bytes
    }

    fn hex(bytes: &[u8]) -> String {
        use std::fmt::Write as _;
        let mut text = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            let _ = write!(text, "{byte:02x}");
        }
        text
    }

    #[test]
    fn format_arithmetic_matches_the_layout() {
        assert_eq!(PROLOGUE_LEN, 103);
        assert_eq!(HEADER_LEN, 93);
        assert_eq!(HEADER_OFFSET + HEADER_LEN as usize, PROLOGUE_LEN);
        assert_eq!(
            4 + 2 + 4 + 1 + 4 + 4 + 4 + SALT_LEN + BUNDLE_ID_LEN + NONCE_PREFIX_LEN + 4 + 8 + 8 + 4,
            PROLOGUE_LEN
        );
        assert_eq!(OFF_FLAGS + 4, PROLOGUE_LEN);
        assert_eq!(AAD_LEN, 4 + 2 + 32 + BUNDLE_ID_LEN + 8 + 1 + 4);
        assert_eq!(FRAME_HEADER_LEN, 4 + 1 + 1 + KEY_LEN + 4);
    }

    #[test]
    fn prologue_is_the_documented_layout() {
        let archive = [0xaa, 0xbb, 0xcc];
        let bytes = bundle(&archive);
        assert_eq!(&bytes[OFF_MAGIC..OFF_MAGIC + 4], b"ZWB1");
        assert_eq!(le_u16(&bytes[OFF_VERSION..OFF_VERSION + 2]), FORMAT_VERSION);
        assert_eq!(
            le_u32(&bytes[OFF_HEADER_LEN..OFF_HEADER_LEN + 4]),
            HEADER_LEN
        );
        assert_eq!(bytes[OFF_KDF], KDF_ARGON2ID);
        assert_eq!(le_u32(&bytes[OFF_M_COST..OFF_M_COST + 4]), TEST_M_COST);
        assert_eq!(le_u32(&bytes[OFF_T_COST..OFF_T_COST + 4]), TEST_T_COST);
        assert_eq!(le_u32(&bytes[OFF_P_COST..OFF_P_COST + 4]), TEST_P_COST);
        assert_eq!(
            &bytes[OFF_SALT..OFF_SALT + SALT_LEN],
            TEST_SEED.salt.as_slice()
        );
        assert_eq!(
            &bytes[OFF_BUNDLE_ID..OFF_BUNDLE_ID + BUNDLE_ID_LEN],
            TEST_SEED.bundle_id.as_slice()
        );
        assert_eq!(
            &bytes[OFF_NONCE_PREFIX..OFF_NONCE_PREFIX + NONCE_PREFIX_LEN],
            TEST_SEED.nonce_prefix.as_slice()
        );
        assert_eq!(
            le_u32(&bytes[OFF_CHUNK_SIZE..OFF_CHUNK_SIZE + 4]),
            CHUNK_SIZE
        );
        let plaintext_len = (frame_len() + archive.len()) as u64;
        assert_eq!(plaintext_len, 3 + frame_len() as u64);
        assert_eq!(le_u64(&bytes[OFF_CHUNK_COUNT..OFF_CHUNK_COUNT + 8]), 1);
        assert_eq!(
            le_u64(&bytes[OFF_PLAINTEXT_LEN..OFF_PLAINTEXT_LEN + 8]),
            plaintext_len
        );
        assert_eq!(le_u32(&bytes[OFF_FLAGS..OFF_FLAGS + 4]), 0);
        assert_eq!(
            bytes.len() as u64,
            PROLOGUE_LEN as u64 + plaintext_len + TAG_LEN as u64
        );
        // A fixed passphrase, seed, manifest, archive key and payload: the
        // whole bundle, and so its wire format, is reproducible.
        assert_eq!(hex(&sha256(&bytes)), GOLDEN_DIGEST);
    }

    #[test]
    fn default_kdf_parameters_are_rfc_9106_and_in_bounds() {
        let params = KdfParams::default();
        assert_eq!(
            (params.m_cost_kib, params.t_cost, params.p_cost),
            (65536, 3, 1)
        );
        assert!(params.within_bounds());
        assert!(
            KdfParams {
                m_cost_kib: 8192,
                t_cost: 16,
                p_cost: 8
            }
            .within_bounds()
        );
        for params in [
            KdfParams {
                m_cost_kib: 8191,
                ..params
            },
            KdfParams {
                m_cost_kib: 1024 * 1024 + 1,
                ..params
            },
            KdfParams {
                t_cost: 0,
                ..params
            },
            KdfParams {
                t_cost: 17,
                ..params
            },
            KdfParams {
                p_cost: 0,
                ..params
            },
            KdfParams {
                p_cost: 9,
                ..params
            },
        ] {
            assert!(!params.within_bounds(), "{params:?} was accepted");
        }
    }

    #[test]
    fn empty_passphrase_is_refused() {
        assert!(Passphrase::new("").is_none());
        assert!(Passphrase::new(" ").is_some());
        assert_eq!(passphrase().expose(), TEST_PASSPHRASE);
    }

    #[test]
    fn passphrase_debug_is_redacted() {
        let passphrase = Passphrase::new("hunter2").expect("not empty");
        assert_eq!(format!("{passphrase:?}"), "<redacted>");
        assert!(!format!("{passphrase:?}").contains("hunter2"));
    }

    #[test]
    fn empty_archive_round_trips() {
        let bytes = bundle(&[]);
        let (reader, archive) = read_bundle(&bytes).expect("the bundle opens");
        assert_eq!(reader.manifest(), &manifest());
        assert_eq!(reader.archive_key().as_slice(), ARCHIVE_KEY.as_slice());
        assert_eq!(reader.archive_len(), 0);
        assert!(archive.is_empty());
    }

    #[test]
    fn small_archive_round_trips() {
        let original = archive_bytes(4096);
        let bytes = bundle(&original);
        let (reader, archive) = read_bundle(&bytes).expect("the bundle opens");
        assert_eq!(reader.manifest(), &manifest());
        assert_eq!(reader.archive_key().as_slice(), ARCHIVE_KEY.as_slice());
        assert_eq!(reader.archive_len(), original.len() as u64);
        assert_eq!(archive, original);
    }

    #[test]
    fn chunk_boundaries_round_trip() {
        let frame = frame_len();
        let chunk = CHUNK_SIZE as usize;
        // Plaintext lengths of exactly one chunk minus one, one chunk, one
        // chunk plus one, and three chunks.
        for archive_len in [
            chunk - frame - 1,
            chunk - frame,
            chunk - frame + 1,
            2 * chunk,
        ] {
            let original = archive_bytes(archive_len);
            let plaintext_len = (frame + archive_len) as u64;
            let chunks = plaintext_len.div_ceil(u64::from(CHUNK_SIZE));
            let bytes = bundle(&original);
            assert_eq!(
                bytes.len() as u64,
                PROLOGUE_LEN as u64 + plaintext_len + chunks * TAG_LEN as u64
            );
            let (_, archive) = read_bundle(&bytes).expect("the bundle opens");
            assert_eq!(archive, original, "archive of {archive_len} bytes");
        }
    }

    #[test]
    fn progress_reaches_the_archive_length() {
        let original = archive_bytes(CHUNK_SIZE as usize + 17);
        let bytes = bundle(&original);
        let mut reader =
            Reader::open(&bytes[..], bytes.len() as u64, &passphrase()).expect("the bundle opens");
        let mut archive = Vec::new();
        let mut seen = Vec::new();
        reader
            .copy_archive(&mut archive, &AtomicBool::new(false), &mut |done, total| {
                seen.push((done, total))
            })
            .expect("the archive copies");
        assert_eq!(archive, original);
        assert_eq!(
            seen.last(),
            Some(&(original.len() as u64, original.len() as u64))
        );
    }

    #[test]
    fn public_write_round_trips() {
        let original = archive_bytes(1024);
        let mut bytes = Vec::new();
        let mut source = original.as_slice();
        write(
            &mut bytes,
            &passphrase(),
            &test_params(),
            &manifest(),
            &ARCHIVE_KEY,
            &mut source,
            original.len() as u64,
            &AtomicBool::new(false),
            &mut |_, _| {},
        )
        .expect("the bundle writes");
        assert_ne!(
            &bytes[OFF_SALT..OFF_SALT + SALT_LEN],
            TEST_SEED.salt.as_slice()
        );
        let (_, archive) = read_bundle(&bytes).expect("the bundle opens");
        assert_eq!(archive, original);
    }

    #[test]
    fn writing_requires_the_declared_archive_length() {
        let original = archive_bytes(64);
        for (declared, expected) in [(63, "too large"), (65, "truncated")] {
            let mut out = Vec::new();
            let mut source = original.as_slice();
            let Err(error) = write_seeded(
                &mut out,
                &passphrase(),
                &test_params(),
                &manifest(),
                &ARCHIVE_KEY,
                &mut source,
                declared,
                &AtomicBool::new(false),
                &mut |_, _| {},
                &TEST_SEED,
            ) else {
                panic!("a {declared}-byte declaration wrote a 64-byte archive");
            };
            match (expected, &error) {
                ("too large", BackupError::TooLarge) | ("truncated", BackupError::Truncated) => {}
                _ => panic!("unexpected error for {declared}: {error:?}"),
            }
        }
    }

    #[test]
    fn wrong_passphrase_is_refused_before_output() {
        let bytes = bundle(&archive_bytes(1000));
        let wrong = Passphrase::new("incorrect horse").expect("not empty");
        let Err(error) = Reader::open(&bytes[..], bytes.len() as u64, &wrong) else {
            panic!("the bundle opened with the wrong passphrase");
        };
        assert!(matches!(error, BackupError::WrongPassphraseOrDamaged));
        assert!(!format!("{error:?}").contains(TEST_PASSPHRASE));
    }

    #[test]
    fn every_truncation_is_rejected() {
        let bytes = bundle(&archive_bytes(3000));
        for len in [
            0,
            1,
            4,
            10,
            PROLOGUE_LEN - 1,
            PROLOGUE_LEN,
            PROLOGUE_LEN + 1,
            bytes.len() / 2,
            bytes.len() - 1,
        ] {
            let Err(error) = Reader::open(&bytes[..len], len as u64, &passphrase()) else {
                panic!("a {len}-byte truncation opened");
            };
            assert!(
                matches!(error, BackupError::Truncated),
                "{len} bytes: {error:?}"
            );
        }
        // A stream shorter than the length the caller was told fails on its
        // exact read, not on a wild allocation.
        let Err(error) = Reader::open(&bytes[..bytes.len() - 1], bytes.len() as u64, &passphrase())
        else {
            panic!("a short stream opened");
        };
        assert!(matches!(error, BackupError::Truncated));
    }

    #[test]
    fn header_corruption_is_rejected() {
        let bytes = bundle(&archive_bytes(100));
        for (offset, mask) in [
            (OFF_MAGIC, 0xff),
            (OFF_HEADER_LEN, 0x01),
            (OFF_CHUNK_SIZE, 0x01),
            (OFF_CHUNK_COUNT, 0x01),
            (OFF_FLAGS, 0x01),
        ] {
            let corrupted = corrupt(&bytes, offset, mask);
            assert!(
                matches!(open_error(&corrupted), BackupError::BadHeader),
                "offset {offset}"
            );
        }
        // A changed plaintext length no longer matches the file's real
        // length, so the size check refuses it before the key is derived.
        assert!(matches!(
            open_error(&corrupt(&bytes, OFF_PLAINTEXT_LEN, 0x01)),
            BackupError::Truncated
        ));
        assert!(matches!(
            open_error(&corrupt(&bytes, OFF_VERSION, 0x01)),
            BackupError::UnsupportedFormat(0)
        ));
        assert!(matches!(
            open_error(&corrupt(&bytes, OFF_KDF, 0x03)),
            BackupError::UnsupportedFormat(2)
        ));
        // Parameters that are still in bounds derive a different key, so the
        // first chunk no longer authenticates.
        for offset in [OFF_M_COST, OFF_T_COST, OFF_P_COST] {
            let corrupted = corrupt(&bytes, offset, 0x02);
            assert!(
                matches!(
                    open_error(&corrupted),
                    BackupError::WrongPassphraseOrDamaged
                ),
                "offset {offset}"
            );
        }
        // Header material that is authenticated as associated data.
        for offset in [OFF_SALT, OFF_BUNDLE_ID, OFF_NONCE_PREFIX] {
            let corrupted = corrupt(&bytes, offset, 0x01);
            assert!(
                matches!(
                    open_error(&corrupted),
                    BackupError::WrongPassphraseOrDamaged
                ),
                "offset {offset}"
            );
        }
    }

    #[test]
    fn oversized_kdf_parameters_are_rejected() {
        let bytes = bundle(&[]);
        let mut oversized = bytes.clone();
        oversized[OFF_M_COST..OFF_M_COST + 4].copy_from_slice(&(2 * 1024 * 1024u32).to_le_bytes());
        assert!(matches!(open_error(&oversized), BackupError::BadHeader));
        let mut too_many_passes = bytes.clone();
        too_many_passes[OFF_T_COST..OFF_T_COST + 4].copy_from_slice(&17u32.to_le_bytes());
        assert!(matches!(
            open_error(&too_many_passes),
            BackupError::BadHeader
        ));
        let mut too_many_lanes = bytes;
        too_many_lanes[OFF_P_COST..OFF_P_COST + 4].copy_from_slice(&9u32.to_le_bytes());
        assert!(matches!(
            open_error(&too_many_lanes),
            BackupError::BadHeader
        ));
    }

    #[test]
    fn a_huge_declared_length_is_rejected_before_deriving() {
        let bytes = bundle(&[]);
        let mut huge = bytes.clone();
        let plaintext_len = 1u64 << 40;
        huge[OFF_PLAINTEXT_LEN..OFF_PLAINTEXT_LEN + 8]
            .copy_from_slice(&plaintext_len.to_le_bytes());
        huge[OFF_CHUNK_COUNT..OFF_CHUNK_COUNT + 8]
            .copy_from_slice(&plaintext_len.div_ceil(u64::from(CHUNK_SIZE)).to_le_bytes());
        // The declared size is compared with the real file length before the
        // key derivation, so only the prologue is read and nothing chunk-sized
        // is allocated.
        let before = derivations();
        let Err(error) = Reader::open(&huge[..PROLOGUE_LEN], PROLOGUE_LEN as u64, &passphrase())
        else {
            panic!("a huge declared length opened");
        };
        assert!(matches!(error, BackupError::Truncated));
        assert_eq!(derivations(), before, "Argon2 ran before the length check");

        let mut overflowing = bytes;
        overflowing[OFF_PLAINTEXT_LEN..OFF_PLAINTEXT_LEN + 8]
            .copy_from_slice(&u64::MAX.to_le_bytes());
        overflowing[OFF_CHUNK_COUNT..OFF_CHUNK_COUNT + 8]
            .copy_from_slice(&u64::MAX.div_ceil(u64::from(CHUNK_SIZE)).to_le_bytes());
        assert!(matches!(
            open_error(&overflowing[..PROLOGUE_LEN]),
            BackupError::TooLarge
        ));
    }

    #[test]
    fn payload_corruption_is_rejected() {
        let bytes = bundle(&archive_bytes(4096));
        let corrupted = corrupt(&bytes, PROLOGUE_LEN + 5, 0x01);
        assert!(matches!(
            open_error(&corrupted),
            BackupError::WrongPassphraseOrDamaged
        ));

        // A later chunk opens the bundle but fails while copying.
        let original = archive_bytes(CHUNK_SIZE as usize);
        let mut bytes = bundle(&original);
        let last = PROLOGUE_LEN + CHUNK_SIZE as usize + TAG_LEN;
        bytes[last + 1] ^= 0x01;
        let mut reader =
            Reader::open(&bytes[..], bytes.len() as u64, &passphrase()).expect("the bundle opens");
        let mut archive = Vec::new();
        let Err(error) = reader.copy_archive(&mut archive, &AtomicBool::new(false), &mut |_, _| {})
        else {
            panic!("a corrupted later chunk copied");
        };
        assert!(matches!(error, BackupError::WrongPassphraseOrDamaged));
    }

    #[test]
    fn reordered_chunks_are_rejected() {
        let original = archive_bytes(3 * CHUNK_SIZE as usize);
        let mut bytes = bundle(&original);
        let chunk = CHUNK_SIZE as usize + TAG_LEN;
        let first = PROLOGUE_LEN + chunk;
        let second = first + chunk;
        for offset in 0..chunk {
            bytes.swap(first + offset, second + offset);
        }
        let mut reader =
            Reader::open(&bytes[..], bytes.len() as u64, &passphrase()).expect("the bundle opens");
        let mut archive = Vec::new();
        let Err(error) = reader.copy_archive(&mut archive, &AtomicBool::new(false), &mut |_, _| {})
        else {
            panic!("reordered chunks copied");
        };
        assert!(matches!(error, BackupError::WrongPassphraseOrDamaged));
    }

    #[test]
    fn a_chunk_from_another_bundle_is_rejected() {
        let original = archive_bytes(2 * CHUNK_SIZE as usize);
        let mut bytes = bundle(&original);
        let other_seed = Seed {
            salt: TEST_SEED.salt,
            bundle_id: [0x44; BUNDLE_ID_LEN],
            nonce_prefix: TEST_SEED.nonce_prefix,
        };
        let other = bundle_with(&other_seed, &original);
        assert_eq!(bytes.len(), other.len());
        let start = PROLOGUE_LEN + CHUNK_SIZE as usize + TAG_LEN;
        let end = start + CHUNK_SIZE as usize + TAG_LEN;
        bytes[start..end].copy_from_slice(&other[start..end]);
        let mut reader =
            Reader::open(&bytes[..], bytes.len() as u64, &passphrase()).expect("the bundle opens");
        let mut archive = Vec::new();
        let Err(error) = reader.copy_archive(&mut archive, &AtomicBool::new(false), &mut |_, _| {})
        else {
            panic!("a spliced chunk copied");
        };
        assert!(matches!(error, BackupError::WrongPassphraseOrDamaged));
    }

    #[test]
    fn trailing_bytes_are_rejected() {
        let mut bytes = bundle(&archive_bytes(100));
        let total = bytes.len();
        bytes.push(0);
        // The metadata length already disagrees with the header.
        let Err(error) = Reader::open(&bytes[..], bytes.len() as u64, &passphrase()) else {
            panic!("a bundle with a trailing byte opened");
        };
        assert!(matches!(error, BackupError::BadHeader));

        // The declared length is honest but the stream is longer: the copy
        // reads to the exact end and refuses the extra byte.
        let mut reader =
            Reader::open(&bytes[..], total as u64, &passphrase()).expect("the bundle opens");
        let mut archive = Vec::new();
        let Err(error) = reader.copy_archive(&mut archive, &AtomicBool::new(false), &mut |_, _| {})
        else {
            panic!("a trailing byte copied");
        };
        assert!(matches!(error, BackupError::BadHeader));
    }

    #[test]
    fn cancellation_stops_writing() {
        let archive = archive_bytes(CHUNK_SIZE as usize + 1);
        let mut out = Vec::new();
        let mut source = archive.as_slice();
        let Err(error) = write_seeded(
            &mut out,
            &passphrase(),
            &test_params(),
            &manifest(),
            &ARCHIVE_KEY,
            &mut source,
            archive.len() as u64,
            &AtomicBool::new(true),
            &mut |_, _| {},
            &TEST_SEED,
        ) else {
            panic!("a cancelled write succeeded");
        };
        assert!(matches!(error, BackupError::Cancelled));
        assert!(out.is_empty());
    }

    #[test]
    fn cancellation_mid_write_is_not_success() {
        let archive = archive_bytes(CHUNK_SIZE as usize + 1);
        let cancelled = AtomicBool::new(false);
        let mut out = Vec::new();
        let mut source = archive.as_slice();
        let mut calls = 0;
        let result = write_seeded(
            &mut out,
            &passphrase(),
            &test_params(),
            &manifest(),
            &ARCHIVE_KEY,
            &mut source,
            archive.len() as u64,
            &cancelled,
            &mut |_, _| {
                calls += 1;
                if calls == 1 {
                    cancelled.store(true, Ordering::Relaxed);
                }
            },
            &TEST_SEED,
        );
        assert!(matches!(result, Err(BackupError::Cancelled)));
        assert!(!out.is_empty());
    }

    #[test]
    fn cancellation_stops_copying() {
        let bytes = bundle(&archive_bytes(CHUNK_SIZE as usize + 1));
        let mut reader =
            Reader::open(&bytes[..], bytes.len() as u64, &passphrase()).expect("the bundle opens");
        let mut archive = Vec::new();
        let Err(error) = reader.copy_archive(&mut archive, &AtomicBool::new(true), &mut |_, _| {})
        else {
            panic!("a cancelled copy succeeded");
        };
        assert!(matches!(error, BackupError::Cancelled));
        assert!(archive.is_empty());
    }

    #[test]
    fn a_bundle_copies_only_once() {
        let bytes = bundle(&archive_bytes(10));
        let mut reader =
            Reader::open(&bytes[..], bytes.len() as u64, &passphrase()).expect("the bundle opens");
        let mut archive = Vec::new();
        reader
            .copy_archive(&mut archive, &AtomicBool::new(false), &mut |_, _| {})
            .expect("the first copy succeeds");
        let Err(error) = reader.copy_archive(&mut archive, &AtomicBool::new(false), &mut |_, _| {})
        else {
            panic!("the second copy succeeded");
        };
        assert!(matches!(error, BackupError::BadHeader));
    }
}

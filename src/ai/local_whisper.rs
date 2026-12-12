//! The speech-to-text engine every install carries.
//!
//! whisper.cpp is compiled into the app, so a fresh install transcribes a
//! voice message on this computer, offline, with no key and no external
//! program. The model is the multilingual base quantization, about 57 MB,
//! shipped beside the binary or downloaded once by the installer.
//!
//! The model is loaded for one transcription and dropped afterwards; one
//! process-wide lock keeps two chats from running whisper.cpp at once. The
//! audio and its text are never logged.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::ai::AiError;

/// The model file every install carries.
pub const MODEL_FILE_NAME: &str = "ggml-base-q5_1.bin";
/// The model's SHA-256, as the installer and the release packages check it.
pub const MODEL_SHA256: &str = "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898";
/// The model's size in bytes.
pub const MODEL_BYTES: u64 = 59_707_625;
/// A file below this is a cut-off download, not a model.
const MIN_MODEL_BYTES: u64 = 40 * 1024 * 1024;
/// A file above this is not the model this build expects.
const MAX_MODEL_BYTES: u64 = 512 * 1024 * 1024;
/// The longest audio the included engine takes. Longer recordings go to an
/// external tool or a configured endpoint.
pub const MAX_AUDIO_SECONDS: u64 = 600;
/// The cache entry's source for a transcript this engine made.
pub const SOURCE_LOCAL_ENGINE: &str = "local-engine";
/// The message a cancelled transcription carries.
pub const CANCELLED: &str = "a transcrição foi cancelada";
/// How often a waiting request checks whether it was cancelled.
const WAIT_STEP: Duration = Duration::from_millis(50);
/// A stretch of the clip with no segment in it longer than this, while its
/// samples still carry speech-like energy, is treated as speech the engine
/// dropped without a word rather than as a pause. Three seconds is a first
/// guess and needs calibration on real voice notes: long enough that an
/// ordinary breath or pause between sentences never trips it, short enough
/// that a swallowed sentence is reported instead of silently missing.
const SUSPICIOUS_GAP: Duration = Duration::from_secs(3);
/// The root-mean-square energy of a gap at or above which the gap reads as
/// speech rather than silence or room tone. Like [`SUSPICIOUS_GAP`] this
/// needs calibration on real voice notes; it only has to separate a quiet
/// pause from a voice someone kept speaking through.
const SPEECH_LIKE_RMS: f32 = 0.02;

/// Why a file that looked like the model cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelProblem {
    /// The path is missing or is not a regular file.
    NotAFile,
    /// The file is smaller than a complete model.
    TooSmall(u64),
    /// The file is larger than the model this build carries.
    TooLarge(u64),
    /// The file exists but cannot be read.
    Unreadable,
}

impl ModelProblem {
    /// The line the settings page shows under "Motor incluído".
    pub fn description(&self) -> String {
        match self {
            Self::NotAFile => "o arquivo do modelo não existe".into(),
            Self::TooSmall(bytes) => {
                format!("o modelo tem só {bytes} bytes; o download pode ter sido interrompido")
            }
            Self::TooLarge(bytes) => {
                format!("o modelo tem {bytes} bytes, acima do esperado")
            }
            Self::Unreadable => "o modelo não pôde ser lido".into(),
        }
    }
}

/// Whether the install has a usable model, and where it was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WhisperModel {
    /// A complete model at this path.
    Ready(PathBuf),
    /// No candidate was a usable file.
    Missing {
        /// Every path that was tried, in order, for the settings page.
        searched: Vec<PathBuf>,
    },
    /// A candidate exists but is not a complete model.
    Damaged {
        /// The first damaged candidate.
        path: PathBuf,
        /// What is wrong with it.
        problem: ModelProblem,
    },
}

impl WhisperModel {
    /// The model's path when it is ready.
    pub fn ready(&self) -> Option<&Path> {
        match self {
            Self::Ready(path) => Some(path),
            Self::Missing { .. } | Self::Damaged { .. } => None,
        }
    }
}

/// A request's cancellation flag. Cloning it shares the flag.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// Asks the running engine to stop at the next segment.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether a stop was asked for.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Every place this install may keep the model, most specific first.
///
/// A release puts it beside the binary, in the macOS bundle's Resources or
/// in the system's shared data directory; a source install puts it in the
/// user's data directory. `ZAPWELL_WHISPER_MODEL` overrides them all.
pub fn candidates(data: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut push = |path: PathBuf| {
        if !paths.contains(&path) {
            paths.push(path);
        }
    };
    if let Some(value) = std::env::var_os("ZAPWELL_WHISPER_MODEL") {
        let path = PathBuf::from(value);
        if path.is_absolute() {
            push(path);
        } else {
            log::warn!("ignoring a relative ZAPWELL_WHISPER_MODEL");
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        push(dir.join("models").join(MODEL_FILE_NAME));
        push(dir.join("../Resources/models").join(MODEL_FILE_NAME));
        push(dir.join("../share/zapwell/models").join(MODEL_FILE_NAME));
    }
    // A model the person put in their own data directory wins over one a
    // system package installed, and both win over nothing.
    push(data.join("models").join(MODEL_FILE_NAME));
    push(PathBuf::from("/usr/share/zapwell/models").join(MODEL_FILE_NAME));
    push(PathBuf::from("/usr/local/share/zapwell/models").join(MODEL_FILE_NAME));
    paths
}

/// Whether one candidate is a complete model, by a stat alone.
pub fn preflight(path: &Path) -> Result<(), ModelProblem> {
    let metadata = std::fs::metadata(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => ModelProblem::NotAFile,
        _ => ModelProblem::Unreadable,
    })?;
    if !metadata.is_file() {
        return Err(ModelProblem::NotAFile);
    }
    let bytes = metadata.len();
    if bytes < MIN_MODEL_BYTES {
        return Err(ModelProblem::TooSmall(bytes));
    }
    if bytes > MAX_MODEL_BYTES {
        return Err(ModelProblem::TooLarge(bytes));
    }
    Ok(())
}

/// Finds the included model and says why it is unusable when it is.
pub fn status(data: &Path) -> WhisperModel {
    status_of(&candidates(data))
}

/// The same search over an explicit list, so tests need not see a model the
/// host may have installed.
fn status_of(paths: &[PathBuf]) -> WhisperModel {
    let searched = paths.to_vec();
    let mut damaged = None;
    for path in paths {
        match preflight(path) {
            Ok(()) => return WhisperModel::Ready(path.clone()),
            Err(ModelProblem::NotAFile) => {}
            Err(problem) => {
                damaged.get_or_insert((path.clone(), problem));
            }
        }
    }
    match damaged {
        Some((path, problem)) => WhisperModel::Damaged { path, problem },
        None => WhisperModel::Missing { searched },
    }
}

/// The decoding choices one transcription is made with, kept apart from
/// whisper.cpp so a test can check them without loading a model.
#[derive(Clone, Debug, PartialEq)]
struct ParamsSpec {
    /// The language to transcribe in, or `None` to let the engine detect it.
    language: Option<String>,
    /// The starting temperature: greedy first, as before.
    temperature: f32,
    /// How far the temperature climbs when a decode looks doubtful. This is
    /// whisper.cpp's own default and it is what switches its fallback ladder
    /// on: at `0.0` a doubtful window is simply dropped, and `best_of` never
    /// gets a second decoder to look at.
    temperature_inc: f32,
    /// How many candidates the greedy decoder keeps at each step.
    best_of: i32,
}

/// The spec for one transcription in `language` (`None` detects it).
fn params_spec(language: Option<&str>) -> ParamsSpec {
    ParamsSpec {
        language: language
            .map(str::trim)
            .filter(|language| !language.is_empty())
            .map(str::to_owned),
        temperature: 0.0,
        temperature_inc: 0.2,
        best_of: 5,
    }
}

/// Transcribes one audio file at 16 kHz. Blocking: call it from
/// `spawn_blocking`, never from the interface thread or an async worker.
///
/// `language` names the spoken language when the reader's interface hints
/// one; `None` lets the engine detect it, which it does once, from the
/// opening of the clip, and then keeps for the whole file.
pub fn transcribe(
    model: &Path,
    audio: &Path,
    language: Option<&str>,
    cancel: &Cancel,
) -> Result<String, AiError> {
    silence_engine_logs();
    let samples = crate::audio::decode_file(audio).map_err(|error| {
        log::debug!("the included engine could not decode the audio: {error}");
        AiError::AudioFailed("não foi possível decodificar o áudio para transcrever".into())
    })?;
    let limit = crate::voice::RATE as usize * MAX_AUDIO_SECONDS as usize;
    if samples.len() > limit {
        return Err(AiError::AudioFailed(
            "o áudio é longo demais para o motor incluído".into(),
        ));
    }
    let samples = crate::voice::resample_mono(&samples, crate::voice::RATE, 16_000);
    let _running = wait_for_engine(cancel)?;
    let context = WhisperContext::new_with_params(model, WhisperContextParameters::default())
        .map_err(|_| {
            AiError::AudioUnavailable(
                "o modelo de transcrição incluído não pôde ser carregado".into(),
            )
        })?;
    let mut state = context.create_state().map_err(|_| {
        AiError::AudioUnavailable("o modelo de transcrição incluído não pôde ser carregado".into())
    })?;
    let spec = params_spec(language);
    let mut params = FullParams::new(SamplingStrategy::Greedy {
        best_of: spec.best_of,
    });
    params.set_language(spec.language.as_deref());
    params.set_translate(false);
    params.set_no_context(true);
    params.set_suppress_blank(true);
    params.set_suppress_nst(true);
    params.set_temperature(spec.temperature);
    params.set_temperature_inc(spec.temperature_inc);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_n_threads(threads());
    let deadline = Instant::now() + deadline_for(samples.len());
    // `whisper-rs`'s "safe" abort callback boxes the closure incorrectly and
    // reads it as another type; a raw callback with data we own keeps the
    // flag and the deadline sound.
    let mut abort = AbortGuard {
        cancel: cancel.clone(),
        deadline,
    };
    // SAFETY: `abort` lives until `full` returns, and the callback only reads
    // an atomic flag and an `Instant`.
    unsafe {
        params.set_abort_callback(Some(abort_callback));
        params.set_abort_callback_user_data(&mut abort as *mut AbortGuard as *mut std::ffi::c_void);
    }
    let started = Instant::now();
    let result = state.full(params, &samples);
    drop(abort);
    if let Err(error) = result {
        if cancel.is_cancelled() {
            return Err(AiError::AudioUnavailable(CANCELLED.into()));
        }
        if Instant::now() >= deadline {
            return Err(AiError::Timeout);
        }
        log::debug!("the included engine failed: {error}");
        return Err(AiError::AudioFailed(
            "o motor de transcrição incluído falhou".into(),
        ));
    }
    // The spans are kept beside the words: whisper.cpp drops a window it
    // takes for non-speech without a trace, and joining the text alone would
    // make the hole look like a finished transcript.
    let mut parts = Vec::new();
    let mut spans = Vec::new();
    for segment in state.as_iter() {
        parts.push(segment.to_string());
        spans.push((
            centiseconds(segment.start_timestamp()),
            centiseconds(segment.end_timestamp()),
        ));
    }
    let text = parts.join(" ");
    log::debug!(
        "included engine: {} samples in {} ms",
        samples.len(),
        started.elapsed().as_millis()
    );
    let text = checked_transcript(&text)?;
    let duration = Duration::from_millis(samples.len() as u64 * 1_000 / 16_000);
    if suspicious_gap(&spans, duration, |start, end| gap_rms(&samples, start, end)) {
        return Err(AiError::AudioFailed(
            "um trecho com fala ficou sem transcrição".into(),
        ));
    }
    Ok(text)
}

/// A whisper.cpp segment timestamp, in centiseconds, as a duration.
fn centiseconds(value: i64) -> Duration {
    Duration::from_millis(u64::try_from(value).unwrap_or(0).saturating_mul(10))
}

/// The engine's answer as a transcript, or the failure every strategy must
/// fall through on.
///
/// An empty answer and one holding only non-speech markers such as
/// `[BLANK_AUDIO]` are errors, not empty successes: in `Auto` and local mode
/// the next engine gets its turn, and in a direct request the bubble shows
/// the failure and its retry instead of an empty transcript.
fn checked_transcript(text: &str) -> Result<String, AiError> {
    if text.trim().is_empty() || only_annotations(text) {
        return Err(AiError::AudioFailed(
            "nenhuma fala foi reconhecida no áudio".into(),
        ));
    }
    Ok(text.to_owned())
}

/// Whether some stretch of the clip holds speech the engine never turned
/// into a segment: a gap before the first segment, between segments, or
/// after the last one, longer than [`SUSPICIOUS_GAP`] and carrying
/// speech-like energy according to `gap_rms`.
///
/// A long genuine pause, or silence at either end of the clip, is not
/// flagged, because its energy stays low. With no segments at all there is
/// nothing to compare against, and the caller reports the missing speech
/// itself instead.
fn suspicious_gap(
    spans: &[(Duration, Duration)],
    duration: Duration,
    gap_rms: impl Fn(Duration, Duration) -> f32,
) -> bool {
    let Some(first) = spans.first() else {
        return false;
    };
    let is_suspicious = |start: Duration, end: Duration| {
        end > start && end - start > SUSPICIOUS_GAP && gap_rms(start, end) >= SPEECH_LIKE_RMS
    };
    if is_suspicious(Duration::ZERO, first.0) {
        return true;
    }
    for pair in spans.windows(2) {
        if is_suspicious(pair[0].1, pair[1].0) {
            return true;
        }
    }
    let last_end = spans[spans.len() - 1].1;
    last_end < duration && is_suspicious(last_end, duration)
}

/// The root-mean-square energy of `samples` (16 kHz, as the engine heard
/// them) between two instants.
fn gap_rms(samples: &[f32], start: Duration, end: Duration) -> f32 {
    let index = |instant: Duration| (instant.as_secs_f64() * 16_000.0).floor() as usize;
    let from = index(start).min(samples.len());
    let to = index(end).min(samples.len());
    if to <= from {
        return 0.0;
    }
    let mean_square: f64 = samples[from..to]
        .iter()
        .map(|sample| f64::from(*sample) * f64::from(*sample))
        .sum::<f64>()
        / (to - from) as f64;
    mean_square.sqrt() as f32
}

/// Silences whisper.cpp's own log, which prints decoded token text to stderr
/// by default. The app's own debug line records only timing and sample count.
fn silence_engine_logs() {
    static ONCE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    ONCE.get_or_init(|| {
        // SAFETY: the callback only discards its arguments and never unwinds.
        unsafe {
            whisper_rs::whisper_rs_sys::whisper_log_set(Some(discard_log), std::ptr::null_mut());
        }
    });
}

/// The log callback whisper.cpp calls; it never touches the text.
unsafe extern "C" fn discard_log(
    _level: whisper_rs::whisper_rs_sys::ggml_log_level,
    _text: *const std::os::raw::c_char,
    _user_data: *mut std::ffi::c_void,
) {
}

/// What the engine's abort callback reads: the request's flag and the
/// deadline after which a stuck inference is abandoned.
struct AbortGuard {
    cancel: Cancel,
    deadline: Instant,
}

/// # Safety
///
/// `data` must point at the `AbortGuard` whose address was given to
/// `set_abort_callback_user_data`, and it must outlive the inference.
unsafe extern "C" fn abort_callback(data: *mut std::ffi::c_void) -> bool {
    // SAFETY: the caller guarantees a live `AbortGuard` at this address.
    let guard = unsafe { &*(data as *const AbortGuard) };
    guard.cancel.is_cancelled() || Instant::now() >= guard.deadline
}

/// Waits for the one inference slot, stopping when the request is cancelled.
fn wait_for_engine(cancel: &Cancel) -> Result<MutexGuard<'static, ()>, AiError> {
    static INFERENCE: Mutex<()> = Mutex::new(());
    loop {
        if cancel.is_cancelled() {
            return Err(AiError::AudioUnavailable(CANCELLED.into()));
        }
        match INFERENCE.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(WAIT_STEP),
        }
    }
}

/// How long one inference may take, from the audio's length, bounded so a
/// stuck request cannot hold the engine for an hour.
fn deadline_for(samples: usize) -> Duration {
    let seconds = samples as u64 / 16_000;
    Duration::from_secs((120 + 3 * seconds).min(20 * 60))
}

/// Whisper's own thread count: enough to keep a short clip quick, few enough
/// to leave the window and the audio decoder room on a small machine.
fn threads() -> i32 {
    std::thread::available_parallelism()
        .map(|count| count.get().clamp(2, 6) as i32)
        .unwrap_or(4)
}

/// Whether the model only wrote a non-speech marker such as `[BLANK_AUDIO]`.
fn only_annotations(text: &str) -> bool {
    let text = text.trim();
    if text.is_empty() {
        return false;
    }
    text.split_whitespace().all(|word| {
        (word.starts_with('[') && word.ends_with(']'))
            || (word.starts_with('(') && word.ends_with(')'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silence_marker_is_not_speech() {
        assert!(only_annotations("[BLANK_AUDIO]"));
        assert!(only_annotations(" [Música] "));
        assert!(only_annotations("(silence)"));
        assert!(!only_annotations("olá"));
        assert!(!only_annotations("[Música] e boa noite"));
    }

    #[test]
    fn the_spec_carries_the_language_and_the_fallback_ladder() {
        let hinted = params_spec(Some("pt"));
        assert_eq!(hinted.language.as_deref(), Some("pt"));
        assert_eq!(hinted.temperature, 0.0);
        assert_eq!(
            hinted.temperature_inc, 0.2,
            "whisper.cpp's default increment keeps its fallback ladder alive"
        );
        assert_eq!(hinted.best_of, 5);

        let detected = params_spec(None);
        assert_eq!(detected.language, None, "no hint means the engine detects");
        assert_eq!(detected.temperature_inc, 0.2);

        assert_eq!(
            params_spec(Some("  ")).language,
            None,
            "a blank hint detects like no hint"
        );
    }

    #[test]
    fn an_annotation_only_answer_is_an_error_not_an_empty_success() {
        for answer in ["", "   ", "[BLANK_AUDIO]", " [Música] ", "(silence)"] {
            let error = checked_transcript(answer).unwrap_err();
            assert!(
                matches!(error, AiError::AudioFailed(_)),
                "{answer:?} must fail so the next engine is tried: {error}"
            );
        }
        assert_eq!(checked_transcript("olá").unwrap(), "olá");
        assert_eq!(
            checked_transcript("[Música] e boa noite").unwrap(),
            "[Música] e boa noite",
            "an annotation beside speech is speech"
        );
    }

    /// Builds spans and energies in whole seconds and asks [`suspicious_gap`].
    fn gap_flagged(segments: &[(u64, u64)], duration: u64, energies: &[((u64, u64), f32)]) -> bool {
        let spans: Vec<(Duration, Duration)> = segments
            .iter()
            .map(|(start, end)| (Duration::from_secs(*start), Duration::from_secs(*end)))
            .collect();
        suspicious_gap(&spans, Duration::from_secs(duration), |start, end| {
            let gap = (start.as_secs(), end.as_secs());
            energies
                .iter()
                .find(|(range, _)| *range == gap)
                .map(|(_, energy)| *energy)
                .unwrap_or(0.0)
        })
    }

    #[test]
    fn a_long_gap_full_of_speech_is_flagged_wherever_it_sits() {
        // Seven seconds of speech energy between two segments.
        assert!(gap_flagged(&[(0, 2), (9, 11)], 11, &[((2, 9), 0.1)]));
        // The same stretch trailing the last segment.
        assert!(gap_flagged(&[(0, 2)], 9, &[((2, 9), 0.1)]));
        // And leading into the first one.
        assert!(gap_flagged(&[(7, 9)], 9, &[((0, 7), 0.1)]));
    }

    #[test]
    fn a_pause_or_silence_is_not_flagged_as_dropped_speech() {
        // One second is a pause, however energetic.
        assert!(!gap_flagged(&[(0, 2), (3, 5)], 5, &[((2, 3), 0.1)]));
        // Five seconds of near-silence between segments is a quiet stretch.
        assert!(!gap_flagged(&[(0, 2), (7, 9)], 9, &[((2, 7), 0.001)]));
        // A clip that opens with silence before the first word.
        assert!(!gap_flagged(&[(5, 7)], 7, &[((0, 5), 0.001)]));
        // Trailing silence after the last word.
        assert!(!gap_flagged(&[(0, 2)], 8, &[((2, 8), 0.001)]));
        // No segments at all: the missing speech is reported by the caller.
        assert!(!gap_flagged(&[], 10, &[((0, 10), 0.1)]));
        // Segments that meet never leave a gap to flag.
        assert!(!gap_flagged(&[(0, 2), (2, 4)], 4, &[((2, 2), 0.1)]));
    }

    #[test]
    fn gap_energy_is_the_rms_of_the_gap_samples() {
        let silence = vec![0.0f32; 16_000 * 4];
        assert_eq!(
            gap_rms(&silence, Duration::ZERO, Duration::from_secs(4)),
            0.0
        );
        let voice = vec![0.5f32; 16_000 * 4];
        let energy = gap_rms(&voice, Duration::from_secs(1), Duration::from_secs(3));
        assert!((energy - 0.5).abs() < 0.001, "{energy}");
        assert_eq!(
            gap_rms(&voice, Duration::from_secs(9), Duration::from_secs(12)),
            0.0,
            "past the end of the clip there is no energy to read"
        );
    }

    #[test]
    fn a_cancel_flag_is_shared_by_its_clones() {
        let cancel = Cancel::default();
        let clone = cancel.clone();
        assert!(!cancel.is_cancelled());
        clone.cancel();
        assert!(cancel.is_cancelled());
    }

    #[test]
    fn a_shortened_model_is_damaged() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        std::fs::create_dir_all(&models).unwrap();
        let path = models.join(MODEL_FILE_NAME);
        std::fs::write(&path, vec![0u8; 1024]).unwrap();
        assert!(matches!(
            preflight(&path),
            Err(ModelProblem::TooSmall(1024))
        ));
        assert!(matches!(
            status_of(std::slice::from_ref(&path)),
            WhisperModel::Damaged {
                problem: ModelProblem::TooSmall(1024),
                ..
            }
        ));
    }

    #[test]
    fn a_complete_sized_file_is_ready() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        std::fs::create_dir_all(&models).unwrap();
        let path = models.join(MODEL_FILE_NAME);
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MODEL_BYTES).unwrap();
        assert_eq!(preflight(&path), Ok(()));
        assert_eq!(status(dir.path()), WhisperModel::Ready(path));
    }

    #[test]
    fn the_model_constants_match_the_install_manifest() {
        let manifest = include_str!("../../packaging/whisper-model.env");
        let value = |key: &str| {
            manifest
                .lines()
                .find_map(|line| line.strip_prefix(&format!("{key}=")))
                .unwrap_or_else(|| panic!("{key} in the manifest"))
        };
        assert_eq!(value("WHISPER_MODEL_NAME"), MODEL_FILE_NAME);
        assert_eq!(value("WHISPER_MODEL_SHA256"), MODEL_SHA256);
        assert_eq!(value("WHISPER_MODEL_BYTES"), MODEL_BYTES.to_string());
    }

    #[test]
    #[ignore = "needs ZAPWELL_WHISPER_MODEL and ZAPWELL_WHISPER_TEST_AUDIO"]
    fn the_included_engine_loads_a_real_model() {
        let Some(model) = std::env::var_os("ZAPWELL_WHISPER_MODEL") else {
            return;
        };
        let Some(audio) = std::env::var_os("ZAPWELL_WHISPER_TEST_AUDIO") else {
            return;
        };
        let text = transcribe(
            Path::new(&model),
            Path::new(&audio),
            Some("pt"),
            &Cancel::default(),
        )
        .expect("the model and the clip transcribe");
        let _ = text;
    }
}

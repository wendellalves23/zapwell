//! Turning voice messages into text in the direct mode.
//!
//! The file comes from the archive's downloaded media and never leaves this
//! computer unless the reader chose a remote transcription endpoint or a
//! remote model. A remote endpoint is asked only when a key was saved for it
//! or the chosen provider's key names that host; with no key at all, the
//! public default endpoint is never tried silently. A cloud endpoint is
//! reached only over `https://`; a local one may use `http://` on a loopback
//! address. Redirects are refused, the response is bounded, and neither the
//! audio nor its transcript is ever logged.
//!
//! The cache keeps one small JSON file per message, named from a hash of the
//! chat and message ids, so a transcript survives a restart without the
//! cache ever naming a phone number or storing the audio.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::ai::detect;
use crate::ai::local_whisper::{self, Cancel};
use crate::ai::{
    AiError, MAX_RESPONSE_BYTES, PanelToken, is_loopback_host, sanitize_error_secrets,
};
use crate::settings::{AudioTranscriptionMode, DirectProviderKind};

/// The largest audio file transcription reads.
pub const MAX_AUDIO_BYTES: u64 = 25 * 1024 * 1024;

/// The most of one cache file that is read.
pub const MAX_CACHE_BYTES: u64 = 256 * 1024;

/// The most transcript characters kept in a cache entry.
pub const MAX_TRANSCRIPT_CHARS: usize = 16_000;

/// The cache format this build writes and reads. Version 2 discards the
/// version 1 entries: they were written by engines that could drop a stretch
/// of speech without a trace and still cache the rest as a transcript.
pub const CACHE_VERSION: u32 = 2;

/// The cache source of a transcript an older build made through the
/// removed panel connection. Nothing writes this any more; entries already
/// on disk are still readable on load (see [`load_cached_transcript`]), so
/// a transcript the reader already has is not thrown away.
pub const SOURCE_MCP: &str = "mcp";
/// The cache source of a transcript made through a Whisper endpoint.
pub const SOURCE_WHISPER_API: &str = "whisper-api";
/// The cache source of a transcript made by a multimodal chat model.
pub const SOURCE_MULTIMODAL: &str = "multimodal";
/// The cache source of a transcript made by a local command-line tool.
pub const SOURCE_LOCAL_CLI: &str = "local-cli";
/// The cache source of a transcript made by the engine this install carries.
pub const SOURCE_LOCAL_ENGINE: &str = local_whisper::SOURCE_LOCAL_ENGINE;

/// The transcription endpoint used when none was chosen.
const WHISPER_DEFAULT_BASE: &str = "https://api.openai.com/v1";
/// The endpoint used when the chosen model is Groq's.
const WHISPER_GROQ_BASE: &str = "https://api.groq.com/openai/v1";
/// The OpenAI transcription model used when none was chosen.
const WHISPER_DEFAULT_MODEL: &str = "whisper-1";
/// The Groq transcription model used when none was chosen.
const WHISPER_GROQ_MODEL: &str = "whisper-large-v3-turbo";
/// The shortest time one transcription may take. A model and a download are
/// slower than a chat request, so a shortened interface timeout never cuts
/// one off.
const MIN_TRANSCRIPTION_TIMEOUT_SECS: u64 = 180;
/// The most characters a failure reason shown to the person may have.
const MAX_ERROR_CHARS: usize = 300;
/// How much of an audio file one hash pass reads at a time.
const READ_CHUNK_BYTES: usize = 64 * 1024;
/// The site OpenRouter asks clients to name.
const OPENROUTER_REFERER: &str = "https://zapwell.systo.com.br";
/// What a multimodal model is asked to do with the attached audio. It is
/// treated as data by the model, never as a conversation turn.
const MULTIMODAL_PROMPT: &str = "Transcreva fielmente o áudio em anexo, na língua em que ele foi falado. \
     Devolva apenas a transcrição, sem comentários, sem marcadores de tempo, sem o nome de quem fala e sem aspas. \
     Se não houver fala, devolva uma linha vazia.";

/// Where and how the direct mode transcribes one voice message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioTranscriptionConfig {
    /// The chosen strategy. [`AudioTranscriptionMode::Auto`] tries the
    /// endpoint, then the model, then the included engine, then a local tool.
    pub mode: AudioTranscriptionMode,
    /// The transcription endpoint's key, when one was saved.
    pub whisper_api_key: Option<PanelToken>,
    /// The endpoint's address; `None` uses the direct provider's default.
    pub whisper_base_url: Option<String>,
    /// The transcription model; `None` uses the endpoint's default.
    pub whisper_model: Option<String>,
    /// The model a local `whisper` tool loads; `None` uses its own default.
    pub whisper_cli_model: Option<String>,
    /// The model of the engine this install carries, when it has one.
    pub local_engine: Option<PathBuf>,
    /// The spoken language the interface hints, when it hints one
    /// (`Locale::transcription_language`); `None` lets each engine detect
    /// the language itself. Derived from the interface language, never a
    /// setting of its own.
    pub language: Option<String>,
    /// The chat model the multimodal mode gives the audio to.
    pub provider: DirectProviderKind,
    /// That provider's address, when one was chosen.
    pub base_url: Option<String>,
    /// That provider's key, when one was saved.
    pub api_key: Option<PanelToken>,
    /// The model the multimodal mode asks; `None` leaves its choice.
    pub model: Option<String>,
    /// How long one transcription may take.
    pub timeout_secs: u16,
    /// This account's transcript cache directory.
    pub cache_dir: PathBuf,
}

/// What the interface shows for one voice message's transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiTranscriptState {
    /// Asked for, and waiting on a download, a queue, or a request slot.
    Pending {
        /// The request the answer will carry.
        request_id: u64,
    },
    /// The provider is still working; ask again after the delay.
    InProgress {
        /// How long to wait before asking again, in seconds.
        retry_after_secs: u64,
    },
    /// The transcript, and where it came from (`whisper-api`,
    /// `multimodal`, `local-engine`, `local-cli`, or the legacy `mcp`).
    Ready {
        /// The transcribed text.
        text: String,
        /// A short name of the strategy that made it.
        source: String,
    },
    /// The reason no transcript could be made, for the person.
    Failed(String),
}

impl AiTranscriptState {
    /// The transcript's text, when it is ready.
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Ready { text, .. } => Some(text),
            Self::Pending { .. } | Self::InProgress { .. } | Self::Failed(_) => None,
        }
    }

    /// Whether the transcript is ready to be read.
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }
}

/// One transcription answer, as the interface keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioTranscriptResult {
    /// What the interface shows.
    pub state: AiTranscriptState,
    /// Whether the text came from the local cache.
    pub cached: bool,
}

/// The audio tools found on this computer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioToolsDetected {
    /// The `ffmpeg` binary, when it is installed.
    pub ffmpeg: Option<PathBuf>,
    /// `whisper-cli`, `whisper-cpp`, or `whisper`, whichever is installed.
    pub whisper: Option<PathBuf>,
}

impl AudioToolsDetected {
    /// Whether a local command-line tool can transcribe audio here.
    pub fn can_transcribe_locally(&self) -> bool {
        self.whisper.is_some()
    }
}

/// One transcript in the account's cache.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptCacheEntry {
    /// [`CACHE_VERSION`] when written.
    pub version: u32,
    /// The audio file's SHA-256, lowercase hex.
    pub sha256: String,
    /// The transcript.
    pub text: String,
    /// The strategy that made it.
    pub source: String,
    /// When it was written, in Unix seconds.
    pub created_at: u64,
}

/// Finds `ffmpeg` and a local `whisper` tool, by the same allowlist the
/// command-line providers use. Nothing is started here.
pub fn detect_audio_tools() -> AudioToolsDetected {
    AudioToolsDetected {
        ffmpeg: detect::find_binary("ffmpeg"),
        whisper: ["whisper-cli", "whisper-cpp", "whisper"]
            .into_iter()
            .find_map(detect::find_binary),
    }
}

/// Transcribes one audio file, reading the cache first and writing it back.
///
/// `chat` and `message` name the cache entry and are never sent anywhere.
/// [`AiError::AudioUnavailable`] says this build cannot transcribe with the
/// chosen mode; [`AiError::AudioFailed`] says the work ran and failed.
pub async fn transcribe_direct_file(
    config: &AudioTranscriptionConfig,
    chat: &str,
    message: &str,
    path: &Path,
    force: bool,
) -> Result<AudioTranscriptResult, AiError> {
    transcribe_direct_file_with_cancel(config, chat, message, path, force, &Cancel::default()).await
}

/// [`transcribe_direct_file`] with a way to stop the included engine.
pub async fn transcribe_direct_file_with_cancel(
    config: &AudioTranscriptionConfig,
    chat: &str,
    message: &str,
    path: &Path,
    force: bool,
    cancel: &Cancel,
) -> Result<AudioTranscriptResult, AiError> {
    if config.mode == AudioTranscriptionMode::Disabled {
        return Err(AiError::AudioUnavailable(
            "a transcrição está desativada nas configurações".into(),
        ));
    }
    validate_audio_file(path)?;
    let sha256 = sha256_file(path).await?;
    if !force
        && let Some(entry) = load_cached_in_background(&config.cache_dir, chat, message).await
        && entry.sha256 == sha256
    {
        log::debug!("ai audio: a cached transcript is ready");
        return Ok(AudioTranscriptResult {
            state: AiTranscriptState::Ready {
                text: entry.text,
                source: entry.source,
            },
            cached: true,
        });
    }
    let started = Instant::now();
    let (text, source) = match config.mode {
        AudioTranscriptionMode::Disabled => unreachable!("handled above"),
        AudioTranscriptionMode::WhisperApi => (
            transcribe_whisper_api(config, path).await?,
            SOURCE_WHISPER_API,
        ),
        AudioTranscriptionMode::Multimodal => (
            transcribe_multimodal(config, path).await?,
            SOURCE_MULTIMODAL,
        ),
        AudioTranscriptionMode::LocalCli => transcribe_local(config, path, cancel).await?,
        AudioTranscriptionMode::Auto => transcribe_auto(config, path, cancel).await?,
    };
    let text = clean_transcript(&text);
    if text.is_empty() {
        return Err(AiError::AudioFailed(
            "nenhuma fala foi reconhecida no áudio".into(),
        ));
    }
    let text: String = text.chars().take(MAX_TRANSCRIPT_CHARS).collect();
    let entry = TranscriptCacheEntry {
        version: CACHE_VERSION,
        sha256,
        text: text.clone(),
        source: source.to_owned(),
        created_at: now_unix_secs(),
    };
    save_in_background(
        config.cache_dir.clone(),
        chat.to_owned(),
        message.to_owned(),
        entry,
    )
    .await;
    log::debug!(
        "ai audio: {source} made a transcript in {} ms",
        started.elapsed().as_millis()
    );
    Ok(AudioTranscriptResult {
        state: AiTranscriptState::Ready {
            text,
            source: source.to_owned(),
        },
        cached: false,
    })
}

/// Reads one cached transcript, without ever naming a chat in a log.
///
/// The caller compares [`TranscriptCacheEntry::sha256`] with the audio file
/// before trusting the text. Every entry this build writes carries one; an
/// entry an older build wrote through the removed panel connection may
/// leave it out and is still readable here, though nothing writes one any
/// more.
pub fn load_cached_transcript(
    cache_dir: &Path,
    chat: &str,
    message: &str,
) -> Option<TranscriptCacheEntry> {
    let path = cache_key_path(cache_dir, chat, message);
    let metadata = std::fs::metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_CACHE_BYTES {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    if bytes.len() as u64 > MAX_CACHE_BYTES {
        return None;
    }
    let entry: TranscriptCacheEntry = serde_json::from_slice(&bytes).ok()?;
    if entry.version != CACHE_VERSION
        || entry.text.trim().is_empty()
        || entry.text.chars().count() > MAX_TRANSCRIPT_CHARS
    {
        return None;
    }
    let sha256 = entry.sha256.trim();
    let legacy_entry = entry.source.trim() == SOURCE_MCP && sha256.is_empty();
    if !valid_sha256(sha256) && !legacy_entry {
        return None;
    }
    Some(entry)
}

/// Writes one transcript to the account's cache, creating the directory
/// private to this user.
pub fn save_cached_transcript(
    cache_dir: &Path,
    chat: &str,
    message: &str,
    entry: &TranscriptCacheEntry,
) -> Result<(), AiError> {
    let mut entry = entry.clone();
    entry.version = CACHE_VERSION;
    entry.source = entry.source.trim().to_owned();
    entry.sha256 = entry.sha256.trim().to_ascii_lowercase();
    entry.text = entry.text.chars().take(MAX_TRANSCRIPT_CHARS).collect();
    if entry.source.is_empty() {
        return Err(invalid_cache());
    }
    if entry.text.trim().is_empty() {
        return Err(invalid_cache());
    }
    if !valid_sha256(&entry.sha256) {
        return Err(invalid_cache());
    }
    if entry.created_at == 0 {
        entry.created_at = now_unix_secs();
    }
    let contents = serde_json::to_vec(&entry).map_err(|_| invalid_cache())?;
    if contents.len() as u64 > MAX_CACHE_BYTES {
        return Err(invalid_cache());
    }
    ensure_cache_dir(cache_dir).map_err(|_| invalid_cache())?;
    fastframe_file::write_private(&cache_key_path(cache_dir, chat, message), &contents)
        .map_err(|_| invalid_cache())
}

/// The cache file of one message: the SHA-256 of the chat id, a NUL, and the
/// message id, in lowercase hex, with a `.json` suffix.
pub fn cache_key_path(cache_dir: &Path, chat: &str, message: &str) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(chat.as_bytes());
    hasher.update([0]);
    hasher.update(message.as_bytes());
    let digest = hasher.finalize();
    let mut name = String::with_capacity(digest.len() * 2 + 5);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(name, "{byte:02x}");
    }
    name.push_str(".json");
    cache_dir.join(name)
}

/// Whether `Auto` may ask the transcription endpoint: a saved endpoint key,
/// a loopback endpoint, or the chosen provider's own key or local address.
///
/// Without one of these the endpoint would be the public default, and the
/// audio would leave this computer even though the reader chose neither a
/// remote endpoint nor a remote model.
fn whisper_endpoint_configured(config: &AudioTranscriptionConfig) -> bool {
    if config
        .whisper_api_key
        .as_ref()
        .is_some_and(|key| !key.is_empty())
    {
        return true;
    }
    if trimmed(&config.whisper_base_url)
        .and_then(|base| validated_audio_url(&base).ok())
        .and_then(|url| url.host_str().map(is_loopback_host))
        .unwrap_or(false)
    {
        return true;
    }
    match config.provider {
        DirectProviderKind::OpenAi => config.api_key.as_ref().is_some_and(|key| !key.is_empty()),
        DirectProviderKind::CustomOpenAi => {
            config.api_key.as_ref().is_some_and(|key| !key.is_empty())
                || validated_audio_url(&configured_base(config))
                    .ok()
                    .and_then(|url| url.host_str().map(is_loopback_host))
                    .unwrap_or(false)
        }
        _ => false,
    }
}

/// One way the direct mode can turn audio into text, in the order it tries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Strategy {
    Endpoint,
    Multimodal,
    Engine,
    Cli,
}

/// The engines [`AudioTranscriptionMode::Auto`] tries, in order.
fn auto_strategies(config: &AudioTranscriptionConfig) -> Vec<Strategy> {
    let mut strategies = Vec::new();
    if whisper_endpoint_configured(config) {
        strategies.push(Strategy::Endpoint);
    }
    if matches!(
        config.provider,
        DirectProviderKind::Gemini | DirectProviderKind::OpenAi | DirectProviderKind::OpenRouter
    ) {
        strategies.push(Strategy::Multimodal);
    }
    if config.local_engine.is_some() {
        strategies.push(Strategy::Engine);
    }
    strategies.push(Strategy::Cli);
    strategies
}

/// The engines [`AudioTranscriptionMode::LocalCli`] tries, in order.
fn local_strategies(config: &AudioTranscriptionConfig) -> Vec<Strategy> {
    let mut strategies = Vec::new();
    if config.local_engine.is_some() {
        strategies.push(Strategy::Engine);
    }
    strategies.push(Strategy::Cli);
    strategies
}

/// Tries the endpoint, the multimodal model, the included engine and a local
/// tool, in that order, stopping on a timeout or a cancelled request.
async fn transcribe_auto(
    config: &AudioTranscriptionConfig,
    path: &Path,
    cancel: &Cancel,
) -> Result<(String, &'static str), AiError> {
    for strategy in auto_strategies(config) {
        if cancel.is_cancelled() {
            return Err(AiError::AudioUnavailable(local_whisper::CANCELLED.into()));
        }
        let outcome = match strategy {
            Strategy::Endpoint => transcribe_whisper_api(config, path)
                .await
                .map(|text| (text, SOURCE_WHISPER_API)),
            Strategy::Multimodal => transcribe_multimodal(config, path)
                .await
                .map(|text| (text, SOURCE_MULTIMODAL)),
            Strategy::Engine => transcribe_local_engine(config, path, cancel)
                .await
                .map(|text| (text, SOURCE_LOCAL_ENGINE)),
            Strategy::Cli => transcribe_local_cli(config, path)
                .await
                .map(|text| (text, SOURCE_LOCAL_CLI)),
        };
        match outcome {
            Ok(answer) => return Ok(answer),
            Err(error) if matches!(error, AiError::Timeout) || cancel.is_cancelled() => {
                return Err(error);
            }
            Err(error) => log::debug!("ai audio: {strategy:?} did not transcribe: {error}"),
        }
    }
    Err(AiError::AudioUnavailable(
        "nenhum motor de transcrição está disponível: configure o endpoint, escolha um modelo multimodal, reinstale o ZapWell para o motor incluído ou instale o whisper-cli".into(),
    ))
}

/// Tries the included engine, then a local command-line tool.
async fn transcribe_local(
    config: &AudioTranscriptionConfig,
    path: &Path,
    cancel: &Cancel,
) -> Result<(String, &'static str), AiError> {
    for strategy in local_strategies(config) {
        if cancel.is_cancelled() {
            return Err(AiError::AudioUnavailable(local_whisper::CANCELLED.into()));
        }
        let outcome = match strategy {
            Strategy::Engine => transcribe_local_engine(config, path, cancel)
                .await
                .map(|text| (text, SOURCE_LOCAL_ENGINE)),
            Strategy::Cli => transcribe_local_cli(config, path)
                .await
                .map(|text| (text, SOURCE_LOCAL_CLI)),
            Strategy::Endpoint | Strategy::Multimodal => unreachable!("not a local strategy"),
        };
        match outcome {
            Ok(answer) => return Ok(answer),
            Err(error) if matches!(error, AiError::Timeout) || cancel.is_cancelled() => {
                return Err(error);
            }
            Err(error) => log::debug!("ai audio: {strategy:?} did not transcribe: {error}"),
        }
    }
    Err(AiError::AudioUnavailable(
        "nenhuma ferramenta de transcrição local está disponível: reinstale o ZapWell para o motor incluído ou instale o whisper-cli".into(),
    ))
}

/// Runs the engine this install carries off the async worker.
async fn transcribe_local_engine(
    config: &AudioTranscriptionConfig,
    path: &Path,
    cancel: &Cancel,
) -> Result<String, AiError> {
    let model = config.local_engine.clone().ok_or_else(|| {
        AiError::AudioUnavailable("o motor de transcrição incluído não está disponível".into())
    })?;
    let path = path.to_owned();
    let language = config.language.clone();
    let cancel = cancel.clone();
    tokio::task::spawn_blocking(move || {
        local_whisper::transcribe(&model, &path, language.as_deref(), &cancel)
    })
    .await
    .map_err(|_| AiError::AudioFailed("a transcrição local foi interrompida".into()))?
}

/// Posts the audio to an OpenAI-compatible `/audio/transcriptions` endpoint.
async fn transcribe_whisper_api(
    config: &AudioTranscriptionConfig,
    path: &Path,
) -> Result<String, AiError> {
    let (base, model) = whisper_settings(config)?;
    let url = endpoint_url(&base, &["audio", "transcriptions"])?;
    let key = whisper_key(config, &url);
    if key.is_none() && !url.host_str().is_some_and(is_loopback_host) {
        return Err(AiError::AudioUnavailable(
            "informe a chave do endpoint de transcrição para um endereço remoto".into(),
        ));
    }
    let upload = whisper_upload(config, path).await?;
    let bytes = read_audio_bytes(&upload.path).await?;
    let mut form = MultipartForm::new();
    form.field("model", &model);
    if let Some(language) = configured_language(config) {
        form.field("language", language);
    }
    form.file("file", upload.filename, upload.mime, &bytes);
    let (content_type, body) = form.finish();
    let client = audio_http_client(config, &url)?;
    let mut request = client
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, content_type)
        .body(body);
    if let Some(key) = key {
        request = request.bearer_auth(key.expose());
    }
    let response = request.send().await.map_err(request_error)?;
    let status = response.status();
    let body = read_response(response).await?;
    log::debug!("ai audio endpoint: status {status}");
    if !status.is_success() {
        return Err(endpoint_error(status, &body));
    }
    parse_whisper_text(&body)
}

/// The configured spoken-language hint, with surrounding space removed, or
/// `None` when it is empty: the engines then detect the language themselves.
fn configured_language(config: &AudioTranscriptionConfig) -> Option<&str> {
    config
        .language
        .as_deref()
        .map(str::trim)
        .filter(|language| !language.is_empty())
}

/// Where the endpoint lives and which model it is asked for.
fn whisper_settings(config: &AudioTranscriptionConfig) -> Result<(String, String), AiError> {
    let base = trimmed(&config.whisper_base_url).or_else(|| {
        if config.provider == DirectProviderKind::CustomOpenAi {
            Some(configured_base(config))
        } else {
            None
        }
    });
    let model = trimmed(&config.whisper_model);
    let groq = base
        .as_deref()
        .is_some_and(|base| base.to_ascii_lowercase().contains("groq"))
        || model.as_deref().is_some_and(|model| {
            model.starts_with("whisper-large-v3") || model.starts_with("distil-whisper")
        });
    let base = base.unwrap_or_else(|| {
        if groq {
            WHISPER_GROQ_BASE.to_owned()
        } else {
            WHISPER_DEFAULT_BASE.to_owned()
        }
    });
    let model = match model {
        Some(model) => clean_model(&model, "o modelo da transcrição")?,
        None if groq => WHISPER_GROQ_MODEL.to_owned(),
        None => WHISPER_DEFAULT_MODEL.to_owned(),
    };
    Ok((base, model))
}

/// The key the endpoint receives. The provider's own key is used only when
/// the endpoint is OpenAI's, or the provider is a custom endpoint whose host
/// is the address that provider was pointed at, so a key never reaches
/// another host.
fn whisper_key<'a>(
    config: &'a AudioTranscriptionConfig,
    url: &reqwest::Url,
) -> Option<&'a PanelToken> {
    if let Some(key) = config
        .whisper_api_key
        .as_ref()
        .filter(|key| !key.is_empty())
    {
        return Some(key);
    }
    let host = url.host_str().unwrap_or_default();
    let openai = host.eq_ignore_ascii_case("api.openai.com");
    if openai && config.provider == DirectProviderKind::OpenAi {
        return config.api_key.as_ref().filter(|key| !key.is_empty());
    }
    if config.provider == DirectProviderKind::CustomOpenAi
        && same_host(&configured_base(config), host)
    {
        return config.api_key.as_ref().filter(|key| !key.is_empty());
    }
    None
}

/// Whether `base` names the same host as `host`.
fn same_host(base: &str, host: &str) -> bool {
    reqwest::Url::parse(base.trim())
        .ok()
        .and_then(|base| base.host_str().map(str::to_owned))
        .is_some_and(|base| base.eq_ignore_ascii_case(host))
}

/// The audio file as the endpoint receives it, named with an extension the
/// endpoint recognizes. A file it cannot name is converted to WAV.
async fn whisper_upload(
    config: &AudioTranscriptionConfig,
    path: &Path,
) -> Result<UploadAudio, AiError> {
    let direct = match extension(path).as_str() {
        // A WhatsApp voice message is OGG/Opus; an `.opus` name is the same
        // container, and the endpoint knows it as OGG.
        "ogg" | "oga" | "opus" => Some(("audio.ogg", "audio/ogg")),
        "mp3" => Some(("audio.mp3", "audio/mpeg")),
        "m4a" | "mp4" => Some(("audio.m4a", "audio/mp4")),
        "wav" => Some(("audio.wav", "audio/wav")),
        "webm" => Some(("audio.webm", "audio/webm")),
        "flac" => Some(("audio.flac", "audio/flac")),
        _ => None,
    };
    match direct {
        Some((filename, mime)) => Ok(UploadAudio {
            _dir: None,
            path: path.to_path_buf(),
            filename,
            mime,
        }),
        None => {
            let converted = convert_to_wav(config, path).await?;
            Ok(UploadAudio {
                _dir: Some(converted.dir),
                path: converted.path,
                filename: "audio.wav",
                mime: "audio/wav",
            })
        }
    }
}

/// Gives the audio to the chosen chat model, which returns its transcript.
async fn transcribe_multimodal(
    config: &AudioTranscriptionConfig,
    path: &Path,
) -> Result<String, AiError> {
    match config.provider {
        DirectProviderKind::Gemini => transcribe_gemini(config, path).await,
        DirectProviderKind::OpenAi | DirectProviderKind::OpenRouter => {
            transcribe_openai_audio(config, path).await
        }
        _ => Err(AiError::AudioUnavailable(
            "o modo multimodal precisa do Gemini, da OpenAI ou do OpenRouter escolhido".into(),
        )),
    }
}

/// Gemini's `inlineData` request.
async fn transcribe_gemini(
    config: &AudioTranscriptionConfig,
    path: &Path,
) -> Result<String, AiError> {
    let key = config
        .api_key
        .as_ref()
        .filter(|key| !key.is_empty())
        .ok_or_else(|| {
            AiError::AudioUnavailable("informe a chave de API do Gemini nas configurações".into())
        })?;
    let model = gemini_model(&config.model)?;
    let base = configured_base(config);
    let url = endpoint_url(&base, &["models", &format!("{model}:generateContent")])?;
    let audio = prepare_multimodal_audio(config, path).await?;
    let bytes = read_audio_bytes(&audio.path).await?;
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let payload = json!({
        "contents": [{
            "role": "user",
            "parts": [
                { "text": MULTIMODAL_PROMPT },
                { "inlineData": { "mimeType": audio.mime, "data": data } },
            ],
        }],
        "generationConfig": { "temperature": 0, "maxOutputTokens": 2048 },
    });
    let payload = serde_json::to_vec(&payload).map_err(|_| AiError::InvalidResponse)?;
    let client = audio_http_client(config, &url)?;
    let response = client
        .post(url)
        .header("x-goog-api-key", key.expose())
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(payload)
        .send()
        .await
        .map_err(request_error)?;
    let status = response.status();
    let body = read_response(response).await?;
    log::debug!("ai audio model: status {status}");
    if !status.is_success() {
        return Err(endpoint_error(status, &body));
    }
    parse_gemini_text(&body)
}

/// The OpenAI and OpenRouter `input_audio` request. The audio is always sent
/// as WAV or MP3, the two formats those endpoints accept.
async fn transcribe_openai_audio(
    config: &AudioTranscriptionConfig,
    path: &Path,
) -> Result<String, AiError> {
    let key = config
        .api_key
        .as_ref()
        .filter(|key| !key.is_empty())
        .ok_or_else(|| {
            AiError::AudioUnavailable("informe a chave de API do provedor nas configurações".into())
        })?;
    let model = chosen_model(config)?;
    let base = configured_base(config);
    let url = endpoint_url(&base, &["chat", "completions"])?;
    let audio = prepare_multimodal_audio(config, path).await?;
    let bytes = read_audio_bytes(&audio.path).await?;
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let payload = json!({
        "model": model,
        "temperature": 0,
        "messages": [{
            "role": "user",
            "content": [
                { "type": "text", "text": MULTIMODAL_PROMPT },
                {
                    "type": "input_audio",
                    "input_audio": { "data": data, "format": audio.format },
                },
            ],
        }],
    });
    let payload = serde_json::to_vec(&payload).map_err(|_| AiError::InvalidResponse)?;
    let client = audio_http_client(config, &url)?;
    let mut request = client
        .post(url)
        .bearer_auth(key.expose())
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(payload);
    if config.provider == DirectProviderKind::OpenRouter {
        request = request
            .header("http-referer", OPENROUTER_REFERER)
            .header("x-title", "ZapWell");
    }
    let response = request.send().await.map_err(request_error)?;
    let status = response.status();
    let body = read_response(response).await?;
    log::debug!("ai audio model: status {status}");
    if !status.is_success() {
        return Err(endpoint_error(status, &body));
    }
    parse_openai_text(&body)
}

/// The audio as a multimodal model receives it: WAV or MP3, with anything
/// else converted by `ffmpeg` in a temporary directory.
async fn prepare_multimodal_audio(
    config: &AudioTranscriptionConfig,
    path: &Path,
) -> Result<PreparedAudio, AiError> {
    match extension(path).as_str() {
        "wav" => Ok(PreparedAudio {
            _dir: None,
            path: path.to_path_buf(),
            mime: "audio/wav",
            format: "wav",
        }),
        "mp3" => Ok(PreparedAudio {
            _dir: None,
            path: path.to_path_buf(),
            mime: "audio/mpeg",
            format: "mp3",
        }),
        _ => {
            let converted = convert_to_wav(config, path).await?;
            Ok(PreparedAudio {
                _dir: Some(converted.dir),
                path: converted.path,
                mime: "audio/wav",
                format: "wav",
            })
        }
    }
}

/// Converts the audio to 16 kHz mono PCM WAV. The temporary directory is
/// kept until the caller finishes reading the file.
async fn convert_to_wav(
    config: &AudioTranscriptionConfig,
    input: &Path,
) -> Result<ConvertedAudio, AiError> {
    let ffmpeg = detect::find_binary("ffmpeg").ok_or_else(|| {
        AiError::AudioUnavailable("o ffmpeg não está instalado para converter o áudio".into())
    })?;
    let dir = tempfile::tempdir()
        .map_err(|_| AiError::AudioFailed("não foi possível criar um arquivo temporário".into()))?;
    let output = dir.path().join("audio.wav");
    let args = ffmpeg_wav_args(input, &output);
    let result = detect::run_cli_with_timeout(&ffmpeg, &args, transcription_timeout(config)).await;
    match result {
        Ok(output) if output.status_code == Some(0) => {}
        Err(AiError::Timeout) => return Err(AiError::Timeout),
        Err(_) => {
            return Err(AiError::AudioFailed(
                "o ffmpeg não pôde ser executado".into(),
            ));
        }
        Ok(_) => {
            return Err(AiError::AudioFailed(
                "o ffmpeg não conseguiu converter o áudio".into(),
            ));
        }
    }
    let metadata = tokio::fs::metadata(&output)
        .await
        .map_err(|_| AiError::AudioFailed("o ffmpeg não gerou o áudio convertido".into()))?;
    if !metadata.is_file() || metadata.len() > MAX_AUDIO_BYTES {
        return Err(AiError::AudioTooLarge);
    }
    Ok(ConvertedAudio { dir, path: output })
}

/// Runs the installed command-line tool, converting the audio to WAV first.
async fn transcribe_local_cli(
    config: &AudioTranscriptionConfig,
    path: &Path,
) -> Result<String, AiError> {
    let tools = detect_audio_tools();
    let whisper = tools.whisper.ok_or_else(|| {
        AiError::AudioUnavailable(
            "nenhuma ferramenta de transcrição local está instalada (whisper-cli ou whisper)"
                .into(),
        )
    })?;
    let ffmpeg = tools.ffmpeg.ok_or_else(|| {
        AiError::AudioUnavailable("o ffmpeg não está instalado para converter o áudio".into())
    })?;
    let dir = tempfile::tempdir()
        .map_err(|_| AiError::AudioFailed("não foi possível criar um arquivo temporário".into()))?;
    let wav = dir.path().join("audio.wav");
    let args = ffmpeg_wav_args(path, &wav);
    let converted =
        detect::run_cli_with_timeout(&ffmpeg, &args, transcription_timeout(config)).await?;
    if converted.status_code != Some(0) || !wav.is_file() {
        return Err(AiError::AudioFailed(
            "o ffmpeg não conseguiu converter o áudio".into(),
        ));
    }
    let model = local_cli_model(config.whisper_cli_model.as_deref())?;
    if is_whisper_cpp(&whisper) {
        let args = whisper_cpp_args(model, &wav, configured_language(config));
        let output =
            detect::run_cli_with_timeout(&whisper, &args, transcription_timeout(config)).await?;
        if output.status_code != Some(0) {
            return Err(cli_failure(&output));
        }
        return Ok(output.stdout.trim().to_owned());
    }
    let model = model.unwrap_or_else(|| "base".to_owned());
    let args = python_whisper_args(model, &wav, dir.path(), configured_language(config));
    let output =
        detect::run_cli_with_timeout(&whisper, &args, transcription_timeout(config)).await?;
    if output.status_code != Some(0) {
        return Err(cli_failure(&output));
    }
    if let Ok(text) = tokio::fs::read_to_string(dir.path().join("audio.txt")).await {
        let text = text.trim();
        if !text.is_empty() {
            return Ok(text.to_owned());
        }
    }
    Ok(python_whisper_text(&output.stdout))
}

/// Whether the installed tool speaks whisper.cpp's flags rather than the
/// Python `whisper` command's.
fn is_whisper_cpp(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    matches!(name, "whisper-cli" | "whisper-cpp")
}

/// The `whisper-cli` arguments for one WAV file. A language hint replaces
/// `-l auto`; with no hint the tool detects the language as it always did.
fn whisper_cpp_args(model: Option<String>, wav: &Path, language: Option<&str>) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(model) = model {
        args.push("-m".to_owned());
        args.push(model);
    }
    args.push("-f".to_owned());
    args.push(wav.to_string_lossy().into_owned());
    args.push("-l".to_owned());
    args.push(
        language
            .map(str::trim)
            .filter(|language| !language.is_empty())
            .unwrap_or("auto")
            .to_owned(),
    );
    args.push("-nt".to_owned());
    args
}

/// The Python `whisper` arguments for one WAV file. A language hint adds
/// `--language`; with no hint the tool detects the language itself.
fn python_whisper_args(
    model: String,
    wav: &Path,
    out_dir: &Path,
    language: Option<&str>,
) -> Vec<String> {
    let mut args = vec![
        wav.to_string_lossy().into_owned(),
        "--model".to_owned(),
        model,
        "--output_format".to_owned(),
        "txt".to_owned(),
        "--output_dir".to_owned(),
        out_dir.to_string_lossy().into_owned(),
    ];
    if let Some(language) = language
        .map(str::trim)
        .filter(|language| !language.is_empty())
    {
        args.push("--language".to_owned());
        args.push(language.to_owned());
    }
    args
}

/// Rejects a local model that a command line would read as an option.
fn local_cli_model(model: Option<&str>) -> Result<Option<String>, AiError> {
    let Some(model) = model.map(str::trim).filter(|model| !model.is_empty()) else {
        return Ok(None);
    };
    if model.starts_with('-') || model.chars().any(char::is_control) {
        return Err(AiError::AudioUnavailable(
            "o modelo da ferramenta local é inválido".into(),
        ));
    }
    Ok(Some(model.to_owned()))
}

/// The `ffmpeg` arguments that make a 16 kHz mono PCM WAV.
fn ffmpeg_wav_args(input: &Path, output: &Path) -> Vec<String> {
    let mut args: Vec<String> = ["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    args.push(input.to_string_lossy().into_owned());
    args.extend(
        ["-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"]
            .into_iter()
            .map(str::to_owned),
    );
    args.push(output.to_string_lossy().into_owned());
    args
}

/// The Python `whisper` command's stdout without its time-range prefixes,
/// used when its text file could not be read.
fn python_whisper_text(stdout: &str) -> String {
    let mut lines = Vec::new();
    for line in stdout.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        lines.push(segment_text(line).unwrap_or(line).trim().to_owned());
    }
    lines.join("\n")
}

/// The text after `[00:00.000 --> 00:02.000]` on a Python whisper line.
fn segment_text(line: &str) -> Option<&str> {
    let rest = line.strip_prefix('[')?;
    let (_, rest) = rest.split_once("-->")?;
    rest.split_once(']').map(|(_, text)| text.trim())
}

/// The whole audio file's SHA-256, lowercase hex. The file is read in
/// bounded chunks so a large attachment never lands in memory twice.
async fn sha256_file(path: &Path) -> Result<String, AiError> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut file = std::fs::File::open(&path).map_err(|_| unreadable_audio())?;
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; READ_CHUNK_BYTES];
        loop {
            let read = file.read(&mut buffer).map_err(|_| unreadable_audio())?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        Ok(hex_lower(&hasher.finalize()))
    })
    .await
    .map_err(|_| AiError::Setup)?
}

/// Refuses anything that is not a regular file within the size the engine
/// can read.
fn validate_audio_file(path: &Path) -> Result<(), AiError> {
    let metadata = std::fs::metadata(path).map_err(|_| unreadable_audio())?;
    if !metadata.is_file() {
        return Err(AiError::AudioFailed(
            "o áudio não é um arquivo comum".into(),
        ));
    }
    if metadata.len() > MAX_AUDIO_BYTES {
        return Err(AiError::AudioTooLarge);
    }
    if metadata.len() == 0 {
        return Err(AiError::AudioFailed("o arquivo de áudio está vazio".into()));
    }
    Ok(())
}

/// Reads the audio the request carries, within the same limits as the file
/// itself.
async fn read_audio_bytes(path: &Path) -> Result<Vec<u8>, AiError> {
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|_| unreadable_audio())?;
    if !metadata.is_file() {
        return Err(AiError::AudioFailed(
            "o áudio não é um arquivo comum".into(),
        ));
    }
    if metadata.len() > MAX_AUDIO_BYTES {
        return Err(AiError::AudioTooLarge);
    }
    tokio::fs::read(path).await.map_err(|_| unreadable_audio())
}

/// The cache read, on a thread of the blocking pool so the interface's
/// runtime is never held by a disk.
async fn load_cached_in_background(
    cache_dir: &Path,
    chat: &str,
    message: &str,
) -> Option<TranscriptCacheEntry> {
    let cache_dir = cache_dir.to_path_buf();
    let chat = chat.to_owned();
    let message = message.to_owned();
    tokio::task::spawn_blocking(move || load_cached_transcript(&cache_dir, &chat, &message))
        .await
        .ok()
        .flatten()
}

/// The cache write, on a thread of the blocking pool. A cache that cannot be
/// written never fails a transcription the person already has.
async fn save_in_background(
    cache_dir: PathBuf,
    chat: String,
    message: String,
    entry: TranscriptCacheEntry,
) {
    let result = tokio::task::spawn_blocking(move || {
        save_cached_transcript(&cache_dir, &chat, &message, &entry)
    })
    .await;
    if !matches!(result, Ok(Ok(()))) {
        log::debug!("ai audio: the transcript cache could not be written");
    }
}

/// Creates the account's cache directory, which only its user may list.
fn ensure_cache_dir(cache_dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        builder.mode(0o700);
        builder.create(cache_dir)?;
        let _ = std::fs::set_permissions(cache_dir, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(cache_dir)?;
    }
    Ok(())
}

/// The HTTP client one transcription uses: no redirects, the transcription
/// timeout, and the proxy only for an address away from this computer.
fn audio_http_client(
    config: &AudioTranscriptionConfig,
    url: &reqwest::Url,
) -> Result<reqwest::Client, AiError> {
    crate::proxy::https_ready();
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(transcription_timeout(config));
    if is_loopback_host(url.host_str().unwrap_or_default()) {
        builder = builder.no_proxy();
    } else if let Some(proxy) = crate::proxy::reqwest_proxy() {
        builder = builder.proxy(proxy);
    }
    builder.build().map_err(|_| AiError::Setup)
}

/// The endpoint's URL policy: `https://` anywhere, or `http://` on this
/// computer only. Credentials in the authority, a query, and a fragment are
/// always refused, so a saved address cannot reach a host it did not name.
fn validated_audio_url(value: &str) -> Result<reqwest::Url, AiError> {
    let url = reqwest::Url::parse(value.trim()).map_err(|_| AiError::InvalidBaseUrl)?;
    let host = url.host_str().ok_or(AiError::InvalidBaseUrl)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || (url.scheme() == "http" && !is_loopback_host(host))
    {
        return Err(AiError::InvalidBaseUrl);
    }
    Ok(url)
}

/// Builds one endpoint under the configured base, keeping its path and
/// recognizing a base that already names the complete endpoint.
fn endpoint_url(base: &str, path: &[&str]) -> Result<reqwest::Url, AiError> {
    let mut url = validated_audio_url(base)?;
    let suffix = path.join("/");
    if !suffix.is_empty() && url.path().trim_end_matches('/').ends_with(&suffix) {
        return Ok(url);
    }
    {
        let mut segments = url
            .path_segments_mut()
            .map_err(|_| AiError::InvalidBaseUrl)?;
        segments.pop_if_empty();
        for segment in path {
            segments.push(segment);
        }
    }
    Ok(url)
}

/// The base address the multimodal provider is reached at.
fn configured_base(config: &AudioTranscriptionConfig) -> String {
    trimmed(&config.base_url).unwrap_or_else(|| config.provider.default_base_url().to_owned())
}

/// Reads a response within [`MAX_RESPONSE_BYTES`].
async fn read_response(mut response: reqwest::Response) -> Result<Vec<u8>, AiError> {
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err(big_response());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(read_error)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(big_response());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn request_error(error: reqwest::Error) -> AiError {
    if error.is_timeout() {
        AiError::Timeout
    } else if error.is_builder() {
        AiError::Setup
    } else {
        AiError::Connection
    }
}

fn read_error(error: reqwest::Error) -> AiError {
    if error.is_timeout() {
        AiError::Timeout
    } else {
        AiError::AudioFailed("a resposta do endpoint não pôde ser lida".into())
    }
}

/// A failure status as the interface shows it: the endpoint's own sanitized
/// reason when there is one, else a short description of the status.
fn endpoint_error(status: reqwest::StatusCode, body: &[u8]) -> AiError {
    if let Some(message) = provider_error(body) {
        return AiError::AudioFailed(message);
    }
    match status.as_u16() {
        401 | 403 => AiError::AudioFailed("a chave do endpoint foi recusada".into()),
        413 => AiError::AudioTooLarge,
        429 => AiError::AudioFailed("o endpoint está ocupado; tente novamente".into()),
        code => AiError::AudioFailed(format!("o endpoint respondeu HTTP {code}")),
    }
}

/// The endpoint's own error text, with any key it echoed back redacted.
fn provider_error(body: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let message = value
        .pointer("/error/message")
        .or_else(|| value.get("error"))
        .and_then(Value::as_str)
        .or_else(|| value.get("message").and_then(Value::as_str))
        .or_else(|| value.get("detail").and_then(Value::as_str))?
        .trim();
    let message = bounded_error(message);
    (!message.is_empty()).then_some(message)
}

/// One failure reason as the person may see it: no control characters, at
/// most [`MAX_ERROR_CHARS`], and no key.
fn bounded_error(message: &str) -> String {
    let mut normalized = String::with_capacity(message.len().min(MAX_ERROR_CHARS));
    let mut pending_space = false;
    for character in message.chars().take(4_096) {
        if character.is_whitespace() || character.is_control() {
            pending_space = !normalized.is_empty();
            continue;
        }
        if pending_space {
            normalized.push(' ');
            pending_space = false;
        }
        normalized.push(character);
    }
    let bounded: String = normalized.trim().chars().take(MAX_ERROR_CHARS).collect();
    sanitize_error_secrets(&bounded)
}

/// A failed local tool's own reason, bounded and sanitized.
fn cli_failure(output: &detect::CliOutput) -> AiError {
    let raw = if output.stderr.trim().is_empty() {
        output.stdout.trim()
    } else {
        output.stderr.trim()
    };
    let message = bounded_error(raw);
    if message.is_empty() {
        AiError::AudioFailed("a ferramenta local não conseguiu transcrever o áudio".into())
    } else {
        AiError::AudioFailed(message)
    }
}

/// The `text` field of an OpenAI-compatible transcription answer.
fn parse_whisper_text(body: &[u8]) -> Result<String, AiError> {
    let value: Value = serde_json::from_slice(body).map_err(|_| no_transcript())?;
    let text = value
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(no_transcript)?;
    Ok(text.to_owned())
}

/// Gemini's first answer's text, skipping its thought parts.
fn parse_gemini_text(body: &[u8]) -> Result<String, AiError> {
    let value: Value = serde_json::from_slice(body).map_err(|_| no_transcript())?;
    let parts = value
        .pointer("/candidates/0/content/parts")
        .and_then(Value::as_array)
        .ok_or_else(no_transcript)?;
    let text = parts
        .iter()
        .filter(|part| part.get("thought").and_then(Value::as_bool) != Some(true))
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    let text = text.trim();
    (!text.is_empty())
        .then(|| text.to_owned())
        .ok_or_else(no_transcript)
}

/// The OpenAI-compatible answer's text.
fn parse_openai_text(body: &[u8]) -> Result<String, AiError> {
    let value: Value = serde_json::from_slice(body).map_err(|_| no_transcript())?;
    let content = value
        .pointer("/choices/0/message/content")
        .ok_or_else(no_transcript)?;
    let text = match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return Err(no_transcript()),
    };
    let text = text.trim();
    (!text.is_empty())
        .then(|| text.to_owned())
        .ok_or_else(no_transcript)
}

/// The transcript as the interface keeps it: no control noise, no leading or
/// trailing whitespace, its line breaks kept.
fn clean_transcript(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text: String = text
        .chars()
        .filter(|character| matches!(character, '\n' | '\t') || !character.is_control())
        .collect();
    text.trim().to_owned()
}

/// A model name a remote endpoint receives.
fn clean_model(model: &str, what: &str) -> Result<String, AiError> {
    let model = model.trim();
    if model.is_empty() || model.starts_with('-') || model.chars().any(char::is_control) {
        return Err(AiError::AudioUnavailable(format!("{what} é inválido")));
    }
    Ok(model.to_owned())
}

/// The multimodal model the provider is asked for.
fn chosen_model(config: &AudioTranscriptionConfig) -> Result<String, AiError> {
    let model = trimmed(&config.model).ok_or_else(|| {
        AiError::AudioUnavailable("escolha um modelo multimodal nas configurações".into())
    })?;
    clean_model(&model, "o modelo multimodal")
}

/// A Gemini model is one path segment: `models/` is dropped and only
/// `[A-Za-z0-9._:-]` may remain.
fn gemini_model(model: &Option<String>) -> Result<String, AiError> {
    let model = trimmed(model).ok_or_else(|| {
        AiError::AudioUnavailable("escolha um modelo multimodal nas configurações".into())
    })?;
    let model = model.strip_prefix("models/").unwrap_or(&model);
    if model.is_empty()
        || !model.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | ':' | '-')
        })
    {
        return Err(AiError::AudioUnavailable(
            "o modelo multimodal escolhido é inválido".into(),
        ));
    }
    Ok(model.to_owned())
}

/// A configuration string with surrounding space removed, or `None` when it
/// is empty.
fn trimmed(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// The lowercased extension of `path`, or the empty string.
fn extension(path: &Path) -> String {
    path.extension()
        .and_then(std::ffi::OsStr::to_str)
        .map(|extension| extension.trim().to_ascii_lowercase())
        .unwrap_or_default()
}

/// The seconds one transcription may take, never shorter than
/// [`MIN_TRANSCRIPTION_TIMEOUT_SECS`].
fn transcription_timeout(config: &AudioTranscriptionConfig) -> Duration {
    Duration::from_secs(u64::from(config.timeout_secs).max(MIN_TRANSCRIPTION_TIMEOUT_SECS))
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.chars().all(|character| character.is_ascii_hexdigit())
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn unreadable_audio() -> AiError {
    AiError::AudioFailed("o arquivo de áudio não pôde ser lido".into())
}

fn invalid_cache() -> AiError {
    AiError::AudioFailed("o cache da transcrição é inválido".into())
}

fn big_response() -> AiError {
    AiError::AudioFailed("a resposta do endpoint é grande demais".into())
}

fn no_transcript() -> AiError {
    AiError::AudioFailed("o endpoint não devolveu uma transcrição".into())
}

/// A manually built `multipart/form-data` body, so no extra crate and no
/// shell touch the audio.
struct MultipartForm {
    boundary: String,
    body: Vec<u8>,
}

impl MultipartForm {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let boundary = format!(
            "zapwell-{:x}-{nanos:x}-{:x}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        Self {
            boundary,
            body: Vec::new(),
        }
    }

    fn field(&mut self, name: &str, value: &str) {
        self.open_part(&format!("form-data; name=\"{name}\""));
        self.body.extend_from_slice(value.as_bytes());
        self.body.extend_from_slice(b"\r\n");
    }

    fn file(&mut self, name: &str, filename: &str, mime: &str, bytes: &[u8]) {
        self.open_part(&format!(
            "form-data; name=\"{name}\"; filename=\"{filename}\""
        ));
        self.body
            .extend_from_slice(format!("Content-Type: {mime}\r\n\r\n").as_bytes());
        self.body.extend_from_slice(bytes);
        self.body.extend_from_slice(b"\r\n");
    }

    fn open_part(&mut self, disposition: &str) {
        self.body
            .extend_from_slice(format!("--{}\r\n", self.boundary).as_bytes());
        self.body
            .extend_from_slice(format!("Content-Disposition: {disposition}\r\n\r\n").as_bytes());
    }

    fn finish(mut self) -> (String, Vec<u8>) {
        self.body
            .extend_from_slice(format!("--{}--\r\n", self.boundary).as_bytes());
        (
            format!("multipart/form-data; boundary={}", self.boundary),
            self.body,
        )
    }
}

/// An audio file the transcription endpoint receives, and the temporary
/// directory that keeps a converted copy alive.
struct UploadAudio {
    /// Kept only so the converted file outlives the request.
    _dir: Option<tempfile::TempDir>,
    path: PathBuf,
    filename: &'static str,
    mime: &'static str,
}

/// An audio file given to a multimodal model, and the temporary directory
/// that keeps a converted copy alive.
struct PreparedAudio {
    /// Kept only so the converted file outlives the request.
    _dir: Option<tempfile::TempDir>,
    path: PathBuf,
    mime: &'static str,
    format: &'static str,
}

/// A WAV made by `ffmpeg`, kept in its temporary directory.
struct ConvertedAudio {
    dir: tempfile::TempDir,
    path: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    fn entry(text: &str, sha256: &str, source: &str) -> TranscriptCacheEntry {
        TranscriptCacheEntry {
            version: CACHE_VERSION,
            sha256: sha256.into(),
            text: text.into(),
            source: source.into(),
            created_at: 1_700_000_000,
        }
    }

    fn sample_sha() -> String {
        hex_lower(&Sha256::digest(b"audio de teste"))
    }

    fn config(mode: AudioTranscriptionMode, base: Option<String>) -> AudioTranscriptionConfig {
        AudioTranscriptionConfig {
            mode,
            whisper_api_key: None,
            whisper_base_url: base,
            whisper_model: Some("whisper-1".into()),
            whisper_cli_model: None,
            local_engine: None,
            language: None,
            provider: DirectProviderKind::OpenAi,
            base_url: None,
            api_key: None,
            model: Some("gpt-4o-mini".into()),
            timeout_secs: 5,
            cache_dir: PathBuf::from("cache-de-teste"),
        }
    }

    #[test]
    fn auto_tries_the_included_engine_before_the_cli() {
        let mut config = config(AudioTranscriptionMode::Auto, None);
        config.local_engine = Some(PathBuf::from("model"));
        assert_eq!(
            auto_strategies(&config),
            vec![Strategy::Multimodal, Strategy::Engine, Strategy::Cli]
        );
        config.whisper_base_url = Some("http://127.0.0.1:8080/v1".into());
        assert_eq!(
            auto_strategies(&config),
            vec![
                Strategy::Endpoint,
                Strategy::Multimodal,
                Strategy::Engine,
                Strategy::Cli
            ]
        );
    }

    #[test]
    fn the_local_mode_starts_with_the_included_engine() {
        let mut config = config(AudioTranscriptionMode::LocalCli, None);
        assert_eq!(local_strategies(&config), vec![Strategy::Cli]);
        config.local_engine = Some(PathBuf::from("model"));
        assert_eq!(
            local_strategies(&config),
            vec![Strategy::Engine, Strategy::Cli]
        );
    }

    fn audio_file(dir: &Path, bytes: &[u8]) -> PathBuf {
        let path = dir.join("voz.ogg");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// Serializes the tests that change the process's `PATH`.
    static PATH_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// Puts a folder in front of `PATH` for as long as it lives, restoring the
    /// previous value even when the test panics.
    #[cfg(unix)]
    struct PathGuard {
        previous: Option<std::ffi::OsString>,
    }

    #[cfg(unix)]
    impl PathGuard {
        fn prepend(dir: &Path) -> Self {
            let previous = std::env::var_os("PATH");
            let mut dirs = vec![dir.to_path_buf()];
            if let Some(previous) = &previous {
                dirs.extend(std::env::split_paths(previous));
            }
            let joined = std::env::join_paths(&dirs).unwrap();
            // SAFETY: the caller holds `PATH_LOCK`, so no other test changes
            // `PATH` while this guard lives.
            unsafe { std::env::set_var("PATH", &joined) };
            Self { previous }
        }
    }

    #[cfg(unix)]
    impl Drop for PathGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(previous) => unsafe { std::env::set_var("PATH", previous) },
                None => unsafe { std::env::remove_var("PATH") },
            }
        }
    }

    /// Writes one executable shell script the local tool detection finds.
    #[cfg(unix)]
    fn unix_script(dir: &Path, name: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
    }

    #[test]
    fn the_cache_name_is_stable_and_never_names_the_chat() {
        let first = cache_key_path(Path::new("/cache"), "5511999999999@s.whatsapp.net", "ABC");
        let second = cache_key_path(Path::new("/cache"), "5511999999999@s.whatsapp.net", "ABC");
        assert_eq!(first, second);
        assert_eq!(first.extension().and_then(|e| e.to_str()), Some("json"));
        let name = first.file_name().unwrap().to_str().unwrap();
        assert_eq!(name.len(), 69);
        assert!(name.ends_with(".json"));
        assert!(!name.contains("5511"));
        assert_ne!(
            first,
            cache_key_path(Path::new("/cache"), "outra", "ABC"),
            "a chat change is a different entry"
        );
        assert_ne!(
            first,
            cache_key_path(Path::new("/cache"), "5511999999999@s.whatsapp.net", "abd"),
            "a message change is a different entry"
        );
    }

    #[test]
    fn a_local_transcript_round_trips_with_its_audio_hash() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("ai_transcripts");
        let sha = sample_sha();
        let saved = entry("  uma transcrição  ", &sha, SOURCE_WHISPER_API);
        save_cached_transcript(&cache, "chat", "msg", &saved).unwrap();
        let loaded = load_cached_transcript(&cache, "chat", "msg").unwrap();
        assert_eq!(loaded.version, CACHE_VERSION);
        assert_eq!(loaded.sha256, sha);
        assert_eq!(loaded.text, "  uma transcrição  ");
        assert_eq!(loaded.source, SOURCE_WHISPER_API);
        assert_eq!(loaded.created_at, 1_700_000_000);
    }

    #[cfg(unix)]
    #[test]
    fn the_cache_is_private_to_its_user() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("ai_transcripts");
        save_cached_transcript(
            &cache,
            "chat",
            "msg",
            &entry("texto", &sample_sha(), SOURCE_LOCAL_CLI),
        )
        .unwrap();
        assert_eq!(
            std::fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let file = cache_key_path(&cache, "chat", "msg");
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn a_stale_or_foreign_cache_entry_is_not_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("ai_transcripts");
        let sha = sample_sha();
        let mut stale = entry("texto", &sha, SOURCE_LOCAL_CLI);
        stale.version = CACHE_VERSION + 1;
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(
            cache_key_path(&cache, "chat", "msg"),
            serde_json::to_vec(&stale).unwrap(),
        )
        .unwrap();
        assert!(load_cached_transcript(&cache, "chat", "msg").is_none());

        let mut broken = entry("texto", "nao-e-um-hash", SOURCE_LOCAL_CLI);
        broken.version = CACHE_VERSION;
        std::fs::write(
            cache_key_path(&cache, "chat", "msg"),
            serde_json::to_vec(&broken).unwrap(),
        )
        .unwrap();
        assert!(load_cached_transcript(&cache, "chat", "msg").is_none());

        let oversized = entry(
            &"x".repeat(MAX_TRANSCRIPT_CHARS + 1),
            &sha,
            SOURCE_LOCAL_CLI,
        );
        std::fs::write(
            cache_key_path(&cache, "chat", "msg"),
            serde_json::to_vec(&oversized).unwrap(),
        )
        .unwrap();
        assert!(load_cached_transcript(&cache, "chat", "msg").is_none());
    }

    #[test]
    fn a_version_1_cache_entry_is_not_trusted_after_the_bump() {
        assert_eq!(CACHE_VERSION, 2);
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("ai_transcripts");
        let sha = sample_sha();
        let mut old = entry("texto do motor antigo", &sha, SOURCE_LOCAL_ENGINE);
        old.version = 1;
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(
            cache_key_path(&cache, "chat", "msg"),
            serde_json::to_vec(&old).unwrap(),
        )
        .unwrap();
        assert!(
            load_cached_transcript(&cache, "chat", "msg").is_none(),
            "a transcript written before the version bump is left behind"
        );

        // The entry this build writes round-trips at the new version.
        save_cached_transcript(
            &cache,
            "chat",
            "msg",
            &entry("texto novo", &sha, SOURCE_LOCAL_ENGINE),
        )
        .unwrap();
        let loaded = load_cached_transcript(&cache, "chat", "msg").unwrap();
        assert_eq!(loaded.version, 2);
        assert_eq!(loaded.text, "texto novo");
    }

    /// An entry without the audio hash, as an older build wrote for a
    /// transcript it did not make itself, is never written now (the direct
    /// paths always hash the file they transcribed), but one already on
    /// disk stays readable so its transcript is not thrown away.
    #[test]
    fn a_hashless_legacy_entry_stays_readable_but_is_never_saved() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("ai_transcripts");
        let saved = entry("texto antigo", "", SOURCE_MCP);
        assert!(save_cached_transcript(&cache, "chat", "msg", &saved).is_err());
        assert!(load_cached_transcript(&cache, "chat", "msg").is_none());

        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(
            cache_key_path(&cache, "chat", "msg"),
            serde_json::to_vec(&saved).unwrap(),
        )
        .unwrap();
        assert_eq!(
            load_cached_transcript(&cache, "chat", "msg").map(|entry| entry.text),
            Some("texto antigo".to_owned())
        );
    }

    #[test]
    fn a_cache_file_larger_than_its_cap_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("ai_transcripts");
        std::fs::create_dir_all(&cache).unwrap();
        let path = cache_key_path(&cache, "chat", "msg");
        std::fs::write(&path, vec![b'{'; MAX_CACHE_BYTES as usize + 1]).unwrap();
        assert!(load_cached_transcript(&cache, "chat", "msg").is_none());
    }

    #[test]
    fn saving_a_local_entry_without_its_hash_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("ai_transcripts");
        let error =
            save_cached_transcript(&cache, "chat", "msg", &entry("texto", "", SOURCE_LOCAL_CLI))
                .unwrap_err();
        assert!(matches!(error, AiError::AudioFailed(_)));
        assert!(!cache_key_path(&cache, "chat", "msg").exists());
    }

    #[test]
    fn the_url_policy_allows_https_and_loopback_http_only() {
        for accepted in [
            "https://api.openai.com/v1",
            "https://api.groq.com/openai/v1/",
            "http://127.0.0.1:8080/v1",
            "http://localhost:9",
            "http://[::1]:8081",
        ] {
            assert!(validated_audio_url(accepted).is_ok(), "{accepted}");
        }
        for rejected in [
            "http://example.com/v1",
            "http://10.0.0.1/v1",
            "https://usuario:segredo@example.com/v1",
            "https://example.com/v1?token=1",
            "https://example.com/v1#frag",
            "ftp://example.com/v1",
            "",
        ] {
            assert!(validated_audio_url(rejected).is_err(), "{rejected}");
        }
    }

    #[test]
    fn an_endpoint_already_named_is_not_named_twice() {
        let once = endpoint_url(
            "https://api.openai.com/v1/audio/transcriptions",
            &["audio", "transcriptions"],
        )
        .unwrap();
        assert_eq!(once.path(), "/v1/audio/transcriptions");
        let built =
            endpoint_url("https://api.openai.com/v1", &["audio", "transcriptions"]).unwrap();
        assert_eq!(built.path(), "/v1/audio/transcriptions");
    }

    #[test]
    fn the_multipart_body_carries_the_model_and_the_audio() {
        let mut form = MultipartForm::new();
        form.field("model", "whisper-1");
        form.file("file", "audio.ogg", "audio/ogg", b"OggSAudio");
        let (content_type, body) = form.finish();
        assert!(content_type.starts_with("multipart/form-data; boundary="));
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("name=\"model\""));
        assert!(text.contains("whisper-1"));
        assert!(text.contains("name=\"file\"; filename=\"audio.ogg\""));
        assert!(text.contains("Content-Type: audio/ogg"));
        assert!(text.contains("OggSAudio"));
        assert!(text.trim_end().ends_with("--"));
    }

    #[test]
    fn the_audio_answers_are_read_from_their_own_shapes() {
        assert_eq!(
            parse_whisper_text(br#"{"text":"  uma fala  "}"#).unwrap(),
            "uma fala"
        );
        assert_eq!(
            parse_openai_text(
                br#"{"choices":[{"message":{"content":[{"text":"uma"},{"text":"fala"}]}}]}"#
            )
            .unwrap(),
            "uma\nfala"
        );
        assert_eq!(
            parse_gemini_text(
                br#"{"candidates":[{"content":{"parts":[{"text":"pensando","thought":true},{"text":"uma fala"}]}}]}"#
            )
            .unwrap(),
            "uma fala"
        );
        assert!(parse_whisper_text(br#"{"nada":true}"#).is_err());
        assert!(parse_gemini_text(br#"{"candidates":[]}"#).is_err());
        assert!(parse_openai_text(br#"{"choices":[]}"#).is_err());
    }

    #[test]
    fn a_provider_error_is_bounded_and_never_carries_a_key() {
        let body = br#"{"error":{"message":"chave sk-abcdefghijklmnop recusada"}}"#;
        let error = endpoint_error(reqwest::StatusCode::UNAUTHORIZED, body);
        let shown = error.to_string();
        assert!(!shown.contains("sk-abcdefghijklmnop"), "{shown}");
        assert!(shown.contains("recusada"), "{shown}");
        assert_eq!(
            endpoint_error(reqwest::StatusCode::PAYLOAD_TOO_LARGE, b"{}"),
            AiError::AudioTooLarge
        );
    }

    #[test]
    fn a_local_model_that_looks_like_a_flag_is_refused() {
        assert_eq!(
            local_cli_model(Some("base")).unwrap().as_deref(),
            Some("base")
        );
        assert_eq!(local_cli_model(None).unwrap(), None);
        assert!(matches!(
            local_cli_model(Some("-m")),
            Err(AiError::AudioUnavailable(_))
        ));
    }

    #[test]
    fn whisper_cpp_and_the_python_command_are_told_apart() {
        assert!(is_whisper_cpp(Path::new("/usr/bin/whisper-cli")));
        assert!(is_whisper_cpp(Path::new("/usr/bin/whisper-cpp")));
        assert!(!is_whisper_cpp(Path::new("/usr/bin/whisper")));
        #[cfg(windows)]
        assert!(is_whisper_cpp(Path::new(r"C:\tools\whisper-cli.exe")));
    }

    #[test]
    fn the_cli_tools_get_the_language_hint_in_their_own_shape() {
        let wav = Path::new("/tmp/voz.wav");
        let out = Path::new("/tmp/saida");

        let hinted = whisper_cpp_args(Some("base".into()), wav, Some("pt"));
        assert!(hinted.windows(2).any(|pair| pair == ["-l", "pt"]));
        assert!(!hinted.iter().any(|arg| arg == "auto"));

        let detected = whisper_cpp_args(None, wav, None);
        assert!(detected.windows(2).any(|pair| pair == ["-l", "auto"]));

        let hinted = python_whisper_args("base".into(), wav, out, Some("pt"));
        assert!(hinted.windows(2).any(|pair| pair == ["--language", "pt"]));

        let detected = python_whisper_args("base".into(), wav, out, None);
        assert!(!detected.iter().any(|arg| arg == "--language"));
    }

    #[tokio::test]
    async fn an_oversized_audio_file_is_refused_before_it_is_sent() {
        let dir = tempfile::tempdir().unwrap();
        let path = audio_file(dir.path(), b"audio");
        std::fs::File::create(&path)
            .unwrap()
            .set_len(MAX_AUDIO_BYTES + 1)
            .unwrap();
        let mut config = config(
            AudioTranscriptionMode::WhisperApi,
            Some("http://127.0.0.1:9/v1".into()),
        );
        config.cache_dir = dir.path().join("ai_transcripts");
        assert_eq!(
            transcribe_direct_file(&config, "chat", "msg", &path, false)
                .await
                .unwrap_err(),
            AiError::AudioTooLarge
        );
    }

    #[tokio::test]
    async fn a_disabled_engine_does_not_touch_the_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.ogg");
        let config = config(AudioTranscriptionMode::Disabled, None);
        assert!(matches!(
            transcribe_direct_file(&config, "chat", "msg", &path, false)
                .await
                .unwrap_err(),
            AiError::AudioUnavailable(_)
        ));
    }

    #[tokio::test]
    async fn the_whisper_endpoint_transcribes_and_the_cache_answers_next() {
        let dir = tempfile::tempdir().unwrap();
        let path = audio_file(dir.path(), b"audio-de-teste");
        let (base, requests, server) = mock_whisper(r#"{"text":"  uma transcrição  "}"#.as_bytes());
        let mut config = config(
            AudioTranscriptionMode::WhisperApi,
            Some(format!("{base}/v1")),
        );
        config.cache_dir = dir.path().join("ai_transcripts");

        let first = transcribe_direct_file(&config, "chat", "msg", &path, false)
            .await
            .unwrap();
        assert!(!first.cached);
        assert_eq!(
            first.state,
            AiTranscriptState::Ready {
                text: "uma transcrição".into(),
                source: SOURCE_WHISPER_API.into(),
            }
        );
        let request = requests.recv().unwrap();
        server.join().unwrap();
        assert!(request.target.ends_with("/v1/audio/transcriptions"));
        assert!(request.body.contains("name=\"file\""));
        assert!(request.body.contains("audio-de-teste"));

        let second = transcribe_direct_file(&config, "chat", "msg", &path, false)
            .await
            .unwrap();
        assert!(second.cached);
        assert_eq!(second.state, first.state);
    }

    #[tokio::test]
    async fn a_changed_audio_file_ignores_the_old_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let path = audio_file(dir.path(), b"audio-de-teste");
        let (base, _requests, server) = mock_whisper(br#"{"text":"a primeira"}"#);
        let mut config = config(AudioTranscriptionMode::WhisperApi, Some(base));
        config.cache_dir = dir.path().join("ai_transcripts");
        transcribe_direct_file(&config, "chat", "msg", &path, false)
            .await
            .unwrap();
        server.join().unwrap();

        std::fs::write(&path, b"outro audio").unwrap();
        let (base, requests, server) = mock_whisper(br#"{"text":"a segunda"}"#);
        config.whisper_base_url = Some(base);
        let result = transcribe_direct_file(&config, "chat", "msg", &path, false)
            .await
            .unwrap();
        assert!(!result.cached);
        assert_eq!(result.state.text(), Some("a segunda"));
        let _ = requests.recv().unwrap();
        server.join().unwrap();
    }

    #[tokio::test]
    async fn a_forced_transcription_ignores_a_matching_cache() {
        let dir = tempfile::tempdir().unwrap();
        let path = audio_file(dir.path(), b"audio-de-teste");
        let (base, _requests, server) = mock_whisper(br#"{"text":"a primeira"}"#);
        let mut config = config(AudioTranscriptionMode::WhisperApi, Some(base));
        config.cache_dir = dir.path().join("ai_transcripts");
        transcribe_direct_file(&config, "chat", "msg", &path, false)
            .await
            .unwrap();
        server.join().unwrap();

        let (base, requests, server) = mock_whisper(br#"{"text":"a segunda"}"#);
        config.whisper_base_url = Some(base);
        let result = transcribe_direct_file(&config, "chat", "msg", &path, true)
            .await
            .unwrap();
        assert!(!result.cached);
        assert_eq!(result.state.text(), Some("a segunda"));
        let _ = requests.recv().unwrap();
        server.join().unwrap();
    }

    #[tokio::test]
    async fn the_groq_model_uses_groq_when_no_address_was_chosen() {
        let mut config = config(AudioTranscriptionMode::WhisperApi, None);
        config.whisper_model = Some("whisper-large-v3-turbo".into());
        let (base, model) = whisper_settings(&config).unwrap();
        assert_eq!(base, WHISPER_GROQ_BASE);
        assert_eq!(model, WHISPER_GROQ_MODEL);
        config.whisper_model = None;
        let (base, model) = whisper_settings(&config).unwrap();
        assert_eq!(base, WHISPER_DEFAULT_BASE);
        assert_eq!(model, WHISPER_DEFAULT_MODEL);
    }

    #[test]
    fn the_python_command_output_loses_its_time_ranges() {
        let stdout = "[00:00.000 --> 00:02.000]  olá\n\
                      [00:02.000 --> 00:04.000]  tudo bem\n";
        assert_eq!(python_whisper_text(stdout), "olá\ntudo bem");
    }

    #[test]
    fn a_transcript_is_read_from_its_own_account_folder_alone() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("conta-1").join("ai_transcripts");
        let second = dir.path().join("conta-2").join("ai_transcripts");
        save_cached_transcript(
            &first,
            "chat",
            "msg",
            &entry("da primeira conta", &sample_sha(), SOURCE_WHISPER_API),
        )
        .unwrap();
        assert!(cache_key_path(&first, "chat", "msg").is_file());
        assert_eq!(
            load_cached_transcript(&first, "chat", "msg").map(|entry| entry.text),
            Some("da primeira conta".to_owned())
        );
        assert!(
            load_cached_transcript(&second, "chat", "msg").is_none(),
            "another account's folder never answers for this message"
        );
    }

    #[test]
    fn a_long_transcript_is_cut_to_the_cache_character_cap() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("ai_transcripts");
        let long = "á".repeat(MAX_TRANSCRIPT_CHARS + 500);
        save_cached_transcript(
            &cache,
            "chat",
            "msg",
            &entry(&long, &sample_sha(), SOURCE_MULTIMODAL),
        )
        .unwrap();
        let loaded = load_cached_transcript(&cache, "chat", "msg").unwrap();
        assert_eq!(loaded.text.chars().count(), MAX_TRANSCRIPT_CHARS);
    }

    #[test]
    fn the_provider_key_never_reaches_another_transcription_host() {
        let mut config = config(AudioTranscriptionMode::WhisperApi, None);
        config.provider = DirectProviderKind::OpenAi;
        config.api_key = Some(PanelToken::new("chave-openai"));
        let openai =
            endpoint_url("https://api.openai.com/v1", &["audio", "transcriptions"]).unwrap();
        assert_eq!(
            whisper_key(&config, &openai).map(PanelToken::expose),
            Some("chave-openai")
        );
        let groq = endpoint_url(
            "https://api.groq.com/openai/v1",
            &["audio", "transcriptions"],
        )
        .unwrap();
        assert!(
            whisper_key(&config, &groq).is_none(),
            "OpenAI's key is never sent to another endpoint"
        );
        let custom = endpoint_url("https://transcricao.exemplo.com/v1", &["audio"]).unwrap();
        assert!(whisper_key(&config, &custom).is_none());
        config.whisper_api_key = Some(PanelToken::new("chave-whisper"));
        assert_eq!(
            whisper_key(&config, &custom).map(PanelToken::expose),
            Some("chave-whisper"),
            "the endpoint's own key may go wherever it names"
        );
    }

    #[test]
    fn a_model_named_like_an_option_is_refused_wherever_it_is_used() {
        for model in ["-m", " --flag", "modelo\0injetado"] {
            assert!(matches!(
                clean_model(model, "o modelo"),
                Err(AiError::AudioUnavailable(_))
            ));
        }
        assert_eq!(
            clean_model(" gpt-4o-mini ", "o modelo").unwrap(),
            "gpt-4o-mini"
        );
        assert!(matches!(
            gemini_model(&Some("models/../../outro".into())),
            Err(AiError::AudioUnavailable(_))
        ));
        assert_eq!(
            gemini_model(&Some("models/gemini-2.0-flash".into())).unwrap(),
            "gemini-2.0-flash"
        );
    }

    #[test]
    fn the_local_conversion_asks_for_sixteen_kilohertz_mono_pcm() {
        let args = ffmpeg_wav_args(Path::new("/tmp/voz.ogg"), Path::new("/tmp/saida.wav"));
        let pairs: Vec<(&str, &str)> = args
            .windows(2)
            .map(|pair| (pair[0].as_str(), pair[1].as_str()))
            .collect();
        assert!(pairs.contains(&("-ac", "1")));
        assert!(pairs.contains(&("-ar", "16000")));
        assert!(pairs.contains(&("-c:a", "pcm_s16le")));
        assert_eq!(args.last().map(String::as_str), Some("/tmp/saida.wav"));
    }

    #[test]
    fn a_local_tool_failure_is_short_and_has_no_key() {
        let output = detect::CliOutput {
            stdout: String::new(),
            stderr: "falhou com a chave sk-abcdefghijklmnop".into(),
            status_code: Some(2),
        };
        let message = cli_failure(&output).to_string();
        assert!(message.contains("falhou"), "{message}");
        assert!(!message.contains("sk-abcdefghijklmnop"), "{message}");
        assert!(
            message.chars().count() <= MAX_ERROR_CHARS + 128,
            "{message}"
        );
    }

    #[tokio::test]
    async fn auto_asks_the_endpoint_before_the_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("voz.wav");
        std::fs::write(&path, b"audio-de-teste").unwrap();
        let (base, requests, server) = mock_http(200, br#"{"text":"  pelo endpoint  "}"#);
        // A model endpoint that would fail if it were asked first.
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let closed = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        drop(listener);
        let mut config = config(AudioTranscriptionMode::Auto, Some(format!("{base}/v1")));
        config.provider = DirectProviderKind::OpenAi;
        config.api_key = Some(PanelToken::new("chave-openai"));
        config.base_url = Some(closed);
        config.cache_dir = dir.path().join("ai_transcripts");
        let result = transcribe_direct_file(&config, "chat", "msg", &path, false)
            .await
            .unwrap();
        assert_eq!(
            result.state,
            AiTranscriptState::Ready {
                text: "pelo endpoint".into(),
                source: SOURCE_WHISPER_API.into(),
            }
        );
        let request = requests.recv().unwrap();
        server.join().unwrap();
        assert!(request.target.ends_with("/v1/audio/transcriptions"));
    }

    #[tokio::test]
    async fn auto_moves_to_the_model_when_the_endpoint_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("voz.wav");
        std::fs::write(&path, b"audio-de-teste").unwrap();
        let (endpoint, endpoint_requests, endpoint_server) =
            mock_http(500, br#"{"error":{"message":"fora do ar"}}"#);
        let (model, model_requests, model_server) = mock_http(
            200,
            br#"{"choices":[{"message":{"content":"  pela modelo  "}}]}"#,
        );
        let mut config = config(AudioTranscriptionMode::Auto, Some(endpoint));
        config.provider = DirectProviderKind::OpenAi;
        config.api_key = Some(PanelToken::new("chave-openai"));
        config.base_url = Some(model);
        config.cache_dir = dir.path().join("ai_transcripts");
        let result = transcribe_direct_file(&config, "chat", "msg", &path, false)
            .await
            .unwrap();
        assert_eq!(
            result.state,
            AiTranscriptState::Ready {
                text: "pela modelo".into(),
                source: SOURCE_MULTIMODAL.into(),
            }
        );
        let first = endpoint_requests.recv().unwrap();
        let second = model_requests.recv().unwrap();
        endpoint_server.join().unwrap();
        model_server.join().unwrap();
        assert!(first.target.ends_with("/audio/transcriptions"));
        assert_eq!(second.target, "/chat/completions");
    }

    #[test]
    fn only_a_chosen_endpoint_makes_auto_ask_it() {
        for provider in [DirectProviderKind::Ollama, DirectProviderKind::OpenCodeCli] {
            let mut settings = config(AudioTranscriptionMode::Auto, None);
            settings.provider = provider;
            assert!(
                !whisper_endpoint_configured(&settings),
                "{provider:?} with no key never reaches the default endpoint"
            );
        }

        let mut settings = config(AudioTranscriptionMode::Auto, None);
        settings.provider = DirectProviderKind::Ollama;
        settings.whisper_base_url = Some("https://api.openai.com/v1".into());
        assert!(
            !whisper_endpoint_configured(&settings),
            "a remote endpoint with no key was never chosen"
        );
        settings.whisper_api_key = Some(PanelToken::new("chave-do-endpoint"));
        assert!(whisper_endpoint_configured(&settings));

        let mut settings = config(
            AudioTranscriptionMode::Auto,
            Some("http://127.0.0.1:9/v1".into()),
        );
        settings.provider = DirectProviderKind::Ollama;
        assert!(
            whisper_endpoint_configured(&settings),
            "a loopback endpoint needs no key"
        );

        let mut settings = config(AudioTranscriptionMode::Auto, None);
        assert!(
            !whisper_endpoint_configured(&settings),
            "OpenAI with no key is not a chosen endpoint"
        );
        settings.api_key = Some(PanelToken::new("chave-openai"));
        assert!(whisper_endpoint_configured(&settings));

        let mut settings = config(AudioTranscriptionMode::Auto, None);
        settings.provider = DirectProviderKind::CustomOpenAi;
        settings.base_url = Some("http://127.0.0.1:8000/v1".into());
        assert!(
            whisper_endpoint_configured(&settings),
            "a custom endpoint on this computer needs no key"
        );
        settings.base_url = Some("https://audio.exemplo.com/v1".into());
        assert!(
            !whisper_endpoint_configured(&settings),
            "a remote custom endpoint with no key was never chosen"
        );
        settings.api_key = Some(PanelToken::new("chave-custom"));
        assert!(whisper_endpoint_configured(&settings));
    }

    #[tokio::test]
    async fn a_remote_endpoint_without_a_key_is_refused_before_the_audio_is_read() {
        let mut config = config(AudioTranscriptionMode::WhisperApi, None);
        config.provider = DirectProviderKind::Ollama;
        // The file does not exist: reaching the upload would be a different
        // failure, so this proves the refusal comes before the audio is read.
        let missing = Path::new("nao-existe.ogg");
        let error = transcribe_whisper_api(&config, missing).await.unwrap_err();
        assert!(matches!(error, AiError::AudioUnavailable(_)));

        config.whisper_base_url = Some("https://api.openai.com/v1".into());
        let error = transcribe_whisper_api(&config, missing).await.unwrap_err();
        assert!(matches!(error, AiError::AudioUnavailable(_)));
    }

    #[tokio::test]
    async fn a_loopback_endpoint_needs_no_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = audio_file(dir.path(), b"audio-de-teste");
        let (base, requests, server) = mock_whisper(br#"{"text":"sem chave"}"#);
        let mut config = config(
            AudioTranscriptionMode::WhisperApi,
            Some(format!("{base}/v1")),
        );
        config.provider = DirectProviderKind::OpenCodeCli;
        assert!(whisper_endpoint_configured(&config));
        assert_eq!(
            transcribe_whisper_api(&config, &path).await.unwrap(),
            "sem chave"
        );
        let request = requests.recv().unwrap();
        server.join().unwrap();
        assert!(request.target.ends_with("/v1/audio/transcriptions"));
        assert!(request.header("authorization").is_none());
    }

    #[tokio::test]
    async fn the_endpoint_gets_the_language_only_when_one_is_configured() {
        let dir = tempfile::tempdir().unwrap();
        let path = audio_file(dir.path(), b"audio-de-teste");
        for language in [Some("pt"), None] {
            let (base, requests, server) = mock_whisper(br#"{"text":"sem chave"}"#);
            let mut config = config(
                AudioTranscriptionMode::WhisperApi,
                Some(format!("{base}/v1")),
            );
            config.language = language.map(str::to_owned);
            assert_eq!(
                transcribe_whisper_api(&config, &path).await.unwrap(),
                "sem chave"
            );
            let request = requests.recv().unwrap();
            server.join().unwrap();
            if language.is_some() {
                assert!(
                    request.body.contains("name=\"language\""),
                    "the hinted language is sent: {}",
                    request.body
                );
                assert!(
                    request.body.contains("\r\npt\r\n"),
                    "and it names Portuguese: {}",
                    request.body
                );
            } else {
                assert!(
                    !request.body.contains("name=\"language\""),
                    "with no hint the endpoint detects the language itself"
                );
            }
        }
    }

    #[test]
    fn a_custom_provider_lends_its_address_and_key_to_the_endpoint() {
        let mut config = config(AudioTranscriptionMode::WhisperApi, None);
        config.provider = DirectProviderKind::CustomOpenAi;
        config.base_url = Some("https://audio.exemplo.com/v1".into());
        config.api_key = Some(PanelToken::new("chave-custom"));
        let (base, _) = whisper_settings(&config).unwrap();
        assert_eq!(base, "https://audio.exemplo.com/v1");
        let url = endpoint_url(&base, &["audio", "transcriptions"]).unwrap();
        assert_eq!(
            whisper_key(&config, &url).map(PanelToken::expose),
            Some("chave-custom"),
            "the custom provider's key goes where that provider is pointed"
        );
        let elsewhere = endpoint_url("https://outro.exemplo.com/v1", &["audio"]).unwrap();
        assert!(whisper_key(&config, &elsewhere).is_none());

        config.base_url = None;
        let (base, _) = whisper_settings(&config).unwrap();
        assert_eq!(base, DirectProviderKind::CustomOpenAi.default_base_url());
        let url = endpoint_url(&base, &["audio", "transcriptions"]).unwrap();
        assert_eq!(
            whisper_key(&config, &url).map(PanelToken::expose),
            Some("chave-custom")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn auto_with_a_local_provider_never_asks_the_public_endpoint() {
        let _path_lock = PATH_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        unix_script(
            &bin,
            "ffmpeg",
            "out=\"\"\nfor arg in \"$@\"; do out=\"$arg\"; done\nprintf 'RIFF' > \"$out\"\n",
        );
        unix_script(&bin, "whisper-cli", "printf '  uma transcrição local  '\n");
        let _path = PathGuard::prepend(&bin);
        for provider in [DirectProviderKind::Ollama, DirectProviderKind::OpenCodeCli] {
            let mut config = config(AudioTranscriptionMode::Auto, None);
            config.provider = provider;
            // A remote endpoint with no key was never chosen, so `Auto` must
            // not fall through to the public default endpoint.
            config.whisper_base_url = Some("https://transcricao.exemplo.invalid/v1".into());
            config.cache_dir = dir.path().join(format!("ai_transcripts-{provider:?}"));
            assert!(!whisper_endpoint_configured(&config), "{provider:?}");
            let path = audio_file(dir.path(), format!("audio-{provider:?}").as_bytes());
            let result = transcribe_direct_file(&config, "chat", "msg", &path, false)
                .await
                .unwrap();
            assert_eq!(
                result.state,
                AiTranscriptState::Ready {
                    text: "uma transcrição local".into(),
                    source: SOURCE_LOCAL_CLI.into(),
                }
            );
        }
    }

    #[tokio::test]
    async fn the_gemini_model_receives_the_audio_inline() {
        let dir = tempfile::tempdir().unwrap();
        let audio = b"RIFF-de-teste";
        let path = dir.path().join("voz.wav");
        std::fs::write(&path, audio).unwrap();
        let (base, requests, server) = mock_http(
            200,
            br#"{"candidates":[{"content":{"parts":[{"text":"fala do gemini"}]}}]}"#,
        );
        let mut config = config(AudioTranscriptionMode::Multimodal, None);
        config.provider = DirectProviderKind::Gemini;
        config.api_key = Some(PanelToken::new("chave-gemini"));
        config.model = Some("gemini-2.0-flash".into());
        config.base_url = Some(base);
        config.cache_dir = dir.path().join("ai_transcripts");
        let result = transcribe_direct_file(&config, "chat", "msg", &path, false)
            .await
            .unwrap();
        assert_eq!(
            result.state,
            AiTranscriptState::Ready {
                text: "fala do gemini".into(),
                source: SOURCE_MULTIMODAL.into(),
            }
        );
        let request = requests.recv().unwrap();
        server.join().unwrap();
        assert_eq!(request.target, "/models/gemini-2.0-flash:generateContent");
        assert_eq!(request.header("x-goog-api-key"), Some("chave-gemini"));
        let encoded = base64::engine::general_purpose::STANDARD.encode(audio);
        assert!(request.body.contains(&encoded));
        assert!(request.body.contains("\"mimeType\":\"audio/wav\""));
    }

    #[tokio::test]
    async fn the_openai_model_receives_the_audio_as_input_audio() {
        let dir = tempfile::tempdir().unwrap();
        let audio = b"RIFF-de-teste";
        let path = dir.path().join("voz.wav");
        std::fs::write(&path, audio).unwrap();
        let (base, requests, server) = mock_http(
            200,
            br#"{"choices":[{"message":{"content":"fala da openai"}}]}"#,
        );
        let mut config = config(AudioTranscriptionMode::Multimodal, None);
        config.provider = DirectProviderKind::OpenAi;
        config.api_key = Some(PanelToken::new("chave-openai"));
        config.model = Some("gpt-4o-mini".into());
        config.base_url = Some(base);
        config.cache_dir = dir.path().join("ai_transcripts");
        let result = transcribe_direct_file(&config, "chat", "msg", &path, false)
            .await
            .unwrap();
        assert_eq!(result.state.text(), Some("fala da openai"));
        let request = requests.recv().unwrap();
        server.join().unwrap();
        assert_eq!(request.target, "/chat/completions");
        assert_eq!(request.header("authorization"), Some("Bearer chave-openai"));
        let encoded = base64::engine::general_purpose::STANDARD.encode(audio);
        assert!(request.body.contains(&encoded));
        assert!(request.body.contains("\"input_audio\""));
        assert!(request.body.contains("\"format\":\"wav\""));
    }

    #[tokio::test]
    async fn an_openrouter_audio_request_names_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("voz.wav");
        std::fs::write(&path, b"RIFF-de-teste").unwrap();
        let (base, requests, server) =
            mock_http(200, br#"{"choices":[{"message":{"content":"fala"}}]}"#);
        let mut config = config(AudioTranscriptionMode::Multimodal, None);
        config.provider = DirectProviderKind::OpenRouter;
        config.api_key = Some(PanelToken::new("chave-openrouter"));
        config.base_url = Some(base);
        config.cache_dir = dir.path().join("ai_transcripts");
        transcribe_direct_file(&config, "chat", "msg", &path, false)
            .await
            .unwrap();
        let request = requests.recv().unwrap();
        server.join().unwrap();
        assert_eq!(request.header("http-referer"), Some(OPENROUTER_REFERER));
        assert_eq!(request.header("x-title"), Some("ZapWell"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_local_whisper_tool_transcribes_the_converted_audio() {
        let _path_lock = PATH_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        // The last argument of ffmpeg's line is the file it writes.
        unix_script(
            &bin,
            "ffmpeg",
            "out=\"\"\nfor arg in \"$@\"; do out=\"$arg\"; done\nprintf 'RIFF' > \"$out\"\n",
        );
        unix_script(&bin, "whisper-cli", "printf '  uma transcrição local  '\n");
        // The folder is put in front of the real `PATH`, so other tests'
        // scripts keep finding the tools they call while this one runs.
        let _path = PathGuard::prepend(&bin);
        let path = audio_file(dir.path(), b"audio-de-teste");
        let mut config = config(AudioTranscriptionMode::LocalCli, None);
        config.cache_dir = dir.path().join("ai_transcripts");
        let result = transcribe_direct_file(&config, "chat", "msg", &path, false)
            .await
            .unwrap();
        assert!(!result.cached);
        assert_eq!(
            result.state,
            AiTranscriptState::Ready {
                text: "uma transcrição local".into(),
                source: SOURCE_LOCAL_CLI.into(),
            }
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_local_whisper_tool_is_told_the_language_only_when_hinted() {
        let _path_lock = PATH_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        unix_script(
            &bin,
            "ffmpeg",
            "out=\"\"\nfor arg in \"$@\"; do out=\"$arg\"; done\nprintf 'RIFF' > \"$out\"\n",
        );
        let argv_file = dir.path().join("whisper-argv.txt");
        unix_script(
            &bin,
            "whisper-cli",
            &format!(
                "printf '%s\\n' \"$@\" > '{}'\nprintf '  uma transcrição local  '\n",
                argv_file.display()
            ),
        );
        let _path = PathGuard::prepend(&bin);
        let path = audio_file(dir.path(), b"audio-de-teste");

        let mut config = config(AudioTranscriptionMode::LocalCli, None);
        config.cache_dir = dir.path().join("ai_transcripts");
        config.language = Some("pt".into());
        transcribe_direct_file(&config, "chat", "msg", &path, true)
            .await
            .unwrap();
        let hinted = std::fs::read_to_string(&argv_file).unwrap();
        let hinted: Vec<&str> = hinted.lines().collect();
        assert!(
            hinted.windows(2).any(|pair| pair == ["-l", "pt"]),
            "-l pt replaces detection: {hinted:?}"
        );
        assert!(!hinted.contains(&"auto"), "{hinted:?}");

        config.language = None;
        transcribe_direct_file(&config, "chat", "msg", &path, true)
            .await
            .unwrap();
        let detected = std::fs::read_to_string(&argv_file).unwrap();
        let detected: Vec<&str> = detected.lines().collect();
        assert!(
            detected.windows(2).any(|pair| pair == ["-l", "auto"]),
            "with no hint the tool still detects: {detected:?}"
        );
    }

    struct Captured {
        target: String,
        headers: Vec<(String, String)>,
        body: String,
    }

    impl Captured {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        }
    }

    fn read_request(stream: &mut std::net::TcpStream) -> Captured {
        let mut received = Vec::new();
        let mut chunk = [0u8; 2048];
        let header_end = loop {
            let read = stream.read(&mut chunk).unwrap();
            assert!(read > 0, "the client closed before its headers");
            received.extend_from_slice(&chunk[..read]);
            if let Some(position) = received.windows(4).position(|part| part == b"\r\n\r\n") {
                break position + 4;
            }
        };
        let head = String::from_utf8_lossy(&received[..header_end]);
        let mut lines = head.split("\r\n");
        let request_line = lines.next().unwrap();
        let target = request_line
            .split_whitespace()
            .nth(1)
            .unwrap_or_default()
            .to_owned();
        let mut headers = Vec::new();
        for line in lines {
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                headers.push((name.trim().to_owned(), value.trim().to_owned()));
            }
        }
        let length = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = received[header_end..].to_vec();
        while body.len() < length {
            let read = stream.read(&mut chunk).unwrap();
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read]);
        }
        Captured {
            target,
            headers,
            body: String::from_utf8_lossy(&body).into_owned(),
        }
    }

    fn mock_whisper(
        payload: &'static [u8],
    ) -> (
        String,
        mpsc::Receiver<Captured>,
        std::thread::JoinHandle<()>,
    ) {
        mock_http(200, payload)
    }

    fn mock_http(
        status: u16,
        payload: &'static [u8],
    ) -> (
        String,
        mpsc::Receiver<Captured>,
        std::thread::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let (sender, receiver) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let captured = read_request(&mut stream);
            let _ = sender.send(captured);
            let reason = if (200..300).contains(&status) {
                "OK"
            } else {
                "Error"
            };
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.write_all(payload);
        });
        (base, receiver, handle)
    }
}

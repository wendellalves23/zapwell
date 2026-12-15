//! The personal AI assist: the direct providers.
//!
//! ZapWell talks to the chosen provider itself (see [`direct`]). The archive
//! stays out of it: the worker reads the conversation for a reply draft and
//! sends the composer text for a revision or completion. A persona generated
//! from a conversation is read on the worker too: only the reader's own text
//! messages reach the model, never a chat title, a sender name, a JID, or an
//! attachment.

pub mod audio;
pub mod auto_reply;
pub mod context;
pub mod detect;
pub mod direct;
pub mod local_whisper;
pub mod persona;
pub mod rules;
pub mod slash;
pub mod web;

use std::fmt;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use keyring_core::api::CredentialStoreApi;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::settings::DirectProviderKind;

/// The largest answer from a provider read into memory.
pub(crate) const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
/// The most characters one translation request may carry. Longer texts are
/// refused as unavailable instead of being truncated silently.
pub const MAX_TRANSLATE_CHARS: usize = 4000;
/// The most characters a target-language label may carry.
const MAX_TARGET_LANG_CHARS: usize = 40;

/// The languages a translation may arrive in: a BCP 47 code and the name the
/// language writes for itself. The interface locales come first, in the
/// picker's order, then the rest.
pub const TARGET_LANGUAGES: [(&str, &str); 28] = [
    ("en", "English"),
    ("pt-BR", "Português (Brasil)"),
    ("pt-PT", "Português (Portugal)"),
    ("de", "Deutsch"),
    ("es", "Español"),
    ("it", "Italiano"),
    ("fr", "Français"),
    ("ru", "Русский"),
    ("zh-Hans", "简体中文"),
    ("zh-Hant", "繁體中文"),
    ("tr", "Türkçe"),
    ("id", "Bahasa Indonesia"),
    ("jv", "Basa Jawa"),
    ("nl", "Nederlands"),
    ("pl", "Polski"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("ar", "العربية"),
    ("hi", "हिन्दी"),
    ("he", "עברית"),
    ("uk", "Українська"),
    ("sv", "Svenska"),
    ("da", "Dansk"),
    ("nb", "Norsk bokmål"),
    ("fi", "Suomi"),
    ("el", "Ελληνικά"),
    ("cs", "Čeština"),
    ("hu", "Magyar"),
];

/// Portuguese names for the target languages, as the reader types them after
/// `/traduzir`, keyed by their search form.
const TARGET_LANGUAGE_ALIASES: [(&str, &str); 26] = [
    ("ingles", "en"),
    ("portugues", "pt-BR"),
    ("alemao", "de"),
    ("espanhol", "es"),
    ("italiano", "it"),
    ("frances", "fr"),
    ("russo", "ru"),
    ("chines", "zh-Hans"),
    ("turco", "tr"),
    ("indonesio", "id"),
    ("javanês", "jv"),
    ("holandes", "nl"),
    ("polones", "pl"),
    ("japones", "ja"),
    ("coreano", "ko"),
    ("arabe", "ar"),
    ("hindi", "hi"),
    ("hebraico", "he"),
    ("ucraniano", "uk"),
    ("sueco", "sv"),
    ("dinamarques", "da"),
    ("noruegues", "nb"),
    ("finlandes", "fi"),
    ("grego", "el"),
    ("tcheco", "cs"),
    ("hungaro", "hu"),
];

/// The endonym of `code`, matched case-insensitively and then by its
/// primary (and, for Chinese, script) subtag. An unknown code is its own
/// label.
pub fn language_label(code: &str) -> String {
    let code = code.trim();
    if code.is_empty() {
        return code.to_owned();
    }
    if let Some((_, endonym)) = TARGET_LANGUAGES
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(code))
    {
        return (*endonym).to_owned();
    }
    let mut parts = code.split('-');
    let primary = parts.next().unwrap_or_default();
    let script = parts.next().unwrap_or_default();
    if primary.eq_ignore_ascii_case("zh") && script.eq_ignore_ascii_case("hant") {
        return "繁體中文".to_owned();
    }
    if let Some((_, endonym)) = TARGET_LANGUAGES.iter().find(|(candidate, _)| {
        candidate
            .split('-')
            .next()
            .is_some_and(|sub| sub.eq_ignore_ascii_case(primary))
    }) {
        return (*endonym).to_owned();
    }
    code.to_owned()
}

/// Cleans a typed target language the way a prompt label is cleaned: one
/// line, no control characters or markup, at most 40 characters. `None`
/// when nothing usable remains or the cleaned text is longer.
fn clean_target_lang(input: &str) -> Option<String> {
    let cleaned: String = input
        .trim()
        .chars()
        .filter(|character| !character.is_control() && !matches!(character, '<' | '>' | '`'))
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() || cleaned.chars().count() > MAX_TARGET_LANG_CHARS {
        return None;
    }
    Some(cleaned.to_owned())
}

/// Resolves a typed target language to a code of [`TARGET_LANGUAGES`],
/// matching by code, endonym, search key, or a Portuguese alias. Cleaned
/// text that matches nothing passes through as written, so a slash argument
/// keeps naming a language the list does not carry; `None` when the cleaned
/// text is empty or overlong.
pub fn normalize_target_lang(input: &str) -> Option<String> {
    let cleaned = clean_target_lang(input)?;
    if let Some((code, _)) = TARGET_LANGUAGES
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(&cleaned))
    {
        return Some((*code).to_owned());
    }
    let key = crate::util::search_key(&cleaned);
    if let Some((code, _)) = TARGET_LANGUAGES.iter().find(|(code, endonym)| {
        crate::util::search_key(code) == key || crate::util::search_key(endonym) == key
    }) {
        return Some((*code).to_owned());
    }
    if let Some((_, code)) = TARGET_LANGUAGE_ALIASES
        .iter()
        .find(|(alias, _)| crate::util::search_key(alias) == key)
    {
        return Some((*code).to_owned());
    }
    if let Some((code, _)) = TARGET_LANGUAGES.iter().find(|(candidate, _)| {
        candidate
            .split('-')
            .next()
            .is_some_and(|sub| sub.eq_ignore_ascii_case(&cleaned))
    }) {
        return Some((*code).to_owned());
    }
    Some(cleaned)
}

/// One translation, as the provider answered it: the text, the language it
/// detected in the source, the language it was asked for, and which
/// provider and model made it, so a cached copy knows its own key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Translation {
    pub text: String,
    pub source_lang: String,
    pub target_lang: String,
    pub provider: String,
    pub model: String,
    pub latency_ms: u64,
    /// Lowercase hex SHA-256 of the exact source text this was translated
    /// from, so the interface can tell a stale in-session copy (the message
    /// was edited since) from a current one. Empty until the worker stamps
    /// it: the provider's own reply carries no source.
    pub source_hash: String,
}

/// What the interface shows for one message's translation: ready, still
/// being made for `target_lang`, or refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranslationState {
    Ready(Translation),
    Pending {
        request_id: u64,
        target_lang: String,
    },
    Failed,
}
/// The keyring service this app's credentials live under.
const KEYRING_SERVICE: &str = "app.zapwell.ZapWell";

/// An API key or token that is never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct PanelToken(Zeroizing<String>);

impl PanelToken {
    pub fn new(token: impl Into<String>) -> Self {
        let token = Zeroizing::new(token.into());
        let trimmed = token.trim();
        if trimmed.len() == token.len() {
            Self(token)
        } else {
            Self(Zeroizing::new(trimmed.to_owned()))
        }
    }

    /// The token for the request's own `Authorization` header.
    pub fn expose(&self) -> &str {
        self.0.as_str()
    }

    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl From<String> for PanelToken {
    fn from(token: String) -> Self {
        Self::new(token)
    }
}

impl From<&str> for PanelToken {
    fn from(token: &str) -> Self {
        Self::new(token)
    }
}

impl fmt::Debug for PanelToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PanelToken(redacted)")
    }
}

/// Where and how the assistant reaches a provider.
#[derive(Clone, PartialEq, Eq)]
pub struct DirectAiConfig {
    pub provider: crate::settings::DirectProviderKind,
    /// The address to use instead of the provider's own default.
    pub base_url: Option<String>,
    /// The key stored for this provider in the OS keyring, when it needs one.
    pub api_key: Option<PanelToken>,
    /// The model to ask for; `None` leaves the provider's choice.
    pub model: Option<String>,
    /// The persona document every request carries, when one was chosen.
    pub persona_path: Option<std::path::PathBuf>,
    /// The reader's permanent rules, already enabled and normalized.
    pub rules: Vec<String>,
    /// How many messages of the conversation a reply draft may read.
    pub context_limit: u16,
    /// How many characters of that conversation one request may read.
    pub context_chars: u32,
    /// How long one request may take.
    pub timeout_secs: u16,
    /// The account's private directory for a command-line tool's per-run
    /// workspace. `None` refuses a conversation rather than falling back to
    /// the temporary directory every program can write to.
    pub cli_dir: Option<std::path::PathBuf>,
    /// How a voice message is transcribed when a reply draft reads one, or
    /// `None` when transcription is off. Boxed because the configuration is
    /// large and would otherwise grow every configuration the command queue
    /// carries.
    pub audio: Option<Box<audio::AudioTranscriptionConfig>>,
}

impl Default for DirectAiConfig {
    fn default() -> Self {
        Self {
            provider: crate::settings::DirectProviderKind::default(),
            base_url: None,
            api_key: None,
            model: None,
            persona_path: None,
            rules: Vec::new(),
            context_limit: 40,
            context_chars: crate::settings::AI_CONTEXT_CHARS_DEFAULT,
            timeout_secs: 180,
            cli_dir: None,
            audio: None,
        }
    }
}

impl fmt::Debug for DirectAiConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectAiConfig")
            .field("provider", &self.provider)
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key)
            .field("model", &self.model)
            .field("persona_path", &self.persona_path)
            .field("rules", &format_args!("<{} rules>", self.rules.len()))
            .field("context_limit", &self.context_limit)
            .field("context_chars", &self.context_chars)
            .field("timeout_secs", &self.timeout_secs)
            .field("cli_dir", &self.cli_dir)
            .field("audio", &self.audio)
            .finish()
    }
}

impl DirectAiConfig {
    /// Whether this config runs a command-line tool on this computer.
    pub fn is_cli(&self) -> bool {
        self.provider.is_cli()
    }
}

/// Whether the assistant rewrites the composer or finishes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssistMode {
    /// Rewrites the composer text, keeping its meaning.
    #[default]
    Revise,
    /// Finishes the composer text.
    Complete,
    /// Fixes spelling, grammar, and punctuation only.
    Correct,
    /// Rewrites the text in another tone.
    Tone,
    /// Translates the text into another language.
    Translate,
    /// Summarizes a conversation or a long text.
    Summarize,
    /// Researches a subject on the web.
    Research,
    /// Reads a link and answers about it.
    Link,
}

impl AssistMode {
    /// Every mode, in the order Settings offers them.
    pub const ALL: [Self; 8] = [
        Self::Revise,
        Self::Complete,
        Self::Correct,
        Self::Tone,
        Self::Translate,
        Self::Summarize,
        Self::Research,
        Self::Link,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Revise => "revise",
            Self::Complete => "complete",
            Self::Correct => "correct",
            Self::Tone => "tone",
            Self::Translate => "translate",
            Self::Summarize => "summarize",
            Self::Research => "research",
            Self::Link => "link",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        match value.trim() {
            "revise" => Some(Self::Revise),
            "complete" => Some(Self::Complete),
            "correct" => Some(Self::Correct),
            "tone" => Some(Self::Tone),
            "translate" => Some(Self::Translate),
            "summarize" => Some(Self::Summarize),
            "research" => Some(Self::Research),
            "link" => Some(Self::Link),
            _ => None,
        }
    }
}

impl fmt::Display for AssistMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One assistant request: a revision or completion, or one of the extended
/// modes. Everything but the mode and the text is optional.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssistRequest {
    pub mode: AssistMode,
    pub text: String,
    /// An extra instruction for this request only.
    pub instruction: Option<String>,
    /// The language a translation should arrive in.
    pub target_lang: Option<String>,
    /// The tone a `Tone` rewrite should take.
    pub tone: Option<String>,
    /// Web text wrapped as untrusted context before asking.
    pub web_context: Option<String>,
    /// How many messages of the conversation a summary may read.
    pub context_limit: Option<u16>,
    /// The chat the request belongs to, when it reads its conversation.
    pub jid: Option<String>,
    /// The model to ask for instead of the configured one.
    pub model: Option<String>,
}

impl AssistRequest {
    pub fn new(mode: AssistMode, text: impl Into<String>) -> Self {
        Self {
            mode,
            text: text.into(),
            ..Self::default()
        }
    }
}

/// One revision or completion of the composer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssistReply {
    pub text: String,
    pub mode: AssistMode,
    pub model: String,
    pub latency_ms: u64,
}

/// A draft answer to the open conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyDraft {
    pub draft: String,
    pub analysis: String,
    pub size: String,
    pub chat_name: String,
    /// How many of the conversation's voice messages the draft could read,
    /// when audio transcription was on.
    pub audio_summary: Option<AiAudioSummary>,
    /// The web pages the draft read, when it read any.
    pub sources: Vec<web::WebSource>,
    /// A title a provider gave the draft, when it gave one.
    pub title: Option<String>,
}

/// What a reply draft did with the conversation's voice messages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiAudioSummary {
    /// Voice messages transcribed for this draft.
    pub transcribed: usize,
    /// Voice messages whose transcript was already cached.
    pub cached: usize,
    /// Voice messages the provider is still transcribing.
    pub in_progress: usize,
    /// Voice messages that could not be transcribed.
    pub failed: usize,
}

/// One provider and the models it offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderModels {
    pub id: String,
    pub models: Vec<String>,
}

/// A provider's answer to a model test, including its own error detail.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AiTestOutcome {
    pub ok: bool,
    pub model: String,
    pub agent: String,
    pub latency_ms: u64,
    pub reply: String,
    pub error: Option<String>,
}

/// One message of the open conversation, as a direct reply draft reads it.
/// Media is already replaced by a placeholder; no attachment data crosses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiContextMessage {
    pub sender: String,
    pub from_me: bool,
    /// Seconds since the Unix epoch, as the archive stores it.
    pub timestamp: i64,
    pub body: String,
}

/// One provider the direct mode's detection found on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedProvider {
    pub kind: crate::settings::DirectProviderKind,
    pub available: bool,
    /// A short, person-readable reason, such as a missing login.
    pub detail: String,
    pub base_url: Option<String>,
    pub binary_path: Option<String>,
    pub models: Vec<String>,
}

/// Why the assistant could not answer. Messages are for the person reading
/// them and never carry a key, the composer text, or a chat id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiError {
    /// The configured address is not a loopback HTTP address.
    InvalidBaseUrl,
    /// No conversation was given for a reply draft.
    MissingChat,
    /// The conversation is locked here, so its messages are never read or
    /// sent to a model.
    ChatLocked,
    /// The provider is not running or refused the connection.
    Connection,
    /// 401: the credential was refused.
    Unauthorized,
    /// 403: the provider refused the request.
    Forbidden,
    /// 400: the provider rejected the request.
    Validation,
    /// 409: another change is in flight at the provider.
    Conflict,
    /// 429/503: the provider is busy; the number is its status.
    ServerBusy(u16),
    /// 502/504: the model behind the provider failed.
    ModelFailed(u16),
    /// The provider did not answer in time.
    Timeout,
    /// Audio transcription was asked for but cannot run here; the reason is
    /// for the person, never the audio or its text.
    AudioUnavailable(String),
    /// The audio file is larger than transcription accepts.
    AudioTooLarge,
    /// Transcription ran but failed; the reason is sanitized.
    AudioFailed(String),
    /// Web search or page reading is turned off.
    WebDisabled,
    /// The address or the query was refused as private, local, or malformed;
    /// the reason is for the person.
    WebBlocked(String),
    /// The search or the page read failed; the reason is sanitized.
    WebFailed(String),
    /// A command-line provider cannot be given a conversation safely. Only a
    /// tool that accepts the request in a file without arguments may run one.
    CliConversationUnsupported,
    /// No private account directory was available for a command-line tool's
    /// run, so it was refused instead of falling back to the temporary
    /// directory every program can write to.
    CliWorkspaceUnavailable,
    /// Automatic sending is not available through a command-line provider,
    /// which keeps its own history and has no guaranteed tool restrictions.
    CliAutoReplyUnavailable,
    /// A successful answer that could not be understood.
    InvalidResponse,
    /// Any other status the provider answered with.
    UnexpectedStatus(u16),
    /// A failed answer that named its own reason, with the provider's status.
    Provider { status: u16, message: String },
    /// The HTTP client could not be started.
    Setup,
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBaseUrl => f.write_str(
                "O endereço do assistente de IA é inválido: use HTTPS para um provedor externo ou HTTP deste computador (127.0.0.1, localhost ou ::1).",
            ),
            Self::MissingChat => f.write_str("Abra uma conversa antes de pedir uma resposta."),
            Self::ChatLocked => f.write_str(
                "Este chat está bloqueado. Desbloqueie-o para usar a IA nele.",
            ),
            Self::Connection => f.write_str(
                "Não foi possível conectar ao assistente de IA. Confira o endereço e se o serviço está em execução.",
            ),
            Self::Unauthorized => f.write_str(
                "A credencial do assistente de IA foi recusada. Confira o token ou a chave de API nas configurações.",
            ),
            Self::Forbidden => f.write_str(
                "O assistente de IA recusou a requisição. Confira a credencial e as permissões.",
            ),
            Self::Validation => {
                f.write_str("O assistente de IA recusou o pedido. Verifique o texto e tente novamente.")
            }
            Self::Conflict => {
                f.write_str("O assistente de IA está ocupado com outra alteração. Tente novamente.")
            }
            Self::ServerBusy(429) => f.write_str(
                "O assistente de IA está recebendo pedidos demais. Aguarde um instante e tente novamente.",
            ),
            Self::ServerBusy(_) => {
                f.write_str("O assistente de IA está ocupado. Aguarde um instante e tente novamente.")
            }
            Self::ModelFailed(504) => {
                f.write_str("O modelo de IA demorou demais para responder. Tente novamente.")
            }
            Self::ModelFailed(_) => {
                f.write_str("O modelo de IA não conseguiu responder. Tente novamente.")
            }
            Self::Timeout => {
                f.write_str("O assistente de IA demorou demais para responder. Tente novamente.")
            }
            Self::AudioUnavailable(reason) if reason.trim().is_empty() => {
                f.write_str("A transcrição de áudio não está disponível.")
            }
            Self::AudioUnavailable(reason) => {
                write!(f, "A transcrição de áudio não está disponível: {reason}")
            }
            Self::AudioTooLarge => f.write_str(
                "O áudio é grande demais para transcrever. O limite é 25 MB.",
            ),
            Self::AudioFailed(reason) if reason.trim().is_empty() => {
                f.write_str("Não foi possível transcrever o áudio.")
            }
            Self::AudioFailed(reason) => {
                write!(f, "Não foi possível transcrever o áudio: {reason}")
            }
            Self::WebDisabled => {
                f.write_str("A pesquisa na web está desativada nas configurações do assistente de IA.")
            }
            Self::WebBlocked(reason) if reason.trim().is_empty() => {
                f.write_str("O endereço ou o pedido foi recusado pela proteção da pesquisa na web.")
            }
            Self::WebBlocked(reason) => {
                write!(f, "O endereço ou o pedido foi recusado pela proteção da pesquisa na web: {reason}")
            }
            Self::WebFailed(reason) if reason.trim().is_empty() => {
                f.write_str("Não foi possível concluir a pesquisa na web.")
            }
            Self::WebFailed(reason) => {
                write!(f, "Não foi possível concluir a pesquisa na web: {reason}")
            }
            Self::CliConversationUnsupported => f.write_str(
                "O envio de conversas pelo agy não é seguro e foi recusado. Use o OpenCode CLI, o OpenCode serve, um provedor local ou uma API.",
            ),
            Self::CliWorkspaceUnavailable => f.write_str(
                "Não foi possível preparar uma pasta privada para a ferramenta de IA. Confira as permissões da pasta de dados do ZapWell.",
            ),
            Self::CliAutoReplyUnavailable => f.write_str(
                "O envio automático não está disponível com provedores de linha de comando. Use um provedor por API.",
            ),
            Self::InvalidResponse => {
                f.write_str("O assistente de IA devolveu uma resposta inválida.")
            }
            Self::UnexpectedStatus(status) => write!(
                f,
                "O assistente de IA respondeu com um erro inesperado (código {status})."
            ),
            Self::Provider { status, message } => {
                let reason = match status {
                    400 => "O assistente de IA recusou o pedido.",
                    401 => "A credencial do assistente de IA foi recusada.",
                    403 => "O assistente de IA recusou a requisição.",
                    404 => "O recurso pedido não existe no assistente de IA.",
                    409 => "O assistente de IA está ocupado com outra alteração.",
                    429 | 503 => "O assistente de IA está ocupado.",
                    502 => "O modelo de IA não conseguiu responder.",
                    504 => "O modelo de IA demorou demais para responder.",
                    _ => "O assistente de IA recusou o pedido.",
                };
                write!(f, "{reason} ({message})")
            }
            Self::Setup => f.write_str("Não foi possível iniciar o assistente de IA."),
        }
    }
}

impl std::error::Error for AiError {}

impl AiError {
    /// The HTTP status behind this error, when the provider answered.
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Validation => Some(400),
            Self::Unauthorized => Some(401),
            Self::Forbidden => Some(403),
            Self::Conflict => Some(409),
            Self::ServerBusy(status) | Self::ModelFailed(status) => Some(*status),
            Self::WebDisabled => Some(403),
            Self::WebBlocked(_) => Some(400),
            Self::WebFailed(_) => Some(502),
            Self::UnexpectedStatus(status) => Some(*status),
            Self::Provider { status, .. } => Some(*status),
            _ => None,
        }
    }
}

/// Whether `host` names this computer: `127.0.0.1`, `localhost`, or the IPv6
/// loopback address, with or without its brackets.
pub(crate) fn is_loopback_host(host: &str) -> bool {
    matches!(
        host.trim().to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1" | "[::1]"
    )
}

/// Hides the API keys and bearer tokens a provider may echo in an error
/// message, so a key never reaches a log, a toast, or a bug report.
pub(crate) fn sanitize_error_secrets(input: &str) -> String {
    const REDACTED: &str = "[redacted]";
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some((start, end)) = secret_at(rest) {
        output.push_str(&rest[..start]);
        output.push_str(REDACTED);
        rest = &rest[end..];
    }
    output.push_str(rest);
    output
}

/// The byte range of the first secret in `haystack`, prefix included.
fn secret_at(haystack: &str) -> Option<(usize, usize)> {
    const BEARER: &str = "Bearer ";
    const KEY_PREFIXES: [&str; 3] = ["sk-", "AIza", "gsk_"];
    const MIN_KEY_CHARS: usize = 8;
    for (index, _) in haystack.char_indices() {
        // A key never starts in the middle of another word (`risk-free`).
        if index > 0 {
            let before = haystack[..index].chars().next_back().unwrap_or(' ');
            if before.is_ascii_alphanumeric() || before == '_' || before == '-' {
                continue;
            }
        }
        let rest = &haystack[index..];
        if rest
            .get(..BEARER.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(BEARER))
        {
            let start = index + BEARER.len();
            let end = key_end(haystack, start);
            if end > start {
                return Some((start, end));
            }
            continue;
        }
        for prefix in KEY_PREFIXES {
            if rest.starts_with(prefix) {
                let start = index + prefix.len();
                let end = key_end(haystack, start);
                if end - start >= MIN_KEY_CHARS {
                    return Some((index, end));
                }
            }
        }
    }
    None
}

/// Where the key characters starting at `start` end.
fn key_end(haystack: &str, start: usize) -> usize {
    haystack[start..]
        .char_indices()
        .find(|(_, character)| {
            !(character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
        })
        .map(|(offset, _)| start + offset)
        .unwrap_or(haystack.len())
}

/// The keyring entry builds before the panel connection was removed wrote
/// the assistant's token under. It is kept only so the upgrade path can
/// forget that entry; nothing reads or writes it any more.
const PANEL_TOKEN_USER: &str = "ai-panel-token";

/// Forgets the token an older build saved for the removed panel connection.
/// A missing entry is already forgotten, so running this on every start is
/// harmless. The token itself is never read here, and never logged.
pub fn delete_panel_token() -> Result<()> {
    let store = platform_store()?;
    delete_panel_token_in(&*store)
}

fn delete_panel_token_in(store: &dyn CredentialStoreApi) -> Result<()> {
    let entry = keyring_entry_in(
        store,
        PANEL_TOKEN_USER,
        "O token antigo do assistente não pôde ser aberto no chaveiro do sistema",
    )?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(error) => Err(keyring_error(error))
            .context("O token antigo do assistente não pôde ser removido do chaveiro do sistema"),
    }
}

/// The keyring entry of one direct provider's API key, so two providers never
/// share a key.
fn direct_api_key_user(provider: DirectProviderKind) -> String {
    format!("direct-api-key:{}", provider.id())
}

/// Reads a direct provider's API key; `None` when none was saved.
pub fn read_direct_api_key(provider: DirectProviderKind) -> Result<Option<PanelToken>> {
    let entry = keyring_entry(
        &direct_api_key_user(provider),
        "A chave de API do provedor não pôde ser aberta no chaveiro do sistema",
    )?;
    match entry.get_secret() {
        Ok(secret) => {
            let secret = Zeroizing::new(secret);
            let token = std::str::from_utf8(&secret)
                .context("A chave de API no chaveiro não é um texto válido")?
                .trim()
                .to_owned();
            Ok((!token.is_empty()).then(|| PanelToken::new(token)))
        }
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(error) => Err(keyring_error(error))
            .context("A chave de API não pôde ser lida do chaveiro do sistema"),
    }
}

/// Saves a direct provider's API key in the OS keyring. An empty key removes
/// the saved one.
pub fn write_direct_api_key(provider: DirectProviderKind, key: &str) -> Result<()> {
    let key = key.trim();
    if key.is_empty() {
        return delete_direct_api_key(provider);
    }
    let entry = keyring_entry(
        &direct_api_key_user(provider),
        "A chave de API do provedor não pôde ser aberta no chaveiro do sistema",
    )?;
    entry
        .set_secret(key.as_bytes())
        .map_err(keyring_error)
        .context("A chave de API não pôde ser salva no chaveiro do sistema")
}

/// Forgets a direct provider's API key when the reader explicitly removes it.
pub fn delete_direct_api_key(provider: DirectProviderKind) -> Result<()> {
    let entry = keyring_entry(
        &direct_api_key_user(provider),
        "A chave de API do provedor não pôde ser aberta no chaveiro do sistema",
    )?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(error) => Err(keyring_error(error))
            .context("A chave de API não pôde ser removida do chaveiro do sistema"),
    }
}

/// The keyring entry of the audio transcription endpoint's API key.
const WHISPER_API_KEY_USER: &str = "direct-whisper-api-key";

/// Reads the transcription endpoint's API key; `None` when none was saved.
pub fn read_whisper_api_key() -> Result<Option<PanelToken>> {
    let entry = keyring_entry(
        WHISPER_API_KEY_USER,
        "A chave da transcrição de áudio não pôde ser aberta no chaveiro do sistema",
    )?;
    match entry.get_secret() {
        Ok(secret) => {
            let secret = Zeroizing::new(secret);
            let token = std::str::from_utf8(&secret)
                .context("A chave da transcrição de áudio no chaveiro não é um texto válido")?
                .trim()
                .to_owned();
            Ok((!token.is_empty()).then(|| PanelToken::new(token)))
        }
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(error) => Err(keyring_error(error))
            .context("A chave da transcrição de áudio não pôde ser lida do chaveiro do sistema"),
    }
}

/// Saves the transcription endpoint's API key. An empty key removes it.
pub fn write_whisper_api_key(key: &str) -> Result<()> {
    let key = key.trim();
    if key.is_empty() {
        return delete_whisper_api_key();
    }
    let entry = keyring_entry(
        WHISPER_API_KEY_USER,
        "A chave da transcrição de áudio não pôde ser aberta no chaveiro do sistema",
    )?;
    entry
        .set_secret(key.as_bytes())
        .map_err(keyring_error)
        .context("A chave da transcrição de áudio não pôde ser salva no chaveiro do sistema")
}

/// Forgets the transcription endpoint's API key when the reader removes it.
pub fn delete_whisper_api_key() -> Result<()> {
    let entry = keyring_entry(
        WHISPER_API_KEY_USER,
        "A chave da transcrição de áudio não pôde ser aberta no chaveiro do sistema",
    )?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(error) => Err(keyring_error(error)).context(
            "A chave da transcrição de áudio não pôde ser removida do chaveiro do sistema",
        ),
    }
}

/// One named entry of this app's credentials in the OS keyring.
fn keyring_entry(user: &str, purpose: &'static str) -> Result<keyring_core::Entry> {
    let store = platform_store()?;
    keyring_entry_in(&*store, user, purpose)
}

fn keyring_entry_in(
    store: &dyn CredentialStoreApi,
    user: &str,
    purpose: &'static str,
) -> Result<keyring_core::Entry> {
    store
        .build(KEYRING_SERVICE, user, None)
        .map_err(keyring_error)
        .context(purpose)
}

fn platform_store() -> Result<Arc<dyn CredentialStoreApi>> {
    #[cfg(target_os = "linux")]
    let store = zbus_secret_service_keyring_store::Store::new();
    #[cfg(target_os = "macos")]
    let store = apple_native_keyring_store::keychain::Store::new();
    #[cfg(windows)]
    let store = windows_native_keyring_store::Store::new();
    Ok(store
        .map_err(keyring_error)
        .context("Desbloqueie o chaveiro do sistema e tente novamente")?
        as Arc<dyn CredentialStoreApi>)
}

fn keyring_error(error: keyring_core::Error) -> anyhow::Error {
    anyhow::anyhow!("{error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_assist_mode_travels_as_a_stable_lowercase_name() {
        assert_eq!(AssistMode::Revise.to_string(), "revise");
        assert_eq!(AssistMode::Complete.to_string(), "complete");
        assert_eq!(
            serde_json::to_string(&AssistMode::Revise).unwrap(),
            r#""revise""#
        );
        assert_eq!(
            serde_json::from_str::<AssistMode>(r#""complete""#).unwrap(),
            AssistMode::Complete
        );
        for mode in AssistMode::ALL {
            assert_eq!(AssistMode::from_wire(mode.as_str()), Some(mode));
            assert_eq!(
                serde_json::from_str::<AssistMode>(&format!("\"{mode}\"")).unwrap(),
                mode
            );
        }
        assert_eq!(AssistMode::default(), AssistMode::Revise);
        assert_eq!(AssistMode::from_wire("outro"), None);
    }

    /// A provider that echoes a key in its error text must not leak it into
    /// the log, a toast, or a bug report.
    #[test]
    fn provider_keys_are_hidden_from_error_text() {
        let input = "chave sk-proj-abc123XYZ recusada; Bearer eyJhbGciOiJIUzI1NiJ9; \
                     Gemini AIzaSyD-1234567890abcdef e Groq gsk_abcdefghijklmnop";
        let shown = sanitize_error_secrets(input);
        for secret in [
            "sk-proj-abc123XYZ",
            "eyJhbGciOiJIUzI1NiJ9",
            "AIzaSyD-1234567890abcdef",
            "gsk_abcdefghijklmnop",
        ] {
            assert!(!shown.contains(secret), "{shown}");
        }
        assert_eq!(shown.matches("[redacted]").count(), 4, "{shown}");
        assert!(shown.contains("chave "), "{shown}");
        assert!(shown.contains(" recusada"), "{shown}");
        assert!(shown.contains("Bearer "), "{shown}");
    }

    /// Words that merely contain a key prefix stay as they were written.
    #[test]
    fn ordinary_words_that_resemble_a_key_prefix_are_kept() {
        for text in [
            "risk-free, task-list e desk-lamp",
            "pedido sk-curta recusado",
            "sem chave",
        ] {
            assert_eq!(sanitize_error_secrets(text), text);
        }
    }

    /// Redaction cuts on character boundaries, so other scripts survive.
    #[test]
    fn redaction_keeps_text_in_other_scripts() {
        assert_eq!(
            sanitize_error_secrets("ação: chave sk-abcdefghijklmnop ção"),
            "ação: chave [redacted] ção"
        );
        assert_eq!(
            sanitize_error_secrets("日本語 AIzaSyD-1234567890abcdef 日本語"),
            "日本語 [redacted] 日本語"
        );
    }

    /// Only this computer's own names count as loopback.
    #[test]
    fn loopback_hosts_are_named_exactly() {
        for accepted in [
            "127.0.0.1",
            "localhost",
            "LOCALHOST",
            "::1",
            "[::1]",
            " 127.0.0.1 ",
        ] {
            assert!(is_loopback_host(accepted), "{accepted}");
        }
        for rejected in [
            "127.0.0.2",
            "10.0.0.1",
            "::2",
            "[::2]",
            "example.com",
            "localhost.example.com",
            "",
        ] {
            assert!(!is_loopback_host(rejected), "{rejected}");
        }
    }

    /// Each provider stores its key under its own entry.
    #[test]
    fn each_provider_has_its_own_keyring_entry() {
        let mut users = std::collections::HashSet::new();
        for provider in DirectProviderKind::ALL {
            let user = direct_api_key_user(provider);
            assert_eq!(
                user,
                format!("direct-api-key:{}", provider.id()),
                "{provider:?}"
            );
            assert!(users.insert(user), "{provider:?} shares an entry");
        }
        assert_eq!(users.len(), DirectProviderKind::ALL.len());
        assert!(users.iter().all(|user| user.starts_with("direct-api-key:")));
    }

    /// The direct config starts at the same defaults as the settings, and its
    /// key stays out of every debug output.
    #[test]
    fn the_direct_config_defaults_match_the_settings_and_hide_its_key() {
        let config = DirectAiConfig::default();
        assert_eq!(config.provider, DirectProviderKind::OpenCodeCli);
        assert_eq!((config.context_limit, config.timeout_secs), (40, 180));
        assert_eq!(config.api_key, None);
        assert_eq!(config.cli_dir, None, "no workspace is guessed by default");
        let with_key = DirectAiConfig {
            api_key: Some(PanelToken::new("chave-que-nao-pode-vazar")),
            ..DirectAiConfig::default()
        };
        assert!(!format!("{with_key:?}").contains("chave-que-nao-pode-vazar"));
    }

    #[test]
    fn a_rule_never_reaches_a_debug_output() {
        let direct = DirectAiConfig {
            rules: vec!["regra confidencial da família".into()],
            ..DirectAiConfig::default()
        };
        assert!(!format!("{direct:?}").contains("confidencial"));
    }

    #[test]
    fn the_token_is_redacted_in_every_debug_output() {
        let token = PanelToken::new("  segredo-que-nao-pode-vazar\n");
        assert_eq!(token.expose(), "segredo-que-nao-pode-vazar");
        let shown = format!("{token:?}");
        assert!(!shown.contains("segredo"));
        assert!(shown.contains("redacted"));

        let config = DirectAiConfig {
            api_key: Some(PanelToken::new("token-secreto")),
            ..DirectAiConfig::default()
        };
        let shown = format!("{config:?}");
        assert!(!shown.contains("token-secreto"));
        assert!(shown.contains("redacted"));
    }

    /// The entry an older build saved for the removed panel connection is
    /// forgotten on upgrade, through the mock keyring: only that entry goes,
    /// a direct provider key and an archive-style entry under the same
    /// service stay, a platform failure surfaces no secret, and forgetting
    /// it twice (or when nothing was saved) is fine.
    #[test]
    fn the_removed_panel_token_entry_is_forgotten_from_the_keyring() {
        let store = keyring_core::mock::Store::new().unwrap();
        // Nothing saved yet: deleting is a no-op, not an error.
        delete_panel_token_in(&*store).unwrap();

        let entry = store
            .build(KEYRING_SERVICE, PANEL_TOKEN_USER, None)
            .unwrap();
        entry
            .set_secret(b"token-antigo-que-nao-pode-vazar")
            .unwrap();
        let direct = store
            .build(KEYRING_SERVICE, "direct-api-key:ollama", None)
            .unwrap();
        direct.set_secret(b"chave-direta").unwrap();
        let archive_entry = store
            .build(KEYRING_SERVICE, "archive-fixture", None)
            .unwrap();
        archive_entry.set_secret(&[7_u8; 32]).unwrap();

        delete_panel_token_in(&*store).unwrap();
        assert!(matches!(
            entry.get_secret(),
            Err(keyring_core::Error::NoEntry)
        ));
        assert_eq!(direct.get_secret().unwrap(), b"chave-direta");
        assert_eq!(archive_entry.get_secret().unwrap(), [7_u8; 32]);
        // And again, once it is gone.
        delete_panel_token_in(&*store).unwrap();

        // A platform failure is reported without the stored secret.
        entry
            .set_secret(b"token-antigo-que-nao-pode-vazar")
            .unwrap();
        let mock = entry
            .as_any()
            .downcast_ref::<keyring_core::mock::Cred>()
            .unwrap();
        mock.set_error(keyring_core::Error::PlatformFailure(Box::new(
            std::io::Error::other("locked"),
        )));
        let error = delete_panel_token_in(&*store).unwrap_err();
        assert!(
            !error.to_string().contains("token-antigo"),
            "no secret reaches the error: {error}"
        );
    }

    /// These errors are the provider's, so none may assume a panel or its
    /// token.
    #[test]
    fn error_messages_stay_about_the_provider() {
        for error in [
            AiError::InvalidBaseUrl,
            AiError::Connection,
            AiError::Unauthorized,
            AiError::Forbidden,
            AiError::Provider {
                status: 401,
                message: "chave recusada".into(),
            },
            AiError::Provider {
                status: 403,
                message: "sem permissão".into(),
            },
            AiError::CliConversationUnsupported,
            AiError::CliWorkspaceUnavailable,
            AiError::CliAutoReplyUnavailable,
            AiError::ChatLocked,
        ] {
            let shown = error.to_string().to_lowercase();
            assert!(!shown.contains("painel"), "{shown}");
            assert!(!shown.is_empty(), "{error:?}");
        }
        let address = AiError::InvalidBaseUrl.to_string();
        assert!(address.contains("HTTPS"), "{address}");
        assert!(address.contains("127.0.0.1"), "{address}");
        let connection = AiError::Connection.to_string();
        assert!(connection.contains("conectar"), "{connection}");
        let auto = AiError::CliAutoReplyUnavailable.to_string();
        assert!(auto.contains("envio automático"), "{auto}");
        assert!(auto.contains("linha de comando"), "{auto}");
        let locked = AiError::ChatLocked.to_string();
        assert!(locked.contains("bloqueado"), "{locked}");
        assert!(locked.contains("IA"), "{locked}");
        assert_eq!(AiError::ChatLocked.status(), None);
    }

    #[test]
    fn a_language_code_is_labelled_by_its_own_name() {
        assert_eq!(language_label("en"), "English");
        assert_eq!(language_label("EN"), "English");
        assert_eq!(language_label("pt-BR"), "Português (Brasil)");
        assert_eq!(language_label("PT-br"), "Português (Brasil)");
        assert_eq!(language_label("pt"), "Português (Brasil)");
        assert_eq!(language_label("zh-Hant"), "繁體中文");
        assert_eq!(language_label("zh-HK"), "简体中文");
        assert_eq!(language_label("ja"), "日本語");
        // An unknown code is its own label, exactly as written.
        assert_eq!(language_label("xx-YY"), "xx-YY");
        assert_eq!(language_label(""), "");
    }

    #[test]
    fn a_typed_target_language_resolves_to_its_code() {
        assert_eq!(normalize_target_lang("EN").as_deref(), Some("en"));
        assert_eq!(normalize_target_lang("inglês").as_deref(), Some("en"));
        assert_eq!(normalize_target_lang("espanhol").as_deref(), Some("es"));
        assert_eq!(normalize_target_lang("Español").as_deref(), Some("es"));
        assert_eq!(normalize_target_lang("pt-br").as_deref(), Some("pt-BR"));
        assert_eq!(normalize_target_lang("  Deutsch ").as_deref(), Some("de"));
        // Unknown but cleaned text passes through for a slash argument.
        assert_eq!(normalize_target_lang("klingon").as_deref(), Some("klingon"));
        assert_eq!(normalize_target_lang(""), None);
        assert_eq!(normalize_target_lang("   "), None);
        assert_eq!(normalize_target_lang(&"a".repeat(41)), None);
    }

    #[test]
    fn a_cli_config_is_recognized_before_an_automatic_send() {
        assert!(
            DirectAiConfig {
                provider: DirectProviderKind::OpenCodeCli,
                ..DirectAiConfig::default()
            }
            .is_cli()
        );
        assert!(
            DirectAiConfig {
                provider: DirectProviderKind::AgyCli,
                ..DirectAiConfig::default()
            }
            .is_cli()
        );
        assert!(
            !DirectAiConfig {
                provider: DirectProviderKind::Ollama,
                ..DirectAiConfig::default()
            }
            .is_cli()
        );
    }
}

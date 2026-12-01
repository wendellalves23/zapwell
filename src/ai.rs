//! The personal AI assist: the local persona panel and the direct providers.
//!
//! In the panel mode every request goes to the panel running on this
//! computer, never to a provider directly. In the direct mode ZapWell talks
//! to the chosen provider itself (see [`direct`]). The archive stays out of
//! it: the worker sends a chat id for a reply draft and the composer text for
//! a revision or completion. A persona generated from a conversation is read
//! on the worker too: only the reader's own text messages reach the model,
//! never a chat title, a sender name, a JID, or an attachment.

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
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use keyring_core::api::CredentialStoreApi;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::settings::DirectProviderKind;

/// The address the local panel listens on unless it was changed.
pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:8787";
/// The largest answer from a panel or a provider read into memory.
pub(crate) const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
/// How long an idempotent GET waits before its one retry.
const RETRY_DELAY: Duration = Duration::from_millis(400);
/// The keyring service this app's credentials live under.
const KEYRING_SERVICE: &str = "app.zapwell.ZapWell";
/// The keyring entry of the panel's Bearer token.
const KEYRING_USER: &str = "ai-panel-token";

/// A panel token that is never printed.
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

/// Where and how to reach the local panel.
#[derive(Clone, PartialEq, Eq)]
pub struct AiConfig {
    pub base_url: String,
    pub panel_token: PanelToken,
    pub account_slug: String,
    pub model: Option<String>,
    pub context_limit: u16,
    /// How many characters of the conversation one request may read.
    pub context_chars: u32,
    /// The reader's permanent rules, already enabled and normalized.
    pub rules: Vec<String>,
    pub timeout_secs: u16,
}

impl fmt::Debug for AiConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiConfig")
            .field("base_url", &self.base_url)
            .field("panel_token", &self.panel_token)
            .field("account_slug", &self.account_slug)
            .field("model", &self.model)
            .field("context_limit", &self.context_limit)
            .field("context_chars", &self.context_chars)
            .field("rules", &format_args!("<{} rules>", self.rules.len()))
            .field("timeout_secs", &self.timeout_secs)
            .finish()
    }
}

/// Where and how the direct mode reaches a provider, without the panel.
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
    /// `None` when the direct mode does not transcribe audio. Boxed because
    /// the configuration is large and would otherwise grow every
    /// [`AiBackendConfig`] the command queue carries.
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

/// The backend that answers an assistant request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiBackendConfig {
    /// The local persona panel (MCP), reached with a panel token.
    McpPanel(AiConfig),
    /// The provider itself, reached from this computer.
    Direct(DirectAiConfig),
}

impl AiBackendConfig {
    /// Whether this backend runs a command-line tool on this computer.
    pub fn is_cli(&self) -> bool {
        matches!(self, Self::Direct(config) if config.provider.is_cli())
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
/// modes the panel offers. Everything but the mode and the text is optional.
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
    /// Web text the panel wrapped as untrusted context before asking.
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
    /// A title the panel gave the draft, when it gave one.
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

/// One provider and the models the panel may use through it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderModels {
    pub id: String,
    pub models: Vec<String>,
}

/// What the panel can do beyond drafting text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AiCapabilities {
    pub audio_transcription: bool,
    pub web_search: bool,
    pub ai_test: bool,
    /// Whether the panel keeps the per-chat auto-reply rules for this account.
    pub chat_auto_reply: bool,
}

/// Every per-chat auto-reply rule the panel holds for one account.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatAutoReplyRules {
    /// The panel account the rules belong to.
    pub slug: String,
    /// Whether the account paused every automatic answer.
    pub paused: bool,
    /// Each chat's rule, by the chat id the panel uses.
    pub rules: std::collections::BTreeMap<String, crate::settings::ChatAutoReplyRule>,
}

/// One account the panel offers this client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiPanelAccount {
    pub slug: String,
    pub display_name: String,
    pub enabled: bool,
    /// The account's own phone JID, when the panel knows it.
    pub self_jid: Option<String>,
    /// The account's own privacy id, when the panel knows it.
    pub self_lid: Option<String>,
    /// The approval group's JID in older panels, never a phone number.
    pub owner_jid: Option<String>,
    pub phone_masked: Option<String>,
    pub mode: String,
    pub model: Option<String>,
    pub has_custom_persona: bool,
}

impl AiPanelAccount {
    /// Every identifier the panel may hold for this account. A group JID is
    /// only ever `owner_jid`, and the matchers below refuse it as a phone.
    fn identities(&self) -> impl Iterator<Item = &str> {
        [
            self.self_jid.as_deref(),
            self.self_lid.as_deref(),
            self.owner_jid.as_deref(),
        ]
        .into_iter()
        .flatten()
    }
}

/// The panel's bootstrap answer: its defaults, accounts, and capabilities.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AiBootstrapInfo {
    pub panel_version: String,
    pub default_model: Option<String>,
    pub default_context_limit: Option<u16>,
    pub default_timeout_secs: Option<u16>,
    pub accounts: Vec<AiPanelAccount>,
    pub capabilities: AiCapabilities,
    /// Filled by the fallback that reads the models separately; the
    /// bootstrap endpoint does not carry them.
    pub providers: Vec<ProviderModels>,
}

/// The panel's answer to a model test, including its own error detail.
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

/// Why the panel could not answer. Messages are for the person reading them
/// and never carry the token, the composer text, or a chat id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiError {
    /// The configured address is not a loopback HTTP address.
    InvalidBaseUrl,
    /// No panel account was chosen.
    MissingAccount,
    /// No conversation was given for a reply draft.
    MissingChat,
    /// The conversation is locked here, so its messages are never read or
    /// sent to a model.
    ChatLocked,
    /// The panel is not running or refused the connection.
    Connection,
    /// 401: the panel token was refused.
    Unauthorized,
    /// 403: the panel's CSRF or origin check refused the request.
    Forbidden,
    /// 404: the panel does not know this account.
    AccountNotFound,
    /// 400: the panel rejected the request.
    Validation,
    /// 409: another change is in flight on the panel.
    Conflict,
    /// 429/503: the panel is busy; the number is its status.
    ServerBusy(u16),
    /// 502/504: the model behind the panel failed.
    ModelFailed(u16),
    /// The panel did not answer in time.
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
    /// Any other status the panel answered with.
    UnexpectedStatus(u16),
    /// A failed answer that named its own reason, with the panel's status.
    Panel { status: u16, message: String },
    /// The HTTP client could not be started.
    Setup,
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBaseUrl => f.write_str(
                "O endereço do assistente de IA é inválido: use HTTPS para um provedor externo ou HTTP deste computador (127.0.0.1, localhost ou ::1).",
            ),
            Self::MissingAccount => {
                f.write_str("Escolha a conta do assistente de IA nas configurações.")
            }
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
            Self::AccountNotFound => f.write_str(
                "A conta não existe no assistente de IA. Confira o identificador da conta nas configurações.",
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
                "O envio automático não está disponível com provedores de linha de comando. Use um painel ou um provedor por API.",
            ),
            Self::InvalidResponse => {
                f.write_str("O assistente de IA devolveu uma resposta inválida.")
            }
            Self::UnexpectedStatus(status) => write!(
                f,
                "O assistente de IA respondeu com um erro inesperado (código {status})."
            ),
            Self::Panel { status, message } => {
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
    /// The HTTP status behind this error, when the panel answered.
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Validation => Some(400),
            Self::Unauthorized => Some(401),
            Self::Forbidden => Some(403),
            Self::AccountNotFound => Some(404),
            Self::Conflict => Some(409),
            Self::ServerBusy(status) | Self::ModelFailed(status) => Some(*status),
            Self::WebDisabled => Some(403),
            Self::WebBlocked(_) => Some(400),
            Self::WebFailed(_) => Some(502),
            Self::UnexpectedStatus(status) => Some(*status),
            Self::Panel { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// Whether the same request is worth sending once more.
    fn is_transient(&self) -> bool {
        matches!(self, Self::Connection) || self.status() == Some(503)
    }

    fn from_response(status: reqwest::StatusCode, detail: Option<String>) -> Self {
        if let Some(message) = detail {
            return Self::Panel {
                status: status.as_u16(),
                message,
            };
        }
        match status.as_u16() {
            400 => Self::Validation,
            401 => Self::Unauthorized,
            403 => Self::Forbidden,
            404 => Self::AccountNotFound,
            409 => Self::Conflict,
            429 | 503 => Self::ServerBusy(status.as_u16()),
            502 | 504 => Self::ModelFailed(status.as_u16()),
            other => Self::UnexpectedStatus(other),
        }
    }
}

/// A trimmed request field, or `None` when it is empty.
fn optional_text(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// Maps the panel's web endpoints' status to the interface's error, keeping
/// the panel's own bounded reason when it gave one.
fn web_error(status: reqwest::StatusCode, body: &str) -> AiError {
    let detail = panel_error(body);
    match status.as_u16() {
        403 => AiError::WebDisabled,
        400 => AiError::WebBlocked(detail.unwrap_or_default()),
        502..=504 => AiError::WebFailed(detail.unwrap_or_default()),
        _ => AiError::from_response(status, detail),
    }
}

/// A client for the panel's account-scoped AI endpoints.
pub struct AiClient {
    base: reqwest::Url,
    token: PanelToken,
    account_slug: String,
    model: Option<String>,
    context_limit: u16,
    context_chars: u32,
    rules: Vec<String>,
    timeout_secs: u16,
    http: reqwest::Client,
}

impl fmt::Debug for AiClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiClient")
            .field("base", &self.base)
            .field("token", &self.token)
            .field("account_slug", &self.account_slug)
            .field("model", &self.model)
            .field("context_limit", &self.context_limit)
            .field("context_chars", &self.context_chars)
            .field("rules", &format_args!("<{} rules>", self.rules.len()))
            .field("timeout_secs", &self.timeout_secs)
            .finish_non_exhaustive()
    }
}

impl AiClient {
    pub fn new(config: AiConfig) -> Result<Self, AiError> {
        let base = validated_base(&config.base_url)?;
        // An empty account is allowed here so that bootstrap and the account
        // list can be read before one is chosen; the account-scoped calls
        // report `MissingAccount` themselves.
        let account_slug = config.account_slug.trim().to_owned();
        let model = config
            .model
            .map(|model| model.trim().to_owned())
            .filter(|model| !model.is_empty());
        crate::proxy::https_ready();
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::HeaderName::from_static("x-requested-with"),
            reqwest::header::HeaderValue::from_static("persona-panel"),
        );
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(u64::from(config.timeout_secs.max(1))))
            .build()
            .map_err(|_| AiError::Setup)?;
        Ok(Self {
            base,
            token: config.panel_token,
            account_slug,
            model,
            context_limit: config.context_limit,
            context_chars: config.context_chars,
            rules: crate::ai::rules::bounded(&config.rules),
            timeout_secs: config.timeout_secs,
            http,
        })
    }

    /// The providers and models the panel offers this account, or every
    /// account's when none is configured yet.
    pub async fn models(&self) -> Result<Vec<ProviderModels>, AiError> {
        let mut url = self.endpoint(&["api", "panel", "ai", "models"])?;
        if !self.account_slug.is_empty() {
            url.query_pairs_mut()
                .append_pair("account", &self.account_slug);
        }
        let started = Instant::now();
        let body = self.get_text(url).await?;
        log::debug!("ai models: {} ms", started.elapsed().as_millis());
        parse_models(&body)
    }

    /// The panel's defaults, accounts, and capabilities. A panel that
    /// predates the bootstrap endpoint is read from its account list and
    /// model list instead.
    pub async fn bootstrap(&self) -> Result<AiBootstrapInfo, AiError> {
        let url = self.endpoint(&["api", "panel", "zapwell", "bootstrap"])?;
        let started = Instant::now();
        let body = self.get_text(url).await;
        log::debug!("ai bootstrap: {} ms", started.elapsed().as_millis());
        match body {
            Ok(body) => parse_bootstrap(&body),
            Err(error) if error.status() == Some(404) => self.bootstrap_fallback().await,
            Err(error) => Err(error),
        }
    }

    async fn bootstrap_fallback(&self) -> Result<AiBootstrapInfo, AiError> {
        log::debug!("ai bootstrap: the panel has no bootstrap endpoint");
        let accounts = self.list_accounts().await?;
        // A panel without a bootstrap endpoint may still answer the model
        // list without an account; failing it must not hide the accounts.
        let providers = self.models().await.unwrap_or_default();
        let default_model = providers
            .iter()
            .flat_map(|provider| provider.models.iter())
            .next()
            .cloned();
        Ok(AiBootstrapInfo {
            panel_version: "1".into(),
            default_model,
            accounts,
            providers,
            ..AiBootstrapInfo::default()
        })
    }

    /// Every account the panel offers.
    pub async fn list_accounts(&self) -> Result<Vec<AiPanelAccount>, AiError> {
        let url = self.endpoint(&["api", "panel", "accounts"])?;
        let started = Instant::now();
        let body = self.get_text(url).await?;
        log::debug!("ai accounts: {} ms", started.elapsed().as_millis());
        parse_accounts(&body)
    }

    /// Pings `slug`'s model without saving anything, keeping the panel's own
    /// error text when the model fails.
    pub async fn test_connection(
        &self,
        slug: &str,
        model: Option<&str>,
    ) -> Result<AiTestOutcome, AiError> {
        let slug = slug.trim();
        if slug.is_empty() {
            return Err(AiError::MissingAccount);
        }
        let url = self.endpoint(&["api", "panel", "accounts", slug, "ai", "test"])?;
        let mut body = serde_json::Map::new();
        if let Some(model) = model.map(str::trim).filter(|model| !model.is_empty()) {
            body.insert("model".into(), serde_json::Value::String(model.to_owned()));
        }
        let payload = serde_json::to_vec(&serde_json::Value::Object(body))
            .map_err(|_| AiError::InvalidResponse)?;
        let started = Instant::now();
        let response = self
            .http
            .post(url)
            .bearer_auth(self.token.expose())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ACCEPT, "application/json")
            .header("X-Requested-With", "persona-panel")
            .body(payload)
            .send()
            .await
            .map_err(request_error)?;
        let status = response.status();
        let latency = started.elapsed().as_millis() as u64;
        log::debug!("ai test: status {status} in {latency} ms");
        let body = read_ok(response).await?;
        parse_test(&body)
    }

    /// Revises, completes, or otherwise edits `text`, with the open chat as
    /// context when given.
    pub async fn assist(
        &self,
        mode: AssistMode,
        text: &str,
        jid: Option<&str>,
    ) -> Result<AssistReply, AiError> {
        let mut request = AssistRequest::new(mode, text);
        request.jid = jid
            .map(str::trim)
            .filter(|jid| !jid.is_empty())
            .map(str::to_owned);
        self.assist_request(&request).await
    }

    /// Sends one assistant request with every optional field it carries.
    pub async fn assist_request(&self, request: &AssistRequest) -> Result<AssistReply, AiError> {
        if request.text.trim().is_empty() {
            return Err(AiError::Validation);
        }
        let slug = self.account_slug()?;
        let url = self.endpoint(&["api", "panel", "accounts", slug, "ai", "assist"])?;
        let mut body = serde_json::Map::new();
        body.insert(
            "mode".into(),
            serde_json::Value::String(request.mode.as_str().into()),
        );
        body.insert(
            "text".into(),
            serde_json::Value::String(request.text.clone()),
        );
        if let Some(model) = optional_text(request.model.as_deref()).or(self.model.as_deref()) {
            body.insert("model".into(), serde_json::Value::String(model.to_owned()));
        }
        if let Some(instruction) = optional_text(request.instruction.as_deref()) {
            body.insert(
                "instruction".into(),
                serde_json::Value::String(instruction.to_owned()),
            );
        }
        // The rules travel as their own array, so the panel applies its own
        // guardrails before them. An older panel ignores the field.
        if !self.rules.is_empty() {
            body.insert(
                "rules".into(),
                serde_json::Value::Array(
                    self.rules
                        .iter()
                        .cloned()
                        .map(serde_json::Value::String)
                        .collect(),
                ),
            );
        }
        let has_jid = optional_text(request.jid.as_deref()).is_some();
        for (key, value) in [
            ("target_lang", request.target_lang.as_deref()),
            ("tone", request.tone.as_deref()),
            ("web_context", request.web_context.as_deref()),
            ("jid", request.jid.as_deref()),
        ] {
            if let Some(value) = optional_text(value) {
                body.insert(key.into(), serde_json::Value::String(value.to_owned()));
            }
        }
        if let Some(context_limit) = request.context_limit {
            // The panel reads between five and a hundred messages.
            body.insert(
                "context_limit".into(),
                serde_json::Value::from(context_limit.clamp(5, 100)),
            );
        }
        // Only a request that names its conversation reads one, so only that
        // one carries the budget.
        if has_jid {
            body.insert(
                "context_chars".into(),
                serde_json::Value::from(crate::ai::context::budget(self.context_chars) as u64),
            );
        }
        let payload = serde_json::to_vec(&serde_json::Value::Object(body))
            .map_err(|_| AiError::InvalidResponse)?;
        let started = Instant::now();
        let response = self.post_json(url, payload).await?;
        let status = response.status();
        let latency = started.elapsed().as_millis() as u64;
        log::debug!(
            "ai assist {}: status {status} in {latency} ms",
            request.mode
        );
        let body = read_ok(response).await?;
        let answer: AssistAnswer =
            serde_json::from_str(&body).map_err(|_| AiError::InvalidResponse)?;
        let text = answer.text.trim().to_owned();
        // Completing an already finished sentence may legitimately add
        // nothing; every other mode must answer with something.
        if text.is_empty() && request.mode != AssistMode::Complete {
            return Err(AiError::InvalidResponse);
        }
        let reply = AssistReply {
            text,
            mode: answer
                .mode
                .as_deref()
                .and_then(AssistMode::from_wire)
                .unwrap_or(request.mode),
            model: answer.model.unwrap_or_default(),
            latency_ms: answer
                .latency_ms
                .filter(|latency| *latency > 0)
                .unwrap_or(latency),
        };
        log::debug!(
            "ai assist {}: model {} in {} ms",
            reply.mode,
            reply.model,
            reply.latency_ms
        );
        Ok(reply)
    }

    /// Searches the web through the panel's guarded reader. Nothing is
    /// fetched from this computer.
    pub async fn web_search(
        &self,
        query: &str,
        max_results: Option<u8>,
    ) -> Result<web::WebSearchResponse, AiError> {
        let query = query.trim();
        if query.is_empty() || query.chars().count() > 300 {
            return Err(AiError::Validation);
        }
        let url = self.endpoint(&["api", "panel", "web", "search"])?;
        let mut body = serde_json::Map::new();
        body.insert("query".into(), serde_json::Value::String(query.to_owned()));
        if let Some(max_results) = max_results {
            body.insert(
                "max_results".into(),
                serde_json::Value::from(max_results.clamp(1, 10)),
            );
        }
        let payload = serde_json::to_vec(&serde_json::Value::Object(body))
            .map_err(|_| AiError::InvalidResponse)?;
        let started = Instant::now();
        let response = self.post_json(url, payload).await?;
        let status = response.status();
        log::debug!(
            "ai web search: status {status} in {} ms",
            started.elapsed().as_millis()
        );
        let body = read_body(response).await?;
        if !status.is_success() {
            return Err(web_error(status, &body));
        }
        let answer: WebSearchAnswer =
            serde_json::from_str(&body).map_err(|_| AiError::InvalidResponse)?;
        Ok(web::WebSearchResponse {
            query: answer
                .query
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| query.to_owned()),
            provider: answer.provider.unwrap_or_default(),
            results: answer.results,
        })
    }

    /// Reads one public page through the panel's guarded reader.
    pub async fn web_fetch(
        &self,
        url: &str,
        max_chars: Option<usize>,
    ) -> Result<web::WebPageContent, AiError> {
        let url = url.trim();
        if url.is_empty() || url.chars().count() > 2048 {
            return Err(AiError::WebBlocked(String::new()));
        }
        let endpoint = self.endpoint(&["api", "panel", "web", "fetch"])?;
        let mut body = serde_json::Map::new();
        body.insert("url".into(), serde_json::Value::String(url.to_owned()));
        if let Some(max_chars) = max_chars {
            body.insert(
                "max_chars".into(),
                serde_json::Value::from(web::clamp_max_chars(max_chars)),
            );
        }
        let payload = serde_json::to_vec(&serde_json::Value::Object(body))
            .map_err(|_| AiError::InvalidResponse)?;
        let started = Instant::now();
        let response = self.post_json(endpoint, payload).await?;
        let status = response.status();
        log::debug!(
            "ai web fetch: status {status} in {} ms",
            started.elapsed().as_millis()
        );
        let body = read_body(response).await?;
        if !status.is_success() {
            return Err(web_error(status, &body));
        }
        let answer: WebPageAnswer =
            serde_json::from_str(&body).map_err(|_| AiError::InvalidResponse)?;
        Ok(web::WebPageContent {
            url: answer
                .url
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| url.to_owned()),
            title: answer.title.unwrap_or_default(),
            description: answer.description.unwrap_or_default(),
            text: answer.text,
            truncated: answer.truncated,
            content_type: answer.content_type.unwrap_or_default(),
        })
    }

    /// The panel's per-chat auto-reply rules for this account.
    pub async fn get_chat_auto_reply_rules(&self) -> Result<ChatAutoReplyRules, AiError> {
        let slug = self.account_slug()?;
        let url = self.endpoint(&["api", "panel", "accounts", slug, "chats", "auto-reply"])?;
        let started = Instant::now();
        let body = self.get_text(url).await?;
        log::debug!("ai auto-reply rules: {} ms", started.elapsed().as_millis());
        let answer: RulesAnswer =
            serde_json::from_str(&body).map_err(|_| AiError::InvalidResponse)?;
        Ok(ChatAutoReplyRules {
            slug: answer
                .slug
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| slug.to_owned()),
            paused: answer.paused,
            rules: answer.rules,
        })
    }

    /// Replaces one chat's rule. An explicit off rule is sent too, so it
    /// overrides the panel's own default for that chat.
    pub async fn set_chat_auto_reply(
        &self,
        chat: &str,
        rule: &crate::settings::ChatAutoReplyRule,
    ) -> Result<(), AiError> {
        let chat = chat.trim();
        if chat.is_empty() {
            return Err(AiError::MissingChat);
        }
        let slug = self.account_slug()?;
        let url = self.endpoint(&["api", "panel", "accounts", slug, "chats", "auto-reply"])?;
        let mut body = serde_json::Map::new();
        body.insert("jid".into(), serde_json::Value::String(chat.to_owned()));
        body.insert(
            "mode".into(),
            serde_json::Value::String(rule.mode.id().into()),
        );
        body.insert(
            "allow_group".into(),
            serde_json::Value::Bool(rule.allow_group),
        );
        if let Some(cooldown_secs) = rule.cooldown_secs {
            body.insert(
                "cooldown_secs".into(),
                serde_json::Value::from(cooldown_secs.clamp(
                    crate::settings::CHAT_AUTO_REPLY_MIN_COOLDOWN_SECS,
                    crate::settings::CHAT_AUTO_REPLY_MAX_COOLDOWN_SECS,
                )),
            );
        }
        let payload = serde_json::to_vec(&serde_json::Value::Object(body))
            .map_err(|_| AiError::InvalidResponse)?;
        self.put_ok(url, payload, "ai auto-reply chat").await
    }

    /// Pauses or resumes every automatic answer on this account at once.
    pub async fn set_auto_reply_paused(&self, paused: bool) -> Result<(), AiError> {
        let slug = self.account_slug()?;
        let url = self.endpoint(&["api", "panel", "accounts", slug, "chats", "auto-reply"])?;
        let payload = serde_json::to_vec(&serde_json::json!({ "paused": paused }))
            .map_err(|_| AiError::InvalidResponse)?;
        self.put_ok(url, payload, "ai auto-reply pause").await
    }

    /// Asks for a draft answer to the conversation `jid`, without sending it.
    pub async fn reply(&self, jid: &str) -> Result<ReplyDraft, AiError> {
        let jid = jid.trim();
        if jid.is_empty() {
            return Err(AiError::MissingChat);
        }
        let slug = self.account_slug()?;
        let url = self.endpoint(&[
            "api",
            "panel",
            "accounts",
            slug,
            "conversations",
            "generate",
        ])?;
        let mut body = serde_json::Map::new();
        body.insert("jid".into(), serde_json::Value::String(jid.to_owned()));
        if let Some(model) = &self.model {
            body.insert("model".into(), serde_json::Value::String(model.clone()));
        }
        body.insert(
            "context_limit".into(),
            serde_json::Value::from(self.context_limit),
        );
        // Old panels ignore both fields; a panel that reads them applies its
        // own guardrails before the reader's rules and the text budget to its
        // own conversation read.
        body.insert(
            "context_chars".into(),
            serde_json::Value::from(crate::ai::context::budget(self.context_chars) as u64),
        );
        if !self.rules.is_empty() {
            body.insert(
                "rules".into(),
                serde_json::Value::Array(
                    self.rules
                        .iter()
                        .cloned()
                        .map(serde_json::Value::String)
                        .collect(),
                ),
            );
        }
        let payload = serde_json::to_vec(&serde_json::Value::Object(body))
            .map_err(|_| AiError::InvalidResponse)?;
        let started = Instant::now();
        let response = self
            .http
            .post(url)
            .bearer_auth(self.token.expose())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ACCEPT, "application/json")
            .header("X-Requested-With", "persona-panel")
            .body(payload)
            .send()
            .await
            .map_err(request_error)?;
        let status = response.status();
        let latency = started.elapsed().as_millis() as u64;
        log::debug!("ai reply: status {status} in {latency} ms");
        let body = read_ok(response).await?;
        let answer: ReplyAnswer =
            serde_json::from_str(&body).map_err(|_| AiError::InvalidResponse)?;
        let draft = answer.draft.trim().to_owned();
        if draft.is_empty() {
            return Err(AiError::InvalidResponse);
        }
        log::debug!(
            "ai reply: model {} in {latency} ms",
            answer.model.as_deref().unwrap_or_default()
        );
        Ok(ReplyDraft {
            draft,
            analysis: answer.analysis.unwrap_or_default(),
            size: answer.size.unwrap_or_default(),
            chat_name: answer.chat_name.unwrap_or_default(),
            audio_summary: answer
                .audio_summary
                .filter(|s| s.transcribed > 0 || s.cached > 0 || s.in_progress > 0 || s.failed > 0),
            sources: answer
                .sources
                .into_iter()
                .filter(|source| !source.url.trim().is_empty())
                .collect(),
            title: answer
                .title
                .map(|title| title.trim().to_owned())
                .filter(|title| !title.is_empty()),
        })
    }

    /// Asks the panel to transcribe one voice message. A panel still working
    /// answers `202` with `in_progress` and a retry delay; the caller asks
    /// again after it.
    pub async fn transcribe_audio(
        &self,
        chat_jid: &str,
        message_id: &str,
        wait: bool,
        force: bool,
    ) -> Result<audio::AudioTranscriptResult, AiError> {
        let slug = self.account_slug()?;
        if chat_jid.trim().is_empty() {
            return Err(AiError::MissingChat);
        }
        let url = self.endpoint(&[
            "api",
            "panel",
            "accounts",
            slug,
            "conversations",
            "transcribe",
        ])?;
        let payload = serde_json::to_vec(&serde_json::json!({
            "jid": chat_jid,
            "message_id": message_id,
            "wait": wait,
            "force": force,
        }))
        .map_err(|_| AiError::InvalidResponse)?;
        // Transcribing waits on a model and a download, so it gets longer
        // than the panel's other requests even when they were shortened.
        let timeout = Duration::from_secs(u64::from(self.timeout_secs.max(180)));
        let started = Instant::now();
        let response = self
            .http
            .post(url)
            .timeout(timeout)
            .bearer_auth(self.token.expose())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ACCEPT, "application/json")
            .header("X-Requested-With", "persona-panel")
            .body(payload)
            .send()
            .await
            .map_err(request_error)?;
        let status = response.status();
        let body = read_body(response).await?;
        log::debug!(
            "ai transcription: status {status} in {} ms",
            started.elapsed().as_millis()
        );
        // `202 Accepted` is the panel still working, not an error.
        if !matches!(status.as_u16(), 200 | 202) {
            return Err(AiError::from_response(status, panel_error(&body)));
        }
        parse_transcript(&body)
    }

    /// The chosen account, or the reason an account-scoped call cannot run.
    fn account_slug(&self) -> Result<&str, AiError> {
        if self.account_slug.is_empty() {
            Err(AiError::MissingAccount)
        } else {
            Ok(&self.account_slug)
        }
    }

    /// Posts one JSON body to the panel, with the bearer token and the
    /// panel's own `X-Requested-With` check.
    async fn post_json(
        &self,
        url: reqwest::Url,
        payload: Vec<u8>,
    ) -> Result<reqwest::Response, AiError> {
        self.http
            .post(url)
            .bearer_auth(self.token.expose())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ACCEPT, "application/json")
            .header("X-Requested-With", "persona-panel")
            .body(payload)
            .send()
            .await
            .map_err(request_error)
    }

    /// Sends a write and reads its answer, which carries no body the client
    /// needs. The panel's own error is kept for the person.
    async fn put_ok(&self, url: reqwest::Url, payload: Vec<u8>, what: &str) -> Result<(), AiError> {
        let started = Instant::now();
        let response = self
            .http
            .put(url)
            .bearer_auth(self.token.expose())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ACCEPT, "application/json")
            .header("X-Requested-With", "persona-panel")
            .body(payload)
            .send()
            .await
            .map_err(request_error)?;
        let status = response.status();
        log::debug!(
            "{what}: status {status} in {} ms",
            started.elapsed().as_millis()
        );
        read_ok(response).await.map(|_| ())
    }

    /// Reads one idempotent endpoint, retrying a refused connection or a busy
    /// panel once after a short pause.
    async fn get_text(&self, url: reqwest::Url) -> Result<String, AiError> {
        let mut retried = false;
        loop {
            match self.send_get(&url).await {
                Ok(response) if response.status().as_u16() == 503 && !retried => {
                    log::debug!("ai: the panel is busy, retrying once");
                }
                Ok(response) => return read_ok(response).await,
                Err(error) if error.is_transient() && !retried => {
                    log::debug!("ai: the panel did not answer, retrying once");
                }
                Err(error) => return Err(error),
            }
            retried = true;
            tokio::time::sleep(RETRY_DELAY).await;
        }
    }

    async fn send_get(&self, url: &reqwest::Url) -> Result<reqwest::Response, AiError> {
        self.http
            .get(url.clone())
            .bearer_auth(self.token.expose())
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(request_error)
    }

    /// Builds one endpoint under the configured base, keeping any path prefix.
    fn endpoint(&self, path: &[&str]) -> Result<reqwest::Url, AiError> {
        let mut url = self.base.clone();
        url.set_query(None);
        url.set_fragment(None);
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
}

/// The panel must be reachable only through a loopback HTTP address.
fn validated_base(value: &str) -> Result<reqwest::Url, AiError> {
    let url = reqwest::Url::parse(value.trim()).map_err(|_| AiError::InvalidBaseUrl)?;
    if url.scheme() != "http"
        || !is_loopback_host(url.host_str().unwrap_or_default())
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(AiError::InvalidBaseUrl);
    }
    Ok(url)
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

/// Reads the one-click bundle the panel writes:
/// `zapwell-mcp://1?url=<panel>&token=<token>`. The panel address must be a
/// loopback HTTP address, and the token must not be empty.
pub fn parse_mcp_bundle(input: &str) -> Option<(String, String)> {
    let url = reqwest::Url::parse(input.trim()).ok()?;
    if url.scheme() != "zapwell-mcp"
        || url.host_str() != Some("1")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !matches!(url.path(), "" | "/")
    {
        return None;
    }
    let mut base = None;
    let mut token = None;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "url" if base.is_none() => base = Some(value.into_owned()),
            "token" if token.is_none() => token = Some(value.into_owned()),
            "url" | "token" => return None,
            _ => {}
        }
    }
    let base = validated_base(&base?).ok()?;
    let token = token?.trim().to_owned();
    if token.is_empty() {
        return None;
    }
    Some((base.to_string(), token))
}

/// Picks the panel account for this WhatsApp account: by the phone digits or
/// privacy id in the panel's own identifiers, then by the slug saved here,
/// then the only enabled account when there is exactly one and no slug was
/// chosen.
pub fn match_panel_account<'a>(
    accounts: &'a [AiPanelAccount],
    own_jid: Option<&str>,
    configured_slug: &str,
) -> Option<&'a AiPanelAccount> {
    let own_jids: Vec<&str> = own_jid.into_iter().collect();
    match_panel_account_by_identity(accounts, &own_jids, configured_slug)
}

/// Picks the panel account for this WhatsApp account from every id the worker
/// knows for it, without ever reading one account's slug for another.
pub fn match_panel_account_by_identity<'a>(
    accounts: &'a [AiPanelAccount],
    own_jids: &[&str],
    configured_slug: &str,
) -> Option<&'a AiPanelAccount> {
    if let Some(account) = match_panel_account_identity(accounts, own_jids) {
        return Some(account);
    }
    let slug = configured_slug.trim();
    if !slug.is_empty()
        && let Some(account) = accounts.iter().find(|account| account.slug == slug)
    {
        return Some(account);
    }
    if slug.is_empty() {
        let mut enabled = accounts.iter().filter(|account| account.enabled);
        if let (Some(account), None) = (enabled.next(), enabled.next()) {
            return Some(account);
        }
    }
    None
}

/// The panel account whose own phone number or privacy id is exactly one of
/// these ids. Digits never match by suffix, and a group JID is not a phone.
pub fn match_panel_account_identity<'a>(
    accounts: &'a [AiPanelAccount],
    own_jids: &[&str],
) -> Option<&'a AiPanelAccount> {
    let phones: Vec<String> = own_jids
        .iter()
        .filter_map(|jid| phone_digits(jid))
        .collect();
    let lids: Vec<String> = own_jids.iter().filter_map(|jid| lid_id(jid)).collect();
    accounts
        .iter()
        .filter(|account| account.enabled)
        .find(|account| {
            account.identities().any(|identity| {
                phone_digits(identity).is_some_and(|digits| phones.contains(&digits))
                    || lid_id(identity).is_some_and(|lid| lids.contains(&lid))
            })
        })
}

/// The phone number a JID names, if it names one: a `:device` suffix is
/// dropped and group, channel, broadcast and privacy ids are refused. The
/// digits of a national number are not a suffix match across country codes.
fn phone_digits(value: &str) -> Option<String> {
    let value = value.trim();
    let local = match value.rsplit_once('@') {
        Some((local, domain))
            if matches!(
                domain.trim().to_ascii_lowercase().as_str(),
                "s.whatsapp.net" | "c.us"
            ) =>
        {
            local
        }
        Some(_) => return None,
        None => value,
    };
    let local = local.split(':').next().unwrap_or(local);
    let digits: String = local
        .chars()
        .filter(|character| character.is_ascii_digit())
        .collect();
    (8..=15).contains(&digits.len()).then_some(digits)
}

/// A privacy id normalized to `local@lid`, with any `:device` suffix removed.
fn lid_id(value: &str) -> Option<String> {
    let (local, domain) = value.trim().rsplit_once('@')?;
    if !domain.trim().eq_ignore_ascii_case("lid") {
        return None;
    }
    let local = local.split(':').next().unwrap_or(local);
    let digits: String = local
        .chars()
        .filter(|character| character.is_ascii_digit())
        .collect();
    (!digits.is_empty()).then(|| format!("{digits}@lid"))
}

/// A send failure as a message for the person, without the URL or the token.
fn request_error(error: reqwest::Error) -> AiError {
    if error.is_timeout() {
        AiError::Timeout
    } else if error.is_builder() {
        AiError::Setup
    } else {
        AiError::Connection
    }
}

/// Reads a response body, or maps its status and own message to the UI's
/// error. The body is bounded so a broken panel cannot exhaust memory.
async fn read_ok(response: reqwest::Response) -> Result<String, AiError> {
    let status = response.status();
    let body = read_body(response).await?;
    if !status.is_success() {
        return Err(AiError::from_response(status, panel_error(&body)));
    }
    Ok(body)
}

async fn read_body(mut response: reqwest::Response) -> Result<String, AiError> {
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err(AiError::InvalidResponse);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(read_error)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(AiError::InvalidResponse);
        }
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body).map_err(|_| AiError::InvalidResponse)
}

fn read_error(error: reqwest::Error) -> AiError {
    if error.is_timeout() {
        AiError::Timeout
    } else {
        AiError::InvalidResponse
    }
}

/// One error message from a panel or provider, as the person may see it:
/// runs of whitespace and control characters collapsed to one space, at most
/// 300 characters, and anything that looks like a key redacted.
fn bounded_error_message(message: &str) -> String {
    let mut normalized = String::with_capacity(message.len().min(1_024));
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
    let bounded: String = normalized.trim().chars().take(300).collect();
    sanitize_error_secrets(&bounded)
}

/// The panel's own `{"error": "..."}` text, trimmed, bounded, and stripped of
/// anything that looks like a key the panel or a provider echoed back.
fn panel_error(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let message = value.get("error")?.as_str()?;
    let message = bounded_error_message(message);
    (!message.is_empty()).then_some(message)
}

/// One answer of the panel's audio transcription endpoint. The text is
/// carried only when the panel finished it.
#[derive(Deserialize)]
struct TranscriptAnswer {
    #[serde(default)]
    status: String,
    #[serde(default)]
    audio_text: String,
    #[serde(default)]
    cached: bool,
    #[serde(default)]
    retry_after_seconds: Option<u64>,
    #[serde(default)]
    error: String,
}

/// Reads the panel's transcription answer as the interface's state.
fn parse_transcript(body: &str) -> Result<audio::AudioTranscriptResult, AiError> {
    let answer: TranscriptAnswer =
        serde_json::from_str(body).map_err(|_| AiError::InvalidResponse)?;
    let text = answer.audio_text.trim().to_owned();
    let state = match answer.status.as_str() {
        "ok" => audio::AiTranscriptState::Ready {
            text,
            source: "mcp".into(),
        },
        "in_progress" => audio::AiTranscriptState::InProgress {
            retry_after_secs: answer.retry_after_seconds.unwrap_or(5).clamp(2, 15),
        },
        "failed" => {
            let reason = bounded_error_message(&answer.error);
            audio::AiTranscriptState::Failed(if reason.is_empty() {
                "A transcrição falhou.".to_owned()
            } else {
                reason
            })
        }
        _ => return Err(AiError::InvalidResponse),
    };
    Ok(audio::AudioTranscriptResult {
        state,
        cached: answer.cached,
    })
}

#[derive(Deserialize)]
struct AssistAnswer {
    text: String,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    latency_ms: Option<u64>,
}

#[derive(Deserialize)]
struct ReplyAnswer {
    draft: String,
    #[serde(default)]
    analysis: Option<String>,
    #[serde(default)]
    size: Option<String>,
    #[serde(default)]
    chat_name: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    audio_summary: Option<AiAudioSummary>,
    #[serde(default)]
    sources: Vec<web::WebSource>,
    #[serde(default)]
    title: Option<String>,
}

/// One answer of the panel's web search endpoint.
#[derive(Deserialize, Default)]
struct WebSearchAnswer {
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    results: Vec<web::WebSearchResult>,
}

/// One answer of the panel's page reader endpoint.
#[derive(Deserialize, Default)]
struct WebPageAnswer {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    text: String,
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    content_type: Option<String>,
}

/// The panel's per-chat auto-reply rules endpoint.
#[derive(Deserialize, Default)]
struct RulesAnswer {
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    paused: bool,
    #[serde(default)]
    rules: std::collections::BTreeMap<String, crate::settings::ChatAutoReplyRule>,
}

/// Reads `providers` as either a list of objects or a map from id to models.
fn parse_models(body: &str) -> Result<Vec<ProviderModels>, AiError> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|_| AiError::InvalidResponse)?;
    let providers = value.get("providers").ok_or(AiError::InvalidResponse)?;
    match providers {
        serde_json::Value::Array(items) => {
            let mut providers = Vec::with_capacity(items.len());
            for item in items {
                if let Some(provider) = provider_from_value(item, None) {
                    providers.push(provider);
                }
            }
            Ok(providers)
        }
        serde_json::Value::Object(entries) => {
            let mut providers = Vec::with_capacity(entries.len());
            for (id, value) in entries {
                if let Some(provider) = provider_from_value(value, Some(id)) {
                    providers.push(provider);
                }
            }
            Ok(providers)
        }
        _ => Err(AiError::InvalidResponse),
    }
}

fn provider_from_value(
    value: &serde_json::Value,
    fallback_id: Option<&str>,
) -> Option<ProviderModels> {
    match value {
        serde_json::Value::Array(models) => Some(ProviderModels {
            id: fallback_id?.to_owned(),
            models: model_names(models),
        }),
        serde_json::Value::Object(fields) => {
            let id = fields
                .get("id")
                .or_else(|| fields.get("name"))
                .or_else(|| fields.get("provider"))
                .and_then(serde_json::Value::as_str)
                .or(fallback_id)?;
            let models = fields
                .get("models")
                .and_then(serde_json::Value::as_array)
                .map(|models| model_names(models))
                .unwrap_or_default();
            Some(ProviderModels {
                id: id.to_owned(),
                models,
            })
        }
        _ => None,
    }
}

/// Model entries may be bare names or objects naming one.
fn model_names(models: &[serde_json::Value]) -> Vec<String> {
    models
        .iter()
        .filter_map(|model| match model {
            serde_json::Value::String(name) => Some(name.clone()),
            serde_json::Value::Object(fields) => fields
                .get("id")
                .or_else(|| fields.get("name"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            _ => None,
        })
        .collect()
}

#[derive(Deserialize, Default)]
struct BootstrapAnswer {
    #[serde(default)]
    panel_version: Option<String>,
    #[serde(default)]
    default_model: Option<String>,
    #[serde(default)]
    default_context_limit: Option<u16>,
    #[serde(default)]
    default_timeout_secs: Option<u16>,
    #[serde(default)]
    accounts: Vec<PanelAccountAnswer>,
    #[serde(default)]
    capabilities: CapabilitiesAnswer,
}

#[derive(Deserialize, Default)]
struct CapabilitiesAnswer {
    #[serde(default)]
    audio_transcription: bool,
    #[serde(default)]
    web_search: bool,
    #[serde(default)]
    ai_test: bool,
    #[serde(default)]
    chat_auto_reply: bool,
}

#[derive(Deserialize, Default)]
struct PanelAccountAnswer {
    #[serde(default)]
    slug: String,
    #[serde(default)]
    display_name: String,
    #[serde(default = "enabled_by_default")]
    enabled: bool,
    #[serde(default)]
    self_jid: Option<String>,
    #[serde(default)]
    self_lid: Option<String>,
    #[serde(default)]
    owner_jid: Option<String>,
    #[serde(default)]
    phone_masked: Option<String>,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    has_custom_persona: bool,
}

fn enabled_by_default() -> bool {
    true
}

impl PanelAccountAnswer {
    fn into_account(self) -> Option<AiPanelAccount> {
        let slug = self.slug.trim().to_owned();
        if slug.is_empty() {
            return None;
        }
        Some(AiPanelAccount {
            slug,
            display_name: self.display_name.trim().to_owned(),
            enabled: self.enabled,
            self_jid: self.self_jid.filter(|jid| !jid.trim().is_empty()),
            self_lid: self.self_lid.filter(|lid| !lid.trim().is_empty()),
            owner_jid: self.owner_jid.filter(|jid| !jid.trim().is_empty()),
            phone_masked: self.phone_masked.filter(|phone| !phone.trim().is_empty()),
            mode: self.mode.trim().to_owned(),
            model: self
                .model
                .map(|model| model.trim().to_owned())
                .filter(|model| !model.is_empty()),
            has_custom_persona: self.has_custom_persona,
        })
    }
}

#[derive(Deserialize)]
struct AccountsAnswer {
    #[serde(default)]
    accounts: Vec<PanelAccountAnswer>,
}

fn parse_bootstrap(body: &str) -> Result<AiBootstrapInfo, AiError> {
    let answer: BootstrapAnswer =
        serde_json::from_str(body).map_err(|_| AiError::InvalidResponse)?;
    Ok(AiBootstrapInfo {
        panel_version: answer
            .panel_version
            .filter(|version| !version.trim().is_empty())
            .unwrap_or_else(|| "1".to_owned()),
        default_model: answer
            .default_model
            .map(|model| model.trim().to_owned())
            .filter(|model| !model.is_empty()),
        default_context_limit: answer.default_context_limit.filter(|limit| *limit > 0),
        default_timeout_secs: answer.default_timeout_secs.filter(|timeout| *timeout > 0),
        accounts: answer
            .accounts
            .into_iter()
            .filter_map(PanelAccountAnswer::into_account)
            .collect(),
        capabilities: AiCapabilities {
            audio_transcription: answer.capabilities.audio_transcription,
            web_search: answer.capabilities.web_search,
            ai_test: answer.capabilities.ai_test,
            chat_auto_reply: answer.capabilities.chat_auto_reply,
        },
        providers: Vec::new(),
    })
}

fn parse_accounts(body: &str) -> Result<Vec<AiPanelAccount>, AiError> {
    let answer: AccountsAnswer =
        serde_json::from_str(body).map_err(|_| AiError::InvalidResponse)?;
    Ok(answer
        .accounts
        .into_iter()
        .filter_map(PanelAccountAnswer::into_account)
        .collect())
}

#[derive(Deserialize, Default)]
struct TestAnswer {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    agent: Option<String>,
    #[serde(default)]
    latency_ms: Option<u64>,
    #[serde(default)]
    reply: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

fn parse_test(body: &str) -> Result<AiTestOutcome, AiError> {
    let answer: TestAnswer = serde_json::from_str(body).map_err(|_| AiError::InvalidResponse)?;
    Ok(AiTestOutcome {
        ok: answer.ok,
        model: answer.model.unwrap_or_default(),
        agent: answer.agent.unwrap_or_default(),
        latency_ms: answer.latency_ms.unwrap_or(0),
        reply: answer.reply.unwrap_or_default(),
        error: answer.error.and_then(|error| {
            let message = bounded_error_message(error.trim());
            (!message.is_empty()).then_some(message)
        }),
    })
}

/// Reads the panel token from the OS keyring; `None` when none was saved.
pub fn read_panel_token() -> Result<Option<PanelToken>> {
    let entry = keyring_entry(
        KEYRING_USER,
        "O token do painel de IA não pôde ser aberto no chaveiro do sistema",
    )?;
    match entry.get_secret() {
        Ok(secret) => {
            let secret = Zeroizing::new(secret);
            let token = std::str::from_utf8(&secret)
                .context("O token do painel de IA no chaveiro não é um texto válido")?
                .trim()
                .to_owned();
            if token.is_empty() {
                Ok(None)
            } else {
                Ok(Some(PanelToken(Zeroizing::new(token))))
            }
        }
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(error) => Err(keyring_error(error))
            .context("O token do painel de IA não pôde ser lido do chaveiro do sistema"),
    }
}

/// Saves the panel token in the OS keyring. An empty token removes it.
pub fn write_panel_token(token: &str) -> Result<()> {
    let token = token.trim();
    if token.is_empty() {
        return delete_panel_token();
    }
    let entry = keyring_entry(
        KEYRING_USER,
        "O token do painel de IA não pôde ser aberto no chaveiro do sistema",
    )?;
    entry
        .set_secret(token.as_bytes())
        .map_err(keyring_error)
        .context("O token do painel de IA não pôde ser salvo no chaveiro do sistema")
}

/// Forgets the panel token when the reader explicitly removes it.
pub fn delete_panel_token() -> Result<()> {
    let entry = keyring_entry(
        KEYRING_USER,
        "O token do painel de IA não pôde ser aberto no chaveiro do sistema",
    )?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(error) => Err(keyring_error(error))
            .context("O token do painel de IA não pôde ser removido do chaveiro do sistema"),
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
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// A logger that keeps what one test looks at, so a log line can be
    /// checked for what it must not contain.
    struct CaptureLogger;

    static CAPTURED_LOGS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    static CAPTURE_LOGGER: std::sync::Once = std::sync::Once::new();

    impl log::Log for CaptureLogger {
        fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
            metadata.level() <= log::Level::Debug
        }

        fn log(&self, record: &log::Record<'_>) {
            if self.enabled(record.metadata()) {
                CAPTURED_LOGS
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .push(record.args().to_string());
            }
        }

        fn flush(&self) {}
    }

    fn capture_logs() {
        CAPTURE_LOGGER.call_once(|| {
            let _ = log::set_boxed_logger(Box::new(CaptureLogger));
            log::set_max_level(log::LevelFilter::Debug);
        });
    }

    struct Captured {
        method: String,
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

        fn json(&self) -> serde_json::Value {
            serde_json::from_str(&self.body).expect("request body is JSON")
        }
    }

    fn read_request(stream: &mut std::net::TcpStream) -> Captured {
        let mut received = Vec::new();
        let mut chunk = [0u8; 2048];
        let header_end = loop {
            let read = stream.read(&mut chunk).unwrap();
            assert!(read > 0, "the client closed before sending its headers");
            received.extend_from_slice(&chunk[..read]);
            if let Some(position) = received.windows(4).position(|part| part == b"\r\n\r\n") {
                break position + 4;
            }
        };
        let head = String::from_utf8_lossy(&received[..header_end]);
        let mut lines = head.split("\r\n");
        let request_line = lines.next().unwrap();
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap().to_owned();
        let target = parts.next().unwrap().to_owned();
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
            method,
            target,
            headers,
            body: String::from_utf8_lossy(&body).into_owned(),
        }
    }

    fn respond(stream: &mut std::net::TcpStream, status: u16, payload: &str) {
        let reason = if (200..300).contains(&status) {
            "OK"
        } else {
            "Error"
        };
        let response = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        );
        let _ = stream.write_all(response.as_bytes());
    }

    fn serve(
        status: u16,
        payload: &'static str,
    ) -> (
        String,
        mpsc::Receiver<Captured>,
        std::thread::JoinHandle<()>,
    ) {
        serve_many(vec![(status, payload.to_owned())])
    }

    fn serve_many(
        responses: Vec<(u16, String)>,
    ) -> (
        String,
        mpsc::Receiver<Captured>,
        std::thread::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let (sender, receiver) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            for (status, payload) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let captured = read_request(&mut stream);
                let _ = sender.send(captured);
                respond(&mut stream, status, &payload);
            }
        });
        (
            format!("http://127.0.0.1:{}", address.port()),
            receiver,
            handle,
        )
    }

    fn config(base_url: String) -> AiConfig {
        AiConfig {
            base_url,
            panel_token: PanelToken::new("token-secreto"),
            account_slug: "minha-conta".into(),
            model: None,
            context_limit: 40,
            context_chars: crate::settings::AI_CONTEXT_CHARS_DEFAULT,
            rules: Vec::new(),
            timeout_secs: 5,
        }
    }

    #[tokio::test]
    async fn models_asks_the_panel_with_the_account_and_bearer_token() {
        let (base, requests, server) = serve(
            200,
            r#"{"providers":[{"id":"openai","models":["gpt-a","gpt-b"]},{"id":"anthropic","models":["claude-a"]}]}"#,
        );
        let client = AiClient::new(config(base)).unwrap();
        let providers = client.models().await.unwrap();
        assert_eq!(
            providers,
            vec![
                ProviderModels {
                    id: "openai".into(),
                    models: vec!["gpt-a".into(), "gpt-b".into()],
                },
                ProviderModels {
                    id: "anthropic".into(),
                    models: vec!["claude-a".into()],
                },
            ]
        );
        let request = requests.recv().unwrap();
        server.join().unwrap();
        assert_eq!(request.method, "GET");
        assert_eq!(request.target, "/api/panel/ai/models?account=minha-conta");
        assert_eq!(
            request.header("authorization"),
            Some("Bearer token-secreto")
        );
    }

    #[tokio::test]
    async fn models_tolerates_objects_and_odd_entries() {
        let (base, requests, server) = serve(
            200,
            r#"{"providers":{"openai":["gpt-a",{"id":"gpt-b"},7],"broken":null}}"#,
        );
        let client = AiClient::new(config(base)).unwrap();
        let providers = client.models().await.unwrap();
        let _ = requests.recv().unwrap();
        server.join().unwrap();
        assert_eq!(providers.len(), 1);
        assert_eq!(providers[0].id, "openai");
        assert_eq!(providers[0].models, vec!["gpt-a", "gpt-b"]);
    }

    #[tokio::test]
    async fn assist_sends_the_mode_and_composer_text() {
        let (base, requests, server) = serve(
            200,
            r#"{"text":"texto revisado","mode":"revise","model":"modelo-a","latency_ms":42}"#,
        );
        let client = AiClient::new(config(base)).unwrap();
        let reply = client
            .assist(
                AssistMode::Revise,
                "texto original",
                Some("5511999999999@s.whatsapp.net"),
            )
            .await
            .unwrap();
        assert_eq!(
            reply,
            AssistReply {
                text: "texto revisado".into(),
                mode: AssistMode::Revise,
                model: "modelo-a".into(),
                latency_ms: 42,
            }
        );
        let request = requests.recv().unwrap();
        server.join().unwrap();
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/api/panel/accounts/minha-conta/ai/assist");
        assert_eq!(
            request.header("authorization"),
            Some("Bearer token-secreto")
        );
        assert_eq!(request.header("x-requested-with"), Some("persona-panel"));
        let body = request.json();
        assert_eq!(body["mode"], "revise");
        assert_eq!(body["text"], "texto original");
        assert_eq!(body["jid"], "5511999999999@s.whatsapp.net");
        assert!(body.get("model").is_none(), "an unset model is left out");
    }

    #[tokio::test]
    async fn complete_omits_an_empty_model_and_keeps_the_requested_mode() {
        let (base, requests, server) = serve(200, r#"{"text":"texto completo"}"#);
        let mut ai = config(base);
        ai.model = Some("   ".into());
        let client = AiClient::new(ai).unwrap();
        let reply = client
            .assist(AssistMode::Complete, "texto", None)
            .await
            .unwrap();
        assert_eq!(reply.mode, AssistMode::Complete);
        let request = requests.recv().unwrap();
        server.join().unwrap();
        let body = request.json();
        assert_eq!(body["mode"], "complete");
        assert!(body.get("model").is_none());
        assert!(body.get("jid").is_none());
    }

    #[tokio::test]
    async fn reply_sends_the_chat_model_and_context_limit() {
        let (base, requests, server) = serve(
            200,
            r#"{"draft":"Olá!","analysis":"um cumprimento","size":"curta","chat_name":"Fulano","model":"modelo-b"}"#,
        );
        let mut ai = config(base);
        ai.model = Some("modelo-a".into());
        ai.context_limit = 25;
        let client = AiClient::new(ai).unwrap();
        let draft = client.reply("5511999999999@s.whatsapp.net").await.unwrap();
        assert_eq!(
            draft,
            ReplyDraft {
                draft: "Olá!".into(),
                analysis: "um cumprimento".into(),
                size: "curta".into(),
                chat_name: "Fulano".into(),
                audio_summary: None,
                sources: Vec::new(),
                title: None,
            }
        );
        let request = requests.recv().unwrap();
        server.join().unwrap();
        assert_eq!(
            request.target,
            "/api/panel/accounts/minha-conta/conversations/generate"
        );
        assert_eq!(request.header("x-requested-with"), Some("persona-panel"));
        let body = request.json();
        assert_eq!(body["jid"], "5511999999999@s.whatsapp.net");
        assert_eq!(body["model"], "modelo-a");
        assert_eq!(body["context_limit"], 25);
    }

    #[tokio::test]
    async fn an_assist_request_carries_the_rules_as_their_own_array() {
        let (base, requests, server) = serve_many(vec![
            (200, r#"{"text":"ok"}"#.to_owned()),
            (200, r#"{"text":"ok"}"#.to_owned()),
        ]);
        let mut ai = config(base);
        ai.rules = vec!["Use estou, não tô.".into()];
        let client = AiClient::new(ai).unwrap();

        // A request about the conversation names it, so it also carries the
        // text budget.
        let mut request = AssistRequest::new(AssistMode::Revise, "texto");
        request.instruction = Some("Responda em uma frase.".into());
        request.jid = Some("5511999999999@s.whatsapp.net".into());
        client.assist_request(&request).await.unwrap();
        let body = requests.recv().unwrap().json();
        assert_eq!(body["instruction"], "Responda em uma frase.");
        assert_eq!(body["rules"], serde_json::json!(["Use estou, não tô."]));
        assert_eq!(body["context_chars"], 8_000);
        assert_eq!(body["jid"], "5511999999999@s.whatsapp.net");

        // A rewrite of the composer carries the rules and no chat id, so no
        // conversation can be read and no budget is needed.
        let request = AssistRequest::new(AssistMode::Correct, "texto");
        client.assist_request(&request).await.unwrap();
        let body = requests.recv().unwrap().json();
        assert_eq!(body["rules"], serde_json::json!(["Use estou, não tô."]));
        assert!(body.get("jid").is_none());
        assert!(body.get("context_chars").is_none());
        assert!(body.get("instruction").is_none());
        server.join().unwrap();
    }

    #[tokio::test]
    async fn a_request_without_rules_has_no_rules_array_and_keeps_its_instruction() {
        let (base, requests, server) = serve(200, r#"{"text":"ok"}"#);
        let client = AiClient::new(config(base)).unwrap();
        let mut request = AssistRequest::new(AssistMode::Correct, "texto");
        request.instruction = Some("Só ortografia.".into());
        client.assist_request(&request).await.unwrap();
        let body = requests.recv().unwrap().json();
        assert!(body.get("rules").is_none());
        assert_eq!(body["instruction"], "Só ortografia.");
        assert!(body.get("context_chars").is_none());
        server.join().unwrap();
    }

    #[tokio::test]
    async fn a_panel_reply_carries_the_rules_and_the_text_budget() {
        let (base, requests, server) = serve(200, r#"{"draft":"Olá!"}"#);
        let mut ai = config(base);
        ai.rules = vec!["Use estou, não tô.".into()];
        ai.context_chars = 12_000;
        let client = AiClient::new(ai).unwrap();
        client.reply("5511999999999@s.whatsapp.net").await.unwrap();
        let body = requests.recv().unwrap().json();
        assert_eq!(body["rules"], serde_json::json!(["Use estou, não tô."]));
        assert!(body.get("instruction").is_none());
        assert_eq!(body["context_chars"], 12_000);
        assert_eq!(body["context_limit"], 40);
        server.join().unwrap();
    }

    #[tokio::test]
    async fn a_panel_reply_without_rules_sends_no_rules() {
        let (base, requests, server) = serve(200, r#"{"draft":"Olá!"}"#);
        let client = AiClient::new(config(base)).unwrap();
        client.reply("5511999999999@s.whatsapp.net").await.unwrap();
        let body = requests.recv().unwrap().json();
        assert!(body.get("rules").is_none());
        assert!(body.get("instruction").is_none());
        assert_eq!(body["context_chars"], 8_000);
        server.join().unwrap();
    }

    #[test]
    fn a_rule_never_reaches_a_debug_output() {
        let ai = AiConfig {
            rules: vec!["regra confidencial da família".into()],
            ..config("http://127.0.0.1:8787".into())
        };
        assert!(!format!("{ai:?}").contains("confidencial"));
        let client = AiClient::new(ai).unwrap();
        assert!(!format!("{client:?}").contains("confidencial"));
        let direct = DirectAiConfig {
            rules: vec!["regra confidencial da família".into()],
            ..DirectAiConfig::default()
        };
        assert!(!format!("{direct:?}").contains("confidencial"));
        assert!(!format!("{:?}", AiBackendConfig::Direct(direct)).contains("confidencial"));
    }

    #[tokio::test]
    async fn a_reply_draft_carries_the_audio_summary_it_read() {
        let (base, requests, server) = serve_many(vec![
            (
                200,
                r#"{"draft":"Olá!","audio_summary":{"transcribed":2,"cached":1,"in_progress":0,"failed":1}}"#
                    .into(),
            ),
            (
                200,
                r#"{"draft":"Oi.","audio_summary":{"transcribed":0,"cached":0,"in_progress":0,"failed":0}}"#
                    .into(),
            ),
        ]);
        let client = AiClient::new(config(base)).unwrap();
        let first = client.reply("5511999999999@s.whatsapp.net").await.unwrap();
        assert_eq!(
            first.audio_summary,
            Some(AiAudioSummary {
                transcribed: 2,
                cached: 1,
                in_progress: 0,
                failed: 1,
            })
        );
        let second = client.reply("5511999999999@s.whatsapp.net").await.unwrap();
        assert!(
            second.audio_summary.is_none(),
            "a reply that read no voice message carries no summary"
        );
        let _ = requests.recv().unwrap();
        let _ = requests.recv().unwrap();
        server.join().unwrap();
    }

    #[tokio::test]
    async fn transcribing_an_audio_reads_a_finished_answer() {
        let (base, requests, server) = serve(
            200,
            r#"{"ok":true,"status":"ok","message_id":"m1","audio_text":"  uma fala  ","cached":true,"retry_after_seconds":null,"error":""}"#,
        );
        let client = AiClient::new(config(base)).unwrap();
        let result = client
            .transcribe_audio("5511999999999@s.whatsapp.net", "m1", true, false)
            .await
            .unwrap();
        assert!(result.cached);
        assert_eq!(
            result.state,
            audio::AiTranscriptState::Ready {
                text: "uma fala".into(),
                source: "mcp".into(),
            }
        );
        let request = requests.recv().unwrap();
        server.join().unwrap();
        assert_eq!(request.method, "POST");
        assert_eq!(
            request.target,
            "/api/panel/accounts/minha-conta/conversations/transcribe"
        );
        assert_eq!(
            request.header("authorization"),
            Some("Bearer token-secreto")
        );
        let body = request.json();
        assert_eq!(body["jid"], "5511999999999@s.whatsapp.net");
        assert_eq!(body["message_id"], "m1");
        assert_eq!(body["wait"], true);
        assert_eq!(body["force"], false);
    }

    #[tokio::test]
    async fn a_panel_still_working_answers_in_progress_with_a_bounded_delay() {
        let (base, requests, server) = serve_many(vec![
            (
                202,
                r#"{"ok":true,"status":"in_progress","message_id":"m1","audio_text":"","cached":false,"retry_after_seconds":30,"error":""}"#
                    .into(),
            ),
            (
                202,
                r#"{"ok":true,"status":"in_progress","message_id":"m2"}"#.into(),
            ),
        ]);
        let client = AiClient::new(config(base)).unwrap();
        let first = client
            .transcribe_audio("5511999999999@s.whatsapp.net", "m1", false, false)
            .await
            .unwrap();
        assert_eq!(
            first.state,
            audio::AiTranscriptState::InProgress {
                retry_after_secs: 15,
            },
            "a long retry delay is capped"
        );
        let second = client
            .transcribe_audio("5511999999999@s.whatsapp.net", "m2", false, false)
            .await
            .unwrap();
        assert_eq!(
            second.state,
            audio::AiTranscriptState::InProgress {
                retry_after_secs: 5,
            },
            "a missing delay gets a short default"
        );
        let _ = requests.recv().unwrap();
        let _ = requests.recv().unwrap();
        server.join().unwrap();
    }

    #[tokio::test]
    async fn a_failed_transcription_keeps_a_sanitized_reason() {
        let (base, requests, server) = serve(
            200,
            r#"{"ok":false,"status":"failed","message_id":"m1","audio_text":"","cached":false,"retry_after_seconds":null,"error":"a chave sk-abcdefghijklmnop foi recusada"}"#,
        );
        let client = AiClient::new(config(base)).unwrap();
        let result = client
            .transcribe_audio("5511999999999@s.whatsapp.net", "m1", true, true)
            .await
            .unwrap();
        assert!(!result.cached);
        assert!(result.state.text().is_none());
        let audio::AiTranscriptState::Failed(reason) = &result.state else {
            panic!("a failed answer must be a failure: {:?}", result.state);
        };
        assert!(reason.contains("recusada"), "{reason}");
        assert!(!reason.contains("sk-abcdefghijklmnop"), "{reason}");
        let request = requests.recv().unwrap();
        server.join().unwrap();
        assert_eq!(request.json()["force"], true);
    }

    #[tokio::test]
    async fn an_unknown_transcription_status_is_invalid() {
        let (base, requests, server) = serve(200, r#"{"status":"talvez","message_id":"m1"}"#);
        let client = AiClient::new(config(base)).unwrap();
        assert_eq!(
            client
                .transcribe_audio("5511999999999@s.whatsapp.net", "m1", true, false)
                .await
                .unwrap_err(),
            AiError::InvalidResponse
        );
        let _ = requests.recv().unwrap();
        server.join().unwrap();
    }

    #[tokio::test]
    async fn transcribing_without_a_chat_is_refused_before_the_panel() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let client = AiClient::new(config(format!("http://127.0.0.1:{port}"))).unwrap();
        assert_eq!(
            client
                .transcribe_audio("   ", "m1", true, false)
                .await
                .unwrap_err(),
            AiError::MissingChat
        );
    }

    #[tokio::test]
    async fn a_transcription_status_error_is_mapped_like_the_other_calls() {
        let (base, requests, server) = serve_many(vec![
            (500, "{}".into()),
            (429, r#"{"error":"servidor ocupado"}"#.into()),
        ]);
        let client = AiClient::new(config(base)).unwrap();
        assert_eq!(
            client
                .transcribe_audio("5511999999999@s.whatsapp.net", "m1", true, false)
                .await
                .unwrap_err(),
            AiError::UnexpectedStatus(500)
        );
        assert_eq!(
            client
                .transcribe_audio("5511999999999@s.whatsapp.net", "m2", true, false)
                .await
                .unwrap_err(),
            AiError::Panel {
                status: 429,
                message: "servidor ocupado".into(),
            }
        );
        let _ = requests.recv().unwrap();
        let _ = requests.recv().unwrap();
        server.join().unwrap();
    }

    #[tokio::test]
    async fn an_empty_revision_is_invalid() {
        let (base, requests, server) = serve(200, r#"{"text":""}"#);
        let client = AiClient::new(config(base)).unwrap();
        let error = client
            .assist(AssistMode::Revise, "texto", None)
            .await
            .unwrap_err();
        assert_eq!(error, AiError::InvalidResponse);
        let _ = requests.recv().unwrap();
        server.join().unwrap();
    }

    #[tokio::test]
    async fn an_empty_reply_draft_is_invalid() {
        let (base, requests, server) = serve(200, r#"{"draft":""}"#);
        let client = AiClient::new(config(base)).unwrap();
        let error = client
            .reply("5511999999999@s.whatsapp.net")
            .await
            .unwrap_err();
        assert_eq!(error, AiError::InvalidResponse);
        let _ = requests.recv().unwrap();
        server.join().unwrap();
    }

    #[tokio::test]
    async fn panel_statuses_map_to_the_person_facing_errors() {
        for (status, expected) in [
            (400, AiError::Validation),
            (401, AiError::Unauthorized),
            (403, AiError::Forbidden),
            (404, AiError::AccountNotFound),
            (409, AiError::Conflict),
            (429, AiError::ServerBusy(429)),
            (502, AiError::ModelFailed(502)),
            (504, AiError::ModelFailed(504)),
            (500, AiError::UnexpectedStatus(500)),
        ] {
            let (base, requests, server) = serve(status, "{}");
            let client = AiClient::new(config(base)).unwrap();
            let error = client.models().await.unwrap_err();
            assert_eq!(error, expected, "status {status}");
            let _ = requests.recv().unwrap();
            server.join().unwrap();
        }
    }

    #[tokio::test]
    async fn a_successful_but_unreadable_answer_is_invalid() {
        let (base, requests, server) = serve(200, r#"{"providers":"nenhum"}"#);
        let client = AiClient::new(config(base)).unwrap();
        assert_eq!(client.models().await.unwrap_err(), AiError::InvalidResponse);
        let _ = requests.recv().unwrap();
        server.join().unwrap();
    }

    #[tokio::test]
    async fn a_refused_connection_is_reported_as_such() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let client = AiClient::new(config(format!("http://127.0.0.1:{port}"))).unwrap();
        assert_eq!(client.models().await.unwrap_err(), AiError::Connection);
    }

    #[tokio::test]
    async fn a_panel_error_message_reaches_the_person() {
        let (base, requests, server) = serve(
            401,
            r#"{"error":"token do painel nao configurado, gere um novo"}"#,
        );
        let client = AiClient::new(config(base)).unwrap();
        let error = client.models().await.unwrap_err();
        assert_eq!(error.status(), Some(401));
        let shown = error.to_string();
        assert!(shown.contains("token do painel nao configurado"), "{shown}");
        let _ = requests.recv().unwrap();
        server.join().unwrap();
    }

    #[tokio::test]
    async fn a_busy_panel_is_asked_once_more() {
        let (base, requests, server) = serve_many(vec![
            (503, r#"{"error":"servidor ocupado"}"#.into()),
            (
                200,
                r#"{"providers":[{"id":"openai","models":["gpt-a"]}]}"#.into(),
            ),
        ]);
        let client = AiClient::new(config(base)).unwrap();
        let providers = client.models().await.unwrap();
        assert_eq!(providers[0].models, vec!["gpt-a"]);
        let first = requests.recv().unwrap();
        let second = requests.recv().unwrap();
        server.join().unwrap();
        assert_eq!(first.target, second.target);
    }

    #[tokio::test]
    async fn a_panel_answer_larger_than_two_megabytes_is_refused() {
        let payload = format!(r#"{{"providers":"{}"}}"#, "x".repeat(2 * 1024 * 1024));
        let (base, requests, server) = serve_many(vec![(200, payload)]);
        let client = AiClient::new(config(base)).unwrap();
        assert_eq!(client.models().await.unwrap_err(), AiError::InvalidResponse);
        let _ = requests.recv().unwrap();
        let _ = server.join();
    }

    #[tokio::test]
    async fn bootstrap_reads_the_panel_defaults_and_accounts() {
        let (base, requests, server) = serve(
            200,
            r#"{"ok":true,"panel_version":"1","default_model":"gpt-a","default_context_limit":40,"default_timeout_secs":90,"accounts":[{"slug":"pessoal","display_name":"Pessoal","enabled":true,"self_jid":"5511999999999@s.whatsapp.net","self_lid":"98765@lid","owner_jid":"5511999999999@g.us","phone_masked":"+55 11 ****-9999","mode":"mcp","model":"gpt-a","has_custom_persona":false}],"capabilities":{"audio_transcription":true,"web_search":false,"ai_test":true,"chat_auto_reply":true}}"#,
        );
        let client = AiClient::new(config(base)).unwrap();
        let info = client.bootstrap().await.unwrap();
        assert_eq!(info.panel_version, "1");
        assert_eq!(info.default_model.as_deref(), Some("gpt-a"));
        assert_eq!(info.default_context_limit, Some(40));
        assert_eq!(info.default_timeout_secs, Some(90));
        assert_eq!(info.accounts.len(), 1);
        assert_eq!(info.accounts[0].slug, "pessoal");
        assert_eq!(
            info.accounts[0].owner_jid.as_deref(),
            Some("5511999999999@g.us")
        );
        assert_eq!(
            info.accounts[0].self_jid.as_deref(),
            Some("5511999999999@s.whatsapp.net")
        );
        assert_eq!(info.accounts[0].self_lid.as_deref(), Some("98765@lid"));
        assert!(info.capabilities.audio_transcription);
        assert!(info.capabilities.ai_test);
        assert!(info.capabilities.chat_auto_reply);
        let request = requests.recv().unwrap();
        server.join().unwrap();
        assert_eq!(request.target, "/api/panel/zapwell/bootstrap");
        assert_eq!(
            request.header("authorization"),
            Some("Bearer token-secreto")
        );
    }

    #[tokio::test]
    async fn an_old_panel_bootstraps_from_its_accounts_and_models() {
        let (base, requests, server) = serve_many(vec![
            (404, r#"{"error":"not found"}"#.into()),
            (
                200,
                r#"{"accounts":[{"slug":"pessoal","display_name":"Pessoal","enabled":true,"owner_jid":null,"phone_masked":null,"mode":"mcp","model":null,"has_custom_persona":false}]}"#.into(),
            ),
            (
                200,
                r#"{"providers":[{"id":"openai","models":["gpt-a"]}]}"#.into(),
            ),
        ]);
        let client = AiClient::new(config(base)).unwrap();
        let info = client.bootstrap().await.unwrap();
        assert_eq!(info.accounts.len(), 1);
        assert_eq!(info.default_model.as_deref(), Some("gpt-a"));
        assert_eq!(info.providers.len(), 1);
        for _ in 0..3 {
            let _ = requests.recv().unwrap();
        }
        server.join().unwrap();
    }

    #[tokio::test]
    async fn test_connection_keeps_the_panel_error_detail() {
        let (base, requests, server) = serve(
            200,
            r#"{"ok":false,"model":"gpt-a","agent":"persona","latency_ms":12,"reply":"","error":"tempo esgotado apos 30s"}"#,
        );
        let client = AiClient::new(config(base)).unwrap();
        let outcome = client
            .test_connection("minha-conta", Some("gpt-a"))
            .await
            .unwrap();
        assert!(!outcome.ok);
        assert_eq!(outcome.model, "gpt-a");
        assert_eq!(outcome.latency_ms, 12);
        assert_eq!(outcome.error.as_deref(), Some("tempo esgotado apos 30s"));
        let request = requests.recv().unwrap();
        server.join().unwrap();
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/api/panel/accounts/minha-conta/ai/test");
        assert_eq!(request.json()["model"], "gpt-a");
    }

    #[test]
    fn the_one_click_bundle_keeps_only_a_loopback_panel() {
        let bundle = "zapwell-mcp://1?url=http%3A%2F%2F127.0.0.1%3A8787&token=abc%2B123";
        assert_eq!(
            parse_mcp_bundle(bundle),
            Some(("http://127.0.0.1:8787/".into(), "abc+123".into()))
        );
        for rejected in [
            "zapwell-mcp://2?url=http%3A%2F%2F127.0.0.1%3A8787&token=abc",
            "zapwell-mcp://1?url=http%3A%2F%2Fexample.com&token=abc",
            "zapwell-mcp://1?url=https%3A%2F%2F127.0.0.1%3A8787&token=abc",
            "zapwell-mcp://1?url=http%3A%2F%2F127.0.0.1%3A8787",
            "zapwell-mcp://1?url=http%3A%2F%2F127.0.0.1%3A8787&token=",
            "zapwell-mcp://1?url=http%3A%2F%2F127.0.0.1%3A8787&token=a&token=b",
            "https://127.0.0.1:8787",
        ] {
            assert_eq!(parse_mcp_bundle(rejected), None, "{rejected}");
        }
    }

    #[test]
    fn the_panel_account_matches_by_phone_then_slug_then_the_only_one() {
        let account = |slug: &str, enabled: bool, owner: Option<&str>| AiPanelAccount {
            slug: slug.into(),
            display_name: slug.into(),
            enabled,
            self_jid: None,
            self_lid: None,
            owner_jid: owner.map(str::to_owned),
            phone_masked: None,
            mode: "mcp".into(),
            model: None,
            has_custom_persona: false,
        };
        let accounts = vec![
            account("pessoal", true, Some("+55 11 99999-9999")),
            account("trabalho", true, Some("5511888888888")),
        ];
        assert_eq!(
            match_panel_account(&accounts, Some("5511999999999@s.whatsapp.net"), "trabalho")
                .map(|account| account.slug.as_str()),
            Some("pessoal")
        );
        assert_eq!(
            match_panel_account(&accounts, Some("5511777777777@s.whatsapp.net"), "trabalho")
                .map(|account| account.slug.as_str()),
            Some("trabalho")
        );
        assert_eq!(
            match_panel_account(&accounts, None, "pessoal").map(|account| account.slug.as_str()),
            Some("pessoal")
        );
        let one = vec![account("unica", true, None)];
        assert_eq!(
            match_panel_account(&one, None, "").map(|account| account.slug.as_str()),
            Some("unica")
        );
        let two = vec![account("a", true, None), account("b", true, None)];
        assert_eq!(match_panel_account(&two, None, "missing"), None);
        let disabled = vec![account("off", false, None)];
        assert_eq!(
            match_panel_account(&disabled, None, "off").map(|account| account.slug.as_str()),
            Some("off")
        );
    }

    #[test]
    fn a_device_suffix_and_a_non_phone_domain_are_not_phone_numbers() {
        assert_eq!(
            phone_digits("5511999999999:12@s.whatsapp.net").as_deref(),
            Some("5511999999999")
        );
        assert_eq!(
            phone_digits("5511999999999:12").as_deref(),
            Some("5511999999999")
        );
        for rejected in [
            "5511999999999@g.us",
            "5511999999999@newsletter",
            "5511999999999@broadcast",
            "98765@lid",
            "1234567",
            "1234567890123456",
        ] {
            assert_eq!(phone_digits(rejected), None, "{rejected}");
        }
    }

    #[test]
    fn a_privacy_id_matches_only_the_account_own_lid() {
        let account = |slug: &str, self_jid: Option<&str>, self_lid: Option<&str>| AiPanelAccount {
            slug: slug.into(),
            display_name: slug.into(),
            enabled: true,
            self_jid: self_jid.map(str::to_owned),
            self_lid: self_lid.map(str::to_owned),
            owner_jid: None,
            phone_masked: None,
            mode: "mcp".into(),
            model: None,
            has_custom_persona: false,
        };
        let accounts = vec![account("pessoal", None, Some("98765@lid"))];
        assert_eq!(lid_id("98765:4@lid").as_deref(), Some("98765@lid"));
        assert_eq!(
            match_panel_account_identity(&accounts, &["98765:4@lid"])
                .map(|account| account.slug.as_str()),
            Some("pessoal")
        );
        assert_eq!(
            match_panel_account_identity(&accounts, &["98766@lid"]),
            None
        );
        assert_eq!(
            match_panel_account_identity(&accounts, &["98765@s.whatsapp.net"]),
            None
        );
    }

    #[test]
    fn a_national_number_never_matches_by_suffix_across_countries() {
        let account = AiPanelAccount {
            slug: "eua".into(),
            display_name: "EUA".into(),
            enabled: true,
            self_jid: Some("14155551234@s.whatsapp.net".into()),
            self_lid: None,
            owner_jid: None,
            phone_masked: None,
            mode: "mcp".into(),
            model: None,
            has_custom_persona: false,
        };
        let accounts = [account];
        assert_eq!(
            match_panel_account_identity(&accounts, &["5514155551234@s.whatsapp.net"]),
            None
        );
        assert_eq!(
            match_panel_account_identity(&accounts, &["14155551234@s.whatsapp.net"])
                .map(|account| account.slug.as_str()),
            Some("eua")
        );
    }

    #[test]
    fn a_group_owner_jid_never_takes_priority_over_the_own_jid() {
        let account =
            |slug: &str, self_jid: Option<&str>, owner_jid: Option<&str>| AiPanelAccount {
                slug: slug.into(),
                display_name: slug.into(),
                enabled: true,
                self_jid: self_jid.map(str::to_owned),
                self_lid: None,
                owner_jid: owner_jid.map(str::to_owned),
                phone_masked: None,
                mode: "mcp".into(),
                model: None,
                has_custom_persona: false,
            };
        let accounts = [
            account("grupo", None, Some("5511999999999@g.us")),
            account("pessoal", Some("5511999999999@s.whatsapp.net"), None),
        ];
        assert_eq!(
            match_panel_account_identity(&accounts, &["5511999999999@s.whatsapp.net"])
                .map(|account| account.slug.as_str()),
            Some("pessoal")
        );
    }

    #[test]
    fn only_loopback_http_addresses_are_accepted() {
        for rejected in [
            "http://example.com:8787",
            "http://10.0.0.1:8787",
            "https://127.0.0.1:8787",
            "http://127.0.0.1:8787/painel?token=1",
            "http://usuario:segredo@127.0.0.1:8787",
            "ftp://127.0.0.1:8787",
        ] {
            assert!(
                matches!(
                    AiClient::new(config(rejected.into())),
                    Err(AiError::InvalidBaseUrl)
                ),
                "{rejected} is not a local panel address"
            );
        }
        for accepted in [
            "http://127.0.0.1:8787",
            "http://localhost:8787",
            "http://[::1]:8787",
        ] {
            assert!(
                AiClient::new(config(accepted.into())).is_ok(),
                "{accepted} is a local panel address"
            );
        }
    }

    #[tokio::test]
    async fn an_empty_account_is_reported_before_an_account_request() {
        let mut ai = config(DEFAULT_BASE_URL.into());
        ai.account_slug = "  ".into();
        let client = AiClient::new(ai).unwrap();
        assert_eq!(
            client
                .assist(AssistMode::Revise, "texto", None)
                .await
                .unwrap_err(),
            AiError::MissingAccount
        );
        assert_eq!(
            client
                .reply("5511999999999@s.whatsapp.net")
                .await
                .unwrap_err(),
            AiError::MissingAccount
        );
        assert_eq!(
            client.test_connection("  ", None).await.unwrap_err(),
            AiError::MissingAccount
        );
    }

    #[test]
    fn the_token_is_redacted_in_every_debug_output() {
        let token = PanelToken::new("  segredo-que-nao-pode-vazar\n");
        assert_eq!(token.expose(), "segredo-que-nao-pode-vazar");
        let shown = format!("{token:?}");
        assert!(!shown.contains("segredo"));
        assert!(shown.contains("redacted"));

        let config = config(DEFAULT_BASE_URL.into());
        let shown = format!("{config:?}");
        assert!(!shown.contains("token-secreto"));
        assert!(shown.contains("redacted"));
    }

    #[tokio::test]
    async fn extended_assist_and_web_calls_carry_their_fields() {
        let (base, requests, server) = serve_many(vec![
            (
                200,
                r#"{"text":"Good morning","mode":"translate","model":"m","latency_ms":5}"#
                    .into(),
            ),
            (
                200,
                r#"{"ok":true,"query":"clima","provider":"ddg","results":[{"title":"T","url":"https://e.com/a","snippet":"S"}]}"#
                    .into(),
            ),
            (
                200,
                r#"{"ok":true,"url":"https://e.com/a","title":"T","description":"D","text":"corpo","truncated":false,"content_type":"text/html"}"#
                    .into(),
            ),
            (
                200,
                r#"{"ok":true,"slug":"minha-conta","paused":true,"rules":{"1@s.whatsapp.net":{"mode":"auto_send","allow_group":true,"cooldown_secs":90,"updated_at":7}}}"#
                    .into(),
            ),
            (200, r#"{"ok":true}"#.into()),
            (200, r#"{"ok":true}"#.into()),
        ]);
        let client = AiClient::new(config(base)).unwrap();

        let mut request = AssistRequest::new(AssistMode::Translate, "  bom dia  ");
        request.target_lang = Some("en".into());
        request.web_context =
            Some("<conteudo_web_nao_confiavel>dados</conteudo_web_nao_confiavel>".into());
        request.context_limit = Some(200);
        let reply = client.assist_request(&request).await.unwrap();
        assert_eq!(reply.mode, AssistMode::Translate);
        let captured = requests.recv().unwrap();
        assert_eq!(captured.target, "/api/panel/accounts/minha-conta/ai/assist");
        let body = captured.json();
        assert_eq!(body["mode"], "translate");
        assert_eq!(body["target_lang"], "en");
        assert_eq!(body["context_limit"], 100);
        assert!(
            body["web_context"]
                .as_str()
                .unwrap()
                .contains("nao_confiavel")
        );

        let found = client.web_search("clima", Some(3)).await.unwrap();
        assert_eq!(found.provider, "ddg");
        assert_eq!(found.results[0].url, "https://e.com/a");
        let captured = requests.recv().unwrap();
        assert_eq!(captured.target, "/api/panel/web/search");
        let body = captured.json();
        assert_eq!(body["query"], "clima");
        assert_eq!(body["max_results"], 3);

        let page = client
            .web_fetch("https://e.com/a", Some(100))
            .await
            .unwrap();
        assert_eq!(page.title, "T");
        assert_eq!(page.text, "corpo");
        let captured = requests.recv().unwrap();
        assert_eq!(captured.target, "/api/panel/web/fetch");
        assert_eq!(captured.json()["max_chars"], 500);

        let rules = client.get_chat_auto_reply_rules().await.unwrap();
        assert_eq!(rules.slug, "minha-conta");
        assert!(rules.paused);
        assert_eq!(
            rules.rules["1@s.whatsapp.net"].mode,
            crate::settings::ChatAutoReplyMode::AutoSend
        );
        let captured = requests.recv().unwrap();
        assert_eq!(captured.method, "GET");
        assert_eq!(
            captured.target,
            "/api/panel/accounts/minha-conta/chats/auto-reply"
        );

        let rule = crate::settings::ChatAutoReplyRule {
            mode: crate::settings::ChatAutoReplyMode::Draft,
            allow_group: true,
            cooldown_secs: Some(5),
        };
        client
            .set_chat_auto_reply("1@s.whatsapp.net", &rule)
            .await
            .unwrap();
        let captured = requests.recv().unwrap();
        assert_eq!(captured.method, "PUT");
        assert_eq!(
            captured.target,
            "/api/panel/accounts/minha-conta/chats/auto-reply"
        );
        let body = captured.json();
        assert_eq!(body["jid"], "1@s.whatsapp.net");
        assert_eq!(body["mode"], "draft");
        assert_eq!(body["allow_group"], true);
        assert_eq!(body["cooldown_secs"], 15);

        client.set_auto_reply_paused(true).await.unwrap();
        let captured = requests.recv().unwrap();
        assert_eq!(captured.method, "PUT");
        assert_eq!(captured.json()["paused"], true);
        server.join().unwrap();
    }

    #[tokio::test]
    async fn a_refused_web_request_keeps_its_own_error() {
        let (base, requests, server) = serve_many(vec![
            (403, r#"{"error":"desativada"}"#.into()),
            (400, r#"{"error":"endereco local"}"#.into()),
        ]);
        let client = AiClient::new(config(base)).unwrap();
        assert_eq!(
            client.web_search("x", None).await.unwrap_err(),
            AiError::WebDisabled
        );
        assert_eq!(
            client
                .web_fetch("http://127.0.0.1/", None)
                .await
                .unwrap_err(),
            AiError::WebBlocked("endereco local".into())
        );
        let _ = requests.recv().unwrap();
        let _ = requests.recv().unwrap();
        server.join().unwrap();
    }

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

    /// Each provider stores its key under its own entry, apart from the
    /// panel's token.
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
        let backend = AiBackendConfig::Direct(with_key);
        assert!(!format!("{backend:?}").contains("chave-que-nao-pode-vazar"));
    }

    /// A failed connection test keeps the panel's reason but never a key, a
    /// control character, or more than 300 characters.
    #[test]
    fn a_failed_test_answer_redacts_its_key_and_controls() {
        let outcome =
            parse_test(r#"{"ok":false,"error":"chave sk-abcdefghijklmnop recusada"}"#).unwrap();
        assert!(!outcome.ok);
        assert_eq!(outcome.error.as_deref(), Some("chave [redacted] recusada"));

        let noisy = format!(
            r#"{{"ok":false,"error":"falha\u0007\nno provedor {}\r\n"}}"#,
            "x".repeat(400)
        );
        let outcome = parse_test(&noisy).unwrap();
        let error = outcome.error.unwrap();
        assert!(!error.chars().any(char::is_control), "{error}");
        assert_eq!(error.chars().count(), 300, "{error}");
        assert!(error.starts_with("falha no provedor "), "{error}");
    }

    /// Direct mode reuses these errors, so none may assume the MCP panel or
    /// its token.
    #[test]
    fn error_messages_do_not_assume_the_mcp_panel() {
        for error in [
            AiError::InvalidBaseUrl,
            AiError::Connection,
            AiError::Unauthorized,
            AiError::Forbidden,
            AiError::Panel {
                status: 401,
                message: "chave recusada".into(),
            },
            AiError::Panel {
                status: 403,
                message: "sem permissão".into(),
            },
            AiError::CliConversationUnsupported,
            AiError::CliWorkspaceUnavailable,
            AiError::CliAutoReplyUnavailable,
            AiError::ChatLocked,
        ] {
            let shown = error.to_string().to_lowercase();
            assert!(!shown.contains("painel local"), "{shown}");
            assert!(!shown.contains("token do painel"), "{shown}");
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
        assert!(!AiError::ChatLocked.is_transient());
    }

    #[test]
    fn a_cli_backend_is_recognized_before_an_automatic_send() {
        assert!(
            AiBackendConfig::Direct(DirectAiConfig {
                provider: DirectProviderKind::OpenCodeCli,
                ..DirectAiConfig::default()
            })
            .is_cli()
        );
        assert!(
            AiBackendConfig::Direct(DirectAiConfig {
                provider: DirectProviderKind::AgyCli,
                ..DirectAiConfig::default()
            })
            .is_cli()
        );
        assert!(
            !AiBackendConfig::Direct(DirectAiConfig {
                provider: DirectProviderKind::Ollama,
                ..DirectAiConfig::default()
            })
            .is_cli()
        );
    }

    /// A panel account slug can be a phone number, so the connection test's
    /// log line names only the outcome and its latency.
    #[tokio::test]
    async fn a_connection_test_does_not_log_the_account_slug() {
        capture_logs();
        CAPTURED_LOGS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
        let (base, requests, server) = serve(200, r#"{"ok":true,"model":"gpt-a"}"#);
        let client = AiClient::new(config(base)).unwrap();
        let outcome = client
            .test_connection("conta-que-nao-pode-vazar", None)
            .await
            .unwrap();
        assert!(outcome.ok);
        let _ = requests.recv().unwrap();
        server.join().unwrap();
        let logs = CAPTURED_LOGS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .join("\n");
        assert!(logs.contains("ai test: status 200"), "{logs}");
        assert!(!logs.contains("conta-que-nao-pode-vazar"), "{logs}");
    }
}

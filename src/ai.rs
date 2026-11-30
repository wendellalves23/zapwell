//! Local persona-panel client for the personal AI assist.
//!
//! Every request goes to the panel running on this computer, never to a
//! provider directly. The archive stays out of it: the worker sends a chat id
//! for a reply draft and the composer text for a revision or completion.

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use keyring_core::api::CredentialStoreApi;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// The address the local panel listens on unless it was changed.
pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:8787";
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiConfig {
    pub base_url: String,
    pub panel_token: PanelToken,
    pub account_slug: String,
    pub model: Option<String>,
    pub context_limit: u16,
    pub timeout_secs: u16,
}

/// Whether the assistant rewrites the composer or finishes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssistMode {
    Revise,
    Complete,
}

impl AssistMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Revise => "revise",
            Self::Complete => "complete",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "revise" => Some(Self::Revise),
            "complete" => Some(Self::Complete),
            _ => None,
        }
    }
}

impl fmt::Display for AssistMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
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
}

/// One provider and the models the panel may use through it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderModels {
    pub id: String,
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
    /// 502/504: the model behind the panel failed.
    ModelFailed(u16),
    /// The panel did not answer in time.
    Timeout,
    /// A successful answer that could not be understood.
    InvalidResponse,
    /// Any other status the panel answered with.
    UnexpectedStatus(u16),
    /// The HTTP client could not be started.
    Setup,
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBaseUrl => f.write_str(
                "O endereço do assistente de IA precisa ser HTTP deste computador (127.0.0.1, localhost ou ::1).",
            ),
            Self::MissingAccount => {
                f.write_str("Escolha a conta do painel de IA nas configurações.")
            }
            Self::MissingChat => f.write_str("Abra uma conversa antes de pedir uma resposta."),
            Self::Connection => f.write_str(
                "Não foi possível conectar ao assistente de IA. Verifique se o painel local está em execução.",
            ),
            Self::Unauthorized => f.write_str(
                "O token do painel de IA foi recusado. Gere um novo token e salve-o nas configurações.",
            ),
            Self::Forbidden => f.write_str(
                "O painel de IA recusou a requisição. Confira o token e reinicie o painel.",
            ),
            Self::AccountNotFound => f.write_str(
                "A conta não existe no painel de IA. Confira o identificador da conta nas configurações.",
            ),
            Self::Validation => {
                f.write_str("O assistente de IA recusou o pedido. Verifique o texto e tente novamente.")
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
            Self::InvalidResponse => {
                f.write_str("O assistente de IA devolveu uma resposta inválida.")
            }
            Self::UnexpectedStatus(status) => write!(
                f,
                "O assistente de IA respondeu com um erro inesperado (código {status})."
            ),
            Self::Setup => f.write_str("Não foi possível iniciar o assistente de IA."),
        }
    }
}

impl std::error::Error for AiError {}

impl AiError {
    fn from_status(status: reqwest::StatusCode) -> Self {
        match status.as_u16() {
            400 => Self::Validation,
            401 => Self::Unauthorized,
            403 => Self::Forbidden,
            404 => Self::AccountNotFound,
            502 | 504 => Self::ModelFailed(status.as_u16()),
            other => Self::UnexpectedStatus(other),
        }
    }
}

/// A client for the panel's account-scoped AI endpoints.
#[derive(Debug)]
pub struct AiClient {
    base: reqwest::Url,
    token: PanelToken,
    account_slug: String,
    model: Option<String>,
    context_limit: u16,
    http: reqwest::Client,
}

impl AiClient {
    pub fn new(config: AiConfig) -> Result<Self, AiError> {
        let base = validated_base(&config.base_url)?;
        let account_slug = config.account_slug.trim().to_owned();
        if account_slug.is_empty() {
            return Err(AiError::MissingAccount);
        }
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
            http,
        })
    }

    /// The providers and models the panel offers this account.
    pub async fn models(&self) -> Result<Vec<ProviderModels>, AiError> {
        let mut url = self.endpoint(&["api", "panel", "ai", "models"])?;
        url.query_pairs_mut()
            .append_pair("account", &self.account_slug);
        let started = Instant::now();
        let response = self
            .http
            .get(url)
            .bearer_auth(self.token.expose())
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(request_error)?;
        let status = response.status();
        let latency = started.elapsed().as_millis() as u64;
        log::debug!("ai models: status {status} in {latency} ms");
        let body = read_ok(response).await?;
        parse_models(&body)
    }

    /// Revises or completes `text`, with the open chat as context when given.
    pub async fn assist(
        &self,
        mode: AssistMode,
        text: &str,
        jid: Option<&str>,
    ) -> Result<AssistReply, AiError> {
        let url = self.endpoint(&[
            "api",
            "panel",
            "accounts",
            &self.account_slug,
            "ai",
            "assist",
        ])?;
        let mut body = serde_json::Map::new();
        body.insert(
            "mode".into(),
            serde_json::Value::String(mode.as_str().into()),
        );
        body.insert("text".into(), serde_json::Value::String(text.to_owned()));
        if let Some(model) = &self.model {
            body.insert("model".into(), serde_json::Value::String(model.clone()));
        }
        if let Some(jid) = jid.map(str::trim).filter(|jid| !jid.is_empty()) {
            body.insert("jid".into(), serde_json::Value::String(jid.to_owned()));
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
        log::debug!("ai assist {mode}: status {status} in {latency} ms");
        let body = read_ok(response).await?;
        let answer: AssistAnswer =
            serde_json::from_str(&body).map_err(|_| AiError::InvalidResponse)?;
        let text = answer.text.trim().to_owned();
        if text.is_empty() && mode == AssistMode::Revise {
            return Err(AiError::InvalidResponse);
        }
        let reply = AssistReply {
            text,
            mode: answer
                .mode
                .as_deref()
                .and_then(AssistMode::from_wire)
                .unwrap_or(mode),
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

    /// Asks for a draft answer to the conversation `jid`, without sending it.
    pub async fn reply(&self, jid: &str) -> Result<ReplyDraft, AiError> {
        let jid = jid.trim();
        if jid.is_empty() {
            return Err(AiError::MissingChat);
        }
        let url = self.endpoint(&[
            "api",
            "panel",
            "accounts",
            &self.account_slug,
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
        })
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
    let loopback = matches!(
        url.host_str().map(str::to_ascii_lowercase).as_deref(),
        Some("127.0.0.1" | "localhost" | "::1" | "[::1]")
    );
    if url.scheme() != "http"
        || !loopback
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(AiError::InvalidBaseUrl);
    }
    Ok(url)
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

/// Reads a successful response body, or maps its status to the UI's message.
async fn read_ok(response: reqwest::Response) -> Result<String, AiError> {
    let status = response.status();
    if !status.is_success() {
        return Err(AiError::from_status(status));
    }
    response.text().await.map_err(|error| {
        if error.is_timeout() {
            AiError::Timeout
        } else {
            AiError::InvalidResponse
        }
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

/// Reads the panel token from the OS keyring; `None` when none was saved.
pub fn read_panel_token() -> Result<Option<PanelToken>> {
    let store = platform_store()?;
    let entry = store
        .build(KEYRING_SERVICE, KEYRING_USER, None)
        .map_err(keyring_error)
        .context("O token do painel de IA não pôde ser aberto no chaveiro do sistema")?;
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
    let store = platform_store()?;
    let entry = store
        .build(KEYRING_SERVICE, KEYRING_USER, None)
        .map_err(keyring_error)
        .context("O token do painel de IA não pôde ser aberto no chaveiro do sistema")?;
    entry
        .set_secret(token.as_bytes())
        .map_err(keyring_error)
        .context("O token do painel de IA não pôde ser salvo no chaveiro do sistema")
}

/// Forgets the panel token when the reader explicitly removes it.
pub fn delete_panel_token() -> Result<()> {
    let store = platform_store()?;
    let entry = store
        .build(KEYRING_SERVICE, KEYRING_USER, None)
        .map_err(keyring_error)
        .context("O token do painel de IA não pôde ser aberto no chaveiro do sistema")?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(error) => Err(keyring_error(error))
            .context("O token do painel de IA não pôde ser removido do chaveiro do sistema"),
    }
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

    fn serve(
        status: u16,
        payload: &'static str,
    ) -> (
        String,
        mpsc::Receiver<Captured>,
        std::thread::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let (sender, receiver) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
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
            let _ = sender.send(Captured {
                method,
                target,
                headers,
                body: String::from_utf8_lossy(&body).into_owned(),
            });
            let reason = if (200..300).contains(&status) {
                "OK"
            } else {
                "Error"
            };
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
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

    #[test]
    fn an_empty_account_is_reported_before_any_request() {
        let mut ai = config(DEFAULT_BASE_URL.into());
        ai.account_slug = "  ".into();
        assert!(matches!(AiClient::new(ai), Err(AiError::MissingAccount)));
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
    }
}

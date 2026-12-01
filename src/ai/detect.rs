//! Discovery of the model providers on this computer.
//!
//! Only the two known command-line tools are ever started, by their full
//! path, with arguments this module builds: never `sh -c` or `cmd /C`. Their
//! output is bounded, and a call that runs too long is killed and reaped.
//!
//! The HTTP probes are brief and parallel, and they never take a proxy: an
//! address on this computer is reached directly.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::ai::{AiError, DetectedProvider, MAX_RESPONSE_BYTES};
use crate::settings::DirectProviderKind;

/// The command-line tools that may be started, and nothing else. The audio
/// tools are looked up by name and started only by the audio engine.
const ALLOWED_BINARIES: [&str; 6] = [
    "opencode",
    "agy",
    "ffmpeg",
    "whisper-cli",
    "whisper-cpp",
    "whisper",
];

/// Directories beside `PATH` where a user-installed tool usually lives.
const EXTRA_BIN_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

/// The most one stream of a command's output keeps in memory.
const MAX_CLI_OUTPUT_BYTES: usize = 2 * 1024 * 1024;

/// The read size of one capture thread.
const READ_CHUNK_BYTES: usize = 8 * 1024;

/// How long the reader threads get to finish after the command ended.
const READER_GRACE: Duration = Duration::from_millis(500);

/// How often a running command is checked for its exit.
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// How long one command-line probe may take.
const CLI_PROBE_TIMEOUT: Duration = Duration::from_millis(2500);

/// How long one HTTP probe may take.
const HTTP_TIMEOUT: Duration = Duration::from_millis(2000);

/// The most a whole detection may take, however the probes behave.
const PROBE_BUDGET: Duration = Duration::from_millis(3000);

/// The most model names one provider reports to the interface.
const MAX_MODELS: usize = 200;

/// The longest model name kept.
const MAX_MODEL_CHARS: usize = 200;

/// What one command-line tool wrote and how it ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CliOutput {
    pub stdout: String,
    pub stderr: String,
    /// The exit code, or `None` when the tool was ended by a signal.
    pub status_code: Option<i32>,
}

/// The private working directory and minimal environment one conversation
/// run needs. The environment is applied after `env_clear`, so no variable of
/// this process reaches the tool by inheritance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliEnvironment {
    pub current_dir: PathBuf,
    pub vars: Vec<(OsString, OsString)>,
}

/// The full path of `name` when it is one of the known tools and is
/// installed. `name` is an allowlist entry, not a path.
pub fn find_binary(name: &str) -> Option<PathBuf> {
    find_binary_in_dirs(name, search_dirs())
}

/// Runs `path` with `args` for at most `timeout`, reading both streams.
///
/// `path` must name one of the allowlisted tools, by an absolute path: the
/// check is repeated here so no caller can start any other program.
pub async fn run_cli_with_timeout(
    path: &Path,
    args: &[String],
    timeout: Duration,
) -> Result<CliOutput, AiError> {
    run_cli_in_with_timeout(path, args, None, timeout).await
}

/// Runs one command-line tool in `environment`'s directory with only its
/// variables set. The child inherits nothing else, so provider keys, proxy
/// credentials and configuration pointers stay here.
pub async fn run_cli_in_with_timeout(
    path: &Path,
    args: &[String],
    environment: Option<CliEnvironment>,
    timeout: Duration,
) -> Result<CliOutput, AiError> {
    if !is_allowed_binary(path) {
        return Err(AiError::Setup);
    }
    let path = path.to_path_buf();
    let args = args.to_vec();
    // A blocking task is not cancelled when its future is dropped, as an
    // aborted assistant request drops it, so a flag tells the loop to kill
    // the child instead.
    let cancelled = Arc::new(AtomicBool::new(false));
    let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
    tokio::task::spawn_blocking(move || {
        run_cli_blocking(&path, &args, environment.as_ref(), timeout, &cancelled)
    })
    .await
    .map_err(|_| AiError::Setup)?
}

/// Whether `path` names one of the command-line tools this app may start.
fn is_allowed_binary(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let Some(name) = path.file_name().and_then(std::ffi::OsStr::to_str) else {
        return false;
    };
    ALLOWED_BINARIES
        .iter()
        .any(|allowed| name == executable_name(allowed))
}

/// Kills the command when the caller stops waiting for it.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Probes the known local providers, in parallel and briefly, and reports
/// each one it found. A provider that is installed but not usable (no
/// login, no server) is still reported, with `available` false.
pub async fn detect_local_providers() -> Vec<DetectedProvider> {
    let http = discovery_client();
    let opencode = find_binary("opencode");
    let agy = find_binary("agy");
    let (opencode, agy, serve, ollama, lm_studio) = tokio::join!(
        bounded(
            DirectProviderKind::OpenCodeCli,
            probe_cli(DirectProviderKind::OpenCodeCli, opencode)
        ),
        bounded(
            DirectProviderKind::AgyCli,
            probe_cli(DirectProviderKind::AgyCli, agy)
        ),
        bounded(
            DirectProviderKind::OpenCodeServe,
            probe_http(http.as_ref(), DirectProviderKind::OpenCodeServe)
        ),
        bounded(
            DirectProviderKind::Ollama,
            probe_http(http.as_ref(), DirectProviderKind::Ollama)
        ),
        bounded(
            DirectProviderKind::LmStudio,
            probe_http(http.as_ref(), DirectProviderKind::LmStudio)
        ),
    );
    vec![opencode, agy, serve, ollama, lm_studio]
}

/// Runs one probe under the whole detection's deadline, so a misbehaving
/// tool or server can never hold the answer back.
async fn bounded(
    kind: DirectProviderKind,
    probe: impl Future<Output = DetectedProvider>,
) -> DetectedProvider {
    match tokio::time::timeout(PROBE_BUDGET, probe).await {
        Ok(provider) => provider,
        Err(_) => {
            let base = kind.default_base_url();
            unavailable(
                kind,
                "demorou demais para responder",
                (!base.is_empty()).then_some(base),
                None,
            )
        }
    }
}

/// The path of `name` in the first directory that has it. The name is
/// checked against the allowlist again, so only the known tools are ever
/// looked for.
fn find_binary_in_dirs(name: &str, dirs: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    if !ALLOWED_BINARIES.contains(&name) {
        return None;
    }
    let file = executable_name(name);
    for dir in dirs {
        // A relative `PATH` entry would be resolved against the command's
        // working directory, which is not where the tool was installed.
        if !dir.is_absolute() {
            continue;
        }
        let candidate = dir.join(&file);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// `PATH`, then the places a tool installed for the current user lives, then
/// the two system-wide bin directories.
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path).filter(|dir| dir.is_absolute()));
    }
    if let Some(home) = home_dir() {
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".opencode").join("bin"));
    }
    dirs.extend(EXTRA_BIN_DIRS.into_iter().map(PathBuf::from));
    let mut unique = Vec::with_capacity(dirs.len());
    for dir in dirs {
        if !unique.contains(&dir) {
            unique.push(dir);
        }
    }
    unique
}

/// The user's home folder, as the platform names it.
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
}

/// The file name a tool is installed as on this platform.
fn executable_name(name: &str) -> String {
    #[cfg(windows)]
    {
        format!("{name}.exe")
    }
    #[cfg(not(windows))]
    {
        name.to_owned()
    }
}

/// Whether `path` is a file this computer may run.
fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Runs one command to its end or its deadline. This is the blocking half
/// of [`run_cli_with_timeout`], always called on a thread of the blocking
/// pool.
fn run_cli_blocking(
    path: &Path,
    args: &[String],
    environment: Option<&CliEnvironment>,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<CliOutput, AiError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(AiError::Timeout);
    }
    let mut command = Command::new(path);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match environment {
        Some(environment) => {
            command.current_dir(&environment.current_dir);
            command.env_clear();
            command.envs(
                environment
                    .vars
                    .iter()
                    .map(|(name, value)| (name.as_os_str(), value.as_os_str())),
            );
        }
        None => {
            command.current_dir(std::env::temp_dir());
        }
    }
    let child = command.spawn().map_err(|_| AiError::Setup)?;
    // From here on every early return kills and reaps the child.
    let mut child = KillOnDrop {
        child,
        running: true,
    };
    let stdout = child.child.stdout.take().ok_or(AiError::Setup)?;
    let stderr = child.child.stderr.take().ok_or(AiError::Setup)?;
    let (stdout_reader, stdout_sink) = spawn_capture(stdout);
    let (stderr_reader, stderr_sink) = spawn_capture(stderr);
    let deadline = Instant::now() + timeout;
    let status = loop {
        if cancelled.load(Ordering::Relaxed) {
            child.kill_and_wait();
            return Err(AiError::Timeout);
        }
        match child.child.try_wait() {
            Ok(Some(status)) => {
                child.running = false;
                break status;
            }
            Ok(None) => {}
            Err(_) => {
                child.kill_and_wait();
                return Err(AiError::Setup);
            }
        }
        if Instant::now() >= deadline {
            child.kill_and_wait();
            return Err(AiError::Timeout);
        }
        thread::sleep(POLL_INTERVAL);
    };
    let stdout = finish_capture(stdout_reader, &stdout_sink);
    let stderr = finish_capture(stderr_reader, &stderr_sink);
    Ok(CliOutput {
        stdout,
        stderr,
        status_code: status.code(),
    })
}

/// A child that is killed and reaped on any path out of the blocking call,
/// including a panic, so no tool outlives its request.
struct KillOnDrop {
    child: Child,
    running: bool,
}

impl KillOnDrop {
    fn kill_and_wait(&mut self) {
        if self.running {
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.running = false;
        }
    }
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

/// Reads one stream on a thread of its own, keeping at most
/// [`MAX_CLI_OUTPUT_BYTES`] and draining the rest so the child never blocks
/// on a full pipe.
fn spawn_capture(mut reader: impl Read + Send + 'static) -> (thread::JoinHandle<()>, Capture) {
    let sink: Capture = Arc::new(Mutex::new(Vec::new()));
    let shared = Arc::clone(&sink);
    let handle = thread::spawn(move || {
        let mut chunk = [0u8; READ_CHUNK_BYTES];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let mut captured = shared.lock().unwrap_or_else(|error| error.into_inner());
                    let room = MAX_CLI_OUTPUT_BYTES.saturating_sub(captured.len());
                    let keep = room.min(read);
                    captured.extend_from_slice(&chunk[..keep]);
                }
            }
        }
    });
    (handle, sink)
}

/// What one capture thread shares with the caller.
type Capture = Arc<Mutex<Vec<u8>>>;

/// Waits briefly for a capture thread and turns what it kept into text. A
/// reader still blocked after the command was killed (a grandchild holding
/// the pipe) is left behind instead of holding the whole request.
fn finish_capture(handle: thread::JoinHandle<()>, sink: &Capture) -> String {
    let deadline = Instant::now() + READER_GRACE;
    while !handle.is_finished() && Instant::now() < deadline {
        thread::sleep(POLL_INTERVAL);
    }
    if handle.is_finished() {
        let _ = handle.join();
    }
    let captured = sink.lock().unwrap_or_else(|error| error.into_inner());
    String::from_utf8_lossy(&captured).into_owned()
}

/// Probes one command-line tool with its `models` command.
async fn probe_cli(kind: DirectProviderKind, binary: Option<PathBuf>) -> DetectedProvider {
    let Some(binary) = binary else {
        return unavailable(kind, "não instalado", None, None);
    };
    let binary_path = Some(binary.to_string_lossy().into_owned());
    let args = ["models".to_owned()];
    let output = match run_cli_with_timeout(&binary, &args, CLI_PROBE_TIMEOUT).await {
        Ok(output) => output,
        Err(AiError::Timeout) => {
            return unavailable(kind, "demorou demais para responder", None, binary_path);
        }
        Err(_) => return unavailable(kind, "não pôde ser executado", None, binary_path),
    };
    let models = match kind {
        DirectProviderKind::AgyCli => parse_agy_models(&output.stdout),
        _ => parse_opencode_models(&output.stdout),
    };
    if models.is_empty() {
        if login_requested(&output.stdout) || login_requested(&output.stderr) {
            return DetectedProvider {
                kind,
                available: true,
                detail: login_detail(kind),
                base_url: None,
                binary_path,
                models,
            };
        }
        if output.status_code != Some(0) {
            return unavailable(kind, "não respondeu", None, binary_path);
        }
        return unavailable(kind, "nenhum modelo", None, binary_path);
    }
    DetectedProvider {
        kind,
        available: true,
        detail: format!("{} modelos", models.len()),
        base_url: None,
        binary_path,
        models,
    }
}

/// The hint shown when a command-line tool is installed but has no account
/// yet. The tool itself was found, so the reader can still choose it and
/// finish the login.
fn login_detail(kind: DirectProviderKind) -> String {
    match kind {
        DirectProviderKind::AgyCli => "login necessário: entre na conta pelo agy".to_owned(),
        DirectProviderKind::OpenCodeCli => "login necessário: rode opencode auth login".to_owned(),
        _ => "login necessário".to_owned(),
    }
}

/// Whether a tool's answer asks the reader to sign in. Its own words are
/// checked, never a pattern of the output as a whole: the models it lists
/// stay valid text.
fn login_requested(output: &str) -> bool {
    const NEEDLES: [&str; 14] = [
        "not logged in",
        "not signed in",
        "logged out",
        "signed out",
        "login required",
        "log in required",
        "please log in",
        "please login",
        "sign in",
        "sign-in",
        "authentication required",
        "unauthorized",
        "no credentials",
        "faça login",
    ];
    let lower = output.to_lowercase();
    NEEDLES.iter().any(|needle| lower.contains(needle))
}

/// Reads one model per line of an `opencode models` answer.
fn parse_opencode_models(stdout: &str) -> Vec<String> {
    parse_model_lines(stdout)
}

/// Reads one `id<TAB>label` model per line of an `agy models` answer. A
/// status line such as `Fetching available models...` has a space and is
/// refused, so it never becomes a model.
fn parse_agy_models(stdout: &str) -> Vec<String> {
    parse_model_lines(stdout)
}

fn parse_model_lines(stdout: &str) -> Vec<String> {
    let mut models = Vec::new();
    for line in stdout.lines() {
        let line = line.trim();
        let id = line.split_once('\t').map_or(line, |(id, _)| id).trim();
        push_model(&mut models, id);
    }
    models
}

/// Keeps a model name only when it is a plain id, never an option or a
/// sentence, and deduplicates it.
fn push_model(models: &mut Vec<String>, value: &str) {
    if models.len() >= MAX_MODELS {
        return;
    }
    let Some(id) = clean_model_id(value) else {
        return;
    };
    if !models.contains(&id) {
        models.push(id);
    }
}

fn clean_model_id(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > MAX_MODEL_CHARS
        || value.starts_with('-')
        || !value.chars().all(|character| {
            character.is_ascii_alphanumeric()
                || matches!(character, '-' | '_' | '.' | ':' | '/' | '@' | '+')
        })
    {
        return None;
    }
    Some(value.to_owned())
}

/// The HTTP client the probes share. Every address is on this computer, so
/// no proxy is consulted and no redirect is followed.
fn discovery_client() -> Option<reqwest::Client> {
    crate::proxy::https_ready();
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_millis(1200))
        .timeout(HTTP_TIMEOUT)
        .build()
        .ok()
}

/// Probes one local HTTP provider at its own default address.
async fn probe_http(http: Option<&reqwest::Client>, kind: DirectProviderKind) -> DetectedProvider {
    match http {
        Some(http) => probe_http_at(http, kind, kind.default_base_url()).await,
        None => unavailable(
            kind,
            "não foi possível verificar",
            Some(kind.default_base_url()),
            None,
        ),
    }
}

/// The paths one local HTTP provider answers at, in the order they are
/// tried. LM Studio's base already ends in `/v1`.
fn probe_paths(kind: DirectProviderKind) -> &'static [&'static str] {
    match kind {
        DirectProviderKind::Ollama => &["/api/tags"],
        DirectProviderKind::LmStudio => &["/models"],
        DirectProviderKind::OpenCodeServe => &["/config/providers", "/v1/models"],
        _ => &[],
    }
}

/// Runs one HTTP probe against `base`, so a mock server in a test can stand
/// in for the real port.
async fn probe_http_at(
    http: &reqwest::Client,
    kind: DirectProviderKind,
    base: &str,
) -> DetectedProvider {
    let base = base.trim().trim_end_matches('/');
    if base.is_empty() {
        return unavailable(kind, "endereço não configurado", None, None);
    }
    let mut last = ProbeFailure::Unreachable;
    for path in probe_paths(kind) {
        let url = format!("{base}{path}");
        match fetch_json(http, &url).await {
            Ok(value) => {
                let models = match kind {
                    DirectProviderKind::Ollama => parse_ollama_tags(&value),
                    DirectProviderKind::LmStudio => parse_openai_models(&value),
                    DirectProviderKind::OpenCodeServe => parse_opencode_serve(&value),
                    _ => None,
                };
                match models {
                    Some(models) => return available_http(kind, base, models),
                    None => last = ProbeFailure::NotJson,
                }
            }
            // A login requirement is a property of the server, not of the
            // path, so asking another one would not help.
            Err(ProbeFailure::Auth) => {
                last = ProbeFailure::Auth;
                break;
            }
            Err(failure) => last = failure,
        }
    }
    unavailable(kind, &failure_detail(last), Some(base), None)
}

/// A short, person-readable answer for the interface.
fn failure_detail(failure: ProbeFailure) -> String {
    match failure {
        ProbeFailure::Unreachable => "sem resposta".to_owned(),
        ProbeFailure::Auth => "exige autenticação".to_owned(),
        ProbeFailure::Status(status) => format!("resposta HTTP {status}"),
        ProbeFailure::NotJson => "resposta inválida".to_owned(),
        ProbeFailure::TooLarge => "resposta grande demais".to_owned(),
    }
}

fn available_http(kind: DirectProviderKind, base: &str, models: Vec<String>) -> DetectedProvider {
    DetectedProvider {
        kind,
        available: true,
        detail: if models.is_empty() {
            "pronto".to_owned()
        } else {
            format!("{} modelos", models.len())
        },
        base_url: Some(base.to_owned()),
        binary_path: None,
        models,
    }
}

fn unavailable(
    kind: DirectProviderKind,
    detail: &str,
    base_url: Option<&str>,
    binary_path: Option<String>,
) -> DetectedProvider {
    DetectedProvider {
        kind,
        available: false,
        detail: detail.to_owned(),
        base_url: base_url.map(str::to_owned),
        binary_path,
        models: Vec::new(),
    }
}

/// Why one HTTP answer could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProbeFailure {
    Unreachable,
    Auth,
    Status(u16),
    NotJson,
    TooLarge,
}

/// One GET whose answer must be JSON. A redirect is not followed, and the
/// body is bounded before it is parsed.
async fn fetch_json(http: &reqwest::Client, url: &str) -> Result<serde_json::Value, ProbeFailure> {
    let response = http
        .get(url)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| ProbeFailure::Unreachable)?;
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err(ProbeFailure::Auth);
    }
    if !status.is_success() {
        return Err(ProbeFailure::Status(status.as_u16()));
    }
    let body = read_limited(response).await?;
    serde_json::from_slice(&body).map_err(|_| ProbeFailure::NotJson)
}

async fn read_limited(mut response: reqwest::Response) -> Result<Vec<u8>, ProbeFailure> {
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err(ProbeFailure::TooLarge);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| ProbeFailure::NotJson)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(ProbeFailure::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Ollama's `/api/tags`: `{"models":[{"name":"…"}, …]}`.
fn parse_ollama_tags(value: &serde_json::Value) -> Option<Vec<String>> {
    let entries = value.get("models")?.as_array()?;
    Some(collect_models(entries))
}

/// The OpenAI-compatible `/models`: `{"data":[{"id":"…"}, …]}`.
fn parse_openai_models(value: &serde_json::Value) -> Option<Vec<String>> {
    let entries = value.get("data")?.as_array()?;
    Some(collect_models(entries))
}

/// OpenCode serve's `/config/providers` (`providers` with a `models` map or
/// list), or its `/v1/models` fallback (`data`).
fn parse_opencode_serve(value: &serde_json::Value) -> Option<Vec<String>> {
    if let Some(entries) = value.get("data").and_then(serde_json::Value::as_array) {
        return Some(collect_models(entries));
    }
    let providers = value.get("providers")?.as_array()?;
    let mut models = Vec::new();
    for provider in providers {
        let Some(fields) = provider.as_object() else {
            continue;
        };
        match fields.get("models") {
            Some(serde_json::Value::Object(entries)) => {
                for id in entries.keys() {
                    push_model(&mut models, id);
                }
            }
            Some(serde_json::Value::Array(entries)) => {
                for id in collect_models(entries) {
                    push_model(&mut models, &id);
                }
            }
            _ => {}
        }
    }
    Some(models)
}

/// Model entries may be bare names or objects naming one.
fn collect_models(entries: &[serde_json::Value]) -> Vec<String> {
    let mut models = Vec::new();
    for entry in entries {
        let id = match entry {
            serde_json::Value::String(id) => Some(id.as_str()),
            serde_json::Value::Object(fields) => fields
                .get("name")
                .or_else(|| fields.get("model"))
                .or_else(|| fields.get("id"))
                .and_then(serde_json::Value::as_str),
            _ => None,
        };
        if let Some(id) = id {
            push_model(&mut models, id);
        }
    }
    models
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// Writes an executable script for a test, returning its path.
    #[cfg(unix)]
    fn mock_script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        path
    }

    /// Creates a file with the name a tool is installed as in `dir`.
    fn mock_file(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(executable_name(name));
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = std::fs::metadata(&path).unwrap().permissions();
            permissions.set_mode(0o755);
            std::fs::set_permissions(&path, permissions).unwrap();
        }
        path
    }

    #[test]
    fn the_allowlist_refuses_every_other_name() {
        for name in [
            "sh",
            "bash",
            "cmd",
            "powershell",
            "opencode.exe",
            "opencode2",
            "../opencode",
            "/usr/bin/opencode",
            "opencode;id",
            "opencode&&id",
            "AGY",
            "",
        ] {
            assert!(find_binary(name).is_none(), "{name:?} must be refused");
        }
    }

    #[test]
    fn a_known_tool_is_found_in_one_of_its_directories() {
        let dir = tempfile::tempdir().unwrap();
        let expected = mock_file(dir.path(), "opencode");
        let found = find_binary_in_dirs("opencode", [dir.path().to_path_buf()]);
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn the_first_directory_with_the_tool_wins() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let expected = mock_file(first.path(), "agy");
        let _late = mock_file(second.path(), "agy");
        let found = find_binary_in_dirs(
            "agy",
            [first.path().to_path_buf(), second.path().to_path_buf()],
        );
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn a_relative_directory_is_not_searched() {
        assert!(find_binary_in_dirs("opencode", [PathBuf::from("relative-bin")]).is_none());
    }

    #[test]
    fn a_directory_named_like_a_tool_is_not_one() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(executable_name("agy"))).unwrap();
        assert!(find_binary_in_dirs("agy", [dir.path().to_path_buf()]).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_without_execute_permission_is_not_a_tool() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("opencode");
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o644);
        std::fs::set_permissions(&path, permissions).unwrap();
        assert!(find_binary_in_dirs("opencode", [dir.path().to_path_buf()]).is_none());
    }

    #[test]
    fn opencode_models_are_read_one_per_line() {
        let output =
            "deepseek/deepseek-flash\n\nopencode-go/step-5\n  opencode/glm-5.3  \nnot a model\n";
        assert_eq!(
            parse_opencode_models(output),
            vec![
                "deepseek/deepseek-flash",
                "opencode-go/step-5",
                "opencode/glm-5.3"
            ]
        );
    }

    #[test]
    fn agy_models_keep_the_id_before_the_label() {
        let output = "Fetching available models...\n\
             gemini-4-neon-high\tGemini 4 Neon (High)\n\
             claude-opus-5-5-low\tClaude Opus 5.5 (Low)\n";
        assert_eq!(
            parse_agy_models(output),
            vec!["gemini-4-neon-high", "claude-opus-5-5-low"]
        );
    }

    #[test]
    fn duplicate_and_option_like_models_are_dropped() {
        let output = "modelo-a\nmodelo-a\n-m perigoso\nmodelo b\nmodelo_c:1\n";
        assert_eq!(
            parse_opencode_models(output),
            vec!["modelo-a", "modelo_c:1"]
        );
    }

    #[test]
    fn a_tool_asking_for_login_is_recognized() {
        for output in [
            "You are not logged in. Run agy to sign in.",
            "Authentication required: please log in.",
            "PLEASE SIGN IN TO ANTIGRAVITY",
            "Unauthorized",
            "Faça login para continuar",
        ] {
            assert!(login_requested(output), "{output:?}");
        }
        assert!(!login_requested(
            "Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)"
        ));
        assert!(!login_requested(
            "claude-opus-5-5-low\tClaude Opus 5.5 (Low)"
        ));
    }

    #[test]
    fn ollama_tags_are_read_by_name_or_model() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{"models":[{"name":"llama3:8b"},{"model":"qwen:7b"},{"name":"llama3:8b"}]}"#,
        )
        .unwrap();
        assert_eq!(
            parse_ollama_tags(&value),
            Some(vec!["llama3:8b".to_owned(), "qwen:7b".to_owned()])
        );
        assert_eq!(parse_ollama_tags(&serde_json::json!({})), None);
    }

    #[test]
    fn openai_model_lists_are_read_from_data() {
        let value: serde_json::Value =
            serde_json::from_str(r#"{"data":[{"id":"modelo-a"},{"id":"modelo-b"}]}"#).unwrap();
        assert_eq!(
            parse_openai_models(&value),
            Some(vec!["modelo-a".to_owned(), "modelo-b".to_owned()])
        );
        assert_eq!(
            parse_openai_models(&serde_json::json!({"data":[]})),
            Some(Vec::new())
        );
    }

    #[test]
    fn opencode_serve_reads_provider_maps_and_lists() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{"providers":[
                {"id":"um","models":{"modelo-a":{},"modelo-b":{}}},
                {"id":"dois","models":[{"id":"modelo-c"},"modelo-d"]}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            parse_opencode_serve(&value),
            Some(vec![
                "modelo-a".to_owned(),
                "modelo-b".to_owned(),
                "modelo-c".to_owned(),
                "modelo-d".to_owned()
            ])
        );
        assert_eq!(
            parse_opencode_serve(&serde_json::json!({"providers":[]})),
            Some(Vec::new())
        );
        assert_eq!(
            parse_opencode_serve(&serde_json::json!({"nada":true})),
            None
        );
    }

    #[test]
    fn invalid_utf8_output_is_replaced_not_refused() {
        let (handle, sink) = spawn_capture(std::io::Cursor::new(vec![b'a', 0xff, b'b']));
        let text = finish_capture(handle, &sink);
        assert!(text.starts_with('a'));
        assert!(text.ends_with('b'));
    }

    #[test]
    fn an_output_flood_keeps_only_the_first_two_megabytes() {
        let payload = vec![b'x'; MAX_CLI_OUTPUT_BYTES + 4096];
        let (handle, sink) = spawn_capture(std::io::Cursor::new(payload));
        let text = finish_capture(handle, &sink);
        assert_eq!(text.len(), MAX_CLI_OUTPUT_BYTES);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_command_reports_both_streams_and_its_exit_code() {
        let dir = tempfile::tempdir().unwrap();
        let path = mock_script(
            dir.path(),
            "opencode",
            "printf 'saida'\nprintf 'erro' >&2\nexit 3\n",
        );
        let output = run_cli_with_timeout(&path, &[], Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(output.stdout, "saida");
        assert_eq!(output.stderr, "erro");
        assert_eq!(output.status_code, Some(3));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_command_runs_in_the_temporary_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = mock_script(dir.path(), "opencode", "pwd -P\n");
        // A loaded machine can refuse a transient fork. Retry only that
        // setup failure, then report the real error.
        let mut output = None;
        for attempt in 0..5 {
            match run_cli_with_timeout(&path, &[], Duration::from_secs(5)).await {
                Ok(found) => {
                    output = Some(found);
                    break;
                }
                Err(AiError::Setup) if attempt < 4 => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(error) => panic!("the command did not run: {error:?}"),
            }
        }
        let output = output.expect("the command did not run after retries");
        let reported = PathBuf::from(output.stdout.trim());
        assert_eq!(
            std::fs::canonicalize(reported).unwrap(),
            std::fs::canonicalize(std::env::temp_dir()).unwrap()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_command_that_overruns_is_killed_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = mock_script(dir.path(), "opencode", "sleep 30\n");
        let started = Instant::now();
        let error = run_cli_with_timeout(&path, &[], Duration::from_millis(100))
            .await
            .unwrap_err();
        assert_eq!(error, AiError::Timeout);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the command was not killed in time: {:?}",
            started.elapsed()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_command_flooding_stdout_is_capped() {
        let dir = tempfile::tempdir().unwrap();
        let path = mock_script(
            dir.path(),
            "opencode",
            "i=0\nwhile [ \"$i\" -lt 2100 ]; do printf '%01024d' 0; i=$((i+1)); done\n",
        );
        let output = run_cli_with_timeout(&path, &[], Duration::from_secs(10))
            .await
            .unwrap();
        assert_eq!(output.stdout.len(), MAX_CLI_OUTPUT_BYTES);
        assert!(output.stdout.bytes().all(|byte| byte == b'0'));
        assert_eq!(output.status_code, Some(0));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn an_aborted_request_kills_its_command() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pid");
        let path = mock_script(
            dir.path(),
            "opencode",
            "printf '%d' $$ > \"$1\"\nsleep 30\n",
        );
        let args = [pid_file.to_string_lossy().into_owned()];
        let task = tokio::spawn(async move {
            run_cli_with_timeout(&path, &args, Duration::from_secs(60)).await
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while !pid_file.exists() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(pid_file.exists(), "the command never started");
        task.abort();
        let error = task.await.unwrap_err();
        assert!(error.is_cancelled());
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        let process = PathBuf::from(format!("/proc/{}", pid.trim()));
        let deadline = Instant::now() + Duration::from_secs(3);
        while process.exists() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            !process.exists(),
            "the command outlived the aborted request"
        );
    }

    #[tokio::test]
    async fn a_missing_binary_is_a_setup_error() {
        let path = std::env::temp_dir()
            .join(format!("zapwell-missing-binary-{}", std::process::id()))
            .join("opencode");
        let error = run_cli_with_timeout(&path, &[], Duration::from_secs(1))
            .await
            .unwrap_err();
        assert_eq!(error, AiError::Setup);
    }

    #[test]
    fn only_the_allowlisted_tools_may_be_started() {
        let root = if cfg!(windows) {
            PathBuf::from(r"C:\tools")
        } else {
            PathBuf::from("/usr/bin")
        };
        for allowed in ALLOWED_BINARIES {
            assert!(
                is_allowed_binary(&root.join(executable_name(allowed))),
                "{allowed}"
            );
        }
        for refused in [
            "sh",
            "bash",
            "python3",
            "opencode2",
            "opencode.sh",
            "agy.sh",
            "opencode;id",
            "cmd.exe",
        ] {
            assert!(
                !is_allowed_binary(&root.join(refused)),
                "{refused} must be refused"
            );
        }
        assert!(!is_allowed_binary(Path::new("opencode")));
        assert!(!is_allowed_binary(Path::new("agy")));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_binary_outside_the_allowlist_is_never_started() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("rodou");
        let path = mock_script(dir.path(), "sh", "touch \"$1\"\n");
        let args = [marker.to_string_lossy().into_owned()];
        let error = run_cli_with_timeout(&path, &args, Duration::from_secs(1))
            .await
            .unwrap_err();
        assert_eq!(error, AiError::Setup);
        assert!(!marker.exists(), "a refused binary was started");
    }

    /// Serves the responses in order on one loopback port, sending back the
    /// path each request asked for.
    fn mock_server(
        responses: Vec<(u16, &'static str)>,
    ) -> (String, mpsc::Receiver<String>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let (sender, receiver) = mpsc::channel();
        let handle = thread::spawn(move || {
            for (status, payload) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut received = Vec::new();
                let mut chunk = [0u8; 1024];
                loop {
                    let read = stream.read(&mut chunk).unwrap();
                    if read == 0 {
                        break;
                    }
                    received.extend_from_slice(&chunk[..read]);
                    if received.windows(4).any(|part| part == b"\r\n\r\n") {
                        break;
                    }
                }
                let head = String::from_utf8_lossy(&received);
                let target = head
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or_default()
                    .to_owned();
                let _ = sender.send(target);
                let reason = if (200..300).contains(&status) {
                    "OK"
                } else {
                    "Error"
                };
                let content_type = if payload.starts_with('<') {
                    "text/html"
                } else {
                    "application/json"
                };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        (base, receiver, handle)
    }

    async fn probe_at(kind: DirectProviderKind, base: &str) -> DetectedProvider {
        let http = discovery_client().unwrap();
        probe_http_at(&http, kind, base).await
    }

    #[tokio::test]
    async fn the_ollama_probe_reads_its_tag_list() {
        let (base, paths, server) = mock_server(vec![(
            200,
            r#"{"models":[{"name":"llama3:8b"},{"model":"qwen:7b"}]}"#,
        )]);
        let provider = probe_at(DirectProviderKind::Ollama, &base).await;
        server.join().unwrap();
        assert_eq!(paths.recv().unwrap(), "/api/tags");
        assert!(provider.available);
        assert_eq!(provider.models, vec!["llama3:8b", "qwen:7b"]);
        assert_eq!(provider.base_url.as_deref(), Some(base.as_str()));
        assert_eq!(provider.detail, "2 modelos");
    }

    #[tokio::test]
    async fn the_lm_studio_probe_reads_v1_models() {
        let (root, paths, server) = mock_server(vec![(200, r#"{"data":[{"id":"modelo-a"}]}"#)]);
        let base = format!("{root}/v1");
        let provider = probe_at(DirectProviderKind::LmStudio, &base).await;
        server.join().unwrap();
        assert_eq!(paths.recv().unwrap(), "/v1/models");
        assert!(provider.available);
        assert_eq!(provider.models, vec!["modelo-a"]);
    }

    #[tokio::test]
    async fn opencode_serve_falls_back_to_v1_models() {
        let (base, paths, server) = mock_server(vec![
            (200, "<!doctype html><html></html>"),
            (200, r#"{"data":[{"id":"modelo-a"}]}"#),
        ]);
        let provider = probe_at(DirectProviderKind::OpenCodeServe, &base).await;
        server.join().unwrap();
        assert_eq!(paths.recv().unwrap(), "/config/providers");
        assert_eq!(paths.recv().unwrap(), "/v1/models");
        assert!(provider.available);
        assert_eq!(provider.models, vec!["modelo-a"]);
    }

    #[tokio::test]
    async fn a_server_asking_for_login_is_not_mistaken_for_ready() {
        let (base, paths, server) = mock_server(vec![(401, r#"{"_tag":"UnauthorizedError"}"#)]);
        let provider = probe_at(DirectProviderKind::OpenCodeServe, &base).await;
        server.join().unwrap();
        assert_eq!(paths.recv().unwrap(), "/config/providers");
        assert!(!provider.available);
        assert!(provider.detail.contains("autentica"), "{}", provider.detail);
    }

    #[tokio::test]
    async fn html_instead_of_json_is_not_a_provider() {
        let (base, paths, server) = mock_server(vec![(200, "<!doctype html><html></html>")]);
        let provider = probe_at(DirectProviderKind::Ollama, &base).await;
        server.join().unwrap();
        assert_eq!(paths.recv().unwrap(), "/api/tags");
        assert!(!provider.available);
        assert_eq!(provider.detail, "resposta inválida");
        assert!(provider.models.is_empty());
    }

    #[tokio::test]
    async fn a_closed_port_is_not_available() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let provider = probe_at(
            DirectProviderKind::Ollama,
            &format!("http://127.0.0.1:{port}"),
        )
        .await;
        assert!(!provider.available);
        assert_eq!(provider.detail, "sem resposta");
    }

    #[test]
    fn a_cli_login_prompt_stays_available_with_its_hint() {
        // The detection of the login text is separate from the probe so its
        // cases are covered without an installed tool.
        assert!(login_requested("You are not logged in"));
        assert_eq!(
            login_detail(DirectProviderKind::AgyCli),
            "login necessário: entre na conta pelo agy"
        );
        assert_eq!(
            login_detail(DirectProviderKind::OpenCodeCli),
            "login necessário: rode opencode auth login"
        );
    }
}

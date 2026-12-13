//! User preferences stored in JSON.

use std::collections::HashSet;
use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Verifying the locked-chat code costs about 20 ms, paid once per distinct
/// typed string. ponytail: fixed cost, revisit if it lags the search field.
const CHAT_LOCK_ROUNDS: std::num::NonZeroU32 = std::num::NonZeroU32::new(200_000).unwrap();

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn unhex(value: &str) -> Option<Vec<u8>> {
    value
        .len()
        .is_multiple_of(2)
        .then(|| {
            (0..value.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&value[at..at + 2], 16).ok())
                .collect()
        })
        .flatten()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    Dark,
    Light,
    #[default]
    System,
    /// macOS's greys, light or dark as the system is, with bubbles shaped as
    /// Messages draws them.
    Messages,
}

impl ThemeChoice {
    /// The choices Settings offers, on every platform. Messages shows the
    /// desktop through its window where the platform can, and is opaque in
    /// its own colours elsewhere (see [`crate::backdrop`]).
    pub const ALL: &[ThemeChoice] = &[Self::System, Self::Light, Self::Dark, Self::Messages];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::System => "Follow system",
            Self::Messages => "Messages",
        }
    }
}

/// The typeface the interface is drawn with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontChoice {
    /// The platform's own interface font.
    #[default]
    System,
    /// The bundled Inter, the same on every machine.
    Inter,
}

impl FontChoice {
    pub const ALL: [FontChoice; 2] = [Self::System, Self::Inter];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Inter => "Inter",
        }
    }
}

/// Background colours offered by WhatsApp's wallpaper picker, after the
/// active theme's own chat colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperColor {
    /// The active palette's `chat` colour, so a custom theme sets the wallpaper.
    #[default]
    Theme,
    Beige,
    Cruise,
    Scandal,
    MonteCarlo,
    HawkesBlue,
    Downy,
    Seagull,
    Quartz,
    VeryLightGrey,
    Orinoco,
    Tusk,
    CapeHoney,
    Caramel,
    RoseBud,
    Bittersweet,
    RadicalRed,
    MandarinOrange,
    Flamingo,
    Buccaneer,
    BreakerBay,
    Pelorous,
    ToryBlue,
    Fiord,
    Cinder,
    Tolopea,
    Solitude,
    Canary,
    WillowBrook,
    Black,
    Nordic,
    CardinGreen,
    Tangaroa,
    Tiber,
    BlackRussian,
    Nero,
    Marshland,
    Maire,
    BlackMagic,
    CocoaBrown,
    WoodBark,
    SealBrown,
    SealBrownDarker,
    SealBrownLight,
    Cyprus,
    BlueWhale,
    BlackPearl,
    DarkTolopea,
    Woodsmoke,
    MaireTwo,
}

impl WallpaperColor {
    pub const LIGHT: [Self; 29] = [
        Self::Theme,
        Self::Beige,
        Self::Cruise,
        Self::Scandal,
        Self::MonteCarlo,
        Self::HawkesBlue,
        Self::Downy,
        Self::Seagull,
        Self::Quartz,
        Self::VeryLightGrey,
        Self::Orinoco,
        Self::Tusk,
        Self::CapeHoney,
        Self::Caramel,
        Self::RoseBud,
        Self::Bittersweet,
        Self::RadicalRed,
        Self::MandarinOrange,
        Self::Flamingo,
        Self::Buccaneer,
        Self::BreakerBay,
        Self::Pelorous,
        Self::ToryBlue,
        Self::Fiord,
        Self::Cinder,
        Self::Tolopea,
        Self::Solitude,
        Self::Canary,
        Self::WillowBrook,
    ];

    pub const DARK: [Self; 22] = [
        Self::Theme,
        Self::Black,
        Self::Nordic,
        Self::CardinGreen,
        Self::Tangaroa,
        Self::Tiber,
        Self::BlackRussian,
        Self::Nero,
        Self::Marshland,
        Self::Maire,
        Self::BlackMagic,
        Self::CocoaBrown,
        Self::WoodBark,
        Self::SealBrown,
        Self::SealBrownDarker,
        Self::SealBrownLight,
        Self::Cyprus,
        Self::BlueWhale,
        Self::BlackPearl,
        Self::DarkTolopea,
        Self::Woodsmoke,
        Self::MaireTwo,
    ];

    pub fn choices(dark: bool) -> &'static [Self] {
        if dark { &Self::DARK } else { &Self::LIGHT }
    }

    /// The colour's English name. The interface translates [`Self::Theme`]'s.
    pub fn label(self) -> &'static str {
        match self {
            Self::Theme => "Theme",
            Self::Beige => "Beige",
            Self::Cruise => "Cruise",
            Self::Scandal => "Scandal",
            Self::MonteCarlo => "Monte Carlo",
            Self::HawkesBlue => "Hawkes Blue",
            Self::Downy => "Downy",
            Self::Seagull => "Seagull",
            Self::Quartz => "Quartz",
            Self::VeryLightGrey => "Very light grey",
            Self::Orinoco => "Orinoco",
            Self::Tusk => "Tusk",
            Self::CapeHoney => "Cape honey",
            Self::Caramel => "Caramel",
            Self::RoseBud => "Rose bud",
            Self::Bittersweet => "Bittersweet",
            Self::RadicalRed => "Radical red",
            Self::MandarinOrange => "Mandarin Orange",
            Self::Flamingo => "Flamingo",
            Self::Buccaneer => "Buccaneer",
            Self::BreakerBay => "Breaker Bay",
            Self::Pelorous => "Pelorous",
            Self::ToryBlue => "Tory Blue",
            Self::Fiord => "Fiord",
            Self::Cinder => "Cinder",
            Self::Tolopea => "Tolopea",
            Self::Solitude => "Solitude",
            Self::Canary => "Canary",
            Self::WillowBrook => "Willow Brook",
            Self::Black => "Black",
            Self::Nordic => "Nordic",
            Self::CardinGreen => "Cardin Green",
            Self::Tangaroa => "Tangaroa",
            Self::Tiber => "Tiber",
            Self::BlackRussian => "Black Russian",
            Self::Nero => "Nero",
            Self::Marshland => "Marshland",
            Self::Maire => "Maire",
            Self::BlackMagic => "Black Magic",
            Self::CocoaBrown => "Cocoa Brown",
            Self::WoodBark => "Wood Bark",
            Self::SealBrown => "Seal Brown",
            Self::SealBrownDarker => "Seal Brown Darker",
            Self::SealBrownLight => "Seal Brown Light",
            Self::Cyprus => "Cyprus",
            Self::BlueWhale => "Blue Whale",
            Self::BlackPearl => "Black Pearl",
            Self::DarkTolopea => "Tolopea",
            Self::Woodsmoke => "Woodsmoke",
            Self::MaireTwo => "Maire 2",
        }
    }

    /// A fixed colour's value; `None` for [`Self::Theme`], which follows the
    /// palette.
    pub fn rgb(self) -> Option<[u8; 3]> {
        Some(match self {
            Self::Theme => return None,
            Self::Beige => [245, 241, 235],
            Self::Cruise => [187, 228, 229],
            Self::Scandal => [174, 216, 199],
            Self::MonteCarlo => [122, 203, 165],
            Self::HawkesBlue => [203, 218, 236],
            Self::Downy => [102, 210, 213],
            Self::Seagull => [99, 189, 207],
            Self::Quartz => [214, 208, 240],
            Self::VeryLightGrey => [206, 206, 206],
            Self::Orinoco => [209, 218, 190],
            Self::Tusk => [230, 225, 177],
            Self::CapeHoney => [254, 239, 169],
            Self::Caramel => [254, 210, 151],
            Self::RoseBud => [253, 154, 155],
            Self::Bittersweet => [253, 103, 105],
            Self::RadicalRed => [251, 70, 104],
            Self::MandarinOrange => [146, 32, 64],
            Self::Flamingo => [220, 110, 79],
            Self::Buccaneer => [100, 77, 82],
            Self::BreakerBay => [81, 126, 126],
            Self::Pelorous => [49, 144, 187],
            Self::ToryBlue => [53, 85, 138],
            Self::Fiord => [85, 98, 111],
            Self::Cinder => [29, 35, 38],
            Self::Tolopea => [48, 30, 52],
            Self::Solitude => [236, 240, 241],
            Self::Canary => [255, 254, 162],
            Self::WillowBrook => [231, 232, 210],
            Self::Black => [22, 23, 23],
            Self::Nordic => [15, 36, 36],
            Self::CardinGreen => [18, 38, 31],
            Self::Tangaroa => [17, 30, 39],
            Self::Tiber => [14, 33, 37],
            Self::BlackRussian => [31, 29, 37],
            Self::Nero => [33, 33, 33],
            Self::Marshland => [31, 33, 28],
            Self::Maire => [35, 35, 27],
            Self::BlackMagic => [38, 36, 25],
            Self::CocoaBrown => [38, 31, 23],
            Self::WoodBark => [38, 23, 23],
            Self::SealBrown => [38, 15, 16],
            Self::SealBrownDarker => [25, 5, 11],
            Self::SealBrownLight => [33, 16, 12],
            Self::Cyprus => [10, 29, 37],
            Self::BlueWhale => [13, 21, 35],
            Self::BlackPearl => [13, 15, 17],
            Self::DarkTolopea => [17, 11, 18],
            Self::Woodsmoke => [30, 31, 31],
            Self::MaireTwo => [35, 35, 31],
        })
    }

    /// The colour drawn under `palette`: [`Self::Theme`] is its chat colour,
    /// read at draw time so a theme switch or Omarchy reload shows at once.
    pub fn color32(self, palette: &crate::theme::Palette) -> egui::Color32 {
        match self.rgb() {
            Some([r, g, b]) => egui::Color32::from_rgb(r, g, b),
            None => palette.chat,
        }
    }
}

/// How long ZapWell may go without input before the app lock locks it:
/// WhatsApp Web's three choices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoLock {
    OneMinute,
    #[default]
    FifteenMinutes,
    OneHour,
}

impl AutoLock {
    pub const ALL: [AutoLock; 3] = [Self::OneMinute, Self::FifteenMinutes, Self::OneHour];

    pub fn duration(self) -> std::time::Duration {
        std::time::Duration::from_secs(match self {
            Self::OneMinute => 60,
            Self::FifteenMinutes => 15 * 60,
            Self::OneHour => 60 * 60,
        })
    }

    pub fn label(self, locale: crate::i18n::Locale) -> std::borrow::Cow<'static, str> {
        match self {
            Self::OneMinute => crate::i18n::gettext(locale, "After 1 minute"),
            Self::FifteenMinutes => crate::i18n::gettext(locale, "After 15 minutes"),
            Self::OneHour => crate::i18n::gettext(locale, "After 1 hour"),
        }
    }
}

/// Which chats show one notification, then stay quiet for ten minutes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationLimit {
    #[default]
    Off,
    Direct,
    Group,
    Both,
}

impl NotificationLimit {
    pub const ALL: [NotificationLimit; 4] = [Self::Off, Self::Direct, Self::Group, Self::Both];

    /// Whether a chat of this kind is limited.
    pub fn applies(self, is_group: bool) -> bool {
        match self {
            Self::Off => false,
            Self::Direct => !is_group,
            Self::Group => is_group,
            Self::Both => true,
        }
    }

    pub fn label(self, locale: crate::i18n::Locale) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Off => crate::i18n::gettext(locale, "Off"),
            Self::Direct => crate::i18n::gettext(locale, "Direct messages"),
            Self::Group => crate::i18n::gettext(locale, "Groups"),
            Self::Both => crate::i18n::gettext(locale, "Direct messages and groups"),
        }
    }
}

/// The sound a new-message notification makes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationSound {
    /// Pidgin's message sound, the default for new messages.
    #[default]
    #[serde(alias = "chime")]
    Receive,
    /// Pidgin's alert sound, the default for mentions and replies to us.
    #[serde(alias = "ripple")]
    Alert,
    /// Whatever the operating system plays for notifications.
    System,
    /// No sound.
    None,
    /// An audio file ZapWell plays itself.
    Custom(std::path::PathBuf),
}

/// A provider the assistant can talk to from this computer.
///
/// The serde names are the settings file's (`open_code_cli`), while
/// [`Self::id`] is the shorter name the keyring entry and the interface use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectProviderKind {
    /// The `opencode` command-line tool, run on this computer.
    #[default]
    OpenCodeCli,
    /// Antigravity's `agy` command-line tool.
    AgyCli,
    /// An `opencode serve` instance on this computer.
    OpenCodeServe,
    /// Ollama's own HTTP API.
    Ollama,
    /// LM Studio's OpenAI-compatible API.
    LmStudio,
    /// OpenAI's API.
    OpenAi,
    /// Anthropic's API.
    Anthropic,
    /// Google Gemini's API.
    Gemini,
    /// OpenRouter's API.
    OpenRouter,
    /// Any other OpenAI-compatible endpoint, local or remote.
    CustomOpenAi,
}

impl DirectProviderKind {
    /// Every provider, in the order Settings offers them.
    pub const ALL: [Self; 10] = [
        Self::OpenCodeCli,
        Self::AgyCli,
        Self::OpenCodeServe,
        Self::Ollama,
        Self::LmStudio,
        Self::OpenAi,
        Self::Anthropic,
        Self::Gemini,
        Self::OpenRouter,
        Self::CustomOpenAi,
    ];

    /// The stable name of the keyring entry and the interface.
    pub const fn id(&self) -> &'static str {
        match self {
            Self::OpenCodeCli => "opencode-cli",
            Self::AgyCli => "agy-cli",
            Self::OpenCodeServe => "opencode-serve",
            Self::Ollama => "ollama",
            Self::LmStudio => "lm-studio",
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::OpenRouter => "openrouter",
            Self::CustomOpenAi => "custom-openai",
        }
    }

    /// The name Settings shows.
    pub const fn label(&self) -> &'static str {
        match self {
            Self::OpenCodeCli => "OpenCode CLI",
            Self::AgyCli => "Antigravity CLI (agy)",
            Self::OpenCodeServe => "OpenCode serve",
            Self::Ollama => "Ollama",
            Self::LmStudio => "LM Studio",
            Self::OpenAi => "OpenAI",
            Self::Anthropic => "Anthropic",
            Self::Gemini => "Gemini",
            Self::OpenRouter => "OpenRouter",
            Self::CustomOpenAi => "OpenAI-compatible",
        }
    }

    /// Whether the provider runs on this computer, so no request leaves it.
    pub const fn is_local(&self) -> bool {
        matches!(
            self,
            Self::OpenCodeCli | Self::AgyCli | Self::OpenCodeServe | Self::Ollama | Self::LmStudio
        )
    }

    /// Whether the provider is a command-line tool on this computer. Such a
    /// tool keeps its own history, and its conversation runs never answer
    /// automatically.
    pub const fn is_cli(&self) -> bool {
        matches!(self, Self::OpenCodeCli | Self::AgyCli)
    }

    /// Whether the provider cannot answer without an API key.
    pub const fn needs_api_key(&self) -> bool {
        matches!(
            self,
            Self::OpenAi | Self::Anthropic | Self::Gemini | Self::OpenRouter
        )
    }

    /// Whether an API key may be stored for the provider. A custom
    /// OpenAI-compatible server may want one, or may not need one at all.
    pub const fn accepts_api_key(&self) -> bool {
        self.needs_api_key() || matches!(self, Self::CustomOpenAi)
    }

    /// Whether the reader may change the address the provider is reached at.
    pub const fn uses_base_url(&self) -> bool {
        matches!(
            self,
            Self::OpenCodeServe | Self::Ollama | Self::LmStudio | Self::CustomOpenAi
        )
    }

    /// The address used when none was chosen. A command-line tool has none.
    pub const fn default_base_url(&self) -> &'static str {
        match self {
            Self::OpenCodeCli | Self::AgyCli => "",
            Self::OpenCodeServe => "http://127.0.0.1:4096",
            Self::Ollama => "http://127.0.0.1:11434",
            Self::LmStudio => "http://127.0.0.1:1234/v1",
            Self::OpenAi => "https://api.openai.com/v1",
            Self::Anthropic => "https://api.anthropic.com",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::CustomOpenAi => "http://127.0.0.1:8000/v1",
        }
    }
}

/// How the direct mode turns a voice message into text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioTranscriptionMode {
    /// The transcription endpoint, else the chosen model, else a local tool.
    #[default]
    Auto,
    /// An OpenAI-compatible transcription endpoint, such as Whisper's.
    WhisperApi,
    /// The chosen chat model itself, given the audio.
    Multimodal,
    /// A command-line tool on this computer.
    LocalCli,
    /// Voice messages are not transcribed.
    Disabled,
}

impl AudioTranscriptionMode {
    /// Every mode, in the order Settings offers them.
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::WhisperApi,
        Self::Multimodal,
        Self::LocalCli,
        Self::Disabled,
    ];

    /// The stable name of the interface.
    pub const fn id(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::WhisperApi => "whisper-api",
            Self::Multimodal => "multimodal",
            Self::LocalCli => "local-cli",
            Self::Disabled => "disabled",
        }
    }

    /// The name Settings shows.
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Auto => "Automático",
            Self::WhisperApi => "Whisper API",
            Self::Multimodal => "Modelo multimodal",
            Self::LocalCli => "Neste computador",
            Self::Disabled => "Desativado",
        }
    }
}

/// The shortest and longest wait between automatic answers in one chat.
pub const CHAT_AUTO_REPLY_MIN_COOLDOWN_SECS: u32 = 15;
pub const CHAT_AUTO_REPLY_MAX_COOLDOWN_SECS: u32 = 3600;
/// The wait used when a chat's own rule names none.
pub const CHAT_AUTO_REPLY_DEFAULT_COOLDOWN_SECS: u32 = 60;

/// What the assistant does with a new message in one chat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatAutoReplyMode {
    /// The assistant stays out of the chat.
    #[default]
    Off,
    /// The assistant writes a draft for the person to send.
    Draft,
    /// The assistant answers without the person typing.
    AutoSend,
}

impl ChatAutoReplyMode {
    /// Every mode, in the order Settings offers them.
    pub const ALL: [Self; 3] = [Self::Off, Self::Draft, Self::AutoSend];

    /// The stable name the archive store.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Draft => "draft",
            Self::AutoSend => "auto_send",
        }
    }

    /// The mode a stored or received name names, when it names one.
    pub fn from_id(value: &str) -> Option<Self> {
        match value.trim() {
            "off" => Some(Self::Off),
            "draft" => Some(Self::Draft),
            "auto_send" => Some(Self::AutoSend),
            _ => None,
        }
    }

    /// The name Settings shows.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Desligada",
            Self::Draft => "Rascunho automático",
            Self::AutoSend => "Envio automático",
        }
    }

    /// The short name a chat header's picker shows.
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Off => "Desligada",
            Self::Draft => "Rascunho",
            Self::AutoSend => "Automático",
        }
    }

    /// Whether the assistant does anything in a chat with this mode.
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// What the assistant may do in one chat, as the archive keeps it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatAutoReplyRule {
    /// The chat's own choice.
    pub mode: ChatAutoReplyMode,
    /// Whether a group may be answered; one-to-one chats ignore it.
    pub allow_group: bool,
    /// The wait between answers, or `None` for the account's own.
    pub cooldown_secs: Option<u32>,
}

impl ChatAutoReplyRule {
    /// Whether the assistant does anything in this chat.
    pub const fn is_active(self) -> bool {
        self.mode.is_active()
    }

    /// The wait this rule really enforces, kept inside the bounds Settings offers.
    pub fn effective_cooldown_secs(self) -> u32 {
        self.cooldown_secs
            .unwrap_or(CHAT_AUTO_REPLY_DEFAULT_COOLDOWN_SECS)
            .clamp(
                CHAT_AUTO_REPLY_MIN_COOLDOWN_SECS,
                CHAT_AUTO_REPLY_MAX_COOLDOWN_SECS,
            )
    }
}

/// The most permanent AI rules the reader may keep.
pub const AI_RULE_LIMIT: usize = 20;
/// The most characters one permanent AI rule may carry.
pub const AI_RULE_CHARS: usize = 500;
/// The shortest and longest conversation text one AI request may read.
pub const AI_CONTEXT_CHARS_MIN: u32 = 500;
pub const AI_CONTEXT_CHARS_MAX: u32 = 40_000;
/// The conversation text one AI request reads until the reader changes it.
pub const AI_CONTEXT_CHARS_DEFAULT: u32 = 8_000;

/// One permanent rule for the AI: a free-text preference every request
/// follows, before the persona and after ZapWell's own protections.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiRule {
    pub text: String,
    pub enabled: bool,
}

impl Default for AiRule {
    fn default() -> Self {
        Self {
            text: String::new(),
            enabled: true,
        }
    }
}

impl fmt::Debug for AiRule {
    /// A rule is the reader's own writing; it never reaches a log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiRule")
            .field(
                "text",
                &format_args!("<{} chars>", self.text.chars().count()),
            )
            .field("enabled", &self.enabled)
            .finish()
    }
}

/// The personal AI assist's settings. API keys are not here: they live in
/// the OS keyring ([`crate::ai`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettings {
    /// Whether the assist's buttons and settings are offered.
    pub enabled: bool,
    /// The provider the assistant talks to.
    #[serde(default)]
    pub direct_provider: DirectProviderKind,
    /// The address the direct provider is reached at; `None` uses the
    /// provider's own default.
    #[serde(default)]
    pub direct_base_url: Option<String>,
    /// The model the direct provider should use; `None` asks it for one.
    #[serde(default)]
    pub direct_model: Option<String>,
    /// The persona document every account reads, unless an account names its
    /// own.
    #[serde(default)]
    pub persona_path: Option<String>,
    /// The permanent rules every request follows, in the reader's order.
    #[serde(default)]
    pub rules: Vec<AiRule>,
    /// How many messages of the conversation a reply draft may read.
    pub context_limit: u16,
    /// How many characters of that conversation one request may read. Media
    /// placeholders and transcripts count; older messages are left out whole.
    pub context_chars: u32,
    /// How long one request may take.
    pub timeout_secs: u16,
    /// Whether a reply draft may read the text of the conversation's voice
    /// messages, transcribed here.
    pub include_audio_transcripts: bool,
    /// How the direct mode turns a voice message into text.
    #[serde(default)]
    pub audio_transcription_mode: AudioTranscriptionMode,
    /// The transcription endpoint's address. Empty follows the direct
    /// provider's own default (OpenAI, or Groq when `audio_whisper_model`
    /// names a Groq model).
    pub audio_whisper_base_url: String,
    /// The transcription model. Empty uses the endpoint's own default, which
    /// is `whisper-1` for OpenAI.
    pub audio_whisper_model: String,
    /// The model a local `whisper` tool loads. Empty uses its own default.
    pub audio_whisper_cli_model: String,
    /// Whether the assist may search the web and read a linked page for
    /// `/pesquisa` and `/link`. Off, neither leaves this computer.
    pub web_search_enabled: bool,
    /// Stops every automatic answer on this account at once, without touching
    /// each chat's own rule.
    pub auto_reply_paused: bool,
    /// The wait between automatic answers in one chat when its rule names
    /// none.
    pub auto_reply_cooldown_secs: u32,
    /// The most automatic answers one chat may send in an hour.
    pub auto_reply_max_per_hour: u32,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            direct_provider: DirectProviderKind::OpenCodeCli,
            direct_base_url: None,
            direct_model: None,
            persona_path: None,
            rules: Vec::new(),
            context_limit: 40,
            context_chars: AI_CONTEXT_CHARS_DEFAULT,
            timeout_secs: 180,
            include_audio_transcripts: false,
            audio_transcription_mode: AudioTranscriptionMode::Auto,
            audio_whisper_base_url: String::new(),
            audio_whisper_model: String::new(),
            audio_whisper_cli_model: String::new(),
            web_search_enabled: true,
            auto_reply_paused: false,
            auto_reply_cooldown_secs: CHAT_AUTO_REPLY_DEFAULT_COOLDOWN_SECS,
            auto_reply_max_per_hour: 12,
        }
    }
}

impl AiSettings {
    /// The enabled permanent rules, normalized and deduplicated, in the
    /// reader's order.
    pub fn effective_rules(&self) -> Vec<String> {
        crate::ai::rules::effective(&self.rules)
    }

    /// How many characters of the conversation one request may read, kept
    /// inside the bounds Settings offers.
    pub fn effective_context_chars(&self) -> usize {
        usize::try_from(
            self.context_chars
                .clamp(AI_CONTEXT_CHARS_MIN, AI_CONTEXT_CHARS_MAX),
        )
        .unwrap_or(AI_CONTEXT_CHARS_MIN as usize)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// [`SETTINGS_VERSION`] when written; missing, and so 0, in older files.
    #[serde(default)]
    pub version: u32,
    pub theme: ThemeChoice,
    /// Whether a `"system"` theme is really Messages. The file says
    /// `"system"` for Messages, which releases before it read as Follow
    /// system instead of rejecting the whole file; this marks the rest.
    #[serde(skip_serializing)]
    pub(crate) messages_theme: bool,
    /// The interface's typeface.
    pub font: FontChoice,
    /// Windows and Linux: draw ZapWell's own title bar and window buttons
    /// instead of the desktop's. Off by default: on some Intel graphics
    /// drivers a frameless window shows a black band at the top and its
    /// clicks land below where they are drawn (Spotifast #348, #554).
    pub custom_titlebar: bool,
    /// Interface language. `None` follows the operating system's locale.
    pub interface_language: Option<crate::i18n::Locale>,
    /// Filename of the selected local JSON palette.
    pub custom_theme: Option<String>,
    #[serde(
        default,
        deserialize_with = "fastframe_theme::read_cached_theme",
        skip_serializing_if = "Option::is_none"
    )]
    pub custom_theme_cache: Option<crate::theme::CustomTheme>,
    #[serde(
        default,
        deserialize_with = "fastframe_theme::read_cached_theme",
        skip_serializing_if = "Option::is_none"
    )]
    pub system_theme_cache: Option<crate::theme::CustomTheme>,
    /// egui zoom factor.
    pub zoom: f32,
    pub sidebar_width: f32,
    /// Width of the search pane beside the open chat.
    pub search_pane_width: f32,
    /// Width of the info panel beside the open chat.
    pub info_pane_width: f32,
    /// Whether Enter sends. Off, Enter adds a line and Ctrl+Enter (Cmd+Enter
    /// on macOS) sends.
    pub enter_sends: bool,
    /// Correct common Portuguese typos and missing accents when a word is
    /// finished. Local and table-based; off by default because it changes
    /// what the reader typed and only speaks Portuguese.
    pub autocorrect: bool,
    /// Send read receipts, subject to the account privacy setting.
    pub send_read_receipts: bool,
    /// Send typing state while composing.
    pub send_typing: bool,
    /// Download attachments when they enter view instead of on click.
    #[serde(alias = "auto_download_images")]
    pub auto_download: bool,
    /// Show the default doodle wallpaper behind conversations.
    pub show_wallpaper: bool,
    /// Colour selected in the wallpaper picker.
    pub wallpaper_color: WallpaperColor,
    /// Colour selected for the dark wallpaper picker.
    pub dark_wallpaper_color: WallpaperColor,
    /// ZapWell's own copy of the chosen wallpaper image, drawn in place of the
    /// colour and doodles in light and dark mode alike.
    pub wallpaper_image: Option<std::path::PathBuf>,
    /// Last open chat, restored at startup.
    pub last_chat: Option<String>,
    /// The hint bar under the composer, hidden with its × and shown again
    /// from the Keyboard shortcuts dialog.
    pub show_shortcut_hints: bool,
    /// Recently used emoji, newest first.
    pub recent_emoji: Vec<String>,
    /// Emoji reaction usage on this device, most-used first (recent breaks ties).
    pub reaction_emoji: Vec<(String, u32)>,
    /// User GIPHY API key. Empty uses the optional built-in key.
    pub giphy_key: String,
    /// Keep the app linked in the tray when the window closes. On macOS,
    /// where a closed ZapWell always stays in the Dock, whether it has a
    /// menu-bar item.
    pub keep_running_in_background: bool,
    /// Desktop notifications while away from the chat.
    pub notifications: bool,
    /// Notifications name the chat and sender and show the message. Off,
    /// every one says only "New message", as behind the app lock.
    pub notification_content: bool,
    /// Sound for new messages, in one-to-one chats and groups alike.
    pub message_sound: NotificationSound,
    /// Sound for group messages that mention us or reply to one of ours, as
    /// Pidgin alerts when someone says your name in a chat.
    pub mention_sound: NotificationSound,
    /// Play the message sound for ordinary group messages. Mentions and
    /// replies to us sound either way.
    pub group_sounds: bool,
    /// Folder for new downloads. `None` keeps them in the cache. Files
    /// already downloaded stay where they are when this changes.
    pub download_folder: Option<std::path::PathBuf>,
    /// Archived chats stay archived when a message arrives or is sent, as
    /// with the phone's "Keep chats archived". Off, a new message brings the
    /// chat back to the list.
    pub keep_chats_archived: bool,
    /// Proxy for WhatsApp, media, and updates, such as
    /// `socks5h://127.0.0.1:9050`. Empty follows `ALL_PROXY` / `HTTPS_PROXY`.
    pub proxy: String,
    /// The personal AI assist and the provider it talks to.
    #[serde(default)]
    pub ai: AiSettings,
    /// Ask GitHub once a day whether a newer release exists. On by default:
    /// releases are signed with ZapWell's publisher key, and only a signed
    /// one that lists this platform is announced.
    pub check_for_updates: bool,
    /// Download signed updates in the background; restarting remains explicit.
    pub download_updates_automatically: bool,
    /// Voice and audio playback speed multiplier.
    pub voice_speed: f32,
    /// Pause other apps' media while recording, or while a voice message,
    /// audio, or video plays with sound.
    pub pause_other_media: bool,
    /// The two switches `pause_other_media` replaced, read once and folded
    /// into it by [`Settings::load`].
    #[serde(skip_serializing)]
    pub pause_media_while_recording: Option<bool>,
    #[serde(skip_serializing)]
    pub pause_media_while_playing: Option<bool>,
    /// The last choice of the new-contact dialog's "Save to phone" box, which
    /// starts the next one and applies when a contact is renamed.
    pub save_contacts_to_phone: bool,
    /// Legacy plaintext code, accepted once and rewritten as a verifier.
    #[serde(skip_serializing)]
    pub chat_lock_code: Option<String>,
    /// Salted PBKDF2 verifier for the local locked-chats code, `salt$hash`.
    pub chat_lock_code_hash: Option<String>,
    /// The one-time locked-chat code hint has been opened.
    pub chat_lock_hint_dismissed: bool,
    /// Salted, slow verifier of the app lock password
    /// ([`crate::app_lock::verifier`]); `None` leaves the app lock off.
    pub app_lock_hash: Option<String>,
    /// How long ZapWell may go unused before the app lock locks it.
    pub app_lock_after: AutoLock,
    /// Last window width in logical pixels (points at zoom 1), remembered
    /// across restarts; see [`fastframe_shell::window::Geometry`]. `None`
    /// uses the default size.
    pub window_width: Option<f32>,
    /// Last window height in logical pixels. See [`Self::window_width`].
    pub window_height: Option<f32>,
    /// Last window position in logical pixels, as
    /// `ViewportBuilder::with_position` takes it. `None` lets the window
    /// manager place the window, which is also the case on Wayland where the
    /// position is not known.
    pub window_x: Option<f32>,
    /// Last window vertical position. See [`Self::window_x`].
    pub window_y: Option<f32>,
    /// Whether the window was maximized when it last closed.
    pub window_maximized: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            theme: ThemeChoice::System,
            messages_theme: false,
            font: FontChoice::System,
            custom_titlebar: false,
            interface_language: None,
            custom_theme: None,
            custom_theme_cache: None,
            system_theme_cache: None,
            zoom: 1.0,
            sidebar_width: 300.0,
            search_pane_width: 380.0,
            info_pane_width: 380.0,
            enter_sends: true,
            autocorrect: false,
            send_read_receipts: true,
            send_typing: true,
            auto_download: true,
            show_wallpaper: true,
            wallpaper_color: WallpaperColor::Theme,
            dark_wallpaper_color: WallpaperColor::Theme,
            wallpaper_image: None,
            last_chat: None,
            show_shortcut_hints: true,
            recent_emoji: Vec::new(),
            reaction_emoji: Vec::new(),
            giphy_key: String::new(),
            keep_running_in_background: true,
            notifications: true,
            notification_content: true,
            message_sound: NotificationSound::Receive,
            mention_sound: NotificationSound::Alert,
            group_sounds: true,
            download_folder: None,
            keep_chats_archived: true,
            proxy: String::new(),
            ai: AiSettings::default(),
            check_for_updates: true,
            download_updates_automatically: true,
            save_contacts_to_phone: true,
            voice_speed: 1.0,
            pause_other_media: true,
            pause_media_while_recording: None,
            pause_media_while_playing: None,
            chat_lock_code: None,
            chat_lock_code_hash: None,
            chat_lock_hint_dismissed: false,
            app_lock_hash: None,
            app_lock_after: AutoLock::default(),
            window_width: None,
            window_height: None,
            window_x: None,
            window_y: None,
            window_maximized: false,
        }
    }
}

/// The settings file's format. Files without a version predate it and are
/// migrated once by [`Settings::load`]:
///
/// 1. The wallpaper colours that were the defaults (Beige, and Black in dark
///    mode) become [`WallpaperColor::Theme`], the new default.
/// 2. Update checks and automatic downloads were off in this fork while its
///    releases were unsigned; releases are signed now, so both turn on. The
///    old `false` was the default, not a choice, so it is replaced once.
/// 3. The panel connection's fields left the AI settings. Files that still
///    carry them load with those keys ignored and are rewritten scrubbed
///    once; no panel value is carried into a direct choice.
pub const SETTINGS_VERSION: u32 = 3;

/// Optional build-time GIPHY key from `ZAPWELL_GIPHY_KEY`.
/// The previous name remains accepted for existing build setups.
pub const BUILT_IN_GIPHY_KEY: Option<&str> = match option_env!("ZAPWELL_GIPHY_KEY") {
    Some(key) if !key.is_empty() => Some(key),
    _ => option_env!("FASTSAPP_GIPHY_KEY"),
};

impl Settings {
    pub fn wallpaper_color_for(&self, dark: bool) -> WallpaperColor {
        if dark {
            self.dark_wallpaper_color
        } else {
            self.wallpaper_color
        }
    }

    /// The wallpaper colour for `palette`, with Theme resolved against it.
    pub fn wallpaper_background(&self, palette: &crate::theme::Palette) -> egui::Color32 {
        self.wallpaper_color_for(palette.dark).color32(palette)
    }

    pub(crate) fn cached_palette(&self) -> Option<crate::theme::Palette> {
        let theme = if self.custom_theme.is_some() {
            self.custom_theme_cache.as_ref()
        } else if self.theme == ThemeChoice::System {
            self.system_theme_cache.as_ref()
        } else {
            None
        };
        theme.map(|theme| theme.palette)
    }

    /// Returns the user key, built-in key, or `None`.
    pub fn effective_giphy_key(&self) -> Option<String> {
        let own = self.giphy_key.trim();
        if !own.is_empty() {
            return Some(own.to_owned());
        }
        BUILT_IN_GIPHY_KEY
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(str::to_owned)
    }

    /// The remembered window geometry for the next window. A size or
    /// position counts only when both of its values are there.
    pub fn window_geometry(&self) -> fastframe_shell::window::Geometry {
        fastframe_shell::window::Geometry {
            size: self
                .window_width
                .zip(self.window_height)
                .map(<[f32; 2]>::from),
            position: self.window_x.zip(self.window_y).map(<[f32; 2]>::from),
            maximized: self.window_maximized,
        }
    }

    /// Stores the window geometry in the settings' own fields.
    pub fn set_window_geometry(&mut self, geometry: fastframe_shell::window::Geometry) {
        (self.window_width, self.window_height) = geometry.size.map(|[w, h]| (w, h)).unzip();
        (self.window_x, self.window_y) = geometry.position.map(|[x, y]| (x, y)).unzip();
        self.window_maximized = geometry.maximized;
    }

    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(contents) => match serde_json::from_str::<Self>(&contents) {
                Ok(mut settings) => {
                    // A file from before this version's format is written
                    // back once, so the next load does not migrate it again.
                    let mut rewrite = settings.version < SETTINGS_VERSION;
                    settings.migrate();
                    settings.fold_legacy_media_pause();
                    if let Some(code) = settings.chat_lock_code.take() {
                        settings.set_chat_lock_code(Some(&code));
                        rewrite = true;
                    }
                    if rewrite && let Err(error) = settings.save(path) {
                        log::warn!("could not rewrite the settings file: {error}");
                    }
                    settings
                }
                Err(_error) => {
                    log::warn!("settings file is unreadable, using defaults");
                    Self::default()
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => {
                log::warn!("could not read settings: {error}");
                Self::default()
            }
        }
    }

    /// Replaces the settings file whole, never leaving it half written.
    /// Waits for the disk, so never on the thread that draws the window:
    /// there, [`Self::save_to`].
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        fastframe_file::write_private(path, self.contents()?)
    }

    /// Hands the settings file to `files`, which replaces it off this thread.
    pub fn save_to(&self, files: &fastframe_file::Writer, path: &Path) -> std::io::Result<()> {
        files.write(path, self.contents()?, fastframe_file::Access::Private);
        Ok(())
    }

    fn contents(&self) -> std::io::Result<String> {
        serde_json::to_string_pretty(&self.to_file()?).map_err(std::io::Error::other)
    }

    /// The settings as the file stores them: Messages is written as Follow
    /// system plus a mark, so older releases still read the file.
    fn to_file(&self) -> std::io::Result<serde_json::Value> {
        let mut value = serde_json::to_value(self).map_err(std::io::Error::other)?;
        if self.theme == ThemeChoice::Messages
            && let Some(fields) = value.as_object_mut()
        {
            fields.insert("theme".into(), serde_json::to_value(ThemeChoice::System)?);
            fields.insert("messages_theme".into(), true.into());
        }
        Ok(value)
    }

    /// Brings a file written before [`SETTINGS_VERSION`] up to date. Each
    /// step runs once: the next save records the version, so a colour chosen
    /// again afterwards is kept.
    fn migrate(&mut self) {
        if std::mem::take(&mut self.messages_theme) && self.theme == ThemeChoice::System {
            self.theme = ThemeChoice::Messages;
        }
        if self.version < 1 {
            // Old files store every field, so a default colour cannot be told
            // from a chosen one; the old defaults move to the new one.
            if self.wallpaper_color == WallpaperColor::Beige {
                self.wallpaper_color = WallpaperColor::Theme;
            }
            if self.dark_wallpaper_color == WallpaperColor::Black {
                self.dark_wallpaper_color = WallpaperColor::Theme;
            }
        }
        if self.version < 2 {
            // The old `false` was this fork's default while its releases were
            // unsigned, not a choice, so both switches turn on once. A `false`
            // written after this version is kept.
            self.check_for_updates = true;
            self.download_updates_automatically = true;
        }
        // Version 3 needs no step of its own: the fields the removed panel
        // connection wrote are gone, so the load above already ignored
        // those keys (whatever type they held) and the rewrite this version
        // triggers stores the file without them. In particular the panel
        // model is not carried into `direct_model`.
        crate::ai::rules::sanitize(&mut self.ai.rules);
        self.version = self.version.max(SETTINGS_VERSION);
    }

    /// Folds the former recording and playback switches into
    /// `pause_other_media`. A file that still has them was last written by a
    /// version without the merged switch, so they win: media keeps pausing
    /// only if neither was turned off, which never pauses music for someone
    /// who asked it not to be. The next save drops them.
    fn fold_legacy_media_pause(&mut self) {
        let recording = self.pause_media_while_recording.take();
        let playing = self.pause_media_while_playing.take();
        if recording.is_some() || playing.is_some() {
            self.pause_other_media = recording.unwrap_or(true) && playing.unwrap_or(true);
        }
    }

    pub fn set_chat_lock_code(&mut self, code: Option<&str>) {
        self.chat_lock_code = None;
        self.chat_lock_code_hash = code
            .map(str::trim)
            .filter(|code| !code.is_empty())
            .map(Self::chat_lock_verifier);
    }

    /// Checking is deliberately slow, so callers memoize the answer.
    pub fn verifies_chat_lock_code(&self, code: &str) -> bool {
        let Some((salt, expected)) = self
            .chat_lock_code_hash
            .as_deref()
            .and_then(|stored| stored.split_once('$'))
        else {
            return false;
        };
        let (Some(salt), Some(expected)) = (unhex(salt), unhex(expected)) else {
            return false;
        };
        ring::pbkdf2::verify(
            ring::pbkdf2::PBKDF2_HMAC_SHA256,
            CHAT_LOCK_ROUNDS,
            &salt,
            code.trim().as_bytes(),
            &expected,
        )
        .is_ok()
    }

    /// `salt$hash`, both hex. Codes are short enough to be guessed offline,
    /// so the stored form is salted and slow rather than a bare digest.
    fn chat_lock_verifier(code: &str) -> String {
        let salt: [u8; 16] = ring::rand::generate(&ring::rand::SystemRandom::new())
            .expect("the system random generator is unavailable")
            .expose();
        let mut hash = [0u8; 32];
        ring::pbkdf2::derive(
            ring::pbkdf2::PBKDF2_HMAC_SHA256,
            CHAT_LOCK_ROUNDS,
            &salt,
            code.as_bytes(),
            &mut hash,
        );
        format!("{}${}", hex(&salt), hex(&hash))
    }
}

/// Preferences that belong to one WhatsApp account.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountSettings {
    pub send_read_receipts: bool,
    pub send_typing: bool,
    #[serde(alias = "auto_download_images")]
    pub auto_download: bool,
    pub last_chat: Option<String>,
    pub notifications: bool,
    /// Which chats notify once, then stay quiet for ten minutes.
    pub limit_notifications: NotificationLimit,
    pub save_contacts_to_phone: bool,
    /// This account's copy of the chosen chat wallpaper image.
    pub wallpaper_image: Option<std::path::PathBuf>,
    /// Whether this account's phone is asked for older history in the
    /// background. Off by default: it asks the phone for history nobody
    /// scrolled to, so an account that has never turned it on does not.
    pub history_prefetch: bool,
    /// The chip or label the chat list last showed, as
    /// [`crate::model::ListFilter::key`] writes it; `None` shows every chat.
    pub list_filter: Option<String>,
    /// The chip the Calls page last showed, as
    /// [`crate::model::CallFilter::key`] writes it; `None` shows every call.
    pub call_filter: Option<String>,
    /// The persona document this account reads instead of the shared one.
    #[serde(default)]
    pub ai_persona_path: Option<String>,
}

impl Default for AccountSettings {
    fn default() -> Self {
        Self {
            send_read_receipts: true,
            send_typing: true,
            auto_download: true,
            last_chat: None,
            notifications: true,
            limit_notifications: NotificationLimit::Off,
            save_contacts_to_phone: true,
            wallpaper_image: None,
            history_prefetch: false,
            list_filter: None,
            call_filter: None,
            ai_persona_path: None,
        }
    }
}

impl AccountSettings {
    pub fn from_legacy(settings: &Settings) -> Self {
        Self {
            send_read_receipts: settings.send_read_receipts,
            send_typing: settings.send_typing,
            auto_download: settings.auto_download,
            last_chat: settings.last_chat.clone(),
            notifications: settings.notifications,
            limit_notifications: NotificationLimit::Off,
            save_contacts_to_phone: settings.save_contacts_to_phone,
            wallpaper_image: settings.wallpaper_image.clone(),
            history_prefetch: false,
            list_filter: None,
            call_filter: None,
            ai_persona_path: None,
        }
    }

    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(contents) => serde_json::from_str(&contents).unwrap_or_else(|error| {
                log::warn!("account settings are unreadable, using the defaults: {error}");
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    /// Replaces the file whole, waiting for the disk: only before the
    /// window's thread is running (the first account's migration).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let contents = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        fastframe_file::write(path, contents)
    }

    /// Hands the file to `files`, which replaces it off this thread.
    pub fn save_to(&self, files: &fastframe_file::Writer, path: &Path) -> std::io::Result<()> {
        let contents = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        files.write(path, contents, fastframe_file::Access::Default);
        Ok(())
    }
}

/// Which accounts exist on this computer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AccountRoster {
    pub next_id: u32,
    pub active: String,
    pub order: Vec<String>,
}

impl Default for AccountRoster {
    fn default() -> Self {
        Self {
            next_id: 2,
            active: "1".into(),
            order: vec!["1".into()],
        }
    }
}

impl AccountRoster {
    pub fn load(path: &Path) -> std::io::Result<Self> {
        let mut roster = match std::fs::read_to_string(path) {
            Ok(contents) => serde_json::from_str(&contents).map_err(std::io::Error::other)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => return Err(error),
        };
        roster.sanitize();
        Ok(roster)
    }

    /// Drops ids that cannot be folder names, so a hand-edited file cannot
    /// point state or a later delete at an arbitrary path. Keeps the first
    /// spelling of a repeated id so two workers never share one archive.
    pub fn sanitize(&mut self) {
        let mut seen = HashSet::new();
        self.order
            .retain(|id| crate::model::AccountId::is_safe(id) && seen.insert(id.clone()));
        if !self.order.iter().any(|id| id == &self.active) {
            self.active = self.order.first().cloned().unwrap_or_else(|| "1".into());
        }
        let highest = self
            .order
            .iter()
            .filter_map(|id| id.parse::<u32>().ok())
            .max()
            .unwrap_or(1);
        self.next_id = self.next_id.max(highest + 1).max(2);
    }

    /// Hands the file to `files`, which replaces it off this thread.
    pub fn save_to(&self, files: &fastframe_file::Writer, path: &Path) -> std::io::Result<()> {
        let contents = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        files.write(path, contents, fastframe_file::Access::Default);
        Ok(())
    }

    pub fn allocate(&mut self) -> crate::model::AccountId {
        let id = crate::model::AccountId(self.next_id.to_string());
        self.next_id += 1;
        self.order.push(id.0.clone());
        self.active = id.0.clone();
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_defaults_to_follow_system_for_new_and_missing_settings() {
        assert_eq!(ThemeChoice::default(), ThemeChoice::System);
        assert_eq!(Settings::default().theme, ThemeChoice::System);

        let dir = tempfile::tempdir().unwrap();
        let missing_path = dir.path().join("missing-settings.json");
        assert_eq!(Settings::load(&missing_path).theme, ThemeChoice::System);

        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        assert_eq!(Settings::load(&path).theme, ThemeChoice::System);
    }

    #[test]
    fn explicitly_saved_themes_survive_load_and_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");

        for theme in [
            ThemeChoice::Dark,
            ThemeChoice::Light,
            ThemeChoice::System,
            ThemeChoice::Messages,
        ] {
            let settings = Settings {
                theme,
                ..Settings::default()
            };
            settings.save(&path).unwrap();
            assert_eq!(Settings::load(&path).theme, theme);
        }
    }

    #[test]
    fn earlier_bundled_sound_names_still_load() {
        let settings: Settings =
            serde_json::from_str(r#"{"message_sound":"chime","mention_sound":"ripple"}"#).unwrap();
        assert_eq!(settings.message_sound, NotificationSound::Receive);
        assert_eq!(settings.mention_sound, NotificationSound::Alert);
    }

    #[test]
    fn the_former_group_sound_gives_way_to_mentions_and_quiet_groups() {
        // Group sound used to play for every group message; it is dropped,
        // and groups follow the message sound until they are silenced.
        let settings: Settings =
            serde_json::from_str(r#"{"message_sound":"system","group_sound":"none"}"#).unwrap();
        assert_eq!(settings.message_sound, NotificationSound::System);
        assert_eq!(settings.mention_sound, NotificationSound::Alert);
        assert!(settings.group_sounds);
    }

    /// Settings written before the font could be chosen draw with the
    /// platform's; the choice is saved by name.
    #[test]
    fn the_font_defaults_to_the_platform_and_is_saved_by_name() {
        let older: Settings = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
        assert_eq!(older.font, FontChoice::System);
        let chosen: Settings = serde_json::from_str(r#"{"font":"inter"}"#).unwrap();
        assert_eq!(chosen.font, FontChoice::Inter);
        let saved = serde_json::to_value(&chosen).unwrap();
        assert_eq!(saved["font"], "inter");
    }

    /// Autocorrect is opt-in, so an older file keeps it off, and the choice
    /// keeps a stable JSON key.
    #[test]
    fn autocorrect_is_off_by_default_and_keeps_its_key() {
        assert!(!Settings::default().autocorrect);
        let older: Settings = serde_json::from_str("{}").unwrap();
        assert!(!older.autocorrect);
        let chosen: Settings = serde_json::from_str(r#"{"autocorrect":true}"#).unwrap();
        assert!(chosen.autocorrect);
        let saved = serde_json::to_value(&chosen).unwrap();
        assert_eq!(saved["autocorrect"], true);
    }

    /// The Messages theme is saved by name, and palettes cached before
    /// bubble styles existed keep WhatsApp's bubbles.
    #[test]
    fn messages_theme_round_trips_and_old_palettes_keep_whatsapp_bubbles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let settings = Settings {
            theme: ThemeChoice::Messages,
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        // Releases before Messages read the file, and see Follow system.
        let written: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written["theme"], "system");
        assert_eq!(written["messages_theme"], true);
        assert_eq!(Settings::load(&path).theme, ThemeChoice::Messages);
        // Follow system stays Follow system, without the mark.
        let system = Settings {
            theme: ThemeChoice::System,
            ..Settings::default()
        };
        system.save(&path).unwrap();
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("messages_theme")
        );
        assert_eq!(Settings::load(&path).theme, ThemeChoice::System);
        // Files written by development builds before this still load.
        let parsed: Settings = serde_json::from_str(r#"{"theme":"messages"}"#).expect("parses");
        assert_eq!(parsed.theme, ThemeChoice::Messages);
        let mut cached = serde_json::to_value(crate::theme::Palette::dark()).unwrap();
        cached.as_object_mut().unwrap().remove("bubbles");
        let cached: crate::theme::Palette = serde_json::from_value(cached).unwrap();
        assert_eq!(cached.bubbles, crate::theme::BubbleStyle::WhatsApp);
    }

    #[test]
    fn unknown_and_missing_fields_are_tolerated() {
        let parsed: Settings =
            serde_json::from_str(r#"{"theme":"light","future_field":1}"#).expect("parses");
        assert_eq!(parsed.theme, ThemeChoice::Light);
        assert!(parsed.enter_sends);
        assert!(parsed.check_for_updates);
        assert!(parsed.download_updates_automatically);
        assert!(parsed.show_wallpaper);
        assert_eq!(parsed.wallpaper_color, WallpaperColor::Theme);
        assert!(parsed.pause_other_media);
        assert_eq!(parsed.window_width, None);
        assert_eq!(parsed.window_height, None);
        assert_eq!(parsed.window_x, None);
        assert_eq!(parsed.window_y, None);
        assert!(!parsed.window_maximized);
    }

    /// Updates are signed now, so both switches are on for a new file and for
    /// one written before them. A `false` written by this version is a choice
    /// and stays off.
    #[test]
    fn signed_updates_are_on_by_default_and_a_v1_false_is_migrated_once() {
        let defaults = Settings::default();
        assert!(defaults.check_for_updates);
        assert!(defaults.download_updates_automatically);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{"version":1,"check_for_updates":false,"download_updates_automatically":false}"#,
        )
        .unwrap();
        let migrated = Settings::load(&path);
        assert!(migrated.check_for_updates);
        assert!(migrated.download_updates_automatically);
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["version"], SETTINGS_VERSION);
        assert_eq!(stored["check_for_updates"], true);
        assert_eq!(stored["download_updates_automatically"], true);

        // Turning them off after the migration sticks: a v2 file is not
        // migrated again.
        let mut turned_off = migrated;
        turned_off.check_for_updates = false;
        turned_off.download_updates_automatically = false;
        turned_off.save(&path).unwrap();
        let loaded = Settings::load(&path);
        assert!(!loaded.check_for_updates);
        assert!(!loaded.download_updates_automatically);
        assert_eq!(loaded.version, SETTINGS_VERSION);

        // Files without a version carried the same old default.
        let old_path = dir.path().join("old.json");
        std::fs::write(
            &old_path,
            r#"{"check_for_updates":false,"download_updates_automatically":false}"#,
        )
        .unwrap();
        let old = Settings::load(&old_path);
        assert!(old.check_for_updates);
        assert!(old.download_updates_automatically);
    }

    #[test]
    fn the_ai_assist_defaults_to_off_and_a_missing_block_fills_in() {
        let settings: Settings = serde_json::from_str(r#"{"zoom":1.25}"#).unwrap();
        assert_eq!(settings.ai, AiSettings::default());
        assert!(!settings.ai.enabled);
        assert_eq!(settings.ai.context_limit, 40);
        assert_eq!(settings.ai.context_chars, AI_CONTEXT_CHARS_DEFAULT);
        assert_eq!(settings.ai.timeout_secs, 180);
        assert!(settings.ai.rules.is_empty());

        // A block written by an older or partial version keeps its values and
        // takes the defaults for the rest.
        let partial: Settings = serde_json::from_str(r#"{"ai":{"enabled":true}}"#).unwrap();
        assert!(partial.ai.enabled);
        assert_eq!(partial.ai.context_limit, 40);
        assert_eq!(partial.ai.context_chars, AI_CONTEXT_CHARS_DEFAULT);
        assert!(partial.ai.rules.is_empty());
    }

    #[test]
    fn the_reader_rules_round_trip_and_a_missing_switch_loads_enabled() {
        let settings: Settings = serde_json::from_str(
            r#"{"ai":{"rules":[{"text":"Não use tô/tá.","enabled":false},{"text":"Sem gírias."}]}}"#,
        )
        .unwrap();
        assert_eq!(
            settings.ai.rules,
            vec![
                AiRule {
                    text: "Não use tô/tá.".into(),
                    enabled: false,
                },
                AiRule {
                    text: "Sem gírias.".into(),
                    enabled: true,
                },
            ]
        );
        assert_eq!(settings.ai.effective_rules(), ["Sem gírias."]);

        let stored = serde_json::to_value(&settings).unwrap();
        assert_eq!(stored["ai"]["rules"][0]["enabled"], false);
        assert_eq!(settings, serde_json::from_value(stored).unwrap());
    }

    #[test]
    fn loading_sanitizes_the_reader_rules() {
        let mut rules = vec![
            r#"{"text":"   ","enabled":true}"#.to_owned(),
            format!(r#"{{"text":"{}"}}"#, "x".repeat(2_000)),
        ];
        rules.extend((0..25).map(|index| format!(r#"{{"text":"regra {index}"}}"#)));
        let contents = format!(r#"{{"ai":{{"rules":[{}]}}}}"#, rules.join(","));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, contents).unwrap();
        let settings = Settings::load(&path);
        assert_eq!(settings.ai.rules.len(), AI_RULE_LIMIT);
        assert_eq!(settings.ai.rules[0].text.chars().count(), AI_RULE_CHARS);
        assert!(settings.ai.rules[0].text.ends_with('…'));
        assert!(settings.ai.rules[0].enabled);
        assert_eq!(settings.ai.rules[1].text, "regra 0");
        assert!(
            settings
                .ai
                .rules
                .iter()
                .all(|rule| !rule.text.trim().is_empty())
        );
    }

    #[test]
    fn the_effective_context_budget_keeps_the_settings_bounds() {
        let mut settings = AiSettings::default();
        assert_eq!(settings.effective_context_chars(), 8_000);
        for (stored, effective) in [
            (0, AI_CONTEXT_CHARS_MIN as usize),
            (499, AI_CONTEXT_CHARS_MIN as usize),
            (500, 500),
            (8_000, 8_000),
            (40_000, 40_000),
            (40_001, AI_CONTEXT_CHARS_MAX as usize),
        ] {
            settings.context_chars = stored;
            assert_eq!(settings.effective_context_chars(), effective, "{stored}");
        }
    }

    #[test]
    fn a_rule_text_never_reaches_a_debug_output() {
        let settings = Settings {
            ai: AiSettings {
                rules: vec![AiRule {
                    text: "segredo da família".into(),
                    enabled: true,
                }],
                ..AiSettings::default()
            },
            ..Settings::default()
        };
        for shown in [
            format!("{settings:?}"),
            format!("{:?}", settings.ai),
            format!("{:?}", settings.ai.rules[0]),
        ] {
            assert!(!shown.contains("segredo"), "{shown}");
        }
        // The rule is only hidden from a log, never from the file.
        let stored = serde_json::to_string(&settings).unwrap();
        assert!(stored.contains("segredo da família"));
    }

    #[cfg(unix)]
    #[test]
    fn the_settings_file_is_written_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        Settings::default().save(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "settings.json must not be world readable");
    }

    /// The audio transcription mode is saved by name, and a file written
    /// before it existed takes Auto and the empty defaults.
    #[test]
    fn the_audio_transcription_mode_defaults_to_auto_and_is_saved_by_name() {
        assert_eq!(
            AudioTranscriptionMode::default(),
            AudioTranscriptionMode::Auto
        );
        let mut ids = std::collections::HashSet::new();
        for (mode, name) in [
            (AudioTranscriptionMode::Auto, "auto"),
            (AudioTranscriptionMode::WhisperApi, "whisper_api"),
            (AudioTranscriptionMode::Multimodal, "multimodal"),
            (AudioTranscriptionMode::LocalCli, "local_cli"),
            (AudioTranscriptionMode::Disabled, "disabled"),
        ] {
            assert!(ids.insert(mode.id()), "{mode:?} is listed twice");
            assert!(!mode.label().is_empty(), "{mode:?} has no label");
            assert_eq!(serde_json::to_string(&mode).unwrap(), format!("\"{name}\""));
            assert_eq!(
                serde_json::from_str::<AudioTranscriptionMode>(&format!("\"{name}\"")).unwrap(),
                mode
            );
        }
        assert_eq!(AudioTranscriptionMode::ALL.len(), ids.len());
        assert!(serde_json::from_str::<AudioTranscriptionMode>(r#""outro""#).is_err());
    }

    #[test]
    fn the_auto_reply_defaults_are_safe_and_older_files_take_them() {
        let defaults = AiSettings::default();
        assert!(defaults.web_search_enabled);
        assert!(!defaults.auto_reply_paused);
        assert_eq!(
            defaults.auto_reply_cooldown_secs,
            CHAT_AUTO_REPLY_DEFAULT_COOLDOWN_SECS
        );
        assert_eq!(defaults.auto_reply_max_per_hour, 12);

        // An `ai` block written before these fields existed keeps its own
        // values and takes the defaults for the rest.
        let older: Settings = serde_json::from_str(r#"{"ai":{"enabled":true}}"#).unwrap();
        assert!(older.ai.web_search_enabled);
        assert!(!older.ai.auto_reply_paused);
        assert_eq!(
            older.ai.auto_reply_cooldown_secs,
            CHAT_AUTO_REPLY_DEFAULT_COOLDOWN_SECS
        );

        assert_eq!(ChatAutoReplyMode::default(), ChatAutoReplyMode::Off);
        let mut ids = std::collections::HashSet::new();
        for (mode, name) in [
            (ChatAutoReplyMode::Off, "off"),
            (ChatAutoReplyMode::Draft, "draft"),
            (ChatAutoReplyMode::AutoSend, "auto_send"),
        ] {
            assert!(ids.insert(mode.id()), "{mode:?} is listed twice");
            assert!(!mode.label().is_empty(), "{mode:?} has no label");
            assert!(
                !mode.short_label().is_empty(),
                "{mode:?} has no short label"
            );
            assert_eq!(ChatAutoReplyMode::from_id(name), Some(mode));
            assert_eq!(serde_json::to_string(&mode).unwrap(), format!("\"{name}\""));
        }
        assert_eq!(ChatAutoReplyMode::ALL.len(), ids.len());
        assert_eq!(ChatAutoReplyMode::from_id("outro"), None);

        let rule = ChatAutoReplyRule {
            mode: ChatAutoReplyMode::Draft,
            allow_group: true,
            cooldown_secs: None,
        };
        assert!(rule.is_active());
        assert_eq!(
            rule.effective_cooldown_secs(),
            CHAT_AUTO_REPLY_DEFAULT_COOLDOWN_SECS
        );
        let short = ChatAutoReplyRule {
            cooldown_secs: Some(1),
            ..rule
        };
        assert_eq!(
            short.effective_cooldown_secs(),
            CHAT_AUTO_REPLY_MIN_COOLDOWN_SECS
        );
        let long = ChatAutoReplyRule {
            cooldown_secs: Some(99_999),
            ..rule
        };
        assert_eq!(
            long.effective_cooldown_secs(),
            CHAT_AUTO_REPLY_MAX_COOLDOWN_SECS
        );
        assert!(!ChatAutoReplyRule::default().is_active());
    }

    #[test]
    fn an_older_ai_block_gets_the_audio_defaults_and_they_round_trip() {
        let older: Settings = serde_json::from_str(r#"{"ai":{"enabled":true}}"#).unwrap();
        assert!(!older.ai.include_audio_transcripts);
        assert_eq!(
            older.ai.audio_transcription_mode,
            AudioTranscriptionMode::Auto
        );
        assert_eq!(older.ai.audio_whisper_base_url, "");
        assert_eq!(older.ai.audio_whisper_model, "");
        assert_eq!(older.ai.audio_whisper_cli_model, "");

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let settings = Settings {
            ai: AiSettings {
                include_audio_transcripts: false,
                audio_transcription_mode: AudioTranscriptionMode::LocalCli,
                audio_whisper_base_url: "http://127.0.0.1:8080/v1".into(),
                audio_whisper_model: "whisper-large-v3-turbo".into(),
                audio_whisper_cli_model: "small".into(),
                ..AiSettings::default()
            },
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["ai"]["audio_transcription_mode"], "local_cli");
        assert_eq!(stored["ai"]["include_audio_transcripts"], false);
        assert_eq!(Settings::load(&path), settings);
    }

    #[test]
    fn the_window_geometry_defaults_to_unset() {
        // Files written before the window was remembered open with the
        // default size.
        let settings = Settings::default();
        assert_eq!(
            settings.window_geometry(),
            fastframe_shell::window::Geometry::default()
        );
        let older: Settings = serde_json::from_str(r#"{"zoom":1.25}"#).unwrap();
        assert_eq!(
            older.window_geometry(),
            fastframe_shell::window::Geometry::default()
        );
        // Half a size or position is no size or position.
        let half = Settings {
            window_width: Some(1280.0),
            window_x: Some(100.0),
            ..Settings::default()
        };
        assert_eq!(
            half.window_geometry(),
            fastframe_shell::window::Geometry::default()
        );
    }

    /// The geometry fastframe-shell remembers lands in the settings' own
    /// fields and comes back from a saved file unchanged.
    #[test]
    fn the_window_geometry_round_trips_through_the_settings_file() {
        let geometry = fastframe_shell::window::Geometry {
            size: Some([1280.0, 800.0]),
            position: Some([100.0, 50.0]),
            maximized: true,
        };
        let mut remembered = Settings {
            zoom: 1.25,
            ..Settings::default()
        };
        remembered.set_window_geometry(geometry);
        assert_eq!(
            (
                remembered.window_width,
                remembered.window_height,
                remembered.window_x,
                remembered.window_y,
                remembered.window_maximized
            ),
            (Some(1280.0), Some(800.0), Some(100.0), Some(50.0), true)
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        remembered.save(&path).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded, remembered);
        assert_eq!(loaded.window_geometry(), geometry);

        // Without a position (Wayland) none is stored.
        remembered.set_window_geometry(fastframe_shell::window::Geometry {
            position: None,
            ..geometry
        });
        assert_eq!((remembered.window_x, remembered.window_y), (None, None));
    }

    fn load_from(contents: &str) -> (Settings, serde_json::Value) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, contents).unwrap();
        let settings = Settings::load(&path);
        settings.save(&path).unwrap();
        let stored = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        (settings, stored)
    }

    #[test]
    fn removed_settings_are_ignored_and_dropped_on_save() {
        let (settings, stored) = load_from(
            r#"{"enter_sends":false,"label_chips":true,"show_sender_pictures":true,
                "names_from_contacts":false,"collapse_chat_list":false,
                "save_contacts_to_phone":false,"keep_chat_list_position":true}"#,
        );
        assert!(!settings.enter_sends, "the rest of the file still loads");
        assert!(
            !settings.save_contacts_to_phone,
            "the old switch starts the new-contact box"
        );
        for key in [
            "label_chips",
            "show_sender_pictures",
            "names_from_contacts",
            "collapse_chat_list",
            "pause_media_while_recording",
            "pause_media_while_playing",
            "keep_chat_list_position",
        ] {
            assert!(stored.get(key).is_none(), "{key} is dropped on save");
        }
        assert_eq!(stored["pause_other_media"], true);
    }

    #[test]
    fn the_two_media_pause_switches_merge_into_one() {
        let merged = |contents: &str| {
            let (settings, stored) = load_from(contents);
            assert!(stored.get("pause_media_while_recording").is_none());
            assert!(stored.get("pause_media_while_playing").is_none());
            settings.pause_other_media
        };
        assert!(merged(
            r#"{"pause_media_while_recording":true,"pause_media_while_playing":true}"#
        ));
        assert!(!merged(
            r#"{"pause_media_while_recording":false,"pause_media_while_playing":true}"#
        ));
        assert!(!merged(
            r#"{"pause_media_while_recording":true,"pause_media_while_playing":false}"#
        ));
        assert!(!merged(r#"{"pause_media_while_playing":false}"#));
        assert!(merged(r#"{"pause_media_while_recording":true}"#));
        assert!(merged("{}"), "on by default");
        assert!(!merged(r#"{"pause_other_media":false}"#));
    }

    #[test]
    fn damaged_theme_cache_does_not_discard_other_settings() {
        let settings: Settings = serde_json::from_str(r#"{"custom_theme":"mine.json","custom_theme_cache":{"damaged":true},"enter_sends":false}"#).unwrap();
        assert!(!settings.enter_sends);
        assert!(settings.custom_theme_cache.is_none());
        assert_eq!(settings.custom_theme.as_deref(), Some("mine.json"));
    }

    #[test]
    fn round_trips_through_disk() {
        let dir = std::env::temp_dir().join(format!("zapwell-settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        let settings = Settings {
            zoom: 1.25,
            enter_sends: false,
            voice_speed: 1.5,
            pause_other_media: false,
            interface_language: Some(crate::i18n::Locale::German),
            message_sound: NotificationSound::None,
            mention_sound: NotificationSound::Custom("/sounds/ding.wav".into()),
            group_sounds: false,
            ..Settings::default()
        };
        settings.save(&path).expect("saves");
        assert_eq!(Settings::load(&path), settings);
        assert!(
            std::fs::read_to_string(&path)
                .expect("reads")
                .contains(r#""interface_language": "de""#),
            "the language keeps its stable serde name"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_locked_chat_verifier_is_salted_and_rejects_other_codes() {
        let mut settings = Settings::default();
        settings.set_chat_lock_code(Some(" 1234 "));
        assert!(settings.verifies_chat_lock_code("1234"));
        assert!(!settings.verifies_chat_lock_code("1235"));
        assert!(!settings.verifies_chat_lock_code(""));
        let first = settings.chat_lock_code_hash.clone();
        settings.set_chat_lock_code(Some("1234"));
        // A fresh salt every time, so the same code never stores the same value.
        assert_ne!(first, settings.chat_lock_code_hash);
        assert!(settings.verifies_chat_lock_code("1234"));
        settings.set_chat_lock_code(None);
        assert!(!settings.verifies_chat_lock_code("1234"));
    }

    #[test]
    fn legacy_locked_chat_code_is_rewritten_as_a_verifier() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"chat_lock_code":"1234"}"#).unwrap();
        let settings = Settings::load(&path);
        assert!(settings.verifies_chat_lock_code("1234"));
        // The random hex verifier may contain "1234" by chance, so check
        // fields rather than searching the file for the digits.
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert!(stored.get("chat_lock_code").is_none());
        let verifier = stored["chat_lock_code_hash"].as_str().unwrap();
        assert_ne!(verifier.trim(), "1234");
        assert!(verifier.contains('$'));
    }

    #[test]
    fn wallpaper_palette_contains_the_official_colours() {
        // WhatsApp's 28 light and 21 dark colours, after the theme's own.
        assert_eq!(WallpaperColor::LIGHT.len(), 29);
        assert_eq!(WallpaperColor::DARK.len(), 22);
        assert_eq!(WallpaperColor::LIGHT[0], WallpaperColor::Theme);
        assert_eq!(WallpaperColor::DARK[0], WallpaperColor::Theme);
        assert_eq!(WallpaperColor::Beige.rgb(), Some([245, 241, 235]));
        assert_eq!(WallpaperColor::Black.rgb(), Some([22, 23, 23]));
        assert_eq!(WallpaperColor::WillowBrook.label(), "Willow Brook");
    }

    #[test]
    fn the_theme_wallpaper_is_the_palettes_chat_colour() {
        use crate::theme::Palette;
        let settings = Settings::default();
        assert_eq!(settings.wallpaper_color, WallpaperColor::Theme);
        assert_eq!(settings.dark_wallpaper_color, WallpaperColor::Theme);
        let light = Palette::light();
        let dark = Palette::dark();
        assert_eq!(settings.wallpaper_background(&light), light.chat);
        assert_eq!(settings.wallpaper_background(&dark), dark.chat);
        let mut custom = Palette::dark();
        custom.chat = egui::Color32::from_rgb(30, 30, 46);
        assert_eq!(settings.wallpaper_background(&custom), custom.chat);
        // A fixed colour ignores the palette.
        let chosen = Settings {
            dark_wallpaper_color: WallpaperColor::Nordic,
            ..Settings::default()
        };
        assert_eq!(
            chosen.wallpaper_background(&custom),
            egui::Color32::from_rgb(15, 36, 36)
        );
        assert_eq!(chosen.wallpaper_background(&light), light.chat);
    }

    /// Saves handed to the file writer write the same files `save` does,
    /// once the writer is flushed.
    #[test]
    fn saves_through_the_writer_land_after_a_flush() {
        let dir = tempfile::tempdir().unwrap();
        let files = fastframe_file::Writer::new();
        let settings = Settings {
            theme: ThemeChoice::Messages,
            check_for_updates: false,
            ..Settings::default()
        };
        let settings_path = dir.path().join("settings.json");
        settings.save_to(&files, &settings_path).unwrap();
        let account = AccountSettings {
            history_prefetch: true,
            ..AccountSettings::default()
        };
        let account_path = dir.path().join("accounts").join("2").join("settings.json");
        account.save_to(&files, &account_path).unwrap();
        let mut roster = AccountRoster::default();
        roster.allocate();
        let roster_path = dir.path().join("accounts.json");
        roster.save_to(&files, &roster_path).unwrap();

        assert!(files.flush(std::time::Duration::from_secs(10)));
        assert_eq!(Settings::load(&settings_path), settings);
        assert_eq!(AccountSettings::load(&account_path), account);
        assert_eq!(AccountRoster::load(&roster_path).unwrap(), roster);
    }

    #[test]
    fn the_old_default_wallpaper_colours_become_the_theme_once() {
        let (settings, stored) =
            load_from(r#"{"wallpaper_color":"beige","dark_wallpaper_color":"black"}"#);
        assert_eq!(settings.wallpaper_color, WallpaperColor::Theme);
        assert_eq!(settings.dark_wallpaper_color, WallpaperColor::Theme);
        assert_eq!(stored["version"], SETTINGS_VERSION);
        assert_eq!(stored["wallpaper_color"], "theme");

        // Chosen colours survive the migration.
        let (settings, _) =
            load_from(r#"{"wallpaper_color":"cruise","dark_wallpaper_color":"nordic"}"#);
        assert_eq!(settings.wallpaper_color, WallpaperColor::Cruise);
        assert_eq!(settings.dark_wallpaper_color, WallpaperColor::Nordic);
        let (settings, _) =
            load_from(r#"{"wallpaper_color":"beige","dark_wallpaper_color":"tiber"}"#);
        assert_eq!(settings.wallpaper_color, WallpaperColor::Theme);
        assert_eq!(settings.dark_wallpaper_color, WallpaperColor::Tiber);

        // Once migrated, choosing Beige or Black again sticks.
        let (settings, _) =
            load_from(r#"{"version":1,"wallpaper_color":"beige","dark_wallpaper_color":"black"}"#);
        assert_eq!(settings.wallpaper_color, WallpaperColor::Beige);
        assert_eq!(settings.dark_wallpaper_color, WallpaperColor::Black);

        // A current file round-trips unchanged, image path included.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let chosen = Settings {
            wallpaper_color: WallpaperColor::Beige,
            dark_wallpaper_color: WallpaperColor::Black,
            wallpaper_image: Some(dir.path().join("wallpaper.png")),
            ..Settings::default()
        };
        chosen.save(&path).unwrap();
        assert_eq!(Settings::load(&path), chosen);
        assert_eq!(
            Settings::load(&path),
            chosen,
            "loading again changes nothing"
        );
    }

    #[test]
    fn a_hand_edited_account_id_cannot_leave_the_accounts_folder() {
        use crate::model::AccountId;
        assert!(AccountId::is_safe("1"));
        assert!(AccountId::is_safe("12"));
        assert!(!AccountId::is_safe(""));
        assert!(!AccountId::is_safe("0"));
        assert!(!AccountId::is_safe("01"));
        assert!(!AccountId::is_safe(".."));
        assert!(!AccountId::is_safe("/tmp"));
        assert!(!AccountId::is_safe("1/../etc"));
    }

    #[test]
    fn a_roster_drops_unsafe_ids() {
        let mut roster = AccountRoster {
            next_id: 4,
            active: "../etc".into(),
            order: vec!["1".into(), "..".into(), "/tmp".into()],
        };
        roster.sanitize();
        assert_eq!(roster.order, ["1".to_string()]);
        assert_eq!(roster.active, "1");
        assert!(roster.next_id > 1);
    }

    #[test]
    fn a_roster_keeps_the_first_copy_of_a_repeated_id() {
        let mut roster = AccountRoster {
            next_id: 3,
            active: "1".into(),
            order: vec!["1".into(), "1".into(), "2".into()],
        };
        roster.sanitize();
        assert_eq!(roster.order, ["1".to_string(), "2".to_string()]);
    }

    #[test]
    fn a_broken_roster_file_does_not_become_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("accounts.json");
        std::fs::write(&path, "{").unwrap();
        assert!(AccountRoster::load(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");
    }

    #[test]
    fn allocating_an_account_advances_the_roster() {
        let mut roster = AccountRoster::default();
        assert_eq!(roster.order, ["1".to_string()]);
        let second = roster.allocate();
        assert_eq!(second.as_str(), "2");
        assert_eq!(roster.next_id, 3);
        assert_eq!(roster.active, "2");
        assert_eq!(roster.order, ["1".to_string(), "2".to_string()]);
    }

    #[test]
    fn a_missing_roster_file_starts_with_the_first_account() {
        let dir = tempfile::tempdir().unwrap();
        let roster = AccountRoster::load(&dir.path().join("accounts.json")).unwrap();
        assert_eq!(roster, AccountRoster::default());
    }

    /// A settings file written with the removed panel fields (the 0.25.0
    /// shape) still loads through `Settings::load`: the unknown keys are
    /// ignored whatever value they held, every kept choice survives, and
    /// the rewrite on load stores the file scrubbed of the panel keys and
    /// values. This fixture is the one place the old field names remain,
    /// as data, to prove the upgrade.
    #[test]
    fn a_settings_file_with_the_removed_ai_fields_loads_as_direct_and_resaves_clean() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{"version":2,"theme":"system","zoom":1.25,"ai":{"enabled":true,"connection_mode":"mcp_panel","base_url":"http://127.0.0.1:8787","account_slug":"casa","model":"modelo-do-painel","auto_reply_sync_mcp":true,"direct_provider":"ollama","direct_model":"qwen3"}}"#,
        )
        .unwrap();
        let settings = Settings::load(&path);
        assert!(settings.ai.enabled);
        assert_eq!(settings.ai.direct_provider, DirectProviderKind::Ollama);
        assert_eq!(settings.ai.direct_model.as_deref(), Some("qwen3"));
        assert_eq!(settings.ai.context_limit, 40);
        assert_eq!(settings.zoom, 1.25);
        assert_eq!(settings.version, SETTINGS_VERSION);

        let raw = std::fs::read_to_string(&path).unwrap();
        let stored: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let ai = stored["ai"].as_object().expect("the ai object");
        // Bare keys, so `direct_base_url` (a kept choice) is not the removed
        // panel `base_url`.
        for removed in [
            "connection_mode",
            "base_url",
            "account_slug",
            "model",
            "auto_reply_sync_mcp",
        ] {
            assert!(
                !ai.contains_key(removed),
                "the rewritten file drops {removed}: {stored}"
            );
        }
        for removed_value in ["mcp_panel", "127.0.0.1:8787", "casa", "modelo-do-painel"] {
            assert!(
                !raw.contains(removed_value),
                "the rewritten file drops the value {removed_value}: {raw}"
            );
        }

        // Unknown keys are skipped whatever type they hold, so a value of
        // the wrong shape cannot make the whole file unreadable.
        let odd: Settings = serde_json::from_str(
            r#"{"ai":{"enabled":true,"connection_mode":123,"account_slug":["x"],"base_url":false,"model":{"nome":"x"},"auto_reply_sync_mcp":"yes","direct_provider":"ollama"}}"#,
        )
        .unwrap();
        assert!(odd.ai.enabled);
        assert_eq!(odd.ai.direct_provider, DirectProviderKind::Ollama);

        // The account file's own removed slug is ignored the same way, and
        // a round trip through it writes no slug back.
        let account: AccountSettings =
            serde_json::from_str(r#"{"notifications":true,"ai_account_slug":"casa"}"#).unwrap();
        assert!(account.notifications);
        let again: AccountSettings =
            serde_json::from_str(&serde_json::to_string(&account).unwrap()).unwrap();
        assert_eq!(again, account);
        let stored_account = serde_json::to_value(&account).unwrap();
        assert!(stored_account.get("ai_account_slug").is_none());
    }

    /// The provider and its choices are saved by name and come back unchanged.
    #[test]
    fn the_direct_mode_and_its_choices_round_trip_through_the_settings_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let settings = Settings {
            ai: AiSettings {
                enabled: true,
                direct_provider: DirectProviderKind::Ollama,
                direct_base_url: Some("http://127.0.0.1:11434".into()),
                direct_model: Some("qwen3".into()),
                persona_path: Some("personalidade-zapwell.md".into()),
                ..AiSettings::default()
            },
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["ai"]["direct_provider"], "ollama");
        assert_eq!(Settings::load(&path), settings);
    }

    /// The ten providers are listed once, with the defaults the interface
    /// and the direct client rely on.
    #[test]
    fn every_direct_provider_is_listed_once_with_its_own_defaults() {
        assert_eq!(
            DirectProviderKind::default(),
            DirectProviderKind::OpenCodeCli
        );
        assert_eq!(DirectProviderKind::ALL.len(), 10);
        let mut ids = std::collections::HashSet::new();
        for provider in DirectProviderKind::ALL {
            assert!(ids.insert(provider.id()), "{provider:?} is listed twice");
            assert!(!provider.label().is_empty(), "{provider:?} has no label");
        }
        for (provider, url) in [
            (DirectProviderKind::OpenCodeCli, ""),
            (DirectProviderKind::AgyCli, ""),
            (DirectProviderKind::OpenCodeServe, "http://127.0.0.1:4096"),
            (DirectProviderKind::Ollama, "http://127.0.0.1:11434"),
            (DirectProviderKind::LmStudio, "http://127.0.0.1:1234/v1"),
            (DirectProviderKind::OpenAi, "https://api.openai.com/v1"),
            (DirectProviderKind::Anthropic, "https://api.anthropic.com"),
            (
                DirectProviderKind::Gemini,
                "https://generativelanguage.googleapis.com/v1beta",
            ),
            (
                DirectProviderKind::OpenRouter,
                "https://openrouter.ai/api/v1",
            ),
            (DirectProviderKind::CustomOpenAi, "http://127.0.0.1:8000/v1"),
        ] {
            assert_eq!(provider.default_base_url(), url, "{provider:?}");
        }
        assert!(DirectProviderKind::OpenCodeServe.is_local());
        assert!(DirectProviderKind::Ollama.is_local());
        assert!(!DirectProviderKind::OpenAi.is_local());
        assert!(!DirectProviderKind::CustomOpenAi.is_local());
        assert!(DirectProviderKind::OpenCodeCli.is_cli());
        assert!(DirectProviderKind::AgyCli.is_cli());
        for http in [
            DirectProviderKind::OpenCodeServe,
            DirectProviderKind::Ollama,
            DirectProviderKind::LmStudio,
            DirectProviderKind::OpenAi,
            DirectProviderKind::Anthropic,
            DirectProviderKind::Gemini,
            DirectProviderKind::OpenRouter,
            DirectProviderKind::CustomOpenAi,
        ] {
            assert!(!http.is_cli(), "{http:?}");
        }
        for cloud in [
            DirectProviderKind::OpenAi,
            DirectProviderKind::Anthropic,
            DirectProviderKind::Gemini,
            DirectProviderKind::OpenRouter,
        ] {
            assert!(cloud.needs_api_key(), "{cloud:?}");
            assert!(cloud.accepts_api_key(), "{cloud:?}");
            assert!(!cloud.uses_base_url(), "{cloud:?}");
        }
        for local in [
            DirectProviderKind::OpenCodeCli,
            DirectProviderKind::AgyCli,
            DirectProviderKind::OpenCodeServe,
            DirectProviderKind::Ollama,
            DirectProviderKind::LmStudio,
        ] {
            assert!(!local.needs_api_key(), "{local:?}");
            assert!(!local.accepts_api_key(), "{local:?}");
        }
        assert!(DirectProviderKind::CustomOpenAi.accepts_api_key());
        assert!(!DirectProviderKind::CustomOpenAi.needs_api_key());
        for editable in [
            DirectProviderKind::OpenCodeServe,
            DirectProviderKind::Ollama,
            DirectProviderKind::LmStudio,
            DirectProviderKind::CustomOpenAi,
        ] {
            assert!(editable.uses_base_url(), "{editable:?}");
        }
        // An unknown name written by a newer release is refused rather than
        // silently taken for another provider.
        assert!(serde_json::from_str::<DirectProviderKind>(r#""outro""#).is_err());
    }

    /// An account's persona is optional, so older account files stay valid,
    /// and a file with one keeps it.
    #[test]
    fn an_accounts_persona_path_is_optional_and_survives_a_save() {
        let older: AccountSettings = serde_json::from_str(r#"{"notifications":true}"#).unwrap();
        assert_eq!(older.ai_persona_path, None);
        assert_eq!(
            AccountSettings::from_legacy(&Settings::default()).ai_persona_path,
            None
        );
        let saved = AccountSettings {
            ai_persona_path: Some("minha-persona.md".into()),
            ..AccountSettings::default()
        };
        let again: AccountSettings =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(again, saved);
    }
}

#[cfg(test)]
mod giphy_tests {
    use super::*;

    #[test]
    fn the_users_key_wins_and_is_trimmed() {
        let settings = Settings {
            giphy_key: "  abc  ".into(),
            ..Settings::default()
        };
        assert_eq!(settings.effective_giphy_key().as_deref(), Some("abc"));
    }

    #[test]
    fn without_a_key_of_their_own_the_built_in_one_is_used() {
        let settings = Settings {
            giphy_key: "   ".into(),
            ..Settings::default()
        };
        let expected = BUILT_IN_GIPHY_KEY
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(str::to_owned);
        assert_eq!(settings.effective_giphy_key(), expected);
    }

    #[test]
    fn notification_limits_are_off_unless_saved() {
        let settings: AccountSettings = serde_json::from_str(r#"{"notifications":true}"#).unwrap();
        assert_eq!(settings.limit_notifications, NotificationLimit::Off);
        let saved = AccountSettings {
            limit_notifications: NotificationLimit::Group,
            ..AccountSettings::default()
        };
        let again: AccountSettings =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(again, saved);
    }

    #[test]
    fn a_notification_limit_names_the_chats_it_applies_to() {
        for (limit, direct, group) in [
            (NotificationLimit::Off, false, false),
            (NotificationLimit::Direct, true, false),
            (NotificationLimit::Group, false, true),
            (NotificationLimit::Both, true, true),
        ] {
            assert_eq!(limit.applies(false), direct, "{limit:?} for direct chats");
            assert_eq!(limit.applies(true), group, "{limit:?} for groups");
        }
    }
}

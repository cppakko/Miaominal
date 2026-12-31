use crate::theme as material_theme;
use miaominal_core::ssh_bridge_security::BridgeSecurityPolicy;
use serde::{Deserialize, Serialize};
#[cfg(feature = "desktop-ui")]
use std::sync::OnceLock;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiProviderKind {
    Anthropic,
    ChatGpt,
    Cohere,
    Copilot,
    DeepSeek,
    Gemini,
    HuggingFace,
    Mistral,
    OpenAi,
    OpenRouter,
    Together,
    Xai,
    Custom,
    CustomAnthropic,
}

impl AiProviderKind {
    pub const fn all() -> &'static [Self] {
        &[
            Self::OpenAi,
            Self::Anthropic,
            Self::DeepSeek,
            Self::Gemini,
            Self::OpenRouter,
            Self::Mistral,
            Self::Cohere,
            Self::Together,
            Self::Xai,
            Self::HuggingFace,
            Self::ChatGpt,
            Self::Copilot,
            Self::Custom,
            Self::CustomAnthropic,
        ]
    }

    pub const fn default_model(self) -> &'static str {
        match self {
            Self::Anthropic => "claude-3-5-sonnet-latest",
            Self::ChatGpt => "gpt-4o",
            Self::Cohere => "command-r-plus",
            Self::Copilot => "gpt-4o",
            Self::DeepSeek => "deepseek-v4-pro",
            Self::Gemini => "gemini-1.5-pro",
            Self::HuggingFace => "meta-llama/Meta-Llama-3.1-8B-Instruct",
            Self::Mistral => "mistral-large-latest",
            Self::OpenAi => "gpt-4o",
            Self::OpenRouter => "openai/gpt-4o",
            Self::Together => "meta-llama/Meta-Llama-3.1-70B-Instruct-Turbo",
            Self::Xai => "grok-2-latest",
            Self::Custom | Self::CustomAnthropic => "",
        }
    }

    pub const fn requires_api_key(self) -> bool {
        !matches!(self, Self::Custom | Self::CustomAnthropic)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiReasoningEffort {
    #[default]
    Default,
    Low,
    Medium,
    High,
}

impl AiReasoningEffort {
    pub const fn all() -> &'static [Self] {
        &[Self::Default, Self::Low, Self::Medium, Self::High]
    }

    pub const fn api_value(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Low => Some("low"),
            Self::Medium => Some("medium"),
            Self::High => Some("high"),
        }
    }
}

/// Agent approval mode. Serialized names are kept from earlier versions;
/// the meaning follows the v2 approval matrix:
/// `Ask` = read-only, `Execute` = standard, `NonBlocking` = cautious,
/// `FullAuto` = full auto.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiAgentMode {
    #[serde(alias = "read_only")]
    Ask,
    #[default]
    #[serde(alias = "standard")]
    Execute,
    #[serde(alias = "cautious")]
    NonBlocking,
    FullAuto,
}

pub const AI_PROVIDER_TEMPERATURE_MIN: f64 = 0.0;
pub const AI_PROVIDER_TEMPERATURE_MAX: f64 = 2.0;
pub const AI_PROVIDER_POSITIVE_INTEGER_MIN: u64 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AiProtocol {
    #[default]
    #[serde(rename = "openai_chat", alias = "open_ai_chat")]
    OpenAiChat,
    #[serde(rename = "anthropic")]
    Anthropic,
}

impl AiProtocol {
    fn compatibility_kind(self) -> AiProviderKind {
        match self {
            Self::Anthropic => AiProviderKind::CustomAnthropic,
            Self::OpenAiChat => AiProviderKind::Custom,
        }
    }
}

impl AiProviderKind {
    pub fn protocol(self) -> AiProtocol {
        match self {
            Self::Anthropic | Self::CustomAnthropic => AiProtocol::Anthropic,
            _ => AiProtocol::OpenAiChat,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningLevel {
    Low,
    Medium,
    High,
    XHigh,
    Max,
    #[serde(rename = "none")]
    Off,
}

impl ReasoningLevel {
    pub const LEVELS: [Self; 5] = [Self::Low, Self::Medium, Self::High, Self::XHigh, Self::Max];
    pub fn value(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
            Self::Off => "none",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSelection {
    pub provider_id: String,
    pub model_id: String,
    #[serde(default)]
    pub reasoning_effort: Option<ReasoningLevel>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiModelConfig {
    pub id: String,
    pub display_name: Option<String>,
    pub max_tokens: Option<u64>,
    pub context_window: Option<u64>,
    pub vision: Option<bool>,
    pub reasoning_levels: Option<Vec<ReasoningLevel>>,
    pub system_prompt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(from = "ProviderRecord", into = "ProviderRecord")]
pub struct AiProviderConfig {
    pub id: String,
    pub name: String,
    pub protocol: AiProtocol,
    pub models: Vec<AiModelConfig>,
    pub base_url: String,
    pub api_key_env: String,
    pub has_api_key: bool,
    pub enabled: bool,
    // Legacy vendor behavior and transient request projection. Selection and
    // limits are never serialized at provider scope.
    pub kind: AiProviderKind,
    pub model: String,
    pub context_window: Option<u64>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u64>,
    pub reasoning_effort: AiReasoningEffort,
}

#[derive(Serialize, Deserialize)]
struct ProviderRecord {
    id: String,
    name: String,
    protocol: Option<AiProtocol>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<AiProviderKind>,
    #[serde(default)]
    models: Vec<AiModelConfig>,
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    api_key_env: String,
    #[serde(default)]
    has_api_key: bool,
    #[serde(default = "default_true")]
    enabled: bool,
    temperature: Option<f64>,
    #[serde(default, skip_serializing)]
    model: String,
    #[serde(default, skip_serializing)]
    context_window: Option<u64>,
    #[serde(default, skip_serializing)]
    max_tokens: Option<u64>,
    #[serde(default, skip_serializing)]
    reasoning_effort: AiReasoningEffort,
}

impl From<ProviderRecord> for AiProviderConfig {
    fn from(r: ProviderRecord) -> Self {
        let protocol = r
            .protocol
            .or_else(|| r.kind.map(AiProviderKind::protocol))
            .unwrap_or_default();
        let kind = r
            .kind
            .filter(|k| k.protocol() == protocol)
            .unwrap_or_else(|| protocol.compatibility_kind());
        let mut p = Self {
            id: r.id,
            name: r.name,
            protocol,
            kind,
            models: r.models,
            base_url: r.base_url,
            api_key_env: r.api_key_env,
            has_api_key: r.has_api_key,
            enabled: r.enabled,
            temperature: r.temperature,
            model: r.model,
            context_window: r.context_window,
            max_tokens: r.max_tokens,
            reasoning_effort: r.reasoning_effort,
        };
        if !p.model.trim().is_empty() {
            let id = p.model.trim().to_owned();
            if !p.models.iter().any(|m| m.id.trim() == id) {
                p.models.push(AiModelConfig {
                    id: id.clone(),
                    ..Default::default()
                });
            }
            if let Some(m) = p.models.iter_mut().find(|m| m.id.trim() == id) {
                m.max_tokens = m.max_tokens.or(p.max_tokens);
                m.context_window = m.context_window.or(p.context_window);
            }
        }
        p.sanitize();
        p
    }
}
impl From<AiProviderConfig> for ProviderRecord {
    fn from(p: AiProviderConfig) -> Self {
        Self {
            models: p.configured_models(),
            id: p.id,
            name: p.name,
            protocol: Some(p.protocol),
            kind: p.kind.requires_api_key().then_some(p.kind),
            base_url: p.base_url,
            api_key_env: p.api_key_env,
            has_api_key: p.has_api_key,
            enabled: p.enabled,
            temperature: p.temperature,
            model: String::new(),
            context_window: None,
            max_tokens: None,
            reasoning_effort: Default::default(),
        }
    }
}

impl PartialEq for AiProviderConfig {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.name == other.name
            && self.protocol == other.protocol
            && self.kind == other.kind
            && self.model == other.model
            && self.models == other.models
            && self.base_url == other.base_url
            && self.api_key_env == other.api_key_env
            && self.has_api_key == other.has_api_key
            && self.enabled == other.enabled
            && self.context_window == other.context_window
            && self.temperature.map(f64::to_bits) == other.temperature.map(f64::to_bits)
            && self.max_tokens == other.max_tokens
            && self.reasoning_effort == other.reasoning_effort
    }
}

impl Eq for AiProviderConfig {}

impl AiProviderConfig {
    pub fn custom(protocol: AiProtocol) -> Self {
        Self::new(protocol.compatibility_kind())
    }

    /// Vendor behavior survives only for existing entries with the original protocol.
    pub fn set_protocol(&mut self, protocol: AiProtocol) {
        if self.kind.protocol() != protocol
            || matches!(self.kind, AiProviderKind::ChatGpt | AiProviderKind::Copilot)
        {
            self.kind = protocol.compatibility_kind();
        }
        self.protocol = protocol;
    }
    pub fn model_ids(&self) -> impl Iterator<Item = &str> {
        self.models.iter().map(|model| model.id.as_str()).chain(
            (self.models.is_empty() && !self.model.trim().is_empty())
                .then_some(self.model.as_str()),
        )
    }

    /// Expand the legacy single-model form when opening the editor.
    pub fn configured_models(&self) -> Vec<AiModelConfig> {
        if self.models.is_empty() && !self.model.trim().is_empty() {
            vec![AiModelConfig {
                id: self.model.clone(),
                max_tokens: self.max_tokens,
                context_window: self.context_window,
                ..Default::default()
            }]
        } else {
            self.models.clone()
        }
    }

    pub fn select_model(&mut self, id: &str) -> bool {
        let Some(index) = self.models.iter().position(|model| model.id == id) else {
            return self.models.is_empty() && !id.is_empty() && self.model == id;
        };
        self.apply_model(index);
        true
    }

    fn apply_model(&mut self, index: usize) {
        let model = &self.models[index];
        self.model.clone_from(&model.id);
        self.max_tokens = model.max_tokens;
        self.context_window = model.context_window;
    }

    pub fn new(kind: AiProviderKind) -> Self {
        let mut provider = Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: ai_provider_kind_label(kind).to_string(),
            kind,
            protocol: kind.protocol(),
            model: kind.default_model().to_string(),
            models: Vec::new(),
            base_url: String::new(),
            api_key_env: String::new(),
            has_api_key: false,
            enabled: true,
            context_window: None,
            temperature: None,
            max_tokens: None,
            reasoning_effort: AiReasoningEffort::Default,
        };
        provider.sanitize();
        provider
    }

    pub fn sanitize(&mut self) {
        self.id = self.id.trim().to_string();
        if self.id.is_empty() {
            self.id = uuid::Uuid::new_v4().to_string();
        }
        self.name = self.name.trim().to_string();
        if self.name.is_empty() {
            self.name = ai_provider_kind_label(self.kind).to_string();
        }
        self.model = self.model.trim().to_string();
        let mut seen = std::collections::HashSet::new();
        self.models.retain_mut(|model| {
            model.id = model.id.trim().to_string();
            model.display_name = model
                .display_name
                .take()
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty());
            model.system_prompt = model
                .system_prompt
                .take()
                .filter(|prompt| !prompt.trim().is_empty());
            if let Some(levels) = &mut model.reasoning_levels {
                *levels = ReasoningLevel::LEVELS
                    .into_iter()
                    .filter(|l| levels.contains(l))
                    .collect();
            }
            model.max_tokens = model.max_tokens.filter(|n| *n > 0);
            model.context_window = model.context_window.filter(|n| *n > 0);
            !model.id.is_empty() && seen.insert(model.id.clone())
        });
        if !self.models.is_empty() {
            let index = self
                .models
                .iter()
                .position(|m| m.id == self.model)
                .unwrap_or(0);
            self.apply_model(index);
        }
        if self.model.is_empty() {
            self.model = self.kind.default_model().to_string();
        }
        self.base_url = self.base_url.trim().trim_end_matches('/').to_string();
        self.api_key_env = self.api_key_env.trim().to_string();
        if self.temperature.is_some_and(|temperature| {
            !temperature.is_finite()
                || !(AI_PROVIDER_TEMPERATURE_MIN..=AI_PROVIDER_TEMPERATURE_MAX)
                    .contains(&temperature)
        }) {
            self.temperature = None;
        }
        if self
            .context_window
            .is_some_and(|context_window| context_window < AI_PROVIDER_POSITIVE_INTEGER_MIN)
        {
            self.context_window = None;
        }
        if self
            .max_tokens
            .is_some_and(|max_tokens| max_tokens < AI_PROVIDER_POSITIVE_INTEGER_MIN)
        {
            self.max_tokens = None;
        }
    }
}

pub fn ai_provider_kind_label(kind: AiProviderKind) -> &'static str {
    match kind {
        AiProviderKind::Anthropic => "Anthropic",
        AiProviderKind::ChatGpt => "ChatGPT",
        AiProviderKind::Cohere => "Cohere",
        AiProviderKind::Copilot => "Copilot",
        AiProviderKind::DeepSeek => "DeepSeek",
        AiProviderKind::Gemini => "Gemini",
        AiProviderKind::HuggingFace => "Hugging Face",
        AiProviderKind::Mistral => "Mistral",
        AiProviderKind::OpenAi => "OpenAI",
        AiProviderKind::OpenRouter => "OpenRouter",
        AiProviderKind::Together => "Together AI",
        AiProviderKind::Xai => "xAI",
        AiProviderKind::Custom | AiProviderKind::CustomAnthropic => "Custom",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebSearchProviderKind {
    Tavily,
    Exa,
    Bocha,
    Zhipu,
    SearXng,
}

impl WebSearchProviderKind {
    pub const fn all() -> &'static [Self] {
        &[
            Self::Tavily,
            Self::Exa,
            Self::Bocha,
            Self::Zhipu,
            Self::SearXng,
        ]
    }

    pub const fn requires_api_key(self) -> bool {
        !matches!(self, Self::SearXng)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Tavily => "Tavily",
            Self::Exa => "Exa",
            Self::Bocha => "Bocha",
            Self::Zhipu => "Zhipu",
            Self::SearXng => "SearXNG",
        }
    }
}

fn default_web_search_provider_kind() -> WebSearchProviderKind {
    WebSearchProviderKind::Tavily
}

fn default_web_search_max_results() -> u32 {
    DEFAULT_WEB_SEARCH_MAX_RESULTS
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSearchConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_web_search_provider_kind")]
    pub kind: WebSearchProviderKind,
    #[serde(default)]
    pub api_key_env: String,
    #[serde(default)]
    pub has_api_key: bool,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default = "default_web_search_max_results")]
    pub max_results: u32,
}

impl Default for WebSearchConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            kind: default_web_search_provider_kind(),
            api_key_env: String::new(),
            has_api_key: false,
            endpoint: String::new(),
            max_results: DEFAULT_WEB_SEARCH_MAX_RESULTS,
        }
    }
}

impl WebSearchConfig {
    pub fn sanitize(&mut self) {
        self.api_key_env = self.api_key_env.trim().to_string();
        self.endpoint = self.endpoint.trim().trim_end_matches('/').to_string();
        self.max_results = self
            .max_results
            .clamp(WEB_SEARCH_MAX_RESULTS_MIN, WEB_SEARCH_MAX_RESULTS_MAX);
        if !self.kind.requires_api_key() && self.api_key_env.is_empty() {
            self.has_api_key = false;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyBinding {
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub platform: bool,
    pub key: String,
}

impl KeyBinding {
    pub fn new(ctrl: bool, shift: bool, alt: bool, key: impl Into<String>) -> Self {
        Self::with_platform(ctrl, shift, alt, false, key)
    }

    pub fn with_platform(
        ctrl: bool,
        shift: bool,
        alt: bool,
        platform: bool,
        key: impl Into<String>,
    ) -> Self {
        Self {
            ctrl,
            shift,
            alt,
            platform,
            key: key.into(),
        }
    }

    pub fn display(&self) -> String {
        let mut result = String::new();
        if self.platform {
            #[cfg(target_os = "macos")]
            result.push_str("Cmd+");
            #[cfg(not(target_os = "macos"))]
            result.push_str("Super+");
        }
        if self.ctrl {
            result.push_str("Ctrl+");
        }
        if self.shift {
            result.push_str("Shift+");
        }
        if self.alt {
            result.push_str("Alt+");
        }
        result.push_str(&self.key.to_uppercase());
        result
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalKeyBindings {
    #[serde(default = "default_binding_copy")]
    pub copy: KeyBinding,
    #[serde(default = "default_binding_paste")]
    pub paste: KeyBinding,
    #[serde(default = "default_binding_search")]
    pub search: KeyBinding,
    #[serde(default = "default_binding_split_right")]
    pub split_right: KeyBinding,
    #[serde(default = "default_binding_split_down")]
    pub split_down: KeyBinding,
    #[serde(default = "default_binding_close_pane")]
    pub close_pane: KeyBinding,
    #[serde(default = "default_binding_prev_command")]
    pub prev_command: KeyBinding,
    #[serde(default = "default_binding_next_command")]
    pub next_command: KeyBinding,
    #[serde(default = "default_binding_next_tab")]
    pub next_tab: KeyBinding,
    #[serde(default = "default_binding_close_tab")]
    pub close_tab: KeyBinding,
    #[serde(default = "default_binding_reopen_tab")]
    pub reopen_tab: KeyBinding,
    #[serde(default = "default_binding_open_settings")]
    pub open_settings: KeyBinding,
}

impl Default for TerminalKeyBindings {
    fn default() -> Self {
        Self {
            copy: default_binding_copy(),
            paste: default_binding_paste(),
            search: default_binding_search(),
            split_right: default_binding_split_right(),
            split_down: default_binding_split_down(),
            close_pane: default_binding_close_pane(),
            prev_command: default_binding_prev_command(),
            next_command: default_binding_next_command(),
            next_tab: default_binding_next_tab(),
            close_tab: default_binding_close_tab(),
            reopen_tab: default_binding_reopen_tab(),
            open_settings: default_binding_open_settings(),
        }
    }
}

fn default_binding_copy() -> KeyBinding {
    KeyBinding::new(true, true, false, "c")
}

fn default_binding_paste() -> KeyBinding {
    KeyBinding::new(true, true, false, "v")
}

fn default_binding_search() -> KeyBinding {
    KeyBinding::new(true, true, false, "f")
}

fn default_binding_split_right() -> KeyBinding {
    KeyBinding::new(true, true, false, "\\")
}

fn default_binding_split_down() -> KeyBinding {
    KeyBinding::new(true, true, false, "-")
}

fn default_binding_close_pane() -> KeyBinding {
    KeyBinding::new(true, true, false, "w")
}

fn default_binding_prev_command() -> KeyBinding {
    KeyBinding::new(true, true, false, "up")
}

fn default_binding_next_command() -> KeyBinding {
    KeyBinding::new(true, true, false, "down")
}

fn default_binding_next_tab() -> KeyBinding {
    KeyBinding::new(true, false, false, "tab")
}

fn default_binding_close_tab() -> KeyBinding {
    KeyBinding::new(true, false, false, "w")
}

fn default_binding_reopen_tab() -> KeyBinding {
    KeyBinding::new(true, true, false, "t")
}

fn default_binding_open_settings() -> KeyBinding {
    KeyBinding::new(true, false, false, ",")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalRightClickBehavior {
    ContextMenu,
    CopySelectionOrPaste,
}

impl TerminalRightClickBehavior {
    pub const fn uses_context_menu(self) -> bool {
        matches!(self, Self::ContextMenu)
    }
}

fn default_terminal_right_click_behavior() -> TerminalRightClickBehavior {
    TerminalRightClickBehavior::ContextMenu
}

fn default_terminal_shift_right_click_context_menu() -> bool {
    true
}

fn default_terminal_free_type_mode() -> bool {
    false
}

fn default_auto_collect_session_monitoring() -> bool {
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LastTabCloseBehavior {
    ExitApplication,
    OpenNewHomeTab,
}

impl LastTabCloseBehavior {
    pub fn all() -> &'static [Self] {
        &[Self::ExitApplication, Self::OpenNewHomeTab]
    }
}

fn default_last_tab_close_behavior() -> LastTabCloseBehavior {
    LastTabCloseBehavior::ExitApplication
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowCloseBehavior {
    ExitApplication,
    MinimizeToTray,
}

impl WindowCloseBehavior {
    pub fn all() -> &'static [Self] {
        &[Self::ExitApplication, Self::MinimizeToTray]
    }
}

fn default_window_close_behavior() -> WindowCloseBehavior {
    WindowCloseBehavior::ExitApplication
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorHistoryDuration {
    OneMinute,
    FiveMinutes,
    TenMinutes,
    ThirtyMinutes,
}

impl MonitorHistoryDuration {
    pub fn history_limit(self) -> usize {
        match self {
            Self::OneMinute => 30,
            Self::FiveMinutes => 150,
            Self::TenMinutes => 300,
            Self::ThirtyMinutes => 900,
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::OneMinute,
            Self::FiveMinutes,
            Self::TenMinutes,
            Self::ThirtyMinutes,
        ]
    }
}

fn default_monitor_history_duration() -> MonitorHistoryDuration {
    MonitorHistoryDuration::FiveMinutes
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalVaultAutoLockDuration {
    Off,
    FiveMinutes,
    FifteenMinutes,
    OneHour,
    OneDay,
}

impl LocalVaultAutoLockDuration {
    pub fn duration(self) -> Option<std::time::Duration> {
        match self {
            Self::Off => None,
            Self::FiveMinutes => Some(std::time::Duration::from_secs(5 * 60)),
            Self::FifteenMinutes => Some(std::time::Duration::from_secs(15 * 60)),
            Self::OneHour => Some(std::time::Duration::from_secs(60 * 60)),
            Self::OneDay => Some(std::time::Duration::from_secs(24 * 60 * 60)),
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::Off,
            Self::FiveMinutes,
            Self::FifteenMinutes,
            Self::OneHour,
            Self::OneDay,
        ]
    }
}

fn default_local_vault_auto_lock_duration() -> LocalVaultAutoLockDuration {
    LocalVaultAutoLockDuration::Off
}

fn default_completed_onboarding_version() -> u32 {
    0
}

fn default_local_vault_enabled() -> bool {
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppLanguage {
    #[serde(rename = "en")]
    English,
    #[serde(rename = "zh-CN", alias = "zh_cn", alias = "zh-cn")]
    SimplifiedChinese,
}

impl AppLanguage {
    pub const fn native_name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::SimplifiedChinese => "简体中文",
        }
    }

    pub const fn supported_languages() -> [Self; 2] {
        [Self::English, Self::SimplifiedChinese]
    }

    pub fn from_locale_code(locale_code: &str) -> Self {
        let normalized_locale = locale_code.trim().replace('_', "-").to_ascii_lowercase();
        if normalized_locale.starts_with("zh") {
            Self::SimplifiedChinese
        } else {
            Self::English
        }
    }
}

fn default_language() -> AppLanguage {
    AppLanguage::English
}

pub const CURRENT_ONBOARDING_VERSION: u32 = 1;
pub const FONT_SIZE_MIN: f32 = 8.0;
pub const FONT_SIZE_MAX: f32 = 32.0;
pub const LINE_HEIGHT_MIN: f32 = 12.0;
pub const LINE_HEIGHT_MAX: f32 = 40.0;
pub const STEP: f32 = 0.5;
pub const RECENT_CONNECTIONS_COUNT_MIN: u8 = 0;
pub const RECENT_CONNECTIONS_COUNT_MAX: u8 = 20;
pub const WEB_SEARCH_MAX_RESULTS_MIN: u32 = 1;
pub const WEB_SEARCH_MAX_RESULTS_MAX: u32 = 50;
pub(crate) const DEFAULT_RECENT_CONNECTIONS_COUNT: u8 = 5;
pub(crate) const DEFAULT_WEB_SEARCH_MAX_RESULTS: u32 = 10;
const SFTP_BROWSER_COLUMN_COUNT: usize = 6;
pub(crate) const DEFAULT_FONT_SIZE: f32 = 14.0;
pub(crate) const DEFAULT_LINE_HEIGHT: f32 = 18.0;
pub(crate) const DEFAULT_CELL_WIDTH: f32 = 8.0;

#[cfg(target_os = "windows")]
pub const PLATFORM_DEFAULT_FONT: &str = "Consolas";

#[cfg(target_os = "macos")]
pub const PLATFORM_DEFAULT_FONT: &str = "Menlo";

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const PLATFORM_DEFAULT_FONT: &str = "DejaVu Sans Mono";

#[cfg(feature = "desktop-ui")]
static AVAILABLE_FONT_FAMILIES: OnceLock<Vec<String>> = OnceLock::new();

#[cfg(all(
    feature = "desktop-ui",
    not(any(target_os = "windows", target_os = "macos"))
))]
static LINUX_DEFAULT_FONT_FAMILY: OnceLock<String> = OnceLock::new();

#[cfg(target_os = "windows")]
pub fn default_font_fallbacks() -> Vec<String> {
    vec!["Microsoft YaHei".to_string(), "SimSun".to_string()]
}

#[cfg(target_os = "macos")]
pub fn default_font_fallbacks() -> Vec<String> {
    vec!["PingFang SC".to_string(), "Hiragino Sans GB".to_string()]
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn default_font_fallbacks() -> Vec<String> {
    vec![
        "Noto Sans CJK SC".to_string(),
        "WenQuanYi Micro Hei".to_string(),
    ]
}

fn default_sftp_browser_hidden_columns() -> Vec<usize> {
    vec![4, 5]
}

fn sanitize_sftp_browser_hidden_columns(columns: &mut Vec<usize>) {
    columns.retain(|column| *column < SFTP_BROWSER_COLUMN_COUNT);
    columns.sort_unstable();
    columns.dedup();

    if columns.len() >= SFTP_BROWSER_COLUMN_COUNT {
        *columns = default_sftp_browser_hidden_columns();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeId {
    Light,
    #[serde(alias = "one_dark")]
    Dark,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalCursorStyle {
    #[default]
    Block,
    Beam,
    Underline,
}

impl TerminalCursorStyle {
    pub const ALL: [Self; 3] = [Self::Block, Self::Beam, Self::Underline];
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalColorScheme {
    #[default]
    ThemeDefault,
    Dracula,
    Nord,
    CatppuccinMocha,
    CatppuccinLatte,
    SolarizedDark,
    SolarizedLight,
    TokyoNight,
    OneDark,
}

impl TerminalColorScheme {
    pub const ALL: [Self; 9] = [
        Self::ThemeDefault,
        Self::Dracula,
        Self::Nord,
        Self::CatppuccinMocha,
        Self::CatppuccinLatte,
        Self::SolarizedDark,
        Self::SolarizedLight,
        Self::TokyoNight,
        Self::OneDark,
    ];

    pub const fn preset_theme_id(self) -> Option<ThemeId> {
        match self {
            Self::ThemeDefault => None,
            Self::Dracula
            | Self::Nord
            | Self::CatppuccinMocha
            | Self::SolarizedDark
            | Self::TokyoNight
            | Self::OneDark => Some(ThemeId::Dark),
            Self::CatppuccinLatte | Self::SolarizedLight => Some(ThemeId::Light),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenSshIntegrationMode {
    #[default]
    Disabled,
    Direct,
    Bridge,
}

pub const SSH_KEEPALIVE_INTERVAL_SECS_DEFAULT: u64 = 30;
pub const SSH_KEEPALIVE_INTERVAL_SECS_MAX: u64 = 600;
pub const SSH_KEEPALIVE_MAX_DEFAULT: u32 = 3;
pub const SSH_KEEPALIVE_MAX_MIN: u32 = 1;
pub const SSH_KEEPALIVE_MAX_MAX: u32 = 20;
pub const SSH_CONNECT_TIMEOUT_SECS_DEFAULT: u64 = 15;
pub const SSH_CONNECT_TIMEOUT_SECS_MIN: u64 = 5;
pub const SSH_CONNECT_TIMEOUT_SECS_MAX: u64 = 120;

fn default_ssh_keepalive_interval_secs() -> u64 {
    SSH_KEEPALIVE_INTERVAL_SECS_DEFAULT
}

fn default_ssh_keepalive_max() -> u32 {
    SSH_KEEPALIVE_MAX_DEFAULT
}

fn default_ssh_connect_timeout_secs() -> u64 {
    SSH_CONNECT_TIMEOUT_SECS_DEFAULT
}

fn default_ssh_bridge_max_connections() -> u16 {
    16
}

fn default_ssh_bridge_max_channels_per_connection() -> u16 {
    64
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshBridgeConfig {
    #[serde(default = "default_ssh_bridge_max_connections")]
    pub max_connections: u16,
    #[serde(default = "default_ssh_bridge_max_channels_per_connection")]
    pub max_channels_per_connection: u16,
    #[serde(default)]
    pub security_policy: BridgeSecurityPolicy,
}

impl Default for SshBridgeConfig {
    fn default() -> Self {
        Self {
            max_connections: default_ssh_bridge_max_connections(),
            max_channels_per_connection: default_ssh_bridge_max_channels_per_connection(),
            security_policy: BridgeSecurityPolicy::default(),
        }
    }
}

impl SshBridgeConfig {
    pub fn sanitize(&mut self) {
        self.max_connections = self.max_connections.clamp(1, 128);
        self.max_channels_per_connection = self.max_channels_per_connection.clamp(1, 256);
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        self.security_policy.level.validate().map(|_| ())
    }
}

impl ThemeId {
    pub const fn is_dark(self) -> bool {
        matches!(self, ThemeId::Dark)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default)]
    pub rdp_client: crate::RdpClientSettings,
    /// If unset, use the built-in desktop when available. Preserve explicit opt-outs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embed_rdp: Option<bool>,
    /// Desktop presentation and input defaults are local to this device.
    #[serde(default)]
    pub vnc_actual_size: bool,
    #[serde(default)]
    pub vnc_view_only: bool,
    #[serde(default)]
    pub vnc_shortcuts: miaominal_core::rdp::RdpShortcuts,
    #[serde(default = "default_language")]
    pub language: AppLanguage,
    #[serde(default = "default_interface_font_family")]
    pub font_family: String,
    #[serde(default = "default_font_family")]
    pub terminal_font_family: String,
    #[serde(default = "default_font_fallbacks")]
    pub font_fallbacks: Vec<String>,
    #[serde(default = "default_font_size")]
    pub interface_font_size: f32,
    #[serde(default = "default_font_size")]
    pub terminal_font_size: f32,
    #[serde(default = "default_line_height")]
    pub line_height: f32,
    #[serde(default = "default_theme")]
    pub theme_id: ThemeId,
    #[serde(default = "default_seed_color")]
    pub seed_color: String,
    #[serde(default)]
    pub terminal_color_scheme: TerminalColorScheme,
    #[serde(default)]
    pub terminal_cursor_style: TerminalCursorStyle,
    #[serde(default = "default_recent_connections_count")]
    pub recent_connections_count: u8,
    #[serde(default)]
    pub key_bindings: TerminalKeyBindings,
    #[serde(default = "default_terminal_right_click_behavior")]
    pub terminal_right_click_behavior: TerminalRightClickBehavior,
    #[serde(default = "default_terminal_shift_right_click_context_menu")]
    pub terminal_shift_right_click_context_menu: bool,
    #[serde(default = "default_terminal_free_type_mode")]
    pub terminal_free_type_mode: bool,
    #[serde(default = "default_auto_collect_session_monitoring")]
    pub auto_collect_session_monitoring: bool,
    #[serde(default = "default_last_tab_close_behavior")]
    pub last_tab_close_behavior: LastTabCloseBehavior,
    #[serde(default = "default_window_close_behavior")]
    pub window_close_behavior: WindowCloseBehavior,
    #[serde(default = "default_monitor_history_duration")]
    pub monitor_history_duration: MonitorHistoryDuration,
    #[serde(default = "default_sftp_browser_hidden_columns")]
    pub local_sftp_hidden_columns: Vec<usize>,
    #[serde(default = "default_sftp_browser_hidden_columns")]
    pub remote_sftp_hidden_columns: Vec<usize>,
    #[serde(default = "default_completed_onboarding_version")]
    pub completed_onboarding_version: u32,
    #[serde(default = "default_local_vault_enabled")]
    pub local_vault_enabled: bool,
    #[serde(default = "default_local_vault_auto_lock_duration")]
    pub local_vault_auto_lock_duration: LocalVaultAutoLockDuration,
    #[serde(default)]
    pub ai_providers: Vec<AiProviderConfig>,
    #[serde(default)]
    pub last_model_selection: Option<ModelSelection>,
    #[serde(default, skip_serializing)]
    pub selected_ai_provider_id: Option<String>,
    #[serde(default)]
    pub agent_mode: AiAgentMode,
    /// In full-auto mode, also run destructive (L3) actions without asking.
    /// Off by default; the UI shows an explicit warning.
    #[serde(default)]
    pub agent_auto_approve_dangerous: bool,
    #[serde(default)]
    pub web_search: WebSearchConfig,
    #[serde(default)]
    pub open_ssh_integration_mode: OpenSshIntegrationMode,
    #[serde(default)]
    pub ssh_bridge: SshBridgeConfig,
    #[serde(default = "default_ssh_keepalive_interval_secs")]
    pub ssh_keepalive_interval_secs: u64,
    #[serde(default = "default_ssh_keepalive_max")]
    pub ssh_keepalive_max: u32,
    #[serde(default = "default_ssh_connect_timeout_secs")]
    pub ssh_connect_timeout_secs: u64,
    /// Deserialize-only compatibility field for settings written before
    /// `open_ssh_integration_mode` replaced the legacy boolean. SettingsStore consumes it during
    /// migration and it must never become persisted or runtime state again.
    #[serde(default, skip_serializing)]
    pub managed_open_ssh_integration_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncedSettings {
    #[serde(default)]
    pub terminal_color_scheme: TerminalColorScheme,
    #[serde(default)]
    pub terminal_cursor_style: TerminalCursorStyle,
    #[serde(default = "default_recent_connections_count")]
    pub recent_connections_count: u8,
    #[serde(default)]
    pub key_bindings: TerminalKeyBindings,
    #[serde(default = "default_terminal_right_click_behavior")]
    pub terminal_right_click_behavior: TerminalRightClickBehavior,
    #[serde(default = "default_terminal_shift_right_click_context_menu")]
    pub terminal_shift_right_click_context_menu: bool,
    #[serde(default = "default_terminal_free_type_mode")]
    pub terminal_free_type_mode: bool,
    #[serde(default = "default_auto_collect_session_monitoring")]
    pub auto_collect_session_monitoring: bool,
    #[serde(default = "default_last_tab_close_behavior")]
    pub last_tab_close_behavior: LastTabCloseBehavior,
    #[serde(default = "default_monitor_history_duration")]
    pub monitor_history_duration: MonitorHistoryDuration,
    #[serde(default = "default_sftp_browser_hidden_columns")]
    pub local_sftp_hidden_columns: Vec<usize>,
    #[serde(default = "default_sftp_browser_hidden_columns")]
    pub remote_sftp_hidden_columns: Vec<usize>,
    #[serde(default = "default_completed_onboarding_version")]
    pub completed_onboarding_version: u32,
    #[serde(default = "default_local_vault_auto_lock_duration")]
    pub local_vault_auto_lock_duration: LocalVaultAutoLockDuration,
    #[serde(default)]
    pub ai_providers: Vec<AiProviderConfig>,
    #[serde(default)]
    pub web_search: WebSearchConfig,
    #[serde(default = "default_ssh_keepalive_interval_secs")]
    pub ssh_keepalive_interval_secs: u64,
    #[serde(default = "default_ssh_keepalive_max")]
    pub ssh_keepalive_max: u32,
    #[serde(default = "default_ssh_connect_timeout_secs")]
    pub ssh_connect_timeout_secs: u64,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub fn default_font_family() -> String {
    PLATFORM_DEFAULT_FONT.to_string()
}

#[cfg(all(
    feature = "desktop-ui",
    not(any(target_os = "windows", target_os = "macos"))
))]
pub fn default_font_family() -> String {
    LINUX_DEFAULT_FONT_FAMILY
        .get_or_init(resolve_linux_default_font_family)
        .clone()
}

#[cfg(all(
    not(feature = "desktop-ui"),
    not(any(target_os = "windows", target_os = "macos"))
))]
pub fn default_font_family() -> String {
    PLATFORM_DEFAULT_FONT.to_string()
}

#[cfg(feature = "desktop-ui")]
pub fn available_font_families() -> Vec<String> {
    AVAILABLE_FONT_FAMILIES
        .get_or_init(discover_system_font_families)
        .clone()
}

#[cfg(feature = "desktop-ui")]
fn discover_system_font_families() -> Vec<String> {
    let mut database = fontdb::Database::new();
    database.load_system_fonts();

    let mut families: Vec<String> = database
        .faces()
        .filter_map(|face| face.families.first())
        .map(|(family, _)| family.trim().to_string())
        .filter(|family| !family.is_empty())
        .collect();
    sort_and_dedup_font_families(&mut families);

    if families.is_empty() {
        families.push(PLATFORM_DEFAULT_FONT.to_string());
    }

    families
}

#[cfg(feature = "desktop-ui")]
fn sort_and_dedup_font_families(families: &mut Vec<String>) {
    families.sort_by_cached_key(|family| family.to_ascii_lowercase());
    families.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
}

#[cfg(all(
    feature = "desktop-ui",
    not(any(target_os = "windows", target_os = "macos"))
))]
fn resolve_linux_default_font_family() -> String {
    let mut database = fontdb::Database::new();
    database.load_system_fonts();

    let families = [fontdb::Family::Monospace];
    let id = database.query(&fontdb::Query {
        families: &families,
        ..Default::default()
    });

    id.and_then(|id| database.face(id))
        .and_then(|face| face.families.first())
        .map(|(family, _)| family.clone())
        .unwrap_or_else(|| PLATFORM_DEFAULT_FONT.to_string())
}

const SYSTEM_UI_FONT: &str = ".SystemUIFont";

/// Keep user-selected and terminal fonts independent from the desktop UI default.
pub fn default_interface_font_family() -> String {
    if cfg!(feature = "desktop-ui") {
        SYSTEM_UI_FONT.to_owned()
    } else {
        default_font_family()
    }
}

fn default_font_size() -> f32 {
    DEFAULT_FONT_SIZE
}

fn default_line_height() -> f32 {
    DEFAULT_LINE_HEIGHT
}

fn default_theme() -> ThemeId {
    ThemeId::Light
}

fn default_seed_color() -> String {
    material_theme::DEFAULT_SEED_COLOR.to_string()
}

fn default_recent_connections_count() -> u8 {
    DEFAULT_RECENT_CONNECTIONS_COUNT
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: default_language(),
            font_family: default_interface_font_family(),
            terminal_font_family: default_font_family(),
            font_fallbacks: default_font_fallbacks(),
            interface_font_size: default_font_size(),
            terminal_font_size: default_font_size(),
            line_height: default_line_height(),
            theme_id: default_theme(),
            seed_color: default_seed_color(),
            terminal_color_scheme: TerminalColorScheme::default(),
            terminal_cursor_style: TerminalCursorStyle::default(),
            recent_connections_count: default_recent_connections_count(),
            key_bindings: TerminalKeyBindings::default(),
            terminal_right_click_behavior: default_terminal_right_click_behavior(),
            terminal_shift_right_click_context_menu:
                default_terminal_shift_right_click_context_menu(),
            terminal_free_type_mode: default_terminal_free_type_mode(),
            auto_collect_session_monitoring: default_auto_collect_session_monitoring(),
            last_tab_close_behavior: default_last_tab_close_behavior(),
            window_close_behavior: default_window_close_behavior(),
            monitor_history_duration: default_monitor_history_duration(),
            local_sftp_hidden_columns: default_sftp_browser_hidden_columns(),
            remote_sftp_hidden_columns: default_sftp_browser_hidden_columns(),
            completed_onboarding_version: default_completed_onboarding_version(),
            local_vault_enabled: default_local_vault_enabled(),
            local_vault_auto_lock_duration: default_local_vault_auto_lock_duration(),
            ai_providers: Vec::new(),
            selected_ai_provider_id: None,
            last_model_selection: None,
            agent_mode: AiAgentMode::default(),
            agent_auto_approve_dangerous: false,
            web_search: WebSearchConfig::default(),
            open_ssh_integration_mode: OpenSshIntegrationMode::Disabled,
            ssh_bridge: SshBridgeConfig::default(),
            ssh_keepalive_interval_secs: default_ssh_keepalive_interval_secs(),
            ssh_keepalive_max: default_ssh_keepalive_max(),
            ssh_connect_timeout_secs: default_ssh_connect_timeout_secs(),
            rdp_client: crate::RdpClientSettings::default(),
            embed_rdp: None,
            vnc_actual_size: false,
            vnc_view_only: false,
            vnc_shortcuts: miaominal_core::rdp::RdpShortcuts::default(),
            managed_open_ssh_integration_enabled: false,
        }
    }
}

impl AppSettings {
    pub fn sanitize(&mut self) {
        if self.font_family.trim().is_empty()
            || should_reset_legacy_platform_font(&self.font_family)
        {
            self.font_family = default_interface_font_family();
        }
        if self.terminal_font_family.trim().is_empty()
            || should_reset_legacy_platform_font(&self.terminal_font_family)
        {
            self.terminal_font_family = default_font_family();
        }
        self.interface_font_size = self.interface_font_size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
        self.terminal_font_size = self.terminal_font_size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
        self.line_height = self.line_height.clamp(LINE_HEIGHT_MIN, LINE_HEIGHT_MAX);
        self.seed_color = material_theme::normalize_seed_color(&self.seed_color)
            .unwrap_or_else(default_seed_color);
        self.recent_connections_count = self
            .recent_connections_count
            .clamp(RECENT_CONNECTIONS_COUNT_MIN, RECENT_CONNECTIONS_COUNT_MAX);
        sanitize_sftp_browser_hidden_columns(&mut self.local_sftp_hidden_columns);
        sanitize_sftp_browser_hidden_columns(&mut self.remote_sftp_hidden_columns);
        sanitize_ai_providers(&mut self.ai_providers);
        if self.last_model_selection.is_none()
            && let Some(id) = &self.selected_ai_provider_id
            && let Some(p) = self
                .ai_providers
                .iter()
                .find(|p| p.id == *id && !p.model.is_empty())
        {
            self.last_model_selection = Some(ModelSelection {
                provider_id: id.clone(),
                model_id: p.model.clone(),
                reasoning_effort: p
                    .reasoning_effort
                    .api_value()
                    .and_then(|v| ReasoningLevel::LEVELS.into_iter().find(|l| l.value() == v)),
            });
        }
        self.selected_ai_provider_id = None;
        self.web_search.sanitize();
        self.ssh_bridge.sanitize();
        self.ssh_keepalive_interval_secs = self
            .ssh_keepalive_interval_secs
            .min(SSH_KEEPALIVE_INTERVAL_SECS_MAX);
        self.ssh_keepalive_max = self
            .ssh_keepalive_max
            .clamp(SSH_KEEPALIVE_MAX_MIN, SSH_KEEPALIVE_MAX_MAX);
        self.ssh_connect_timeout_secs = self
            .ssh_connect_timeout_secs
            .clamp(SSH_CONNECT_TIMEOUT_SECS_MIN, SSH_CONNECT_TIMEOUT_SECS_MAX);
        self.managed_open_ssh_integration_enabled = false;
    }

    pub fn effective_font_family(&self) -> &str {
        if self.font_family.trim().is_empty() {
            if cfg!(feature = "desktop-ui") {
                SYSTEM_UI_FONT
            } else {
                PLATFORM_DEFAULT_FONT
            }
        } else {
            self.font_family.as_str()
        }
    }

    pub fn effective_terminal_font_family(&self) -> &str {
        if self.terminal_font_family.trim().is_empty() {
            PLATFORM_DEFAULT_FONT
        } else {
            self.terminal_font_family.as_str()
        }
    }

    pub fn effective_font_fallbacks(&self) -> &[String] {
        &self.font_fallbacks
    }

    pub fn should_show_onboarding(&self) -> bool {
        self.completed_onboarding_version < CURRENT_ONBOARDING_VERSION
    }

    pub fn mark_current_onboarding_completed(&mut self) {
        self.completed_onboarding_version = CURRENT_ONBOARDING_VERSION;
    }

    pub fn synced_settings(&self) -> SyncedSettings {
        SyncedSettings::from(self)
    }

    pub fn apply_synced_settings(&mut self, synced: &SyncedSettings) {
        self.terminal_color_scheme = synced.terminal_color_scheme;
        self.terminal_cursor_style = synced.terminal_cursor_style;
        self.recent_connections_count = synced.recent_connections_count;
        self.key_bindings = synced.key_bindings.clone();
        self.terminal_right_click_behavior = synced.terminal_right_click_behavior;
        self.terminal_shift_right_click_context_menu =
            synced.terminal_shift_right_click_context_menu;
        self.terminal_free_type_mode = synced.terminal_free_type_mode;
        self.auto_collect_session_monitoring = synced.auto_collect_session_monitoring;
        self.last_tab_close_behavior = synced.last_tab_close_behavior;
        self.monitor_history_duration = synced.monitor_history_duration;
        self.local_sftp_hidden_columns = synced.local_sftp_hidden_columns.clone();
        self.remote_sftp_hidden_columns = synced.remote_sftp_hidden_columns.clone();
        self.completed_onboarding_version = synced.completed_onboarding_version;
        self.local_vault_auto_lock_duration = synced.local_vault_auto_lock_duration;
        let mut ai_providers = synced.ai_providers.clone();
        sanitize_ai_providers(&mut ai_providers);
        self.ai_providers = ai_providers;
        self.web_search = synced.web_search.clone();
        self.web_search.sanitize();
        self.ssh_keepalive_interval_secs = synced
            .ssh_keepalive_interval_secs
            .min(SSH_KEEPALIVE_INTERVAL_SECS_MAX);
        self.ssh_keepalive_max = synced
            .ssh_keepalive_max
            .clamp(SSH_KEEPALIVE_MAX_MIN, SSH_KEEPALIVE_MAX_MAX);
        self.ssh_connect_timeout_secs = synced
            .ssh_connect_timeout_secs
            .clamp(SSH_CONNECT_TIMEOUT_SECS_MIN, SSH_CONNECT_TIMEOUT_SECS_MAX);
    }
}

impl SyncedSettings {
    /// Normalize mutable fields so that the revision hash is stable across
    /// serialize/deserialize/apply cycles. Must be called identically in both
    /// `apply_synced_settings` (before writing to disk) and in
    /// `build_plaintext_payload` (before hashing for the revision), otherwise
    /// the two sides diverge and every pull looks dirty.
    pub fn normalize(&mut self) {
        sanitize_ai_providers(&mut self.ai_providers);
        self.web_search.sanitize();
    }
}

impl From<&AppSettings> for SyncedSettings {
    fn from(settings: &AppSettings) -> Self {
        Self {
            terminal_color_scheme: settings.terminal_color_scheme,
            terminal_cursor_style: settings.terminal_cursor_style,
            recent_connections_count: settings.recent_connections_count,
            key_bindings: settings.key_bindings.clone(),
            terminal_right_click_behavior: settings.terminal_right_click_behavior,
            terminal_shift_right_click_context_menu: settings
                .terminal_shift_right_click_context_menu,
            terminal_free_type_mode: settings.terminal_free_type_mode,
            auto_collect_session_monitoring: settings.auto_collect_session_monitoring,
            last_tab_close_behavior: settings.last_tab_close_behavior,
            monitor_history_duration: settings.monitor_history_duration,
            local_sftp_hidden_columns: settings.local_sftp_hidden_columns.clone(),
            remote_sftp_hidden_columns: settings.remote_sftp_hidden_columns.clone(),
            completed_onboarding_version: settings.completed_onboarding_version,
            local_vault_auto_lock_duration: settings.local_vault_auto_lock_duration,
            ai_providers: settings.ai_providers.clone(),
            web_search: settings.web_search.clone(),
            ssh_keepalive_interval_secs: settings.ssh_keepalive_interval_secs,
            ssh_keepalive_max: settings.ssh_keepalive_max,
            ssh_connect_timeout_secs: settings.ssh_connect_timeout_secs,
        }
    }
}

fn sanitize_ai_providers(providers: &mut Vec<AiProviderConfig>) {
    for provider in providers.iter_mut() {
        provider.sanitize();
    }

    providers.retain(|provider| !provider.id.trim().is_empty());
    providers.sort_by_cached_key(|provider| provider.name.to_ascii_lowercase());

    let mut seen = std::collections::HashSet::new();
    for provider in providers.iter_mut() {
        while !seen.insert(provider.id.clone()) {
            provider.id = uuid::Uuid::new_v4().to_string();
        }
    }
}

fn should_reset_legacy_platform_font(font_family: &str) -> bool {
    let trimmed = font_family.trim();
    trimmed == ".ZedMono" || trimmed.eq_ignore_ascii_case("monospace")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_synced_settings_preserves_local_only_settings() {
        let mut local = AppSettings {
            language: AppLanguage::SimplifiedChinese,
            font_family: "JetBrains Mono".into(),
            terminal_font_family: "Fira Code".into(),
            font_fallbacks: vec!["Noto Sans CJK SC".into()],
            interface_font_size: 18.0,
            terminal_font_size: 19.0,
            line_height: 26.0,
            theme_id: ThemeId::Dark,
            seed_color: "#123456".into(),
            recent_connections_count: 1,
            agent_mode: AiAgentMode::FullAuto,
            window_close_behavior: WindowCloseBehavior::MinimizeToTray,
            ..AppSettings::default()
        };
        let remote = AppSettings {
            language: AppLanguage::English,
            font_family: "Fira Code".into(),
            terminal_font_family: "Cascadia Mono".into(),
            font_fallbacks: vec!["Sarasa Mono SC".into()],
            interface_font_size: 13.0,
            terminal_font_size: 15.0,
            line_height: 17.0,
            theme_id: ThemeId::Light,
            seed_color: "#abcdef".into(),
            recent_connections_count: 8,
            terminal_free_type_mode: true,
            auto_collect_session_monitoring: true,
            last_tab_close_behavior: LastTabCloseBehavior::OpenNewHomeTab,
            monitor_history_duration: MonitorHistoryDuration::ThirtyMinutes,
            local_sftp_hidden_columns: vec![0, 1],
            remote_sftp_hidden_columns: vec![2, 3],
            local_vault_enabled: true,
            local_vault_auto_lock_duration: LocalVaultAutoLockDuration::FiveMinutes,
            ai_providers: vec![AiProviderConfig {
                id: "provider-1".into(),
                name: "OpenAI prod".into(),
                kind: AiProviderKind::OpenAi,
                protocol: AiProviderKind::OpenAi.protocol(),
                model: "gpt-4o".into(),
                models: Vec::new(),
                base_url: String::new(),
                api_key_env: String::new(),
                has_api_key: true,
                enabled: true,
                context_window: None,
                temperature: None,
                max_tokens: None,
                reasoning_effort: AiReasoningEffort::High,
            }],
            ..AppSettings::default()
        };

        local.apply_synced_settings(&remote.synced_settings());

        assert_eq!(local.language, AppLanguage::SimplifiedChinese);
        assert_eq!(local.font_family, "JetBrains Mono");
        assert_eq!(local.terminal_font_family, "Fira Code");
        assert_eq!(local.font_fallbacks, vec!["Noto Sans CJK SC"]);
        assert_eq!(local.interface_font_size, 18.0);
        assert_eq!(local.terminal_font_size, 19.0);
        assert_eq!(local.line_height, 26.0);
        assert_eq!(local.theme_id, ThemeId::Dark);
        assert_eq!(local.seed_color, "#123456");
        assert_eq!(local.recent_connections_count, 8);
        assert_eq!(
            local.window_close_behavior,
            WindowCloseBehavior::MinimizeToTray
        );
        assert!(local.terminal_free_type_mode);
        assert!(local.auto_collect_session_monitoring);
        assert_eq!(
            local.last_tab_close_behavior,
            LastTabCloseBehavior::OpenNewHomeTab
        );
        assert_eq!(
            local.monitor_history_duration,
            MonitorHistoryDuration::ThirtyMinutes
        );
        assert_eq!(local.local_sftp_hidden_columns, vec![0, 1]);
        assert_eq!(local.remote_sftp_hidden_columns, vec![2, 3]);
        assert!(!local.local_vault_enabled);
        assert_eq!(local.agent_mode, AiAgentMode::FullAuto);
        assert_eq!(
            local.local_vault_auto_lock_duration,
            LocalVaultAutoLockDuration::FiveMinutes
        );
        assert_eq!(local.ai_providers.len(), 1);
        assert_eq!(local.ai_providers[0].name, "OpenAI prod");
        assert!(local.ai_providers[0].has_api_key);
        assert_eq!(
            local.ai_providers[0].reasoning_effort,
            AiReasoningEffort::High
        );
    }

    #[test]
    fn legacy_ai_provider_defaults_reasoning_effort() {
        let provider: AiProviderConfig = toml::from_str(
            r#"
id = "provider-1"
name = "OpenAI"
kind = "open_ai"
model = "gpt-4o"
"#,
        )
        .expect("legacy provider should deserialize");

        assert_eq!(provider.reasoning_effort, AiReasoningEffort::Default);
    }

    #[test]
    fn provider_overrides_are_distinct_from_automatic_and_selection_is_local() {
        let mut s: AppSettings = toml::from_str(
            r#"
selected_ai_provider_id="id"
[[ai_providers]]
id="id"
name="custom"
kind="custom_anthropic"
model="A"
max_tokens=400
reasoning_effort="high"
[[ai_providers.models]]
id="A"
vision=false
reasoning_levels=[]
"#,
        )
        .unwrap();
        s.sanitize();
        let saved = toml::to_string(&s).unwrap();
        let synced = toml::to_string(&s.synced_settings()).unwrap();
        assert!(!synced.contains("reasoning_effort"));
        assert!(!synced.contains("last_model_selection"));
        assert!(saved.contains("protocol = \"anthropic\""));
        let mut restored: AppSettings = toml::from_str(&saved).unwrap();
        restored.sanitize();
        assert_eq!(
            restored.last_model_selection.unwrap().reasoning_effort,
            Some(ReasoningLevel::High)
        );
        let m = &restored.ai_providers[0].models[0];
        assert_eq!(m.vision, Some(false));
        assert_eq!(m.reasoning_levels, Some(vec![]));
        assert_eq!(m.max_tokens, Some(400));
    }

    #[test]
    fn agent_mode_round_trips() {
        for mode in [
            AiAgentMode::Ask,
            AiAgentMode::Execute,
            AiAgentMode::NonBlocking,
            AiAgentMode::FullAuto,
        ] {
            let settings = AppSettings {
                agent_mode: mode,
                ..AppSettings::default()
            };
            let serialized = toml::to_string(&settings).expect("settings should serialize");
            let restored: AppSettings =
                toml::from_str(&serialized).expect("settings should deserialize");

            assert_eq!(restored.agent_mode, mode);
        }
    }

    #[test]
    fn ai_provider_sanitize_fills_required_fields() {
        let mut settings = AppSettings {
            ai_providers: vec![AiProviderConfig {
                id: String::new(),
                name: String::new(),
                kind: AiProviderKind::Anthropic,
                protocol: AiProviderKind::Anthropic.protocol(),
                model: String::new(),
                models: Vec::new(),
                base_url: " https://api.example.com/ ".into(),
                api_key_env: " ANTHROPIC_API_KEY ".into(),
                has_api_key: false,
                enabled: true,
                context_window: None,
                temperature: None,
                max_tokens: None,
                reasoning_effort: AiReasoningEffort::Default,
            }],
            ..AppSettings::default()
        };

        settings.sanitize();

        assert!(!settings.ai_providers[0].id.is_empty());
        assert_eq!(settings.ai_providers[0].name, "Anthropic");
        assert_eq!(
            settings.ai_providers[0].model,
            AiProviderKind::Anthropic.default_model()
        );
        assert_eq!(settings.ai_providers[0].base_url, "https://api.example.com");
        assert_eq!(settings.ai_providers[0].api_key_env, "ANTHROPIC_API_KEY");
    }

    #[test]
    fn ai_models_preserve_limits_and_chat_selection_across_round_trips() {
        let mut p = AiProviderConfig::new(AiProviderKind::Custom);
        p.model = "a".into();
        p.max_tokens = Some(321);
        p.models = p.configured_models();
        for id in [" b ", "b", "  "] {
            p.models.push(AiModelConfig {
                id: id.into(),
                max_tokens: None,
                context_window: Some(8192),
                ..Default::default()
            });
        }
        p.sanitize();
        assert_eq!(p.models.len(), 2);
        assert!(p.select_model("b"));
        assert!(!p.select_model("missing"));
        assert_eq!(p.max_tokens, None);
        assert_eq!(p.context_window, Some(8192));
        let mut restored: AiProviderConfig = toml::from_str(&toml::to_string(&p).unwrap()).unwrap();
        assert_eq!(p.models, restored.models);
        assert_eq!(restored.model, "a");
        restored.models.pop();
        restored.sanitize();
        assert_eq!(restored.model, "a");
        assert_eq!(restored.max_tokens, Some(321));
        assert_eq!(restored.context_window, None);
    }

    #[test]
    fn ai_provider_sanitize_clears_invalid_optional_limits() {
        let mut provider = AiProviderConfig {
            id: "provider-1".into(),
            name: "OpenAI".into(),
            kind: AiProviderKind::OpenAi,
            protocol: AiProviderKind::OpenAi.protocol(),
            model: "gpt-4o".into(),
            models: Vec::new(),
            base_url: String::new(),
            api_key_env: String::new(),
            has_api_key: true,
            enabled: true,
            context_window: Some(0),
            temperature: Some(-0.1),
            max_tokens: Some(0),
            reasoning_effort: AiReasoningEffort::Default,
        };

        provider.sanitize();

        assert_eq!(provider.context_window, None);
        assert_eq!(provider.temperature, None);
        assert_eq!(provider.max_tokens, None);
    }

    #[test]
    fn synced_settings_omits_local_vault_enabled() {
        let settings = AppSettings {
            local_vault_enabled: true,
            ..AppSettings::default()
        };

        let serialized =
            toml::to_string(&settings.synced_settings()).expect("synced settings should serialize");

        assert!(!serialized.contains("local_vault_enabled"));
    }

    #[test]
    fn synced_settings_round_trip_preserves_terminal_free_type_mode() {
        let settings = AppSettings {
            terminal_free_type_mode: true,
            ..AppSettings::default()
        };

        let serialized =
            toml::to_string(&settings.synced_settings()).expect("synced settings should serialize");
        let restored: SyncedSettings =
            toml::from_str(&serialized).expect("synced settings should deserialize");

        assert!(restored.terminal_free_type_mode);
    }

    #[test]
    fn legacy_synced_settings_default_terminal_free_type_mode_to_false() {
        let restored: SyncedSettings =
            toml::from_str("").expect("legacy synced settings should deserialize");

        assert!(!restored.terminal_free_type_mode);
        assert_eq!(
            restored.key_bindings.prev_command,
            default_binding_prev_command()
        );
        assert_eq!(
            restored.key_bindings.next_command,
            default_binding_next_command()
        );
    }

    #[test]
    fn sanitize_clears_blank_model_display_name_and_system_prompt() {
        let mut provider = AiProviderConfig::custom(AiProtocol::OpenAiChat);
        provider.models = vec![AiModelConfig {
            id: " m1 ".into(),
            display_name: Some("   ".into()),
            system_prompt: Some(" \n\t ".into()),
            ..Default::default()
        }];
        provider.sanitize();
        assert_eq!(provider.models[0].id, "m1");
        assert_eq!(provider.models[0].display_name, None);
        assert_eq!(provider.models[0].system_prompt, None);
    }
}

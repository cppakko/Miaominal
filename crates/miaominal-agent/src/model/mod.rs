//! Model access layer.
//!
//! The engine talks to language models only through [`ModelClient`]. Two wire
//! protocols are implemented in-house (no third-party agent framework):
//! OpenAI-compatible Chat Completions and Anthropic Messages. Provider presets
//! from Settings select defaults (base URL, protocol, capability table).

mod anthropic;
mod capabilities;
pub mod discovery;
mod http;
mod openai_chat;
mod reasoning;
mod sse;

pub use capabilities::{ProviderPreset, model_capabilities, provider_preset, supports_vision};
pub use reasoning::{AgentReasoningSupport, agent_reasoning_support};

use crate::catalog::resolver::{ResolvedModel, resolve_model};
use crate::error::AgentResult;
use futures::future::BoxFuture;
use futures::stream::BoxStream;
use miaominal_settings::ReasoningLevel;
use miaominal_settings::{AiProviderKind, AiReasoningEffort};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

pub use miaominal_settings::AiProtocol as WireProtocol;

/// Fully resolved model configuration used for one session.
#[derive(Clone)]
pub struct ModelProfile {
    pub resolved: Option<ResolvedModel>,
    pub effort: Option<ReasoningLevel>,
    pub provider_id: String,
    pub provider_name: String,
    pub kind: AiProviderKind,
    pub protocol: WireProtocol,
    pub model: String,
    /// Already resolved: empty user input is replaced by the preset default.
    pub base_url: String,
    pub api_key: String,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u64>,
    pub reasoning_effort: AiReasoningEffort,
    /// User override of the context window in tokens.
    pub context_window: Option<u64>,
}

/// How reasoning produced by the model must be replayed in later requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningReplay {
    /// Never send reasoning back.
    Never,
    /// Send back only for completions inside the current tool loop (i.e. after
    /// the latest user message). Required by DeepSeek thinking mode with tools
    /// and by Anthropic extended thinking with tool use.
    CurrentTurn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelCapabilities {
    pub vision: bool,
    pub parallel_tool_calls: bool,
    pub reasoning_replay: ReasoningReplay,
    /// Context window in tokens (override applied).
    pub context_window: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON schema object for the arguments.
    pub parameters: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserPart {
    Text(String),
    Image {
        mime_type: String,
        data_base64: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssistantPart {
    Text(String),
    /// Model reasoning. `signature` is Anthropic's thinking signature.
    Reasoning {
        text: String,
        signature: Option<String>,
    },
    /// Anthropic `redacted_thinking` block payload.
    RedactedReasoning(String),
    ToolCall {
        id: String,
        name: String,
        /// Raw JSON argument text exactly as produced by the model.
        arguments: String,
    },
}

/// Provider-neutral conversation message.
///
/// Adapters are responsible for protocol-specific grouping, e.g. Anthropic
/// requires consecutive tool results (and any following user text) to be
/// merged into one `user` message, while OpenAI uses one `tool` message per
/// result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireMessage {
    User(Vec<UserPart>),
    Assistant(Vec<AssistantPart>),
    ToolResult {
        call_id: String,
        content: String,
        is_error: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelRequest {
    pub system: String,
    pub messages: Vec<WireMessage>,
    pub tools: Vec<ToolSpec>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Input tokens served from the provider prompt cache, when reported.
    pub cached_input_tokens: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FinishReason {
    Stop,
    ToolCalls,
    Length,
    Other(String),
}

/// Streaming event produced by a model adapter.
///
/// Ordering contract: events arrive in the order the model produced content.
/// A `ReasoningSignature` closes the reasoning block currently being streamed.
/// Tool call `index` values are unique within one completion; argument deltas
/// for an index always follow its `ToolCallStart`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelEvent {
    ResponseModel(String),
    TextDelta(String),
    ReasoningDelta(String),
    ReasoningSignature(String),
    RedactedReasoning(String),
    ToolCallStart {
        index: usize,
        id: String,
        name: String,
    },
    ToolCallArgsDelta {
        index: usize,
        delta: String,
    },
    Usage(TokenUsage),
    Finish(FinishReason),
}

pub type ModelEventStream = BoxStream<'static, AgentResult<ModelEvent>>;

pub trait ModelClient: Send + Sync {
    fn snapshot(&self) -> Option<crate::transcript::ModelSnapshot> {
        self.resolved().map(|r| crate::transcript::ModelSnapshot {
            requested: r.id.clone(),
            display_name: r.display_name.clone(),
            context_window: r.context_window,
            vision: r.vision,
            tools: r.tool_call,
            ..Default::default()
        })
    }
    fn capabilities(&self) -> ModelCapabilities;
    fn resolved(&self) -> Option<&ResolvedModel> {
        None
    }
    fn input_budget(&self, ratio: f64) -> usize {
        let window = self.capabilities().context_window;
        let nominal = (window as f64 * ratio) as u64;
        self.resolved().map_or(nominal, |r| {
            // Catalogs sometimes report output == context (output may fill the
            // whole window). Cap the reserved output headroom so input never
            // collapses to a tiny budget unless max_input_tokens explicitly
            // sets a smaller limit.
            let reserve = r
                .max_output_tokens
                .filter(|out| *out < window)
                .map(|out| out.min(window / 2))
                .unwrap_or(0);
            nominal
                .min(r.max_input_tokens.unwrap_or(window))
                .min(window.saturating_sub(reserve))
        }) as usize
    }

    /// Start one streaming completion. Errors before the first byte (HTTP
    /// status, connection) are returned from the future; errors mid-stream are
    /// yielded as stream items. Dropping the stream aborts the request.
    fn stream(&self, request: ModelRequest) -> BoxFuture<'_, AgentResult<ModelEventStream>>;
}

/// Effective base URL for a provider, falling back to its preset default when blank.
pub fn effective_base_url(config: &miaominal_settings::AiProviderConfig) -> &str {
    let trimmed = config.base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        provider_preset(config.kind).default_base_url
    } else {
        trimmed
    }
}

/// Endpoints are base paths. Clients append the protocol-specific route.
pub fn valid_provider_base_url(value: &str) -> bool {
    let value = value.trim();
    (value.starts_with("https://") || value.starts_with("http://"))
        && !value.chars().any(char::is_whitespace)
        && reqwest::Url::parse(value).is_ok_and(|url| {
            url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
        })
}

impl ModelProfile {
    /// Resolve a Settings provider entry. Fails for providers that need
    /// sign-in flows not supported yet (ChatGPT/Copilot OAuth) and for
    /// custom endpoints without a base URL.
    pub fn from_provider(
        config: &miaominal_settings::AiProviderConfig,
        api_key: String,
    ) -> AgentResult<Self> {
        let preset = provider_preset(config.kind);
        if !preset.supported {
            return Err(crate::error::AgentError::UnsupportedProvider(format!(
                "{} 需要账号登录，当前版本的助手暂不支持，请改用 API Key 方式的服务商。",
                config.name
            )));
        }
        let base_url = effective_base_url(config).to_string();
        if !valid_provider_base_url(&base_url) {
            return Err(crate::error::AgentError::UnsupportedProvider(format!(
                "服务商 {} 没有填写 Base URL。",
                config.name
            )));
        }
        let model = config
            .configured_models()
            .into_iter()
            .find(|m| m.id == config.model)
            .ok_or_else(|| crate::AgentError::UnsupportedProvider("请选择有效模型".into()))?;
        let resolved = resolve_model(config, &model);
        let effort = config.reasoning_effort.api_value().and_then(|value| {
            ReasoningLevel::LEVELS
                .into_iter()
                .find(|l| l.value() == value && resolved.reasoning.accepts(*l))
        });
        Ok(Self {
            resolved: Some(resolved),
            effort,
            provider_id: config.id.clone(),
            provider_name: config.name.clone(),
            kind: config.kind,
            protocol: config.protocol,
            model: config.model.trim().to_string(),
            base_url,
            api_key,
            temperature: config.temperature,
            max_tokens: config.max_tokens,
            // A different model on this provider may have enabled reasoning.
            // Keep that preference, but omit it on incompatible models.
            reasoning_effort: if !config.models.is_empty()
                && agent_reasoning_support(config.kind, &config.model)
                    == AgentReasoningSupport::Unsupported
            {
                AiReasoningEffort::Default
            } else {
                config.reasoning_effort
            },
            context_window: config.context_window,
        })
    }
}

/// Build the client for a resolved profile.
pub fn client_for(profile: ModelProfile) -> AgentResult<Arc<dyn ModelClient>> {
    match profile.protocol {
        WireProtocol::OpenAiChat => Ok(Arc::new(openai_chat::OpenAiChatClient::new(profile)?)),
        WireProtocol::Anthropic => Ok(Arc::new(anthropic::AnthropicClient::new(profile)?)),
    }
}
pub(crate) use capabilities::default_context_window;
pub(crate) use reasoning::uses_thinking_budget;

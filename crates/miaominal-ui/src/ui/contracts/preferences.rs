//! Commands and immutable provider preferences shared by Settings and Agent.
//!
//! Settings owns preference persistence. Shell supplies a weak Settings adapter
//! when it wires Agent; consumers retain no Settings controller or form handles.

use gpui_kit::App;
use miaominal_core::profile::RdpOpenMode;
use miaominal_settings::{AiProviderConfig, AiReasoningEffort};
use std::rc::Rc;

/// An explicit embedded preference must surface an error on external-only builds.
pub(in crate::ui) fn use_embedded_rdp(mode: RdpOpenMode, preference: Option<bool>) -> bool {
    match mode {
        RdpOpenMode::Default => preference.unwrap_or(cfg!(feature = "embedded-rdp")),
        RdpOpenMode::Embedded => true,
        RdpOpenMode::External => false,
    }
}

#[test]
fn rdp_host_overrides_device_preference_and_missing_setting_follows_build() {
    use RdpOpenMode::*;
    assert_eq!(
        use_embedded_rdp(Default, None),
        cfg!(feature = "embedded-rdp")
    );
    for preference in [false, true] {
        assert_eq!(use_embedded_rdp(Default, Some(preference)), preference);
        assert!(use_embedded_rdp(Embedded, Some(preference)));
        assert!(!use_embedded_rdp(External, Some(preference)));
    }
}

#[derive(Clone, Default)]
pub(in crate::ui) struct AgentPreferencesSnapshot {
    providers: Vec<AiProviderConfig>,
    selected_provider_id: Option<String>,
}

impl AgentPreferencesSnapshot {
    pub(in crate::ui) fn new(
        providers: Vec<AiProviderConfig>,
        selected_provider_id: Option<String>,
    ) -> Self {
        Self {
            providers,
            selected_provider_id,
        }
    }

    pub(in crate::ui) fn providers(&self) -> impl Iterator<Item = &AiProviderConfig> {
        self.providers.iter().filter(|p| ai_provider_available(p))
    }

    pub(in crate::ui) fn selected_provider(&self) -> Option<&AiProviderConfig> {
        selected_chat_provider(&self.providers, self.selected_provider_id.as_deref())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum SftpBrowserSide {
    Local,
    Remote,
}

type ReadPreferences = dyn Fn(&App) -> AgentPreferencesSnapshot;
type SelectProvider = dyn Fn(String, String, &mut App);
type SetReasoningEffort = dyn Fn(&str, AiReasoningEffort, &mut App);

pub(in crate::ui) fn ai_provider_available(provider: &AiProviderConfig) -> bool {
    let preset = miaominal_agent::model::provider_preset(provider.kind);
    provider.enabled
        && preset.supported
        && !provider.model.trim().is_empty()
        && (!provider.base_url.trim().is_empty() || !preset.default_base_url.is_empty())
}

pub(in crate::ui) fn selected_chat_provider<'a>(
    providers: &'a [AiProviderConfig],
    selected: Option<&str>,
) -> Option<&'a AiProviderConfig> {
    let mut available = providers.iter().filter(|p| ai_provider_available(p));
    available
        .clone()
        .find(|p| Some(p.id.as_str()) == selected)
        .or_else(|| available.next())
}

#[test]
fn provider_selection_skips_disabled_and_incomplete_entries() {
    use miaominal_settings::AiProviderKind;
    let mut local = AiProviderConfig::new(AiProviderKind::Custom);
    local.base_url = "http://localhost:8888".into();
    let mut disabled = AiProviderConfig::new(AiProviderKind::OpenAi);
    disabled.enabled = false;
    let available = AiProviderConfig::new(AiProviderKind::Anthropic);
    let mut providers = [disabled, local, available];
    let selected = providers[1].id.clone();
    assert_eq!(
        selected_chat_provider(&providers, Some(&selected)),
        Some(&providers[2])
    );
    providers[1].model = "local".into();
    assert_eq!(
        selected_chat_provider(&providers, Some(&selected)),
        Some(&providers[1])
    );
    providers[1].enabled = false;
    assert_eq!(
        selected_chat_provider(&providers, Some(&selected)),
        Some(&providers[2])
    );
}

#[derive(Clone)]
pub(in crate::ui) struct AgentPreferencesPort {
    read: Rc<ReadPreferences>,
    select_provider: Rc<SelectProvider>,
    set_reasoning_effort: Rc<SetReasoningEffort>,
}

impl AgentPreferencesPort {
    pub(in crate::ui) fn new(
        read: impl Fn(&App) -> AgentPreferencesSnapshot + 'static,
        select_provider: impl Fn(String, String, &mut App) + 'static,
        set_reasoning_effort: impl Fn(&str, AiReasoningEffort, &mut App) + 'static,
    ) -> Self {
        Self {
            read: Rc::new(read),
            select_provider: Rc::new(select_provider),
            set_reasoning_effort: Rc::new(set_reasoning_effort),
        }
    }

    pub(in crate::ui) fn snapshot(&self, cx: &App) -> AgentPreferencesSnapshot {
        (self.read)(cx)
    }

    pub(in crate::ui) fn select_provider(&self, provider_id: String, model: String, cx: &mut App) {
        (self.select_provider)(provider_id, model, cx);
    }

    pub(in crate::ui) fn set_reasoning_effort(
        &self,
        provider_id: &str,
        effort: AiReasoningEffort,
        cx: &mut App,
    ) {
        (self.set_reasoning_effort)(provider_id, effort, cx);
    }
}

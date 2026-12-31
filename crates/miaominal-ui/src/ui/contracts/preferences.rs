//! Commands and immutable provider preferences shared by Settings and Agent.
//!
//! Settings owns preference persistence. Shell supplies a weak Settings adapter
//! when it wires Agent; consumers retain no Settings controller or form handles.

use gpui_kit::App;
use miaominal_core::profile::RdpOpenMode;
use miaominal_settings::{AiProviderConfig, ModelSelection};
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
}

impl AgentPreferencesSnapshot {
    pub(in crate::ui) fn new(providers: Vec<AiProviderConfig>) -> Self {
        Self { providers }
    }

    pub(in crate::ui) fn providers(&self) -> impl Iterator<Item = &AiProviderConfig> {
        self.providers.iter().filter(|p| ai_provider_available(p))
    }

    pub(in crate::ui) fn selected(
        &self,
        selection: Option<&ModelSelection>,
    ) -> Option<(
        &AiProviderConfig,
        miaominal_agent::catalog::resolver::ResolvedModel,
    )> {
        let selected = selection?;
        let p = self.providers().find(|p| p.id == selected.provider_id)?;
        let m = p
            .configured_models()
            .into_iter()
            .find(|m| m.id == selected.model_id)?;
        Some((
            p,
            miaominal_services::provider_service::resolve_model(p, &m),
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum SftpBrowserSide {
    Local,
    Remote,
}

type ReadPreferences = dyn Fn(&App) -> AgentPreferencesSnapshot;
type SelectProvider = dyn Fn(ModelSelection, &mut App);

pub(in crate::ui) fn ai_provider_available(provider: &AiProviderConfig) -> bool {
    let preset = miaominal_agent::model::provider_preset(provider.kind);
    let url = if provider.base_url.is_empty() {
        preset.default_base_url
    } else {
        &provider.base_url
    };
    provider.enabled
        && preset.supported
        && provider.model_ids().any(|id| !id.trim().is_empty())
        && miaominal_agent::model::valid_provider_base_url(url)
        && (!provider.kind.requires_api_key()
            || provider.has_api_key
            || !provider.api_key_env.is_empty())
}

#[derive(Clone)]
pub(in crate::ui) struct AgentPreferencesPort {
    read: Rc<ReadPreferences>,
    remember: Rc<SelectProvider>,
}
impl AgentPreferencesPort {
    pub(in crate::ui) fn new(
        read: impl Fn(&App) -> AgentPreferencesSnapshot + 'static,
        remember: impl Fn(ModelSelection, &mut App) + 'static,
    ) -> Self {
        Self {
            read: Rc::new(read),
            remember: Rc::new(remember),
        }
    }
    pub(in crate::ui) fn snapshot(&self, cx: &App) -> AgentPreferencesSnapshot {
        (self.read)(cx)
    }
    pub(in crate::ui) fn remember(&self, selection: ModelSelection, cx: &mut App) {
        (self.remember)(selection, cx)
    }
}

#[test]
fn provider_selection_never_substitutes_another_endpoint() {
    use miaominal_settings::AiProviderKind;
    let mut p = AiProviderConfig::new(AiProviderKind::Custom);
    p.model = "shared".into();
    p.base_url = "http://localhost/v1".into();
    let mut other = p.clone();
    other.id = "other".into();
    let mut snapshot = AgentPreferencesSnapshot::new(vec![p.clone(), other]);
    let mut selection = ModelSelection {
        provider_id: p.id,
        model_id: p.model,
        reasoning_effort: None,
    };
    assert!(snapshot.selected(None).is_none());
    assert!(snapshot.selected(Some(&selection)).is_some());
    snapshot.providers[0].enabled = false;
    assert!(snapshot.selected(Some(&selection)).is_none());
    selection.provider_id = "other".into();
    selection.model_id = "removed".into();
    assert!(snapshot.selected(Some(&selection)).is_none());
}

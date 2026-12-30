use super::*;
#[path = "dialogs.rs"]
mod dialogs;
#[path = "overlays.rs"]
mod overlays;
use crate::ui::components::animation::WorkspaceEntrance;
use crate::ui::components::{
    FontFamilyPickerState, new_font_family_picker, sync_font_family_picker,
};
use crate::ui::contracts::overlay::OverlayRevisionState;
use overlays::{SettingsOverlay, SettingsOverlayPresentation};

use super::{AppCommand, CatalogQueryPort};
use crate::ui::contracts::preferences::ai_provider_kind_chat_supported;
use crate::ui::contracts::settings::{ProfileImportCallback, ProfileImportReport};
use crate::ui::i18n;
use anyhow::{Result, anyhow};
use gpui_kit::component::{
    Colorize, IndexPath,
    color_picker::{ColorPickerEvent, ColorPickerState},
    combobox::ComboboxEvent,
    input::{InputEvent, InputState},
    select::{SelectEvent, SelectState},
};
use gpui_kit::{
    AnyWindowHandle, App, Context, Entity, EventEmitter, FocusHandle, Subscription, Window,
    WindowHandle, rgb,
};
use miaominal_core::profile::ImportSourceKind;
use miaominal_core::proxy::{ProxyAuthMode, ProxyProfile, ProxyProtocol};
use miaominal_core::ssh_bridge_security::{
    BridgeAuthorizationDecision, BridgePendingPhase, BridgeSecurityLevel, BridgeSecurityPolicy,
    BridgeSecuritySnapshot, DEFAULT_BRIDGE_APPROVAL_TIMEOUT_SECS,
};
use miaominal_secrets::{ProtectedPassphrase, SecretStore};
use miaominal_services::{
    LocalVaultPassphraseChangeOutcome, LocalVaultTransition, OpenSshIntegrationService,
    ProxyPasswordUpdate, ProxyService, SettingsService, SshBridgeService, SyncExecutor,
};
use miaominal_settings::{
    AiProviderKind, AiReasoningEffort, AppLanguage, AppSettings, KeyBinding, LastTabCloseBehavior,
    LocalVaultAutoLockDuration, MonitorHistoryDuration, OpenSshIntegrationMode,
    TerminalKeyBindings, TerminalRightClickBehavior, ThemeId, WebSearchProviderKind,
    WindowCloseBehavior,
};
use miaominal_ssh::{SshBridgeStatus, SshBridgeSyncResult};
use miaominal_storage::{ProxyStore, SettingsStore};
use miaominal_sync::{
    SyncConfig, SyncInterventionReason, SyncProvider, SyncStatus, capability::CapabilityReason,
    engine::SyncEngine,
};
use std::cell::Cell;
use std::time::{Duration, Instant};
use tokio::runtime::Handle as TokioHandle;

fn open_ssh_integration_mode_label(mode: OpenSshIntegrationMode) -> String {
    i18n::string(match mode {
        OpenSshIntegrationMode::Disabled => "settings.openssh_integration.modes.disabled",
        OpenSshIntegrationMode::Direct => "settings.openssh_integration.modes.direct",
        OpenSshIntegrationMode::Bridge => "settings.openssh_integration.modes.bridge",
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SshBridgeLifecycleAction {
    Enable,
    Disable,
}

struct BridgeApprovalNotification;

fn ssh_bridge_lifecycle_action(mode: OpenSshIntegrationMode) -> SshBridgeLifecycleAction {
    match mode {
        OpenSshIntegrationMode::Bridge => SshBridgeLifecycleAction::Enable,
        OpenSshIntegrationMode::Disabled | OpenSshIntegrationMode::Direct => {
            SshBridgeLifecycleAction::Disable
        }
    }
}

fn bridge_security_rank(level: BridgeSecurityLevel) -> u8 {
    match level {
        BridgeSecurityLevel::Standard => 0,
        BridgeSecurityLevel::RequireApproval { .. } => 1,
        BridgeSecurityLevel::RequireSystemAuth => 2,
    }
}

fn begin_ssh_bridge_auth(in_flight: &mut HashSet<String>, request_id: &str) -> bool {
    if !in_flight.is_empty() {
        return false;
    }
    in_flight.insert(request_id.to_string())
}

fn bridge_system_auth_decision(
    outcome: crate::ui::bridge_security_platform::SystemAuthVerification,
) -> BridgeAuthorizationDecision {
    use crate::ui::bridge_security_platform::SystemAuthVerification;

    match outcome {
        SystemAuthVerification::Verified => BridgeAuthorizationDecision::SystemAuthVerified,
        SystemAuthVerification::Canceled => BridgeAuthorizationDecision::SystemAuthCancelled,
        SystemAuthVerification::Unavailable => BridgeAuthorizationDecision::SystemAuthUnavailable,
        SystemAuthVerification::Busy
        | SystemAuthVerification::RetriesExhausted
        | SystemAuthVerification::Failed => BridgeAuthorizationDecision::SystemAuthFailed,
    }
}

fn bridge_security_display_text(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

fn apply_open_ssh_integration_mode_change(
    settings_store: &mut SettingsStore,
    integration_service: &OpenSshIntegrationService,
    mode: OpenSshIntegrationMode,
) -> Result<SshBridgeSyncResult> {
    let previous = settings_store.settings().open_ssh_integration_mode;
    let result = if mode == OpenSshIntegrationMode::Bridge {
        integration_service.defer_current_bridge_activation()
    } else {
        integration_service.set_mode(mode)?
    };
    if let Err(error) =
        settings_store.update_unpublished(|next| next.open_ssh_integration_mode = mode)
    {
        return match integration_service.set_mode(previous) {
            Ok(_) => Err(anyhow!(
                "failed to persist OpenSSH integration mode; restored {previous:?}: {error}"
            )),
            Err(rollback_error) => Err(anyhow!(
                "failed to persist OpenSSH integration mode: {error}; failed to restore {previous:?}: {rollback_error}"
            )),
        };
    }
    Ok(result)
}

fn select_ai_provider_setting(settings: &mut AppSettings, provider_id: &str) -> bool {
    let is_available = settings.ai_providers.iter().any(|provider| {
        provider.id == provider_id
            && provider.enabled
            && ai_provider_kind_chat_supported(provider.kind)
    });
    if !is_available {
        return false;
    }
    settings.selected_ai_provider_id = Some(provider_id.to_string());
    true
}

fn set_ai_provider_reasoning_effort_setting(
    settings: &mut AppSettings,
    provider_id: &str,
    effort: AiReasoningEffort,
) -> bool {
    let Some(provider) = settings
        .ai_providers
        .iter_mut()
        .find(|provider| provider.id == provider_id && provider.enabled)
    else {
        return false;
    };
    provider.reasoning_effort = effort;
    true
}

fn proxy_management_select_options(proxies: &[ProxyProfile]) -> Vec<SelectOption<String>> {
    proxies
        .iter()
        .map(|proxy| SelectOption::new(proxy.id.clone(), proxy_management_label(proxy)))
        .collect()
}

fn proxy_management_label(proxy: &ProxyProfile) -> String {
    let protocol = match proxy.protocol {
        ProxyProtocol::Socks5 => "SOCKS5",
        ProxyProtocol::HttpConnect => "HTTP CONNECT",
    };
    format!(
        "{} · {protocol} · {}:{}",
        proxy.connection_label(),
        proxy.host,
        proxy.port
    )
}

mod ai_providers;
mod local_data_reset;
mod local_vault;
mod onboarding_appearance;
mod popup_forms;
mod proxies;
mod secret_visibility;
mod sync;
mod web_search;

pub(in crate::ui) use local_vault::{
    LocalVaultChangePassphraseResult, LocalVaultEnableResult, LocalVaultOperationResult,
    LocalVaultUnlockResult,
};
pub(in crate::ui) use sync::LocalVaultSyncSecretInputs;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum OnboardingStep {
    Welcome,
    Preferences,
    Security,
    Import,
    Finish,
}

impl OnboardingStep {
    const STANDARD_STEPS: [Self; 4] =
        [Self::Welcome, Self::Preferences, Self::Import, Self::Finish];
    const PORTABLE_STEPS: [Self; 5] = [
        Self::Welcome,
        Self::Preferences,
        Self::Security,
        Self::Import,
        Self::Finish,
    ];

    pub(in crate::ui) fn steps(portable: bool) -> &'static [Self] {
        if portable {
            &Self::PORTABLE_STEPS
        } else {
            &Self::STANDARD_STEPS
        }
    }

    pub(in crate::ui) fn index(self, portable: bool) -> Option<usize> {
        Self::steps(portable).iter().position(|step| *step == self)
    }

    pub(in crate::ui) fn next(self, portable: bool) -> Option<Self> {
        let index = self.index(portable)?;
        Self::steps(portable).get(index + 1).copied()
    }

    pub(in crate::ui) fn previous(self, portable: bool) -> Option<Self> {
        let index = self.index(portable)?;
        index
            .checked_sub(1)
            .and_then(|previous| Self::steps(portable).get(previous).copied())
    }
}

fn portable_vault_is_required() -> bool {
    miaominal_paths::credential_policy().ok()
        == Some(miaominal_paths::CredentialPolicy::LocalVaultRequired)
}

fn onboarding_step_is_allowed(
    portable: bool,
    local_vault_status: LocalVaultStatus,
    step: OnboardingStep,
) -> bool {
    let Some(index) = step.index(portable) else {
        return false;
    };
    if !portable || local_vault_status == LocalVaultStatus::Unlocked {
        return true;
    }
    index <= OnboardingStep::Security.index(true).unwrap_or(usize::MAX)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum OnboardingStepTransitionPhase {
    Exiting,
    Entering,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct OnboardingStepTransition {
    pub(in crate::ui) phase: OnboardingStepTransitionPhase,
    pub(in crate::ui) started_at: Instant,
    pub(in crate::ui) duration: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum KeyBindingSlot {
    NextTab,
    CloseTab,
    ReopenTab,
    OpenSettings,
    Copy,
    Paste,
    Search,
    SplitRight,
    SplitDown,
    ClosePane,
    PrevCommand,
    NextCommand,
}

impl KeyBindingSlot {
    fn label_key(self) -> &'static str {
        match self {
            Self::NextTab => "settings.key_bindings.slots.next_tab.label",
            Self::CloseTab => "settings.key_bindings.slots.close_tab.label",
            Self::ReopenTab => "settings.key_bindings.slots.reopen_tab.label",
            Self::OpenSettings => "settings.key_bindings.slots.open_settings.label",
            Self::Copy => "settings.key_bindings.slots.copy.label",
            Self::Paste => "settings.key_bindings.slots.paste.label",
            Self::Search => "settings.key_bindings.slots.search.label",
            Self::SplitRight => "settings.key_bindings.slots.split_right.label",
            Self::SplitDown => "settings.key_bindings.slots.split_down.label",
            Self::ClosePane => "settings.key_bindings.slots.close_pane.label",
            Self::PrevCommand => "settings.key_bindings.slots.prev_command.label",
            Self::NextCommand => "settings.key_bindings.slots.next_command.label",
        }
    }

    fn description_key(self) -> &'static str {
        match self {
            Self::NextTab => "settings.key_bindings.slots.next_tab.description",
            Self::CloseTab => "settings.key_bindings.slots.close_tab.description",
            Self::ReopenTab => "settings.key_bindings.slots.reopen_tab.description",
            Self::OpenSettings => "settings.key_bindings.slots.open_settings.description",
            Self::Copy => "settings.key_bindings.slots.copy.description",
            Self::Paste => "settings.key_bindings.slots.paste.description",
            Self::Search => "settings.key_bindings.slots.search.description",
            Self::SplitRight => "settings.key_bindings.slots.split_right.description",
            Self::SplitDown => "settings.key_bindings.slots.split_down.description",
            Self::ClosePane => "settings.key_bindings.slots.close_pane.description",
            Self::PrevCommand => "settings.key_bindings.slots.prev_command.description",
            Self::NextCommand => "settings.key_bindings.slots.next_command.description",
        }
    }

    pub(in crate::ui) fn label(self) -> String {
        i18n::string(self.label_key())
    }

    pub(in crate::ui) fn description(self) -> String {
        i18n::string(self.description_key())
    }
}

#[derive(Debug, Clone, Copy)]
pub(in crate::ui) struct PendingSyncDirectionState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum SyncPullConfirmReason {
    Manual,
    RemoteChanged,
    BothSidesChanged,
    UnsafeProviderWrite,
    MissingSyncBaseline,
}

#[derive(Debug, Clone, Copy)]
pub(in crate::ui) struct PendingSyncPullConfirmState {
    pub(in crate::ui) reason: SyncPullConfirmReason,
}

#[derive(Debug, Clone, Copy)]
pub(in crate::ui) struct PendingLocalVaultDisableConfirmState;

/// The WebDAV capability probe failed on a write precondition. Enabling
/// automatic sync anyway accepts last-write-wins uploads for this endpoint.
///
/// Carries the probe report so the dialog can name the exact defect instead of
/// describing only the general risk.
#[derive(Debug, Clone)]
pub(in crate::ui) struct PendingSyncUnsafeWriteConsentState {
    pub(in crate::ui) capability: miaominal_sync::capability::CapabilityReport,
}

/// Why the WebDAV capability probe is running.
///
/// This is deliberately *not* a consent decision. Turning the switch on only
/// asks whether automatic sync is possible; accepting unpreconditioned uploads
/// is a separate, explicit choice the confirmation dialog collects. Conflating
/// the two let a plain toggle record consent, which answered the strict probe,
/// enabled automatic sync, and suppressed the dialog entirely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutoSyncEnableRequest {
    /// The user turned the switch on and has accepted nothing yet.
    UserEnable,
    /// A background recheck; never prompts and never records consent.
    Recheck,
}

/// What a finished capability probe means for a pending user-initiated enable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutoSyncEnableDecision {
    /// The probe passed: the service already enabled automatic sync with the
    /// strict request, so the UI only stops waiting and must not re-request.
    AlreadyEnabled,
    /// The stored consent covers this failure; re-enable with that consent.
    EnableWithConsent,
    /// Ask the user to accept last-write-wins uploads for this endpoint.
    AskForConsent,
    /// Not a precondition failure, so the existing failure notification stands.
    ReportFailure,
}

/// Decide how a capability result resolves a pending user-initiated enable.
///
/// Returns `None` while the probe this surface started is still running, so a
/// later snapshot can resolve it. This is the whole enable decision, kept free
/// of controller state so it can be tested directly.
///
/// The already-enabled state is deliberately *not* consulted: a capability that
/// consent does not cover must still be offered to the user even if the service
/// somehow recorded the preference, otherwise the accepted risk would never be
/// shown. Case 3 also keeps confirmation from looping.
fn auto_sync_enable_decision(
    phase: miaominal_services::AutoSyncPhase,
    unsafe_write_consent: bool,
    capability: &miaominal_sync::capability::CapabilityReport,
) -> Option<AutoSyncEnableDecision> {
    if phase == miaominal_services::AutoSyncPhase::CheckingCapability {
        return None;
    }
    // A passing probe needs no consent at all. Re-requesting here would persist
    // an acceptance the user was never shown, granting standing permission to
    // drop write preconditions on a server that does not need it.
    if capability.state == miaominal_sync::capability::CapabilityState::Supported {
        return Some(AutoSyncEnableDecision::AlreadyEnabled);
    }
    if capability.permits_unpreconditioned_write(unsafe_write_consent) {
        return Some(AutoSyncEnableDecision::EnableWithConsent);
    }
    if capability
        .reason
        .is_some_and(CapabilityReason::is_write_precondition_only)
    {
        return Some(AutoSyncEnableDecision::AskForConsent);
    }
    Some(AutoSyncEnableDecision::ReportFailure)
}

#[derive(Debug, Clone, Copy)]
pub(in crate::ui) struct PendingLocalDataResetConfirmState;

#[derive(Debug, Clone, Copy)]
pub(in crate::ui) struct PendingLocalDataResetConfirmationPopupState;

#[derive(Debug, Clone, Copy)]
pub(in crate::ui) struct PendingSyncPassphraseClearConfirmPopupState;

#[derive(Debug, Clone, Copy)]
pub(in crate::ui) struct PendingSyncPassphrasePopupState;

#[derive(Debug, Clone, Copy)]
pub(in crate::ui) struct PendingAiProviderPopupState;

#[derive(Debug, Clone, Copy)]
pub(in crate::ui) struct PendingWebSearchConfigPopupState;

#[derive(Debug, Clone, Copy)]
pub(in crate::ui) struct PendingSshBridgePolicyDowngradeState {
    pub(in crate::ui) level: BridgeSecurityLevel,
}

#[derive(Debug, Clone, Copy)]
pub(in crate::ui) struct PendingSyncProviderConfigPopupState {
    pub(in crate::ui) provider: SyncProvider,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::ui) struct PendingProxyConfigPopupState {
    pub(in crate::ui) proxy_id: String,
    pub(in crate::ui) is_new: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) struct OnboardingState {
    pub(in crate::ui) show_onboarding: bool,
    pub(super) imported: usize,
    pub(super) importing: bool,
    pub(in crate::ui) onboarding_step: OnboardingStep,
    pub(in crate::ui) visible_onboarding_step: OnboardingStep,
    pub(in crate::ui) onboarding_step_transition: Option<OnboardingStepTransition>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum SyncPassphraseOperation {
    Save,
    Clear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum SyncProviderConfigSaveOperation {
    GithubGist,
    WebDav,
}

pub(in crate::ui) struct SyncUiState {
    pub(in crate::ui) sync_engine: SyncEngine,
    pub(in crate::ui) sync_status: SyncStatus,
    pub(in crate::ui) sync_provider_config_save_operation: Option<SyncProviderConfigSaveOperation>,
    pub(in crate::ui) sync_passphrase_operation: Option<SyncPassphraseOperation>,
    pub(in crate::ui) sync_passphrase_configured: bool,
}

#[derive(Clone, Default)]
pub(in crate::ui) struct SecretVisibilityState {
    sync_github_token: bool,
    sync_webdav_password: bool,
    sync_passphrase: bool,
    sync_passphrase_confirmation: bool,
    local_vault_current_passphrase: bool,
    local_vault_passphrase: bool,
    local_vault_passphrase_confirmation: bool,
    web_search_api_key: bool,
    ai_provider_api_keys: std::collections::HashSet<String>,
}

impl SecretVisibilityState {
    pub(in crate::ui) fn is_visible(&self, target: &SecretRevealTarget) -> bool {
        match target {
            SecretRevealTarget::SyncGithubToken => self.sync_github_token,
            SecretRevealTarget::SyncWebdavPassword => self.sync_webdav_password,
            SecretRevealTarget::SyncPassphrase => self.sync_passphrase,
            SecretRevealTarget::SyncPassphraseConfirmation => self.sync_passphrase_confirmation,
            SecretRevealTarget::LocalVaultCurrentPassphrase => self.local_vault_current_passphrase,
            SecretRevealTarget::LocalVaultPassphrase => self.local_vault_passphrase,
            SecretRevealTarget::LocalVaultPassphraseConfirmation => {
                self.local_vault_passphrase_confirmation
            }
            SecretRevealTarget::WebSearchApiKey => self.web_search_api_key,
            SecretRevealTarget::AiProviderApiKey(provider_id) => {
                self.ai_provider_api_keys.contains(provider_id)
            }
        }
    }

    pub(in crate::ui) fn set_visible(&mut self, target: SecretRevealTarget, visible: bool) {
        match target {
            SecretRevealTarget::SyncGithubToken => self.sync_github_token = visible,
            SecretRevealTarget::SyncWebdavPassword => self.sync_webdav_password = visible,
            SecretRevealTarget::SyncPassphrase => self.sync_passphrase = visible,
            SecretRevealTarget::SyncPassphraseConfirmation => {
                self.sync_passphrase_confirmation = visible;
            }
            SecretRevealTarget::LocalVaultCurrentPassphrase => {
                self.local_vault_current_passphrase = visible;
            }
            SecretRevealTarget::LocalVaultPassphrase => self.local_vault_passphrase = visible,
            SecretRevealTarget::LocalVaultPassphraseConfirmation => {
                self.local_vault_passphrase_confirmation = visible;
            }
            SecretRevealTarget::WebSearchApiKey => self.web_search_api_key = visible,
            SecretRevealTarget::AiProviderApiKey(provider_id) => {
                if visible {
                    self.ai_provider_api_keys.insert(provider_id);
                } else {
                    self.ai_provider_api_keys.remove(&provider_id);
                }
            }
        }
    }

    pub(in crate::ui) fn clear_ai_provider_visibility(&mut self) {
        self.ai_provider_api_keys.clear();
    }
}

#[derive(Clone)]
pub(in crate::ui) struct SettingsForms {
    pub(in crate::ui) rdp_path_input: Entity<InputState>,
    pub(in crate::ui) language_select: Entity<SelectState<Vec<SelectOption<AppLanguage>>>>,
    pub(in crate::ui) last_tab_close_behavior_select:
        Entity<SelectState<Vec<SelectOption<LastTabCloseBehavior>>>>,
    pub(in crate::ui) window_close_behavior_select:
        Entity<SelectState<Vec<SelectOption<WindowCloseBehavior>>>>,
    pub(in crate::ui) local_vault_auto_lock_duration_select:
        Entity<SelectState<Vec<SelectOption<LocalVaultAutoLockDuration>>>>,
    pub(in crate::ui) monitor_history_select:
        Entity<SelectState<Vec<SelectOption<MonitorHistoryDuration>>>>,
    pub(in crate::ui) terminal_color_scheme_select:
        Entity<SelectState<Vec<SelectOption<miaominal_settings::TerminalColorScheme>>>>,
    pub(in crate::ui) terminal_cursor_style_select:
        Entity<SelectState<Vec<SelectOption<miaominal_settings::TerminalCursorStyle>>>>,
    pub(in crate::ui) ssh_keepalive_interval_select: Entity<SelectState<Vec<SelectOption<u64>>>>,
    pub(in crate::ui) ssh_keepalive_max_select: Entity<SelectState<Vec<SelectOption<u32>>>>,
    pub(in crate::ui) ssh_connect_timeout_select: Entity<SelectState<Vec<SelectOption<u64>>>>,
    pub(in crate::ui) terminal_right_click_behavior_select:
        Entity<SelectState<Vec<SelectOption<TerminalRightClickBehavior>>>>,
    pub(in crate::ui) open_ssh_integration_mode_select:
        Entity<SelectState<Vec<SelectOption<OpenSshIntegrationMode>>>>,
    pub(in crate::ui) ssh_bridge_security_level_select:
        Entity<SelectState<Vec<SelectOption<BridgeSecurityLevel>>>>,
    pub(in crate::ui) profile_import_source_select:
        Entity<SelectState<Vec<SelectOption<ImportSourceKind>>>>,
    pub(in crate::ui) sync_provider_select: Entity<SelectState<Vec<SelectOption<SyncProvider>>>>,
    pub(in crate::ui) ai_provider_select: Entity<SelectState<Vec<SelectOption<String>>>>,
    pub(in crate::ui) ai_provider_kind_select:
        Entity<SelectState<Vec<SelectOption<AiProviderKind>>>>,
    pub(in crate::ui) web_search_kind_select:
        Entity<SelectState<Vec<SelectOption<WebSearchProviderKind>>>>,
    pub(in crate::ui) proxy_management_select: Entity<SelectState<Vec<SelectOption<String>>>>,
    pub(in crate::ui) proxy_protocol_select: Entity<SelectState<Vec<SelectOption<ProxyProtocol>>>>,
    pub(in crate::ui) proxy_auth_mode_select: Entity<SelectState<Vec<SelectOption<ProxyAuthMode>>>>,
    pub(in crate::ui) font_family_options: Vec<String>,
    pub(in crate::ui) font_family_picker: Entity<FontFamilyPickerState>,
    pub(in crate::ui) terminal_font_family_picker: Entity<FontFamilyPickerState>,
    pub(in crate::ui) font_fallbacks_input: Entity<InputState>,
    pub(in crate::ui) seed_color_picker: Entity<ColorPickerState>,
    pub(in crate::ui) key_capture_focus: FocusHandle,
    pub(in crate::ui) sync_github_token_input: Entity<InputState>,
    pub(in crate::ui) sync_github_gist_id_input: Entity<InputState>,
    pub(in crate::ui) sync_webdav_url_input: Entity<InputState>,
    pub(in crate::ui) sync_webdav_username_input: Entity<InputState>,
    pub(in crate::ui) sync_webdav_password_input: Entity<InputState>,
    pub(in crate::ui) sync_passphrase_input: Entity<InputState>,
    pub(in crate::ui) sync_passphrase_confirmation_input: Entity<InputState>,
    pub(in crate::ui) local_data_reset_confirmation_input: Entity<InputState>,
    pub(in crate::ui) local_vault_current_passphrase_input: Entity<InputState>,
    pub(in crate::ui) local_vault_passphrase_input: Entity<InputState>,
    pub(in crate::ui) local_vault_passphrase_confirmation_input: Entity<InputState>,
    pub(in crate::ui) ai_provider_name_input: Entity<InputState>,
    pub(in crate::ui) ai_provider_model_input: Entity<InputState>,
    pub(in crate::ui) ai_provider_base_url_input: Entity<InputState>,
    pub(in crate::ui) ai_provider_api_key_input: Entity<InputState>,
    pub(in crate::ui) ai_provider_temperature_input: Entity<InputState>,
    pub(in crate::ui) ai_provider_max_tokens_input: Entity<InputState>,
    pub(in crate::ui) ai_provider_context_window_input: Entity<InputState>,
    pub(in crate::ui) web_search_api_key_input: Entity<InputState>,
    pub(in crate::ui) web_search_endpoint_input: Entity<InputState>,
    pub(in crate::ui) web_search_max_results_input: Entity<InputState>,
    pub(in crate::ui) proxy_name_input: Entity<InputState>,
    pub(in crate::ui) proxy_host_input: Entity<InputState>,
    pub(in crate::ui) proxy_port_input: Entity<InputState>,
    pub(in crate::ui) proxy_username_input: Entity<InputState>,
    pub(in crate::ui) proxy_password_input: Entity<InputState>,
}

pub(in crate::ui) struct SettingsControllerArgs {
    pub runtime: TokioHandle,
    pub proxy_store: Option<ProxyStore>,
    pub proxies: Vec<ProxyProfile>,
    pub settings_store: SettingsStore,
    pub secrets: SecretStore,
    pub sync_engine: SyncEngine,
    pub local_vault_status: LocalVaultStatus,
    pub ssh_bridge_service: SshBridgeService,
    pub open_ssh_integration_service: OpenSshIntegrationService,
    pub sync_executor: Option<SyncExecutor>,
    pub auto_sync: miaominal_services::AutoSyncSnapshot,
    pub auto_sync_control: AutoSyncControlPort,
    pub proxy_commit: ProxyCommitPort,
    pub persistence: SettingsPersistencePort,
}

struct SettingsBootstrap {
    forms: SettingsForms,
    sync: SyncUiState,
    onboarding: OnboardingState,
    local_vault_status: LocalVaultStatus,
}

pub(in crate::ui) struct SettingsController {
    pub(super) runtime: TokioHandle,
    proxy_store: Option<ProxyStore>,
    proxies: Vec<ProxyProfile>,
    catalog: CatalogQueryPort,
    editing_proxy_id: Option<String>,
    proxy_resolve_dns_through_proxy: bool,
    proxy_password_clear_requested: bool,
    pub(super) settings_store: SettingsStore,
    pub(super) rdp_detection: String,
    pub(super) rdp_detection_revision: u64,
    secrets: SecretStore,
    ssh_bridge_service: SshBridgeService,
    open_ssh_integration_service: OpenSshIntegrationService,
    sync_executor: Option<SyncExecutor>,
    auto_sync_snapshot: miaominal_services::AutoSyncSnapshot,
    auto_sync_control: AutoSyncControlPort,
    persistence: SettingsPersistencePort,
    ssh_bridge_status: SshBridgeStatus,
    ssh_bridge_sync_result: Option<SshBridgeSyncResult>,
    ssh_bridge_security: BridgeSecuritySnapshot,
    ssh_bridge_auth_in_flight: HashSet<String>,
    ssh_bridge_notification_main_window: AnyWindowHandle,
    ssh_bridge_notification_state: BridgeSecurityNotificationState,
    opening_bridge_notification: Option<std::rc::Rc<BridgeSecurityNotificationModel>>,
    ssh_bridge_notification_window: Option<(
        WindowHandle<BridgeSecurityNotificationView>,
        BridgeSecurityNotificationKey,
    )>,
    pending_ssh_bridge_policy_downgrade: Option<PendingSshBridgePolicyDowngradeState>,
    ssh_bridge_settings_instance_generation: Cell<u64>,
    settings_destination: Cell<Option<SettingsDestination>>,
    pub(super) forms: SettingsForms,
    sync: SyncUiState,
    onboarding: OnboardingState,
    workspace_entrance_start: Cell<Option<Instant>>,
    pub(super) import_report: Option<ProfileImportReport>,
    local_vault_status: LocalVaultStatus,
    local_vault_operation_results: std::collections::VecDeque<LocalVaultOperationResult>,
    local_vault_unlock_in_progress: bool,
    local_vault_disable_in_progress: bool,
    local_vault_session_passphrase: Option<ProtectedPassphrase>,
    recording_binding: Option<KeyBindingSlot>,
    pending_preview: Option<String>,
    pending_binding: Option<KeyBinding>,
    editing_ai_provider_id: Option<String>,
    sync_direction: Option<PendingSyncDirectionState>,
    sync_pull_confirm: Option<PendingSyncPullConfirmState>,
    sync_unsafe_write_consent: Option<PendingSyncUnsafeWriteConsentState>,
    pending_auto_sync_enable: Option<AutoSyncEnableRequest>,
    local_vault_disable_confirm: Option<PendingLocalVaultDisableConfirmState>,
    local_data_reset_confirm: Option<PendingLocalDataResetConfirmState>,
    local_data_reset_confirmation_popup: Option<PendingLocalDataResetConfirmationPopupState>,
    sync_passphrase_clear_confirm_popup: Option<PendingSyncPassphraseClearConfirmPopupState>,
    sync_passphrase_popup: Option<PendingSyncPassphrasePopupState>,
    ai_provider_popup: Option<PendingAiProviderPopupState>,
    web_search_config_popup: Option<PendingWebSearchConfigPopupState>,
    sync_provider_config_popup: Option<PendingSyncProviderConfigPopupState>,
    secret_requests: std::collections::HashMap<&'static str, u64>,
    sync_secret_loaded: Option<u64>,
    proxy_saving: bool,
    proxy_config_popup: Option<PendingProxyConfigPopupState>,
    local_vault_passphrase_popup: Option<LocalVaultPassphrasePopupMode>,
    ai_provider_save_in_progress: bool,
    pub(super) ai_provider_test_in_progress: bool,
    pub(super) ai_provider_test_status: Option<(bool, String)>,
    ai_provider_test_task: Option<gpui_kit::Task<()>>,
    web_search_save_in_progress: bool,
    ai_provider_api_key_load_in_progress: Option<String>,
    ai_provider_api_key_load_tasks: std::collections::HashMap<u64, gpui_kit::Task<()>>,
    next_ai_provider_api_key_load_task_id: u64,
    ai_provider_editor_revision: u64,
    local_data_reset_in_progress: bool,
    secret_visibility: SecretVisibilityState,
    _subscriptions: Vec<Subscription>,
    popup_form_subscriptions: HashMap<&'static str, Vec<Subscription>>,
    proxy_commit: ProxyCommitPort,
    overlay_revisions: OverlayRevisionState,
}

impl SettingsController {
    fn font_family_options(current_font_families: &[&str]) -> Vec<String> {
        let mut families = miaominal_settings::available_font_families();
        families.push(miaominal_settings::default_interface_font_family());
        families.push(miaominal_settings::default_font_family());

        for current_font_family in current_font_families {
            let trimmed_current = current_font_family.trim();
            if !trimmed_current.is_empty()
                && !families
                    .iter()
                    .any(|family| family.eq_ignore_ascii_case(trimmed_current))
            {
                families.push(trimmed_current.to_string());
            }
        }

        families.sort_by_cached_key(|family| family.to_ascii_lowercase());
        families.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
        families
    }

    fn build_bootstrap(
        settings_store: &SettingsStore,
        proxies: &[ProxyProfile],
        sync_engine: SyncEngine,
        local_vault_status: LocalVaultStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SettingsBootstrap {
        let settings = settings_store.settings();
        let show_onboarding = settings.should_show_onboarding();
        if show_onboarding {
            onboarding::preload_artwork(cx);
        }
        let sync_github_token = String::new();
        let sync_webdav_password = String::new();
        let sync_passphrase = String::new();
        let sync_passphrase_configured = sync_engine.config_store.config.has_passphrase;

        let language_options = language_select_options();
        let selected_language = language_options
            .iter()
            .position(|language| *language.value() == settings.language)
            .map(|index| IndexPath::default().row(index));
        let last_tab_close_behavior_options = last_tab_close_behavior_select_options();
        let selected_last_tab_close_behavior = last_tab_close_behavior_options
            .iter()
            .position(|behavior| *behavior.value() == settings.last_tab_close_behavior)
            .map(|index| IndexPath::default().row(index));
        let window_close_behavior_options = window_close_behavior_select_options();
        let selected_window_close_behavior = window_close_behavior_options
            .iter()
            .position(|behavior| *behavior.value() == settings.window_close_behavior)
            .map(|index| IndexPath::default().row(index));
        let local_vault_auto_lock_duration_options =
            local_vault_auto_lock_duration_select_options();
        let selected_local_vault_auto_lock_duration = local_vault_auto_lock_duration_options
            .iter()
            .position(|duration| *duration.value() == settings.local_vault_auto_lock_duration)
            .map(|index| IndexPath::default().row(index));
        let monitor_history_options = monitor_history_select_options();
        let selected_monitor_history = monitor_history_options
            .iter()
            .position(|duration| *duration.value() == settings.monitor_history_duration)
            .map(|index| IndexPath::default().row(index));
        let terminal_color_scheme_options = terminal_color_scheme_select_options();
        let selected_terminal_color_scheme = terminal_color_scheme_options
            .iter()
            .position(|option| *option.value() == settings.terminal_color_scheme)
            .map(|index| IndexPath::default().row(index));
        let terminal_cursor_style_options = terminal_cursor_style_select_options();
        let selected_terminal_cursor_style = terminal_cursor_style_options
            .iter()
            .position(|option| *option.value() == settings.terminal_cursor_style)
            .map(|index| IndexPath::default().row(index));
        let ssh_keepalive_interval_options = ssh_keepalive_interval_select_options();
        let selected_ssh_keepalive_interval = ssh_keepalive_interval_options
            .iter()
            .position(|option| *option.value() == settings.ssh_keepalive_interval_secs)
            .map(|index| IndexPath::default().row(index));
        let ssh_keepalive_max_options = ssh_keepalive_max_select_options();
        let selected_ssh_keepalive_max = ssh_keepalive_max_options
            .iter()
            .position(|option| *option.value() == settings.ssh_keepalive_max)
            .map(|index| IndexPath::default().row(index));
        let ssh_connect_timeout_options = ssh_connect_timeout_select_options();
        let selected_ssh_connect_timeout = ssh_connect_timeout_options
            .iter()
            .position(|option| *option.value() == settings.ssh_connect_timeout_secs)
            .map(|index| IndexPath::default().row(index));
        let terminal_right_click_behavior_options = terminal_right_click_behavior_select_options();
        let selected_terminal_right_click_behavior = terminal_right_click_behavior_options
            .iter()
            .position(|behavior| *behavior.value() == settings.terminal_right_click_behavior)
            .map(|index| IndexPath::default().row(index));
        let open_ssh_integration_mode_options = [
            OpenSshIntegrationMode::Disabled,
            OpenSshIntegrationMode::Direct,
            OpenSshIntegrationMode::Bridge,
        ]
        .into_iter()
        .map(|mode| SelectOption::new(mode, open_ssh_integration_mode_label(mode)))
        .collect::<Vec<_>>();
        let selected_open_ssh_integration_mode = open_ssh_integration_mode_options
            .iter()
            .position(|mode| *mode.value() == settings.open_ssh_integration_mode)
            .map(|index| IndexPath::default().row(index));
        let ssh_bridge_security_level_options = [
            BridgeSecurityLevel::Standard,
            Self::default_bridge_approval_level(),
            BridgeSecurityLevel::RequireSystemAuth,
        ]
        .into_iter()
        .map(|level| SelectOption::new(level, bridge_security_level_label(level)))
        .collect::<Vec<_>>();
        let profile_import_source_options = profile_import_source_select_options();
        let sync_provider_options = vec![
            SelectOption::new(
                SyncProvider::None,
                i18n::string("settings.sync.providers.none"),
            ),
            SelectOption::new(
                SyncProvider::GithubGist,
                i18n::string("settings.sync.providers.gist"),
            ),
            SelectOption::new(
                SyncProvider::WebDav,
                i18n::string("settings.sync.providers.webdav"),
            ),
        ];
        let selected_sync_provider = sync_provider_options
            .iter()
            .position(|provider| *provider.value() == sync_engine.config_store.config.provider)
            .map(|index| IndexPath::default().row(index));
        let ai_provider_options = ai_provider_select_options(settings);
        let selected_ai_provider = settings
            .selected_ai_provider_id
            .as_ref()
            .and_then(|persisted_id| {
                ai_provider_options
                    .iter()
                    .position(|option| option.value() == persisted_id)
            })
            .map(|index| IndexPath::default().row(index))
            .or_else(|| (!ai_provider_options.is_empty()).then(|| IndexPath::default().row(0)));
        let ai_provider_kind_options = AiProviderKind::all()
            .iter()
            .copied()
            .filter(|kind| ai_provider_kind_chat_supported(*kind))
            .map(|kind| SelectOption::new(kind, i18n::string(ai_provider_kind_label_key(kind))))
            .collect::<Vec<_>>();
        let selected_ai_provider_kind = ai_provider_kind_options
            .iter()
            .position(|provider| *provider.value() == AiProviderKind::OpenAi)
            .map(|index| IndexPath::default().row(index));
        let web_search_kind_options = WebSearchProviderKind::all()
            .iter()
            .copied()
            .map(|kind| {
                SelectOption::new(kind, i18n::string(web_search_provider_kind_label_key(kind)))
            })
            .collect::<Vec<_>>();
        let selected_web_search_kind = web_search_kind_options
            .iter()
            .position(|provider| *provider.value() == settings.web_search.kind)
            .map(|index| IndexPath::default().row(index));
        let proxy_management_options = proxy_management_select_options(proxies);
        let selected_proxy_management =
            (!proxy_management_options.is_empty()).then(|| IndexPath::default().row(0));
        let proxy_protocol_options = vec![
            SelectOption::new(ProxyProtocol::Socks5, "SOCKS5"),
            SelectOption::new(ProxyProtocol::HttpConnect, "HTTP CONNECT"),
        ];
        let proxy_auth_mode_options = vec![
            SelectOption::new(
                ProxyAuthMode::None,
                i18n::string("settings.proxies.auth.none"),
            ),
            SelectOption::new(
                ProxyAuthMode::UsernamePassword,
                i18n::string("settings.proxies.auth.username_password"),
            ),
        ];
        let font_family_options = Self::font_family_options(&[
            settings.font_family.as_str(),
            settings.terminal_font_family.as_str(),
        ]);
        let web_search_config = &settings.web_search;

        let forms = SettingsForms {
            rdp_path_input: new_input_state(
                i18n::string("rdp.path_placeholder"),
                settings.rdp_client.path(),
                false,
                window,
                cx,
            ),
            language_select: cx
                .new(|cx| SelectState::new(language_options, selected_language, window, cx)),
            last_tab_close_behavior_select: cx.new(|cx| {
                SelectState::new(
                    last_tab_close_behavior_options,
                    selected_last_tab_close_behavior,
                    window,
                    cx,
                )
            }),
            window_close_behavior_select: cx.new(|cx| {
                SelectState::new(
                    window_close_behavior_options,
                    selected_window_close_behavior,
                    window,
                    cx,
                )
            }),
            local_vault_auto_lock_duration_select: cx.new(|cx| {
                SelectState::new(
                    local_vault_auto_lock_duration_options,
                    selected_local_vault_auto_lock_duration,
                    window,
                    cx,
                )
            }),
            monitor_history_select: cx.new(|cx| {
                SelectState::new(
                    monitor_history_options,
                    selected_monitor_history,
                    window,
                    cx,
                )
            }),
            terminal_color_scheme_select: cx.new(|cx| {
                SelectState::new(
                    terminal_color_scheme_options,
                    selected_terminal_color_scheme,
                    window,
                    cx,
                )
            }),
            terminal_cursor_style_select: cx.new(|cx| {
                SelectState::new(
                    terminal_cursor_style_options,
                    selected_terminal_cursor_style,
                    window,
                    cx,
                )
            }),
            ssh_keepalive_interval_select: cx.new(|cx| {
                SelectState::new(
                    ssh_keepalive_interval_options,
                    selected_ssh_keepalive_interval,
                    window,
                    cx,
                )
            }),
            ssh_keepalive_max_select: cx.new(|cx| {
                SelectState::new(
                    ssh_keepalive_max_options,
                    selected_ssh_keepalive_max,
                    window,
                    cx,
                )
            }),
            ssh_connect_timeout_select: cx.new(|cx| {
                SelectState::new(
                    ssh_connect_timeout_options,
                    selected_ssh_connect_timeout,
                    window,
                    cx,
                )
            }),
            terminal_right_click_behavior_select: cx.new(|cx| {
                SelectState::new(
                    terminal_right_click_behavior_options,
                    selected_terminal_right_click_behavior,
                    window,
                    cx,
                )
            }),
            open_ssh_integration_mode_select: cx.new(|cx| {
                SelectState::new(
                    open_ssh_integration_mode_options,
                    selected_open_ssh_integration_mode,
                    window,
                    cx,
                )
            }),
            ssh_bridge_security_level_select: cx.new(|cx| {
                SelectState::new(
                    ssh_bridge_security_level_options,
                    Some(IndexPath::default().row(0)),
                    window,
                    cx,
                )
            }),
            profile_import_source_select: cx.new(|cx| {
                SelectState::new(
                    profile_import_source_options,
                    Some(IndexPath::default().row(0)),
                    window,
                    cx,
                )
            }),
            sync_provider_select: cx.new(|cx| {
                SelectState::new(sync_provider_options, selected_sync_provider, window, cx)
            }),
            ai_provider_select: cx
                .new(|cx| SelectState::new(ai_provider_options, selected_ai_provider, window, cx)),
            ai_provider_kind_select: cx.new(|cx| {
                SelectState::new(
                    ai_provider_kind_options,
                    selected_ai_provider_kind,
                    window,
                    cx,
                )
            }),
            web_search_kind_select: cx.new(|cx| {
                SelectState::new(
                    web_search_kind_options,
                    selected_web_search_kind,
                    window,
                    cx,
                )
            }),
            proxy_management_select: cx.new(|cx| {
                SelectState::new(
                    proxy_management_options,
                    selected_proxy_management,
                    window,
                    cx,
                )
                .searchable(true)
            }),
            proxy_protocol_select: cx.new(|cx| {
                SelectState::new(
                    proxy_protocol_options,
                    Some(IndexPath::default().row(0)),
                    window,
                    cx,
                )
            }),
            proxy_auth_mode_select: cx.new(|cx| {
                SelectState::new(
                    proxy_auth_mode_options,
                    Some(IndexPath::default().row(0)),
                    window,
                    cx,
                )
            }),
            font_family_picker: new_font_family_picker(
                &font_family_options,
                &settings.font_family,
                window,
                cx,
            ),
            terminal_font_family_picker: new_font_family_picker(
                &font_family_options,
                &settings.terminal_font_family,
                window,
                cx,
            ),
            font_family_options,
            font_fallbacks_input: new_input_state(
                "",
                settings.font_fallbacks.join(", "),
                false,
                window,
                cx,
            ),
            seed_color_picker: cx.new(|cx| {
                let seed_color = miaominal_settings::Theme::from_settings(settings)
                    .material
                    .source;
                ColorPickerState::new(window, cx).default_value(rgb(seed_color))
            }),
            key_capture_focus: cx.focus_handle(),
            sync_github_token_input: new_input_state(
                localized_secret_placeholder(
                    sync_engine.config_store.config.has_github_token,
                    "settings.sync.placeholders.github_token",
                ),
                sync_github_token,
                true,
                window,
                cx,
            ),
            sync_github_gist_id_input: new_input_state(
                i18n::string("settings.sync.placeholders.gist_id"),
                sync_engine
                    .config_store
                    .config
                    .gist_id
                    .clone()
                    .unwrap_or_default(),
                false,
                window,
                cx,
            ),
            sync_webdav_url_input: new_input_state(
                i18n::string("settings.sync.placeholders.webdav_url"),
                sync_engine.config_store.config.webdav_url.clone(),
                false,
                window,
                cx,
            ),
            sync_webdav_username_input: new_input_state(
                i18n::string("settings.sync.placeholders.webdav_username"),
                sync_engine.config_store.config.webdav_username.clone(),
                false,
                window,
                cx,
            ),
            sync_webdav_password_input: new_input_state(
                localized_secret_placeholder(
                    sync_engine.config_store.config.has_webdav_password,
                    "settings.sync.placeholders.webdav_password",
                ),
                sync_webdav_password,
                true,
                window,
                cx,
            ),
            sync_passphrase_input: new_input_state(
                i18n::string("settings.sync.placeholders.passphrase"),
                sync_passphrase,
                true,
                window,
                cx,
            ),
            sync_passphrase_confirmation_input: new_input_state(
                i18n::string("settings.sync.placeholders.passphrase"),
                "",
                true,
                window,
                cx,
            ),
            local_data_reset_confirmation_input: new_input_state(
                i18n::string("settings.about.reset_local.popup.placeholder"),
                "",
                false,
                window,
                cx,
            ),
            local_vault_current_passphrase_input: new_input_state(
                i18n::string("settings.sync.placeholders.vault_current_passphrase"),
                "",
                true,
                window,
                cx,
            ),
            local_vault_passphrase_input: new_input_state(
                i18n::string("settings.sync.placeholders.vault_passphrase"),
                "",
                true,
                window,
                cx,
            ),
            local_vault_passphrase_confirmation_input: new_input_state(
                i18n::string("settings.sync.placeholders.vault_passphrase_confirmation"),
                "",
                true,
                window,
                cx,
            ),
            ai_provider_name_input: new_input_state(
                i18n::string("settings.ai_providers.placeholders.name"),
                "",
                false,
                window,
                cx,
            ),
            ai_provider_model_input: new_input_state(
                i18n::string("settings.ai_providers.placeholders.model"),
                AiProviderKind::OpenAi.default_model(),
                false,
                window,
                cx,
            ),
            ai_provider_base_url_input: new_input_state(
                i18n::string("settings.ai_providers.placeholders.base_url"),
                "",
                false,
                window,
                cx,
            ),
            ai_provider_api_key_input: new_input_state(
                i18n::string("settings.ai_providers.placeholders.api_key"),
                "",
                true,
                window,
                cx,
            ),
            ai_provider_temperature_input: new_input_state(
                i18n::string("settings.ai_providers.placeholders.temperature"),
                "",
                false,
                window,
                cx,
            ),
            ai_provider_max_tokens_input: new_input_state(
                i18n::string("settings.ai_providers.placeholders.max_tokens"),
                "",
                false,
                window,
                cx,
            ),
            ai_provider_context_window_input: new_input_state(
                i18n::string("settings.ai_providers.placeholders.context_window"),
                "",
                false,
                window,
                cx,
            ),
            web_search_api_key_input: new_input_state(
                localized_secret_placeholder(
                    web_search_config.has_api_key,
                    "settings.web_search.placeholders.api_key",
                ),
                "",
                true,
                window,
                cx,
            ),
            web_search_endpoint_input: new_input_state(
                web_search_endpoint_placeholder(web_search_config.kind),
                web_search_config.endpoint.clone(),
                false,
                window,
                cx,
            ),
            web_search_max_results_input: new_input_state(
                i18n::string("settings.web_search.placeholders.max_results"),
                web_search_config.max_results.to_string(),
                false,
                window,
                cx,
            ),
            proxy_name_input: new_input_state(
                i18n::string("settings.proxies.placeholders.name"),
                "",
                false,
                window,
                cx,
            ),
            proxy_host_input: new_input_state(
                i18n::string("settings.proxies.placeholders.host"),
                "",
                false,
                window,
                cx,
            ),
            proxy_port_input: new_input_state(
                i18n::string("settings.proxies.placeholders.port"),
                "1080",
                false,
                window,
                cx,
            ),
            proxy_username_input: new_input_state(
                i18n::string("settings.proxies.placeholders.username"),
                "",
                false,
                window,
                cx,
            ),
            proxy_password_input: new_input_state(
                i18n::string("settings.proxies.placeholders.password"),
                "",
                true,
                window,
                cx,
            ),
        };

        SettingsBootstrap {
            forms,
            sync: SyncUiState {
                sync_engine,
                sync_status: SyncStatus::Idle,
                sync_provider_config_save_operation: None,
                sync_passphrase_operation: None,
                sync_passphrase_configured,
            },
            onboarding: OnboardingState {
                show_onboarding,
                imported: 0,
                importing: false,
                onboarding_step: OnboardingStep::Welcome,
                visible_onboarding_step: OnboardingStep::Welcome,
                onboarding_step_transition: None,
            },
            local_vault_status,
        }
    }

    pub(in crate::ui) fn refresh_localized_placeholders(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (input, key) in [
            (
                &self.forms.ai_provider_name_input,
                "settings.ai_providers.placeholders.name",
            ),
            (
                &self.forms.ai_provider_model_input,
                "settings.ai_providers.placeholders.model",
            ),
            (
                &self.forms.ai_provider_base_url_input,
                "settings.ai_providers.placeholders.base_url",
            ),
            (
                &self.forms.ai_provider_api_key_input,
                "settings.ai_providers.placeholders.api_key",
            ),
            (
                &self.forms.ai_provider_temperature_input,
                "settings.ai_providers.placeholders.temperature",
            ),
            (
                &self.forms.ai_provider_max_tokens_input,
                "settings.ai_providers.placeholders.max_tokens",
            ),
            (
                &self.forms.ai_provider_context_window_input,
                "settings.ai_providers.placeholders.context_window",
            ),
            (
                &self.forms.sync_github_gist_id_input,
                "settings.sync.placeholders.gist_id",
            ),
            (
                &self.forms.sync_webdav_url_input,
                "settings.sync.placeholders.webdav_url",
            ),
            (
                &self.forms.sync_webdav_username_input,
                "settings.sync.placeholders.webdav_username",
            ),
            (
                &self.forms.sync_passphrase_input,
                "settings.sync.placeholders.passphrase",
            ),
            (
                &self.forms.local_vault_current_passphrase_input,
                "settings.sync.placeholders.vault_current_passphrase",
            ),
            (
                &self.forms.local_vault_passphrase_input,
                "settings.sync.placeholders.vault_passphrase",
            ),
            (
                &self.forms.local_vault_passphrase_confirmation_input,
                "settings.sync.placeholders.vault_passphrase_confirmation",
            ),
        ] {
            set_input_placeholder(input, i18n::string(key), window, cx);
        }
        let sync_config = &self.sync.sync_engine.config_store.config;
        set_input_placeholder(
            &self.forms.sync_github_token_input,
            localized_secret_placeholder(
                sync_config.has_github_token,
                "settings.sync.placeholders.github_token",
            ),
            window,
            cx,
        );
        set_input_placeholder(
            &self.forms.sync_webdav_password_input,
            localized_secret_placeholder(
                sync_config.has_webdav_password,
                "settings.sync.placeholders.webdav_password",
            ),
            window,
            cx,
        );
        let settings = self.settings();
        self.forms
            .terminal_color_scheme_select
            .update(cx, |select, cx| {
                select.set_items(terminal_color_scheme_select_options(), window, cx);
                select.set_selected_value(&settings.terminal_color_scheme, window, cx);
            });
        self.forms
            .terminal_cursor_style_select
            .update(cx, |select, cx| {
                select.set_items(terminal_cursor_style_select_options(), window, cx);
                select.set_selected_value(&settings.terminal_cursor_style, window, cx);
            });
        self.forms
            .ssh_keepalive_interval_select
            .update(cx, |select, cx| {
                select.set_items(ssh_keepalive_interval_select_options(), window, cx);
                select.set_selected_value(&settings.ssh_keepalive_interval_secs, window, cx);
            });
        self.forms
            .ssh_keepalive_max_select
            .update(cx, |select, cx| {
                select.set_items(ssh_keepalive_max_select_options(), window, cx);
                select.set_selected_value(&settings.ssh_keepalive_max, window, cx);
            });
        self.forms
            .ssh_connect_timeout_select
            .update(cx, |select, cx| {
                select.set_items(ssh_connect_timeout_select_options(), window, cx);
                select.set_selected_value(&settings.ssh_connect_timeout_secs, window, cx);
            });
    }

    pub(in crate::ui) fn emit(&mut self, command: AppCommand, cx: &mut Context<Self>) {
        cx.emit(command);
    }

    fn close_bridge_security_notification_window(&mut self, cx: &mut App) {
        self.opening_bridge_notification = None;
        if let Some((handle, _)) = self.ssh_bridge_notification_window.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    fn push_bridge_security_in_app_notification(
        &self,
        model: &BridgeSecurityNotificationModel,
        cx: &mut Context<Self>,
    ) {
        let vault_unlock = model.phase == BridgePendingPhase::AwaitingVaultUnlock;
        let mut message = i18n::string_args(
            if vault_unlock {
                "settings.openssh_integration.security.in_app_vault_request"
            } else {
                "settings.openssh_integration.security.in_app_request"
            },
            &[
                ("profile", &model.profile_name),
                ("source", &model.source_summary),
            ],
        );
        if model.additional_count > 0 {
            let count = model.additional_count.to_string();
            message.push(' ');
            message.push_str(&i18n::string_args(
                "settings.openssh_integration.security.notification_additional",
                &[("count", &count)],
            ));
        }
        let controller = cx.entity().clone();
        let notification = AppNotification::new(
            AppNotificationTone::Warning,
            AppNotificationPriority::High,
            i18n::string(if vault_unlock {
                "settings.openssh_integration.security.in_app_vault_title"
            } else {
                "settings.openssh_integration.security.in_app_title"
            }),
            message,
        )
        .toast_action(
            i18n::string(if vault_unlock {
                "settings.openssh_integration.security.unlock_vault"
            } else {
                "settings.openssh_integration.security.view"
            }),
            move |_, cx| {
                controller.update(cx, |controller, cx| {
                    controller.request_ssh_bridge_security_page();
                    if vault_unlock {
                        controller.unlock_ssh_bridge_vault(cx);
                    }
                    cx.emit(AppCommand::SidebarSectionRequested(
                        SidebarSection::Settings,
                    ));
                    cx.notify();
                });
            },
        )
        .id1::<BridgeApprovalNotification>(model.key.request_id.clone());
        let _ = self
            .ssh_bridge_notification_main_window
            .update(cx, move |_, window, cx| {
                crate::ui::components::notifications::push_app_notification(
                    window,
                    notification,
                    cx,
                );
            });
    }

    fn open_bridge_security_notification_window(
        &mut self,
        model: BridgeSecurityNotificationModel,
        cx: &mut Context<Self>,
    ) {
        let display = self
            .ssh_bridge_notification_main_window
            .update(cx, |_, window, cx| window.display(cx))
            .ok()
            .flatten()
            .or_else(|| cx.primary_display());
        let options = bridge_security_notification_window_options(display.as_deref());
        let controller = cx.weak_entity();
        let view_model = model.clone();
        let pending = std::rc::Rc::new(model);
        self.opening_bridge_notification = Some(pending.clone());
        let opening = cx.open_window(options, move |_, cx| {
            cx.new(|cx| BridgeSecurityNotificationView::new(view_model, controller.clone(), cx))
        });
        cx.spawn(async move |owner, cx| {
            let result = opening.await;
            let installed = owner.update(cx, |owner, cx| {
                if !owner
                    .opening_bridge_notification
                    .as_ref()
                    .is_some_and(|current| std::rc::Rc::ptr_eq(current, &pending))
                {
                    return false;
                }
                owner.opening_bridge_notification = None;
                owner
                    .ssh_bridge_notification_state
                    .mark_presented(pending.key.clone());
                let error = match &result {
                    Ok(handle) => match handle
                        .update(cx, |_, window, _| {
                            crate::ui::bridge_security_platform::configure_notification_window(
                                window,
                            )
                        })
                        .and_then(|result| result)
                    {
                        Ok(()) => {
                            owner.ssh_bridge_notification_window =
                                Some((*handle, pending.key.clone()));
                            return true;
                        }
                        Err(error) => error,
                    },
                    Err(error) => anyhow::anyhow!("{error:#}"),
                };
                log::warn!("failed to show SSH Bridge notification window: {error:?}");
                owner.push_bridge_security_in_app_notification(&pending, cx);
                false
            });
            if !matches!(installed, Ok(true))
                && let Ok(handle) = result
            {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        })
        .detach();
    }

    fn sync_bridge_security_notification(
        &mut self,
        snapshot: &BridgeSecuritySnapshot,
        bridge_running: bool,
        app_foreground: bool,
        cx: &mut Context<Self>,
    ) {
        if !bridge_running {
            self.close_bridge_security_notification_window(cx);
            self.ssh_bridge_notification_state.clear();
            return;
        }
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let Some(mut model) = self.ssh_bridge_notification_state.reconcile(snapshot, now) else {
            self.close_bridge_security_notification_window(cx);
            self.ssh_bridge_notification_state.clear();
            return;
        };
        model.vault_locked = self.local_vault_status == LocalVaultStatus::Locked;

        if app_foreground {
            self.close_bridge_security_notification_window(cx);
            if self
                .ssh_bridge_notification_state
                .should_present(&model.key)
            {
                self.push_bridge_security_in_app_notification(&model, cx);
                self.ssh_bridge_notification_state.mark_presented(model.key);
            }
            return;
        }

        if let Some((handle, key)) = self.ssh_bridge_notification_window.as_ref() {
            let handle = *handle;
            if *key == model.key {
                let updated_model = model.clone();
                if handle
                    .update(cx, |view, _, cx| view.set_model(updated_model, cx))
                    .is_ok()
                {
                    return;
                }
                self.ssh_bridge_notification_window = None;
            } else {
                self.close_bridge_security_notification_window(cx);
            }
        }

        if !self
            .ssh_bridge_notification_state
            .should_present(&model.key)
        {
            self.opening_bridge_notification = None;
            return;
        }

        if self.opening_bridge_notification.as_deref() != Some(&model) {
            self.open_bridge_security_notification_window(model, cx);
        }
    }

    pub(in crate::ui) fn dismiss_bridge_security_notification(
        &mut self,
        key: BridgeSecurityNotificationKey,
        cx: &mut Context<Self>,
    ) {
        self.opening_bridge_notification = None;
        self.ssh_bridge_notification_window = None;
        self.ssh_bridge_notification_state.dismiss(key);
        cx.notify();
    }

    pub(in crate::ui) fn handle_bridge_security_notification_action(
        &mut self,
        key: BridgeSecurityNotificationKey,
        action: BridgeSecurityNotificationAction,
        cx: &mut Context<Self>,
    ) {
        self.opening_bridge_notification = None;
        self.ssh_bridge_notification_window = None;
        let activates_main_window = matches!(
            action,
            BridgeSecurityNotificationAction::OpenSecurity
                | BridgeSecurityNotificationAction::UnlockVault
                | BridgeSecurityNotificationAction::ApproveAndUnlock
        );
        if activates_main_window {
            cx.activate(true);
            let _ = self
                .ssh_bridge_notification_main_window
                .update(cx, |_, window, _| window.activate_window());
        }
        let request_still_pending = self
            .ssh_bridge_service
            .security_snapshot()
            .pending
            .iter()
            .any(|request| request.request_id == key.request_id && request.phase == key.phase);
        if !request_still_pending {
            self.request_ssh_bridge_security_page();
            cx.emit(AppCommand::SidebarSectionRequested(
                SidebarSection::Settings,
            ));
            cx.emit(AppCommand::Feedback(i18n::string(
                "settings.openssh_integration.security.request_expired",
            )));
            cx.notify();
            return;
        }
        match action {
            BridgeSecurityNotificationAction::OpenSecurity => {}
            BridgeSecurityNotificationAction::UnlockVault => {
                self.unlock_ssh_bridge_vault(cx);
            }
            BridgeSecurityNotificationAction::Approve => {
                self.approve_ssh_bridge_request(key.request_id, cx);
            }
            BridgeSecurityNotificationAction::ApproveAndUnlock => {
                self.approve_ssh_bridge_request(key.request_id, cx);
                self.unlock_ssh_bridge_vault(cx);
            }
            BridgeSecurityNotificationAction::Reject => {
                self.reject_ssh_bridge_request(key.request_id, cx);
            }
        }
        if activates_main_window {
            self.request_ssh_bridge_security_page();
            cx.emit(AppCommand::SidebarSectionRequested(
                SidebarSection::Settings,
            ));
        }
        cx.notify();
    }

    fn request_ssh_bridge_security_page(&self) {
        self.request_settings_destination(SettingsDestination::SshBridgeSecurity);
    }

    pub(in crate::ui) fn request_settings_destination(&self, destination: SettingsDestination) {
        let mut generation = self
            .ssh_bridge_settings_instance_generation
            .get()
            .wrapping_add(1);
        if generation == 0 {
            generation = 1;
        }
        self.ssh_bridge_settings_instance_generation.set(generation);
        self.settings_destination.set(Some(destination));
    }

    pub(in crate::ui) fn settings_render_request(&self) -> (u64, Option<SettingsDestination>) {
        (
            self.ssh_bridge_settings_instance_generation.get(),
            self.settings_destination.get(),
        )
    }

    pub(in crate::ui) fn new(
        args: SettingsControllerArgs,
        catalog: CatalogQueryPort,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let bootstrap = Self::build_bootstrap(
            &args.settings_store,
            &args.proxies,
            args.sync_engine.clone(),
            args.local_vault_status,
            window,
            cx,
        );
        let forms = bootstrap.forms;
        let last_tab_close_behavior_select = forms.last_tab_close_behavior_select.clone();
        let window_close_behavior_select = forms.window_close_behavior_select.clone();
        let local_vault_auto_lock_duration_select =
            forms.local_vault_auto_lock_duration_select.clone();
        let monitor_history_select = forms.monitor_history_select.clone();
        let terminal_color_scheme_select = forms.terminal_color_scheme_select.clone();
        let terminal_cursor_style_select = forms.terminal_cursor_style_select.clone();
        let ssh_keepalive_interval_select = forms.ssh_keepalive_interval_select.clone();
        let ssh_keepalive_max_select = forms.ssh_keepalive_max_select.clone();
        let ssh_connect_timeout_select = forms.ssh_connect_timeout_select.clone();
        let terminal_right_click_behavior_select =
            forms.terminal_right_click_behavior_select.clone();
        let open_ssh_integration_mode_select = forms.open_ssh_integration_mode_select.clone();
        let ssh_bridge_security_level_select = forms.ssh_bridge_security_level_select.clone();
        let sync_provider_select = forms.sync_provider_select.clone();
        let ai_provider_select = forms.ai_provider_select.clone();
        let language_select = forms.language_select.clone();
        let font_family_picker = forms.font_family_picker.clone();
        let terminal_font_family_picker = forms.terminal_font_family_picker.clone();
        let font_fallbacks_input = forms.font_fallbacks_input.clone();
        let rdp_path_input = forms.rdp_path_input.clone();
        let seed_color_picker = forms.seed_color_picker.clone();
        let proxy_management_select = forms.proxy_management_select.clone();
        let proxy_management_subscription = cx.subscribe(
            &proxy_management_select,
            |_, _, _: &SelectEvent<Vec<SelectOption<String>>>, cx| {
                cx.notify();
            },
        );

        let last_tab_close_behavior_subscription = cx.subscribe(
            &last_tab_close_behavior_select,
            |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                let Some(behavior) = selected.as_ref().copied() else {
                    return;
                };
                if this
                    .change_preference(cx, |settings| settings.last_tab_close_behavior = behavior)
                {
                    let message = match behavior {
                        LastTabCloseBehavior::ExitApplication => {
                            i18n::string("status.last_tab_close_behavior_exit")
                        }
                        LastTabCloseBehavior::OpenNewHomeTab => {
                            i18n::string("status.last_tab_close_behavior_open_home")
                        }
                    };
                    cx.emit(AppCommand::Feedback(message));
                    cx.notify();
                }
            },
        );
        let window_close_behavior_subscription = cx.subscribe(
            &window_close_behavior_select,
            |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                let Some(behavior) = selected.as_ref().copied() else {
                    return;
                };
                if this.change_preference(cx, |settings| settings.window_close_behavior = behavior)
                {
                    crate::ui::sync_system_tray(cx);
                    let message = match behavior {
                        WindowCloseBehavior::ExitApplication => {
                            i18n::string("status.window_close_behavior_exit")
                        }
                        WindowCloseBehavior::MinimizeToTray => {
                            i18n::string("status.window_close_behavior_minimize")
                        }
                    };
                    cx.emit(AppCommand::Feedback(message));
                    cx.notify();
                }
            },
        );
        let local_vault_auto_lock_duration_subscription = cx.subscribe(
            &local_vault_auto_lock_duration_select,
            |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                let Some(duration) = selected.as_ref().copied() else {
                    return;
                };
                if this.change_preference(cx, |settings| {
                    settings.local_vault_auto_lock_duration = duration
                }) {
                    cx.emit(AppCommand::Feedback(i18n::string(
                        "status.local_vault_auto_lock_duration_changed",
                    )));
                    cx.notify();
                }
            },
        );
        let monitor_history_subscription =
            cx.subscribe(&monitor_history_select, |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                let Some(duration) = selected.as_ref().copied() else {
                    return;
                };
                if this
                    .change_preference(cx, |settings| settings.monitor_history_duration = duration)
                {
                    cx.emit(AppCommand::Feedback(i18n::string(
                        "status.monitor_history_duration_changed",
                    )));
                    cx.notify();
                }
            });
        let terminal_color_scheme_subscription = cx.subscribe(
            &terminal_color_scheme_select,
            |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                if let Some(scheme) = selected.as_ref().copied() {
                    this.set_terminal_color_scheme(scheme, cx);
                }
            },
        );
        let terminal_cursor_style_subscription = cx.subscribe(
            &terminal_cursor_style_select,
            |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                if let Some(style) = selected.as_ref().copied() {
                    this.set_terminal_cursor_style(style, cx);
                }
            },
        );
        let ssh_keepalive_interval_subscription = cx.subscribe(
            &ssh_keepalive_interval_select,
            |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                if let Some(secs) = selected.as_ref().copied() {
                    this.set_ssh_keepalive_interval_secs(secs, cx);
                }
            },
        );
        let ssh_keepalive_max_subscription = cx.subscribe(
            &ssh_keepalive_max_select,
            |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                if let Some(count) = selected.as_ref().copied() {
                    this.set_ssh_keepalive_max(count, cx);
                }
            },
        );
        let ssh_connect_timeout_subscription = cx.subscribe(
            &ssh_connect_timeout_select,
            |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                if let Some(secs) = selected.as_ref().copied() {
                    this.set_ssh_connect_timeout_secs(secs, cx);
                }
            },
        );
        let terminal_right_click_behavior_subscription = cx.subscribe(
            &terminal_right_click_behavior_select,
            |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                let Some(behavior) = selected.as_ref().copied() else {
                    return;
                };
                if this.change_preference(cx, |settings| {
                    settings.terminal_right_click_behavior = behavior
                }) {
                    let message = match behavior {
                        TerminalRightClickBehavior::ContextMenu => {
                            i18n::string("status.right_click_context_menu")
                        }
                        TerminalRightClickBehavior::CopySelectionOrPaste => {
                            i18n::string("status.right_click_copy_paste")
                        }
                    };
                    cx.emit(AppCommand::Feedback(message));
                    cx.notify();
                }
            },
        );
        let open_ssh_integration_mode_subscription = cx.subscribe(
            &open_ssh_integration_mode_select,
            |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                if let Some(mode) = selected.as_ref().copied() {
                    this.set_open_ssh_integration_mode(mode, cx);
                }
            },
        );
        let ssh_bridge_security_level_subscription = cx.subscribe(
            &ssh_bridge_security_level_select,
            |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                if let Some(level) = selected.as_ref().copied() {
                    this.request_ssh_bridge_security_policy(level, cx);
                }
            },
        );
        let sync_provider_select_subscription =
            cx.subscribe(&sync_provider_select, |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                if let Some(provider) = selected.as_ref().copied() {
                    this.select_sync_provider(provider, cx);
                }
            });
        let ai_provider_select_subscription =
            cx.subscribe(&ai_provider_select, |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                let Some(provider_id) = selected.as_ref().map(|item| (*item).clone()) else {
                    return;
                };
                this.persist_selected_ai_provider(provider_id, cx);
            });
        let language_select_subscription =
            cx.subscribe(&language_select, |this: &mut Self, _, event, cx| {
                let SelectEvent::Confirm(selected) = event;
                if let Some(language) = selected.as_ref().copied() {
                    this.set_language(language, cx);
                }
            });
        let font_family_subscription =
            cx.subscribe(&font_family_picker, |this: &mut Self, _, event, cx| {
                if let ComboboxEvent::Change(values) = event
                    && let Some(font) = values.first()
                {
                    this.update_font_family(font.clone(), cx);
                }
            });
        let terminal_font_family_subscription = cx.subscribe(
            &terminal_font_family_picker,
            |this: &mut Self, _, event, cx| {
                if let ComboboxEvent::Change(values) = event
                    && let Some(font) = values.first()
                {
                    this.update_terminal_font_family(font.clone(), cx);
                }
            },
        );
        let font_fallbacks_subscription = cx.subscribe(
            &font_fallbacks_input,
            |this: &mut Self, input, event: &InputEvent, cx| {
                if matches!(
                    event,
                    InputEvent::Change | InputEvent::PressEnter { .. } | InputEvent::Blur
                ) {
                    this.update_font_fallbacks(input.read(cx).value().to_string(), cx);
                    if !matches!(event, InputEvent::Change) {
                        crate::ui::application::preferences::flush(cx);
                    }
                }
            },
        );
        let rdp_path_subscription = cx.subscribe(
            &rdp_path_input,
            |this: &mut Self, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    this.save_rdp_path(input.read(cx).value().to_string(), cx);
                }
            },
        );
        let seed_color_subscription = cx.subscribe(
            &seed_color_picker,
            |this: &mut Self, _, event: &ColorPickerEvent, cx| {
                let ColorPickerEvent::Change(Some(color)) = event else {
                    return;
                };
                this.update_seed_color(color.to_hex(), cx);
            },
        );
        let ssh_bridge_status = args.ssh_bridge_service.status();
        let ssh_bridge_sync_result = args.open_ssh_integration_service.last_sync_result();
        let ssh_bridge_security = args.ssh_bridge_service.security_snapshot();
        let ssh_bridge_notification_main_window = window.window_handle();
        let mut controller = Self {
            runtime: args.runtime,
            proxy_commit: args.proxy_commit,
            proxy_store: args.proxy_store,
            proxies: args.proxies,
            catalog,
            editing_proxy_id: None,
            proxy_resolve_dns_through_proxy: true,
            proxy_password_clear_requested: false,
            settings_store: args.settings_store,
            secrets: args.secrets,
            ssh_bridge_service: args.ssh_bridge_service,
            open_ssh_integration_service: args.open_ssh_integration_service,
            sync_executor: args.sync_executor,
            auto_sync_snapshot: args.auto_sync,
            auto_sync_control: args.auto_sync_control,
            persistence: args.persistence,
            ssh_bridge_status,
            ssh_bridge_sync_result,
            ssh_bridge_security,
            ssh_bridge_auth_in_flight: HashSet::new(),
            ssh_bridge_notification_main_window,
            ssh_bridge_notification_state: BridgeSecurityNotificationState::default(),
            ssh_bridge_notification_window: None,
            opening_bridge_notification: None,
            pending_ssh_bridge_policy_downgrade: None,
            ssh_bridge_settings_instance_generation: Cell::new(0),
            settings_destination: Cell::new(None),
            forms,
            sync: bootstrap.sync,
            onboarding: bootstrap.onboarding,
            workspace_entrance_start: Cell::new(None),
            import_report: None,
            local_vault_status: bootstrap.local_vault_status,
            local_vault_operation_results: std::collections::VecDeque::new(),
            local_vault_unlock_in_progress: false,
            local_vault_disable_in_progress: false,
            local_vault_session_passphrase: None,
            recording_binding: None,
            pending_preview: None,
            pending_binding: None,
            editing_ai_provider_id: None,
            sync_direction: None,
            sync_pull_confirm: None,
            sync_unsafe_write_consent: None,
            pending_auto_sync_enable: None,
            local_vault_disable_confirm: None,
            local_data_reset_confirm: None,
            local_data_reset_confirmation_popup: None,
            sync_passphrase_clear_confirm_popup: None,
            sync_passphrase_popup: None,
            ai_provider_popup: None,
            web_search_config_popup: None,
            sync_provider_config_popup: None,
            secret_requests: Default::default(),
            sync_secret_loaded: None,
            proxy_config_popup: None,
            proxy_saving: false,
            local_vault_passphrase_popup: None,
            ai_provider_save_in_progress: false,
            ai_provider_test_in_progress: false,
            ai_provider_test_status: None,
            ai_provider_test_task: None,
            web_search_save_in_progress: false,
            ai_provider_api_key_load_in_progress: None,
            ai_provider_api_key_load_tasks: std::collections::HashMap::new(),
            next_ai_provider_api_key_load_task_id: 0,
            ai_provider_editor_revision: 0,
            local_data_reset_in_progress: false,
            secret_visibility: SecretVisibilityState::default(),
            overlay_revisions: OverlayRevisionState::default(),
            popup_form_subscriptions: HashMap::new(),
            rdp_detection: i18n::string("rdp.detecting"),
            rdp_detection_revision: 0,
            _subscriptions: vec![
                rdp_path_subscription,
                last_tab_close_behavior_subscription,
                window_close_behavior_subscription,
                local_vault_auto_lock_duration_subscription,
                monitor_history_subscription,
                terminal_color_scheme_subscription,
                terminal_cursor_style_subscription,
                ssh_keepalive_interval_subscription,
                ssh_keepalive_max_subscription,
                ssh_connect_timeout_subscription,
                terminal_right_click_behavior_subscription,
                open_ssh_integration_mode_subscription,
                ssh_bridge_security_level_subscription,
                sync_provider_select_subscription,
                ai_provider_select_subscription,
                language_select_subscription,
                font_family_subscription,
                terminal_font_family_subscription,
                font_fallbacks_subscription,
                seed_color_subscription,
                proxy_management_subscription,
            ],
        };
        controller.sync_ssh_bridge_security_level_select(window, cx);
        controller.apply_ssh_network_timeouts();
        controller.detect_rdp(cx);
        controller
    }

    pub(in crate::ui) fn apply_application_bridge_snapshot(
        &mut self,
        status: SshBridgeStatus,
        sync_result: Option<SshBridgeSyncResult>,
        security: BridgeSecuritySnapshot,
        app_foreground: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bridge_running = matches!(status, SshBridgeStatus::Running { .. });
        self.sync_bridge_security_notification(&security, bridge_running, app_foreground, cx);
        let changed = status != self.ssh_bridge_status
            || sync_result != self.ssh_bridge_sync_result
            || security != self.ssh_bridge_security;
        self.ssh_bridge_status = status;
        self.ssh_bridge_sync_result = sync_result;
        if security != self.ssh_bridge_security {
            self.ssh_bridge_security = security;
            self.sync_ssh_bridge_security_level_select(window, cx);
        }
        if changed {
            cx.notify();
        }
    }

    pub(in crate::ui) fn runtime(&self) -> TokioHandle {
        self.runtime.clone()
    }

    pub(in crate::ui) fn settings(&self) -> &AppSettings {
        self.settings_store.settings()
    }

    pub(in crate::ui) fn ssh_bridge_status(&self) -> &SshBridgeStatus {
        &self.ssh_bridge_status
    }

    pub(in crate::ui) fn ssh_bridge_sync_result(&self) -> Option<&SshBridgeSyncResult> {
        self.ssh_bridge_sync_result.as_ref()
    }

    pub(in crate::ui) fn ssh_bridge_endpoint(&self) -> String {
        self.ssh_bridge_service.endpoint().to_string()
    }

    pub(in crate::ui) fn open_ssh_config_path(&self) -> String {
        self.ssh_bridge_sync_result
            .as_ref()
            .map(|result| result.config_path.display().to_string())
            .unwrap_or_else(|| {
                self.open_ssh_integration_service
                    .config_path()
                    .display()
                    .to_string()
            })
    }

    pub(in crate::ui) fn ssh_bridge_validation_diagnostics(&self) -> Vec<String> {
        self.ssh_bridge_service.route_refresh().diagnostics
    }

    pub(in crate::ui) fn ssh_bridge_security(&self) -> &BridgeSecuritySnapshot {
        &self.ssh_bridge_security
    }

    pub(in crate::ui) fn ssh_bridge_security_policy(&self) -> BridgeSecurityPolicy {
        self.ssh_bridge_service.security_policy()
    }

    pub(in crate::ui) fn request_ssh_bridge_security_policy(
        &mut self,
        level: BridgeSecurityLevel,
        cx: &mut Context<Self>,
    ) {
        let current = self.ssh_bridge_service.security_policy().level;
        if bridge_security_rank(level) < bridge_security_rank(current) {
            self.overlay_revisions.begin("ssh-bridge-policy-downgrade");
            self.pending_ssh_bridge_policy_downgrade =
                Some(PendingSshBridgePolicyDowngradeState { level });
            cx.notify();
            return;
        }
        self.apply_ssh_bridge_security_policy(level, cx);
    }

    fn apply_ssh_bridge_security_policy(
        &mut self,
        level: BridgeSecurityLevel,
        cx: &mut Context<Self>,
    ) {
        let bridge = self.ssh_bridge_service.clone();
        let mut store = self.settings_store.clone();
        crate::ui::application::persistence::write(
            cx,
            false,
            move || {
                bridge.set_security_policy(level)?;
                store.reload_from_disk()?;
                Ok(store)
            },
            crate::ui::application::persistence::publish_store,
        )
        .on_mut(self, cx, |owner, r, cx| {
            match r {
                Ok(_) => {
                    owner.ssh_bridge_security = owner.ssh_bridge_service.security_snapshot();
                    owner.sync_ssh_bridge_security_level_select_via_active_window(cx);
                    cx.emit(AppCommand::Feedback(i18n::string(
                        "settings.openssh_integration.security.policy_saved",
                    )));
                }
                Err(error) => cx.emit(AppCommand::Feedback(i18n::string_args(
                    "settings.openssh_integration.security.policy_failed",
                    &[("error", &error.to_string())],
                ))),
            }
            cx.notify();
        });
    }

    fn sync_ssh_bridge_security_level_select(&mut self, window: &mut Window, cx: &mut App) {
        let level = self.ssh_bridge_service.security_policy().level;
        let system_auth_available = self.ssh_bridge_security.system_auth_available;
        let select = self.forms.ssh_bridge_security_level_select.clone();
        let options = [
            BridgeSecurityLevel::Standard,
            Self::default_bridge_approval_level(),
            BridgeSecurityLevel::RequireSystemAuth,
        ]
        .into_iter()
        .map(|level| {
            SelectOption::new(level, bridge_security_level_label(level)).disabled(
                matches!(level, BridgeSecurityLevel::RequireSystemAuth) && !system_auth_available,
            )
        })
        .collect::<Vec<_>>();
        select.update(cx, |select, cx| {
            select.set_items(options, window, cx);
            let index = match level {
                BridgeSecurityLevel::Standard => 0,
                BridgeSecurityLevel::RequireApproval { .. } => 1,
                BridgeSecurityLevel::RequireSystemAuth => 2,
            };
            select.set_selected_index(Some(IndexPath::default().row(index)), window, cx);
        });
    }

    fn sync_ssh_bridge_security_level_select_via_active_window(&mut self, cx: &mut App) {
        let Some(window) = cx.active_window() else {
            return;
        };
        let _ = window.update(cx, |_, window, cx| {
            self.sync_ssh_bridge_security_level_select(window, cx);
        });
    }

    pub(in crate::ui) fn confirm_ssh_bridge_policy_downgrade(&mut self, cx: &mut Context<Self>) {
        if let Some(prompt) = self.pending_ssh_bridge_policy_downgrade.take() {
            cx.emit(AppCommand::OverlayDismissed(self.overlay_snapshot(
                SettingsOverlay::SshBridgePolicyDowngrade(prompt),
                cx.entity(),
                cx,
            )));
            self.apply_ssh_bridge_security_policy(prompt.level, cx);
        }
    }

    pub(in crate::ui) fn cancel_ssh_bridge_policy_downgrade(&mut self, cx: &mut Context<Self>) {
        if let Some(prompt) = self.pending_ssh_bridge_policy_downgrade.take() {
            cx.emit(AppCommand::OverlayDismissed(self.overlay_snapshot(
                SettingsOverlay::SshBridgePolicyDowngrade(prompt),
                cx.entity(),
                cx,
            )));
        }
        self.sync_ssh_bridge_security_level_select_via_active_window(cx);
        cx.notify();
    }

    pub(in crate::ui) fn approve_ssh_bridge_request(
        &mut self,
        request_id: String,
        cx: &mut Context<Self>,
    ) {
        self.decide_ssh_bridge_request(request_id, BridgeAuthorizationDecision::Approve, cx);
    }

    pub(in crate::ui) fn reject_ssh_bridge_request(
        &mut self,
        request_id: String,
        cx: &mut Context<Self>,
    ) {
        self.decide_ssh_bridge_request(request_id, BridgeAuthorizationDecision::Reject, cx);
    }

    pub(in crate::ui) fn cancel_ssh_bridge_request(
        &mut self,
        request_id: String,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.ssh_bridge_service.cancel_pending_request(&request_id) {
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "settings.openssh_integration.security.decision_failed",
                &[("error", &error.to_string())],
            )));
        }
        self.ssh_bridge_security = self.ssh_bridge_service.security_snapshot();
        cx.notify();
    }

    pub(in crate::ui) fn unlock_ssh_bridge_vault(&mut self, cx: &mut Context<Self>) {
        // Only notifications navigate. Reopening settings from the inline button
        // would discard the current search and scroll position.
        if !self.local_vault_unlock_in_progress && self.local_vault_passphrase_popup.is_none() {
            cx.emit(AppCommand::vault_unlock_prompt());
        }
        cx.notify();
    }

    fn decide_ssh_bridge_request(
        &mut self,
        request_id: String,
        decision: BridgeAuthorizationDecision,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self
            .ssh_bridge_service
            .decide_authorization(&request_id, decision)
        {
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "settings.openssh_integration.security.decision_failed",
                &[("error", &error.to_string())],
            )));
        }
        self.ssh_bridge_security = self.ssh_bridge_service.security_snapshot();
        cx.notify();
    }

    pub(in crate::ui) fn ssh_bridge_auth_in_flight(&self) -> bool {
        !self.ssh_bridge_auth_in_flight.is_empty()
    }

    fn try_begin_ssh_bridge_auth(&mut self, request_id: &str) -> bool {
        begin_ssh_bridge_auth(&mut self.ssh_bridge_auth_in_flight, request_id)
    }

    pub(in crate::ui) fn authenticate_ssh_bridge_request(
        &mut self,
        request_id: String,
        owner_hwnd: Option<isize>,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self
            .ssh_bridge_security
            .pending
            .iter()
            .find(|request| request.request_id == request_id)
            .cloned()
        else {
            cx.emit(AppCommand::Feedback(i18n::string(
                "settings.openssh_integration.security.request_expired",
            )));
            return;
        };
        if !self.try_begin_ssh_bridge_auth(&request_id) {
            return;
        }
        cx.notify();
        let source = bridge_security_display_text(
            request
                .peer
                .application_source_path()
                .unwrap_or("unknown process"),
        );
        let profile_name = bridge_security_display_text(&request.profile_name);
        let reason = format!(
            "Allow SSH Bridge request {} to profile {} from {}",
            request.request_id, profile_name, source
        );
        let service = self.ssh_bridge_service.clone();
        cx.spawn(async move |this, cx| {
            let outcome =
                crate::ui::bridge_security_platform::verify_system_auth(&reason, owner_hwnd).await;
            let decision = bridge_system_auth_decision(outcome);
            if let Err(error) = service.decide_authorization(&request_id, decision) {
                log::debug!("failed to finish SSH Bridge system authentication: {error:?}");
            }
            let _ = this.update(cx, |controller, cx| {
                controller.ssh_bridge_auth_in_flight.remove(&request_id);
                controller.ssh_bridge_security = controller.ssh_bridge_service.security_snapshot();
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn default_bridge_approval_level() -> BridgeSecurityLevel {
        BridgeSecurityLevel::RequireApproval {
            timeout_secs: DEFAULT_BRIDGE_APPROVAL_TIMEOUT_SECS,
        }
    }

    pub(in crate::ui) fn set_open_ssh_integration_mode(
        &mut self,
        mode: OpenSshIntegrationMode,
        cx: &mut Context<Self>,
    ) {
        let previous = self.settings_store.settings().open_ssh_integration_mode;
        if previous == mode {
            return;
        }
        let mut store = self.settings_store.clone();
        let integration = self.open_ssh_integration_service.clone();
        let bridge = self.ssh_bridge_service.clone();
        let bridge_integration = integration.clone();
        let runtime = self.runtime.clone();
        crate::ui::application::persistence::write(
            cx,
            false,
            move || {
                store.reload_from_disk()?;
                let result =
                    apply_open_ssh_integration_mode_change(&mut store, &integration, mode)?;
                Ok((store, result))
            },
            move |(store, _), cx| {
                crate::ui::application::persistence::publish_store(store, cx);
                bridge.set_desired_enabled(matches!(
                    ssh_bridge_lifecycle_action(mode),
                    SshBridgeLifecycleAction::Enable
                ));
                runtime.spawn(async move {
            if let Err(error) = bridge.reconcile_desired_state().await {
                log::warn!("failed to reconcile SSH Bridge lifecycle: {error:?}");
                return;
            }
            if mode == OpenSshIntegrationMode::Bridge
                && matches!(bridge.status(), SshBridgeStatus::Running { .. })
                && let Err(error) = bridge_integration.set_mode(OpenSshIntegrationMode::Bridge)
            {
                log::warn!(
                    "failed to activate managed OpenSSH Bridge config after startup: {error:?}"
                );
            }
        });
            },
        )
        .on_mut(self, cx, move |owner, r, cx| {
            let result = match r {
                Ok((_, result)) => result,
                Err(error) => {
                    owner.ssh_bridge_sync_result =
                        owner.open_ssh_integration_service.last_sync_result();
                    let message = error.to_string();
                    cx.emit(AppCommand::Feedback(i18n::string_args(
                        "settings.openssh_integration.notifications.sync_failed",
                        &[("error", &message)],
                    )));
                    if let Some(window_handle) = cx.active_window() {
                        let select = owner.forms.open_ssh_integration_mode_select.clone();
                        let _ = window_handle.update(cx, move |_, window, cx| {
                            select.update(cx, |select, cx| {
                                select.set_selected_value(&previous, window, cx);
                            });
                        });
                    }
                    cx.notify();
                    return;
                }
            };

            owner.ssh_bridge_sync_result = Some(result);
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "settings.openssh_integration.notifications.mode_changed",
                &[("mode", &open_ssh_integration_mode_label(mode))],
            )));
            cx.notify();
        });
    }

    pub(in crate::ui) fn replace_proxies(
        &mut self,
        proxies: Vec<ProxyProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected_proxy_id = self.selected_proxy_management_id(cx);
        self.proxies = proxies;
        self.refresh_proxy_management_select(selected_proxy_id.as_deref(), window, cx);
        cx.notify();
    }

    pub(super) fn change_preference(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut AppSettings),
    ) -> bool {
        crate::ui::application::preferences::change(&mut self.settings_store, cx, f)
    }

    pub(in crate::ui) fn persist_agent_mode_preference(
        &mut self,
        mode: miaominal_settings::AiAgentMode,
        cx: &mut Context<Self>,
    ) {
        if self.change_preference(cx, |settings| settings.agent_mode = mode) {
            cx.notify();
        }
    }

    pub(super) fn forms(&self) -> SettingsForms {
        self.forms.clone()
    }

    pub(in crate::ui) fn render_monitor_history_select(&self) -> AnyElement {
        use gpui_kit::component::select::SelectItem as _;
        let options = monitor_history_select_options();
        let menu_width = crate::ui::components::md3_select_options_width(
            options.iter().map(|opt| opt.title()),
            8.5,
            14.0,
        );
        md3_select(&self.forms.monitor_history_select)
            .with_size(gpui_kit::component::Size::Small)
            .w_full()
            .menu_width(menu_width)
            .into_any_element()
    }

    fn persist_selected_ai_provider(
        &mut self,
        provider_id: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut selected = false;
        if self.change_preference(cx, |settings| {
            selected = select_ai_provider_setting(settings, &provider_id);
        }) {
            cx.notify();
        }
        selected
    }

    pub(in crate::ui) fn select_ai_provider(
        &mut self,
        provider_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.persist_selected_ai_provider(provider_id.clone(), cx) {
            return false;
        }
        self.forms.ai_provider_select.update(cx, |select, cx| {
            select.set_selected_value(&provider_id, window, cx);
        });
        true
    }

    pub(in crate::ui) fn set_ai_provider_reasoning_effort(
        &mut self,
        provider_id: &str,
        effort: AiReasoningEffort,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut updated = false;
        let changed = self.change_preference(cx, |settings| {
            updated = set_ai_provider_reasoning_effort_setting(settings, provider_id, effort);
        });
        if changed {
            cx.notify();
        }
        updated
    }

    pub(in crate::ui) fn request_profile_import(&self, cx: &mut Context<Self>) {
        let source = self
            .forms
            .profile_import_source_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(ImportSourceKind::OpenSshConfig);
        cx.emit(AppCommand::ImportProfilesRequested(source));
    }

    pub(super) fn choose_onboarding_file(
        &mut self,
        source: ImportSourceKind,
        cx: &mut Context<Self>,
    ) {
        if self.onboarding.importing
            || self.onboarding.onboarding_step != OnboardingStep::Import
            || !self.can_visit_onboarding_step(OnboardingStep::Import)
        {
            return;
        }
        self.import_report = None;
        self.onboarding.importing = true;
        cx.emit(AppCommand::ImportProfilesRequested(source));
        cx.notify();
    }

    pub(in crate::ui) fn onboarding_import_callback(
        &self,
        settings: Entity<Self>,
    ) -> Option<ProfileImportCallback> {
        if !self.onboarding.importing {
            return None;
        }
        Some(Box::new(move |report, cx| {
            settings.update(cx, |controller, cx| {
                controller.onboarding.importing = false;
                if let Some(report) = report {
                    controller.onboarding.imported += report.imported;
                    controller.import_report = Some(report);
                }
                cx.notify();
            });
        }))
    }

    pub(in crate::ui) fn onboarding_state(&self) -> OnboardingState {
        self.onboarding
    }

    pub(in crate::ui) fn replace_onboarding_state(&mut self, onboarding: OnboardingState) {
        self.onboarding = onboarding;
    }

    pub(in crate::ui) fn workspace_entrance(&self, cx: &App) -> WorkspaceEntrance {
        let Some(start) = self.workspace_entrance_start.get() else {
            return WorkspaceEntrance::COMPLETE;
        };
        let motion = WorkspaceEntrance::sample(start, Instant::now(), cx.reduce_motion());
        if !motion.active() {
            self.workspace_entrance_start.set(None);
        }
        motion
    }

    pub(in crate::ui) fn show_onboarding(&self) -> bool {
        self.onboarding.show_onboarding
    }

    pub(in crate::ui) fn local_vault_status(&self) -> LocalVaultStatus {
        self.local_vault_status
    }

    pub(in crate::ui) fn set_local_vault_status(&mut self, status: LocalVaultStatus) {
        self.local_vault_status = status;
    }

    pub(in crate::ui) fn open_onboarding(&mut self, cx: &mut Context<Self>) {
        onboarding::preload_artwork(cx);
        self.onboarding.show_onboarding = true;
        self.reset_onboarding_steps();
        cx.notify();
    }

    pub(in crate::ui) fn finish_onboarding(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.show_onboarding()
            || self.onboarding.onboarding_step != OnboardingStep::Finish
            || !self.can_finish_onboarding()
        {
            return false;
        }
        self.onboarding.show_onboarding = false;
        self.workspace_entrance_start
            .set((!cx.reduce_motion()).then(Instant::now));
        cx.emit(AppCommand::SidebarSectionRequested(SidebarSection::Hosts));
        self.change_preference(cx, |settings| settings.mark_current_onboarding_completed());
        cx.notify();
        true
    }

    pub(in crate::ui) fn advance_onboarding_step(&mut self, cx: &mut Context<Self>) -> bool {
        let portable = portable_vault_is_required();
        let Some(next_step) = self.onboarding.onboarding_step.next(portable) else {
            return false;
        };
        self.set_onboarding_step(next_step, cx)
    }

    pub(in crate::ui) fn previous_onboarding_step(&mut self, cx: &mut Context<Self>) -> bool {
        let portable = portable_vault_is_required();
        let Some(previous_step) = self.onboarding.onboarding_step.previous(portable) else {
            return false;
        };
        self.set_onboarding_step(previous_step, cx)
    }

    pub(in crate::ui) fn set_onboarding_step(
        &mut self,
        step: OnboardingStep,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.onboarding.importing
            || self.onboarding.onboarding_step == step
            || !self.can_visit_onboarding_step(step)
        {
            return false;
        }
        self.import_report = None;
        self.onboarding.onboarding_step = step;
        cx.notify();
        true
    }

    pub(in crate::ui) fn onboarding_steps(&self) -> &'static [OnboardingStep] {
        OnboardingStep::steps(portable_vault_is_required())
    }

    pub(in crate::ui) fn can_visit_onboarding_step(&self, step: OnboardingStep) -> bool {
        onboarding_step_is_allowed(portable_vault_is_required(), self.local_vault_status, step)
    }

    pub(in crate::ui) fn can_advance_onboarding(&self) -> bool {
        let portable = portable_vault_is_required();
        self.onboarding
            .onboarding_step
            .next(portable)
            .is_some_and(|step| onboarding_step_is_allowed(portable, self.local_vault_status, step))
    }

    pub(in crate::ui) fn can_go_back_onboarding(&self) -> bool {
        self.onboarding
            .onboarding_step
            .previous(portable_vault_is_required())
            .is_some()
    }

    pub(in crate::ui) fn can_finish_onboarding(&self) -> bool {
        !portable_vault_is_required() || self.local_vault_status == LocalVaultStatus::Unlocked
    }

    fn reset_onboarding_steps(&mut self) {
        self.import_report = None;
        self.onboarding.imported = 0;
        self.onboarding.importing = false;
        self.workspace_entrance_start.set(None);
        self.onboarding.onboarding_step = OnboardingStep::Welcome;
        self.onboarding.visible_onboarding_step = OnboardingStep::Welcome;
        self.onboarding.onboarding_step_transition = None;
    }

    pub(in crate::ui) fn sync_engine(&self) -> &SyncEngine {
        &self.sync.sync_engine
    }

    pub(in crate::ui) fn replace_sync_engine(&mut self, sync_engine: SyncEngine) {
        self.sync.sync_passphrase_configured = sync_engine.config_store.config.has_passphrase;
        self.sync.sync_engine = sync_engine;
    }

    pub(in crate::ui) fn sync_config(&self) -> &SyncConfig {
        &self.sync.sync_engine.config_store.config
    }

    pub(in crate::ui) fn sync_status(&self) -> &SyncStatus {
        &self.sync.sync_status
    }

    pub(in crate::ui) fn auto_sync_enabled(&self) -> bool {
        self.sync_config().auto_sync_enabled
            || self.auto_sync_snapshot.phase
                == miaominal_services::AutoSyncPhase::CheckingCapability
    }

    pub(in crate::ui) fn auto_sync_snapshot(&self) -> &miaominal_services::AutoSyncSnapshot {
        &self.auto_sync_snapshot
    }

    pub(in crate::ui) fn apply_auto_sync_snapshot(
        &mut self,
        snapshot: miaominal_services::AutoSyncSnapshot,
        sync_engine: SyncEngine,
        cx: &mut Context<Self>,
    ) {
        self.replace_sync_engine(sync_engine);
        self.auto_sync_snapshot = snapshot;
        // A user-initiated enable awaits this probe result: it either enables
        // automatic sync or asks the user to accept last-write-wins uploads.
        self.resolve_pending_auto_sync_enable(cx);
        cx.notify();
    }

    pub(in crate::ui) fn set_auto_sync_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled && self.sync_config().provider == SyncProvider::WebDav {
            self.check_auto_sync_capability(true, cx);
            return;
        }
        if !enabled {
            // Turning automatic sync off also withdraws any recorded consent,
            // so a later enable starts from the strict capability check.
            self.sync_unsafe_write_consent = None;
            // Invalidate a user-enable request whose capability probe is still
            // completing; its late snapshot must not reopen the consent dialog
            // or enable automatic sync after the switch was turned off.
            self.pending_auto_sync_enable = None;
            self.auto_sync_control.cancel_check(cx);
        }
        self.commit_sync_option(cx, move |engine| {
            SettingsService::set_auto_sync_enabled(engine, enabled)
        });
    }

    fn commit_sync_option(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut SyncEngine) -> anyhow::Result<()> + Send + 'static,
    ) {
        let mut engine = self.sync.sync_engine.clone();
        self.persistence
            .submit(cx, move || {
                let _guard = miaominal_secrets::lock_sync_data();
                engine.config_store.sync_from_disk();
                edit(&mut engine)?;
                let config = engine.config_store.config;
                Ok((
                    config.clone(),
                    crate::ui::contracts::settings::SettingsPublication::Sync(Box::new(config)),
                ))
            })
            .on_mut(self, cx, |owner, r, cx| {
                match r {
                    Ok(config) => owner.sync.sync_engine.config_store.adopt(config),
                    Err(_) => {
                        crate::ui::application::persistence::warning("persistence.failed", cx)
                    }
                }
                cx.notify();
            });
    }

    pub(in crate::ui) fn check_auto_sync_capability(
        &mut self,
        enable: bool,
        cx: &mut Context<Self>,
    ) {
        if self.sync_requires_local_vault_unlock() {
            cx.emit(AppCommand::vault_unlock(
                crate::ui::contracts::commands::DeferredAppCommand::Settings(
                    crate::ui::contracts::commands::SettingsDeferredCommand::CheckAutoSync(enable),
                ),
            ));
            return;
        }
        if self.sync_config().provider != SyncProvider::WebDav {
            return;
        }
        let request = if enable {
            AutoSyncEnableRequest::UserEnable
        } else {
            AutoSyncEnableRequest::Recheck
        };
        // A plain toggle carries no consent. The probe must run strict first, so
        // a precondition failure can be reported back and offered to the user
        // instead of being silently accepted by the enable request itself.
        let accepted = self.auto_sync_control.request_check(cx, enable, false);
        if accepted {
            self.pending_auto_sync_enable = enable.then_some(request);
            self.auto_sync_snapshot.phase = miaominal_services::AutoSyncPhase::CheckingCapability;
            self.auto_sync_snapshot.capability.state =
                miaominal_sync::capability::CapabilityState::Checking;
            cx.notify();
        }
    }

    /// Turn the capability probe result into a decision for a pending enable.
    ///
    /// Only a probe this surface started can prompt, so a background pause never
    /// interrupts the user. A failure the recorded consent already covers is
    /// applied directly; a precondition-only failure without consent asks the
    /// user to accept last-write-wins uploads; anything else leaves the existing
    /// failure notification to report it.
    fn resolve_pending_auto_sync_enable(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.pending_auto_sync_enable else {
            return;
        };
        if request != AutoSyncEnableRequest::UserEnable {
            return;
        }
        let decision = auto_sync_enable_decision(
            self.auto_sync_snapshot.phase,
            self.sync_config().webdav_unsafe_write_consent,
            &self.auto_sync_snapshot.capability,
        );
        let Some(decision) = decision else {
            return;
        };
        self.pending_auto_sync_enable = None;
        match decision {
            AutoSyncEnableDecision::AlreadyEnabled => {
                // The strict request already succeeded; consent stays untouched.
            }
            AutoSyncEnableDecision::EnableWithConsent => {
                // Consent was granted earlier and survives, so this enable needs
                // no second prompt.
                self.enable_auto_sync_after_capability_check(true, cx);
            }
            AutoSyncEnableDecision::AskForConsent => {
                self.overlay_revisions.begin("sync-unsafe-write-consent");
                self.sync_unsafe_write_consent = Some(PendingSyncUnsafeWriteConsentState {
                    capability: self.auto_sync_snapshot.capability.clone(),
                });
                cx.notify();
            }
            AutoSyncEnableDecision::ReportFailure => {}
        }
    }

    /// Re-ask the auto-sync service to enable automatic sync, this time telling
    /// it which consent applies. The service stores the consent before probing,
    /// so a failure it covers enables automatic sync instead of blocking it.
    fn enable_auto_sync_after_capability_check(
        &mut self,
        unsafe_write_consent: bool,
        cx: &mut Context<Self>,
    ) {
        self.auto_sync_control
            .request_check(cx, true, unsafe_write_consent);
        cx.notify();
    }

    pub(in crate::ui) fn confirm_sync_unsafe_write_consent(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.sync_unsafe_write_consent.take() else {
            return;
        };
        cx.emit(AppCommand::OverlayDismissed(self.overlay_snapshot(
            SettingsOverlay::SyncUnsafeWriteConsent(prompt),
            cx.entity(),
            cx,
        )));
        self.enable_auto_sync_after_capability_check(true, cx);
    }

    pub(in crate::ui) fn cancel_sync_unsafe_write_consent(&mut self, cx: &mut Context<Self>) {
        if let Some(prompt) = self.sync_unsafe_write_consent.take() {
            cx.emit(AppCommand::OverlayDismissed(self.overlay_snapshot(
                SettingsOverlay::SyncUnsafeWriteConsent(prompt),
                cx.entity(),
                cx,
            )));
            cx.notify();
        }
    }

    pub(in crate::ui) fn local_vault_disable_in_progress(&self) -> bool {
        self.local_vault_disable_in_progress
    }

    pub(in crate::ui) fn set_local_vault_session_passphrase(
        &mut self,
        passphrase: Option<ProtectedPassphrase>,
    ) {
        let previous = std::mem::replace(&mut self.local_vault_session_passphrase, passphrase);
        if let Some(previous) = previous
            && self
                .local_vault_session_passphrase
                .as_ref()
                .is_none_or(|current| !previous.shares_allocation_with(current))
        {
            crate::ui::application::persistence::revoke(&self.runtime, previous);
        }
    }

    pub(in crate::ui) fn set_local_data_reset_confirm(
        &mut self,
        prompt: Option<PendingLocalDataResetConfirmState>,
    ) {
        if prompt.is_some() {
            self.overlay_revisions.begin("local-data-reset-confirm");
        }
        self.local_data_reset_confirm = prompt;
    }

    pub(in crate::ui) fn web_search_save_in_progress(&self) -> bool {
        self.web_search_save_in_progress
    }

    pub(in crate::ui) fn local_data_reset_in_progress(&self) -> bool {
        self.local_data_reset_in_progress
    }

    pub(in crate::ui) fn replace_settings_store(
        &mut self,
        settings_store: SettingsStore,
        cx: &mut Context<Self>,
    ) {
        self.settings_store = settings_store;
        cx.notify();
    }

    pub(in crate::ui) fn replace_application_settings(
        &mut self,
        settings_store: SettingsStore,
        sync_engine: SyncEngine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = self.settings_store.settings().clone();
        let provider = self.sync_config().provider;
        self.replace_settings_store(settings_store, cx);
        self.replace_sync_engine(sync_engine);
        let settings = self.settings_store.settings().clone();

        for (picker, selected) in [
            (&self.forms.font_family_picker, &settings.font_family),
            (
                &self.forms.terminal_font_family_picker,
                &settings.terminal_font_family,
            ),
        ] {
            if picker.read(cx).selected_value().as_deref() != Some(selected.as_str()) {
                sync_font_family_picker(
                    picker,
                    &self.forms.font_family_options,
                    selected,
                    window,
                    cx,
                );
            }
        }

        if old.language != settings.language {
            self.forms.language_select.update(cx, |select, cx| {
                select.set_selected_value(&settings.language, window, cx);
            });
        }
        if old.last_tab_close_behavior != settings.last_tab_close_behavior {
            self.forms
                .last_tab_close_behavior_select
                .update(cx, |select, cx| {
                    select.set_selected_value(&settings.last_tab_close_behavior, window, cx);
                });
        }
        if old.window_close_behavior != settings.window_close_behavior {
            self.forms
                .window_close_behavior_select
                .update(cx, |select, cx| {
                    select.set_selected_value(&settings.window_close_behavior, window, cx);
                });
        }
        if old.local_vault_auto_lock_duration != settings.local_vault_auto_lock_duration {
            self.forms
                .local_vault_auto_lock_duration_select
                .update(cx, |select, cx| {
                    select.set_selected_value(&settings.local_vault_auto_lock_duration, window, cx);
                });
        }
        if old.monitor_history_duration != settings.monitor_history_duration {
            self.forms.monitor_history_select.update(cx, |select, cx| {
                select.set_selected_value(&settings.monitor_history_duration, window, cx);
            });
        }
        if old.terminal_color_scheme != settings.terminal_color_scheme {
            self.forms
                .terminal_color_scheme_select
                .update(cx, |select, cx| {
                    select.set_selected_value(&settings.terminal_color_scheme, window, cx);
                });
        }
        if old.terminal_cursor_style != settings.terminal_cursor_style {
            self.forms
                .terminal_cursor_style_select
                .update(cx, |select, cx| {
                    select.set_selected_value(&settings.terminal_cursor_style, window, cx);
                });
        }
        if old.ssh_keepalive_interval_secs != settings.ssh_keepalive_interval_secs {
            self.forms
                .ssh_keepalive_interval_select
                .update(cx, |select, cx| {
                    select.set_selected_value(&settings.ssh_keepalive_interval_secs, window, cx);
                });
        }
        if old.ssh_keepalive_max != settings.ssh_keepalive_max {
            self.forms
                .ssh_keepalive_max_select
                .update(cx, |select, cx| {
                    select.set_selected_value(&settings.ssh_keepalive_max, window, cx);
                });
        }
        if old.ssh_connect_timeout_secs != settings.ssh_connect_timeout_secs {
            self.forms
                .ssh_connect_timeout_select
                .update(cx, |select, cx| {
                    select.set_selected_value(&settings.ssh_connect_timeout_secs, window, cx);
                });
        }
        if old.ssh_keepalive_interval_secs != settings.ssh_keepalive_interval_secs
            || old.ssh_keepalive_max != settings.ssh_keepalive_max
            || old.ssh_connect_timeout_secs != settings.ssh_connect_timeout_secs
        {
            self.apply_ssh_network_timeouts();
        }
        if old.terminal_right_click_behavior != settings.terminal_right_click_behavior {
            self.forms
                .terminal_right_click_behavior_select
                .update(cx, |select, cx| {
                    select.set_selected_value(&settings.terminal_right_click_behavior, window, cx);
                });
        }
        if old.open_ssh_integration_mode != settings.open_ssh_integration_mode {
            self.forms
                .open_ssh_integration_mode_select
                .update(cx, |select, cx| {
                    select.set_selected_value(&settings.open_ssh_integration_mode, window, cx);
                });
        }
        if self.sync_config().provider != provider {
            self.forms.sync_provider_select.update(cx, |select, cx| {
                select.set_selected_value(
                    &self.sync.sync_engine.config_store.config.provider,
                    window,
                    cx,
                );
            });
        }
        if old.ai_providers != settings.ai_providers
            || old.selected_ai_provider_id != settings.selected_ai_provider_id
        {
            let ai_provider_options = ai_provider_select_options(&settings);
            let selected_ai_provider = settings
                .selected_ai_provider_id
                .as_ref()
                .filter(|selected| {
                    ai_provider_options
                        .iter()
                        .any(|option| option.value() == *selected)
                })
                .cloned()
                .or_else(|| {
                    ai_provider_options
                        .first()
                        .map(|option| option.value().clone())
                });
            self.forms.ai_provider_select.update(cx, |select, cx| {
                select.set_items(ai_provider_options, window, cx);
                if let Some(selected) = selected_ai_provider.as_ref() {
                    select.set_selected_value(selected, window, cx);
                } else {
                    select.set_selected_index(None, window, cx);
                }
            });
        }
        if old.web_search.kind != settings.web_search.kind && self.web_search_config_popup.is_none()
        {
            self.forms.web_search_kind_select.update(cx, |select, cx| {
                select.set_selected_value(&settings.web_search.kind, window, cx);
            });
        }
        if old.font_fallbacks != settings.font_fallbacks {
            set_input_value(
                &self.forms.font_fallbacks_input,
                settings.font_fallbacks.join(", "),
                window,
                cx,
            );
        }
        if old.seed_color != settings.seed_color || old.theme_id != settings.theme_id {
            let source = miaominal_settings::Theme::from_settings(&settings)
                .material
                .source;
            self.forms.seed_color_picker.update(cx, |picker, cx| {
                picker.set_value(rgb(source), window, cx);
            });
        }
        if old.ssh_bridge != settings.ssh_bridge {
            self.sync_ssh_bridge_security_level_select(window, cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn update_font_family(
        &mut self,
        value: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let trimmed = value.trim();
        let next = if trimmed.is_empty() {
            miaominal_settings::default_interface_font_family()
        } else {
            trimmed.to_string()
        };

        let changed = self.change_preference(cx, |settings| settings.font_family = next.clone());
        if changed {
            miaominal_settings::sync_component_theme(cx);
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "status.interface_font_set",
                &[("font", &next)],
            )));
            cx.notify();
        }
        changed
    }

    pub(in crate::ui) fn reset_font_family(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let default_font = miaominal_settings::default_interface_font_family();
        let changed =
            self.change_preference(cx, |settings| settings.font_family = default_font.clone());
        sync_font_family_picker(
            &self.forms.font_family_picker,
            &self.forms.font_family_options,
            &default_font,
            window,
            cx,
        );
        if changed {
            miaominal_settings::sync_component_theme(cx);
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "status.interface_font_reset",
                &[("font", &default_font)],
            )));
            cx.notify();
        }
        changed
    }

    pub(in crate::ui) fn update_terminal_font_family(
        &mut self,
        value: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let trimmed = value.trim();
        let next = if trimmed.is_empty() {
            miaominal_settings::default_font_family()
        } else {
            trimmed.to_string()
        };

        let changed =
            self.change_preference(cx, |settings| settings.terminal_font_family = next.clone());
        if changed {
            miaominal_settings::sync_component_theme(cx);
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "status.terminal_font_set",
                &[("font", &next)],
            )));
            cx.notify();
        }
        changed
    }

    pub(in crate::ui) fn reset_terminal_font_family(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let default_font = miaominal_settings::default_font_family();
        let changed = self.change_preference(cx, |settings| {
            settings.terminal_font_family = default_font.clone();
        });
        sync_font_family_picker(
            &self.forms.terminal_font_family_picker,
            &self.forms.font_family_options,
            &default_font,
            window,
            cx,
        );
        if changed {
            miaominal_settings::sync_component_theme(cx);
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "status.terminal_font_reset",
                &[("font", &default_font)],
            )));
            cx.notify();
        }
        changed
    }

    pub(in crate::ui) fn update_font_fallbacks(
        &mut self,
        value: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let fallbacks = value
            .split(',')
            .map(|fallback| fallback.trim().to_string())
            .filter(|fallback| !fallback.is_empty())
            .collect();
        let changed = self.change_preference(cx, |settings| settings.font_fallbacks = fallbacks);
        if changed {
            cx.notify();
        }
        changed
    }

    pub(in crate::ui) fn reset_font_fallbacks(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let defaults = miaominal_settings::default_font_fallbacks();
        let value = defaults.join(", ");
        let changed = self.change_preference(cx, |settings| settings.font_fallbacks = defaults);
        set_input_value(&self.forms.font_fallbacks_input, value, window, cx);
        if changed {
            cx.notify();
        }
        changed
    }

    pub(in crate::ui) fn adjust_interface_font_size(
        &mut self,
        delta: f32,
        cx: &mut Context<Self>,
    ) -> bool {
        let target = (self.settings().interface_font_size + delta).clamp(
            miaominal_settings::FONT_SIZE_MIN,
            miaominal_settings::FONT_SIZE_MAX,
        );
        if !self.change_preference(cx, |s| s.interface_font_size = target) {
            return false;
        };
        miaominal_settings::sync_component_theme(cx);
        let value = format!("{target:.1}");
        cx.emit(AppCommand::Feedback(i18n::string_args(
            "status.interface_font_size",
            &[("value", &value)],
        )));
        cx.notify();
        true
    }

    pub(in crate::ui) fn adjust_terminal_font_size(
        &mut self,
        delta: f32,
        cx: &mut Context<Self>,
    ) -> bool {
        let target = (self.settings().terminal_font_size + delta).clamp(
            miaominal_settings::FONT_SIZE_MIN,
            miaominal_settings::FONT_SIZE_MAX,
        );
        if !self.change_preference(cx, |s| s.terminal_font_size = target) {
            return false;
        };
        miaominal_settings::sync_component_theme(cx);
        let value = format!("{target:.1}");
        cx.emit(AppCommand::Feedback(i18n::string_args(
            "status.terminal_font_size",
            &[("value", &value)],
        )));
        cx.notify();
        true
    }

    pub(in crate::ui) fn adjust_line_height(&mut self, delta: f32, cx: &mut Context<Self>) -> bool {
        let target = (self.settings().line_height + delta).clamp(
            miaominal_settings::LINE_HEIGHT_MIN,
            miaominal_settings::LINE_HEIGHT_MAX,
        );
        if !self.change_preference(cx, |s| s.line_height = target) {
            return false;
        };
        miaominal_settings::sync_component_theme(cx);
        let value = format!("{target:.1}");
        cx.emit(AppCommand::Feedback(i18n::string_args(
            "status.line_height",
            &[("value", &value)],
        )));
        cx.notify();
        true
    }

    pub(in crate::ui) fn update_seed_color(
        &mut self,
        normalized: String,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.show_onboarding() {
            return self.preview_appearance(None, Some(normalized), cx);
        }
        let changed = self.change_preference(cx, |settings| {
            settings.seed_color = normalized.clone();
            settings.terminal_color_scheme = miaominal_settings::TerminalColorScheme::ThemeDefault;
        });
        if changed {
            miaominal_settings::sync_component_theme(cx);
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "status.theme_seed",
                &[("value", &normalized)],
            )));
            cx.notify();
        }
        changed
    }

    pub(in crate::ui) fn reset_seed_color(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let default_seed = crate::ui::theme::DEFAULT_SEED_COLOR.to_string();
        let changed = self.change_preference(cx, |settings| {
            settings.seed_color = default_seed.clone();
            settings.terminal_color_scheme = miaominal_settings::TerminalColorScheme::ThemeDefault;
        });
        let default_color =
            miaominal_settings::Theme::from_settings(self.settings_store.settings())
                .material
                .source;
        self.forms.seed_color_picker.update(cx, |picker, cx| {
            picker.set_value(rgb(default_color), window, cx);
        });
        self.forms
            .terminal_color_scheme_select
            .update(cx, |select, cx| {
                select.set_selected_value(
                    &miaominal_settings::TerminalColorScheme::ThemeDefault,
                    window,
                    cx,
                );
            });
        if changed {
            miaominal_settings::sync_component_theme(cx);
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "status.theme_seed_reset",
                &[("value", &default_seed)],
            )));
            cx.notify();
        }
        changed
    }

    pub(in crate::ui) fn set_theme(&mut self, theme_id: ThemeId, cx: &mut Context<Self>) {
        if self.show_onboarding() {
            self.preview_appearance(Some(theme_id), None, cx);
            return;
        }
        if self.change_preference(cx, |settings| {
            settings.theme_id = theme_id;
            settings.terminal_color_scheme = miaominal_settings::TerminalColorScheme::ThemeDefault;
        }) {
            miaominal_settings::sync_component_theme(cx);
            let theme = theme_id_label(theme_id);
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "status.theme_changed",
                &[("theme", &theme)],
            )));
            cx.notify();
        }
    }

    pub(in crate::ui) fn set_terminal_color_scheme(
        &mut self,
        scheme: miaominal_settings::TerminalColorScheme,
        cx: &mut Context<Self>,
    ) {
        if self.change_preference(cx, |settings| {
            settings.terminal_color_scheme = scheme;
            if let Some(theme_id) = scheme.preset_theme_id() {
                settings.theme_id = theme_id;
            }
        }) {
            miaominal_settings::sync_component_theme(cx);
            cx.notify();
        }
    }

    pub(in crate::ui) fn set_terminal_cursor_style(
        &mut self,
        style: miaominal_settings::TerminalCursorStyle,
        cx: &mut Context<Self>,
    ) {
        if self.change_preference(cx, |settings| settings.terminal_cursor_style = style) {
            cx.notify();
        }
    }

    pub(super) fn apply_ssh_network_timeouts(&self) {
        let settings = self.settings();
        miaominal_ssh::set_ssh_network_timeouts(
            settings.ssh_keepalive_interval_secs,
            settings.ssh_keepalive_max,
            settings.ssh_connect_timeout_secs,
        );
    }

    pub(in crate::ui) fn set_ssh_keepalive_interval_secs(
        &mut self,
        secs: u64,
        cx: &mut Context<Self>,
    ) {
        let clamped = secs.min(miaominal_settings::SSH_KEEPALIVE_INTERVAL_SECS_MAX);
        if self.change_preference(cx, |settings| {
            settings.ssh_keepalive_interval_secs = clamped
        }) {
            self.apply_ssh_network_timeouts();
            cx.notify();
        }
    }

    pub(in crate::ui) fn set_ssh_keepalive_max(&mut self, max: u32, cx: &mut Context<Self>) {
        let clamped = max.clamp(
            miaominal_settings::SSH_KEEPALIVE_MAX_MIN,
            miaominal_settings::SSH_KEEPALIVE_MAX_MAX,
        );
        if self.change_preference(cx, |settings| settings.ssh_keepalive_max = clamped) {
            self.apply_ssh_network_timeouts();
            cx.notify();
        }
    }

    pub(in crate::ui) fn set_ssh_connect_timeout_secs(
        &mut self,
        secs: u64,
        cx: &mut Context<Self>,
    ) {
        let clamped = secs.clamp(
            miaominal_settings::SSH_CONNECT_TIMEOUT_SECS_MIN,
            miaominal_settings::SSH_CONNECT_TIMEOUT_SECS_MAX,
        );
        if self.change_preference(cx, |settings| settings.ssh_connect_timeout_secs = clamped) {
            self.apply_ssh_network_timeouts();
            cx.notify();
        }
    }
}

fn terminal_color_scheme_label(scheme: miaominal_settings::TerminalColorScheme) -> String {
    match scheme {
        miaominal_settings::TerminalColorScheme::ThemeDefault => {
            i18n::string("settings.appearance.terminal_color_schemes.theme_default")
        }
        miaominal_settings::TerminalColorScheme::Dracula => "Dracula".to_string(),
        miaominal_settings::TerminalColorScheme::Nord => "Nord".to_string(),
        miaominal_settings::TerminalColorScheme::CatppuccinMocha => "Catppuccin Mocha".to_string(),
        miaominal_settings::TerminalColorScheme::CatppuccinLatte => "Catppuccin Latte".to_string(),
        miaominal_settings::TerminalColorScheme::SolarizedDark => "Solarized Dark".to_string(),
        miaominal_settings::TerminalColorScheme::SolarizedLight => "Solarized Light".to_string(),
        miaominal_settings::TerminalColorScheme::TokyoNight => "Tokyo Night".to_string(),
        miaominal_settings::TerminalColorScheme::OneDark => "One Dark".to_string(),
    }
}

pub(super) fn language_select_options() -> Vec<SelectOption<AppLanguage>> {
    AppLanguage::supported_languages()
        .into_iter()
        .map(|language| SelectOption::new(language, language.native_name()))
        .collect()
}

pub(super) fn last_tab_close_behavior_select_options() -> Vec<SelectOption<LastTabCloseBehavior>> {
    LastTabCloseBehavior::all()
        .iter()
        .copied()
        .map(|behavior| SelectOption::new(behavior, last_tab_close_behavior_label(behavior)))
        .collect()
}

pub(super) fn window_close_behavior_select_options() -> Vec<SelectOption<WindowCloseBehavior>> {
    WindowCloseBehavior::all()
        .iter()
        .copied()
        .map(|behavior| SelectOption::new(behavior, window_close_behavior_label(behavior)))
        .collect()
}

pub(super) fn local_vault_auto_lock_duration_select_options()
-> Vec<SelectOption<LocalVaultAutoLockDuration>> {
    LocalVaultAutoLockDuration::all()
        .iter()
        .copied()
        .map(|duration| SelectOption::new(duration, local_vault_auto_lock_duration_label(duration)))
        .collect()
}

pub(super) fn monitor_history_select_options() -> Vec<SelectOption<MonitorHistoryDuration>> {
    MonitorHistoryDuration::all()
        .iter()
        .copied()
        .map(|duration| SelectOption::new(duration, monitor_history_duration_label(duration)))
        .collect()
}

pub(super) fn profile_import_source_select_options() -> Vec<SelectOption<ImportSourceKind>> {
    [
        ImportSourceKind::OpenSshConfig,
        ImportSourceKind::PuttyRegistry,
        ImportSourceKind::SecureCrtXml,
        ImportSourceKind::FinalShellJson,
    ]
    .into_iter()
    .map(|source| SelectOption::new(source, localized_profile_import_source_label(source)))
    .collect()
}

pub(super) fn terminal_right_click_behavior_select_options()
-> Vec<SelectOption<TerminalRightClickBehavior>> {
    vec![
        SelectOption::new(
            TerminalRightClickBehavior::ContextMenu,
            i18n::string("settings.key_bindings.context_menu_option"),
        ),
        SelectOption::new(
            TerminalRightClickBehavior::CopySelectionOrPaste,
            i18n::string("settings.key_bindings.copy_paste_option"),
        ),
    ]
}

pub(super) fn terminal_color_scheme_select_options()
-> Vec<SelectOption<miaominal_settings::TerminalColorScheme>> {
    miaominal_settings::TerminalColorScheme::ALL
        .iter()
        .copied()
        .map(|scheme| SelectOption::new(scheme, terminal_color_scheme_label(scheme)))
        .collect()
}

fn terminal_cursor_style_label(style: miaominal_settings::TerminalCursorStyle) -> String {
    match style {
        miaominal_settings::TerminalCursorStyle::Block => {
            i18n::string("settings.appearance.terminal_cursor_styles.block")
        }
        miaominal_settings::TerminalCursorStyle::Beam => {
            i18n::string("settings.appearance.terminal_cursor_styles.beam")
        }
        miaominal_settings::TerminalCursorStyle::Underline => {
            i18n::string("settings.appearance.terminal_cursor_styles.underline")
        }
    }
}

pub(super) fn terminal_cursor_style_select_options()
-> Vec<SelectOption<miaominal_settings::TerminalCursorStyle>> {
    miaominal_settings::TerminalCursorStyle::ALL
        .iter()
        .copied()
        .map(|style| SelectOption::new(style, terminal_cursor_style_label(style)))
        .collect()
}

pub(super) fn ssh_keepalive_interval_select_options() -> Vec<SelectOption<u64>> {
    [0u64, 15, 30, 60, 120, 300]
        .into_iter()
        .map(|secs| {
            let label = if secs == 0 {
                i18n::string("settings.connections.ssh_keepalive_disabled")
            } else {
                i18n::string_args(
                    "settings.connections.seconds_option",
                    &[("seconds", &secs.to_string())],
                )
            };
            SelectOption::new(secs, label)
        })
        .collect()
}

pub(super) fn ssh_keepalive_max_select_options() -> Vec<SelectOption<u32>> {
    [1u32, 3, 5, 10]
        .into_iter()
        .map(|count| SelectOption::new(count, count.to_string()))
        .collect()
}

pub(super) fn ssh_connect_timeout_select_options() -> Vec<SelectOption<u64>> {
    [5u64, 10, 15, 30, 60]
        .into_iter()
        .map(|secs| {
            SelectOption::new(
                secs,
                i18n::string_args(
                    "settings.connections.seconds_option",
                    &[("seconds", &secs.to_string())],
                ),
            )
        })
        .collect()
}

impl SettingsController {
    pub(in crate::ui) fn set_language(&mut self, language: AppLanguage, cx: &mut Context<Self>) {
        if self.change_preference(cx, |settings| settings.language = language) {
            i18n::set_language(language);
            crate::ui::sync_system_tray(cx);
            cx.emit(AppCommand::LocaleRefresh);
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "status.language_changed",
                &[("language", language.native_name())],
            )));
            cx.notify();
        }
    }

    fn on_web_search_kind_changed(&mut self, kind: WebSearchProviderKind, cx: &mut Context<Self>) {
        if let Some(window_handle) = cx.active_window()
            && let Err(error) = window_handle.update(cx, |_, window, cx| {
                set_input_value(&self.forms.web_search_api_key_input, "", window, cx);
                set_input_placeholder(
                    &self.forms.web_search_endpoint_input,
                    web_search_endpoint_placeholder(kind),
                    window,
                    cx,
                );
                let api_key_placeholder = if self.settings_store.settings().web_search.has_api_key {
                    i18n::string("placeholders.saved.keep_existing")
                } else {
                    i18n::string("settings.web_search.placeholders.api_key")
                };
                set_input_placeholder(
                    &self.forms.web_search_api_key_input,
                    api_key_placeholder,
                    window,
                    cx,
                );
            })
        {
            log::debug!("failed to update web search form after provider change: {error:?}");
        }
        self.secret_visibility
            .set_visible(SecretRevealTarget::WebSearchApiKey, false);
        cx.emit(AppCommand::Feedback(i18n::string_args(
            "settings.web_search.status.kind_selected",
            &[(
                "kind",
                &i18n::string(web_search_provider_kind_label_key(kind)),
            )],
        )));
        cx.notify();
    }

    pub(in crate::ui) fn adjust_recent_connections_count(
        &mut self,
        delta: i16,
        cx: &mut Context<Self>,
    ) {
        let current = self.settings_store.settings().recent_connections_count as i16;
        let next = (current + delta).clamp(
            miaominal_settings::RECENT_CONNECTIONS_COUNT_MIN as i16,
            miaominal_settings::RECENT_CONNECTIONS_COUNT_MAX as i16,
        ) as u8;
        if self.change_preference(cx, |settings| settings.recent_connections_count = next) {
            let message = if next == 0 {
                i18n::string("status.recent_connections_hidden")
            } else {
                let count = next.to_string();
                i18n::string_args("status.recent_connections_show_count", &[("count", &count)])
            };
            cx.emit(AppCommand::Feedback(message));
            cx.notify();
        }
    }

    pub(in crate::ui) fn set_auto_collect_session_monitoring(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = self.change_preference(cx, |settings| {
            settings.auto_collect_session_monitoring = enabled
        });
        if changed {
            let message = if enabled {
                i18n::string("status.auto_collect_session_monitoring_enabled")
            } else {
                i18n::string("status.auto_collect_session_monitoring_disabled")
            };
            cx.emit(AppCommand::Feedback(message));
            cx.notify();
        }
        changed
    }

    pub(in crate::ui) fn recording_binding(&self) -> Option<KeyBindingSlot> {
        self.recording_binding
    }

    pub(in crate::ui) fn pending_preview(&self) -> Option<&str> {
        self.pending_preview.as_deref()
    }

    pub(in crate::ui) fn pending_binding(&self) -> Option<&KeyBinding> {
        self.pending_binding.as_ref()
    }

    pub(in crate::ui) fn begin_recording_key_binding(
        &mut self,
        slot: KeyBindingSlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recording_binding = Some(slot);
        self.pending_preview = None;
        self.pending_binding = None;
        self.forms.key_capture_focus.focus(window, cx);
        cx.notify();
    }

    pub(in crate::ui) fn commit_recorded_key_binding(
        &mut self,
        binding: KeyBinding,
        cx: &mut Context<Self>,
    ) {
        self.pending_preview = None;
        self.pending_binding = None;
        let Some(slot) = self.recording_binding.take() else {
            return;
        };
        let changed = self.change_preference(cx, |settings| match slot {
            KeyBindingSlot::NextTab => settings.key_bindings.next_tab = binding.clone(),
            KeyBindingSlot::CloseTab => settings.key_bindings.close_tab = binding.clone(),
            KeyBindingSlot::ReopenTab => settings.key_bindings.reopen_tab = binding.clone(),
            KeyBindingSlot::OpenSettings => settings.key_bindings.open_settings = binding.clone(),
            KeyBindingSlot::Copy => settings.key_bindings.copy = binding.clone(),
            KeyBindingSlot::Paste => settings.key_bindings.paste = binding.clone(),
            KeyBindingSlot::Search => settings.key_bindings.search = binding.clone(),
            KeyBindingSlot::SplitRight => settings.key_bindings.split_right = binding.clone(),
            KeyBindingSlot::SplitDown => settings.key_bindings.split_down = binding.clone(),
            KeyBindingSlot::ClosePane => settings.key_bindings.close_pane = binding.clone(),
            KeyBindingSlot::PrevCommand => settings.key_bindings.prev_command = binding.clone(),
            KeyBindingSlot::NextCommand => settings.key_bindings.next_command = binding.clone(),
        });
        if changed {
            let name = slot.label();
            let binding = binding.display();
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "status.key_binding_updated",
                &[("name", &name), ("binding", &binding)],
            )));
        }
        cx.notify();
    }

    pub(in crate::ui) fn cancel_recording_key_binding(&mut self, cx: &mut Context<Self>) {
        self.pending_preview = None;
        self.pending_binding = None;
        if self.recording_binding.take().is_some() {
            cx.notify();
        }
    }

    pub(in crate::ui) fn accept_pending_key_binding(&mut self, cx: &mut Context<Self>) {
        let Some(binding) = self.pending_binding.take() else {
            return;
        };
        self.commit_recorded_key_binding(binding, cx);
    }

    pub(in crate::ui) fn update_key_preview(
        &mut self,
        preview: String,
        binding: Option<KeyBinding>,
        cx: &mut Context<Self>,
    ) {
        self.pending_preview = Some(preview);
        self.pending_binding = binding;
        cx.notify();
    }

    pub(in crate::ui) fn reset_key_binding(
        &mut self,
        slot: KeyBindingSlot,
        cx: &mut Context<Self>,
    ) {
        let defaults = TerminalKeyBindings::default();
        let default_binding = match slot {
            KeyBindingSlot::NextTab => defaults.next_tab,
            KeyBindingSlot::CloseTab => defaults.close_tab,
            KeyBindingSlot::ReopenTab => defaults.reopen_tab,
            KeyBindingSlot::OpenSettings => defaults.open_settings,
            KeyBindingSlot::Copy => defaults.copy,
            KeyBindingSlot::Paste => defaults.paste,
            KeyBindingSlot::Search => defaults.search,
            KeyBindingSlot::SplitRight => defaults.split_right,
            KeyBindingSlot::SplitDown => defaults.split_down,
            KeyBindingSlot::ClosePane => defaults.close_pane,
            KeyBindingSlot::PrevCommand => defaults.prev_command,
            KeyBindingSlot::NextCommand => defaults.next_command,
        };
        let changed = self.change_preference(cx, |settings| match slot {
            KeyBindingSlot::NextTab => settings.key_bindings.next_tab = default_binding.clone(),
            KeyBindingSlot::CloseTab => settings.key_bindings.close_tab = default_binding.clone(),
            KeyBindingSlot::ReopenTab => settings.key_bindings.reopen_tab = default_binding.clone(),
            KeyBindingSlot::OpenSettings => {
                settings.key_bindings.open_settings = default_binding.clone()
            }
            KeyBindingSlot::Copy => settings.key_bindings.copy = default_binding.clone(),
            KeyBindingSlot::Paste => settings.key_bindings.paste = default_binding.clone(),
            KeyBindingSlot::Search => settings.key_bindings.search = default_binding.clone(),
            KeyBindingSlot::SplitRight => {
                settings.key_bindings.split_right = default_binding.clone()
            }
            KeyBindingSlot::SplitDown => settings.key_bindings.split_down = default_binding.clone(),
            KeyBindingSlot::ClosePane => settings.key_bindings.close_pane = default_binding.clone(),
            KeyBindingSlot::PrevCommand => {
                settings.key_bindings.prev_command = default_binding.clone()
            }
            KeyBindingSlot::NextCommand => {
                settings.key_bindings.next_command = default_binding.clone()
            }
        });
        if changed {
            let name = slot.label();
            let binding = default_binding.display();
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "status.key_binding_reset",
                &[("name", &name), ("binding", &binding)],
            )));
        }
        cx.notify();
    }

    pub(in crate::ui) fn set_terminal_shift_right_click_context_menu(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = self.change_preference(cx, |settings| {
            settings.terminal_shift_right_click_context_menu = enabled
        });
        if changed {
            let message = if enabled {
                i18n::string("status.shift_right_click_enabled")
            } else {
                i18n::string("status.shift_right_click_disabled")
            };
            cx.emit(AppCommand::Feedback(message));
            cx.notify();
        }
    }

    pub(in crate::ui) fn set_terminal_free_type_mode(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let changed =
            self.change_preference(cx, |settings| settings.terminal_free_type_mode = enabled);
        if changed {
            let message = if enabled {
                i18n::string("status.free_type_mode_enabled")
            } else {
                i18n::string("status.free_type_mode_disabled")
            };
            cx.emit(AppCommand::Feedback(message));
            cx.notify();
        }
    }

    pub(in crate::ui) fn persist_sftp_browser_hidden_columns(
        &mut self,
        side: SftpBrowserSide,
        hidden_columns: Vec<usize>,
        cx: &mut Context<Self>,
    ) {
        let changed = match side {
            SftpBrowserSide::Local => self.change_preference(cx, |settings| {
                settings.local_sftp_hidden_columns = hidden_columns
            }),
            SftpBrowserSide::Remote => self.change_preference(cx, |settings| {
                settings.remote_sftp_hidden_columns = hidden_columns
            }),
        };

        if changed {
            cx.notify();
        }
    }

    pub(in crate::ui) fn update_credentials(
        &mut self,
        secrets: SecretStore,
        local_vault_status: LocalVaultStatus,
        cx: &mut Context<Self>,
    ) {
        self.secrets = secrets;
        self.ssh_bridge_service
            .replace_secrets(self.secrets.clone());
        self.local_vault_status = local_vault_status;
        cx.notify();
    }
}

impl EventEmitter<AppCommand> for SettingsController {}

#[cfg(test)]
mod tests {
    use super::*;
    use miaominal_core::profile::SessionProfile;
    use miaominal_settings::{AiProviderConfig, SshBridgeConfig};
    use miaominal_ssh::SshBridgeEndpoint;
    use miaominal_storage::{BridgeAuditLog, BridgeSecuritySettingsStore, KnownHostsStore};
    use tokio::runtime::Runtime;

    #[test]
    fn system_auth_results_keep_cancelled_and_unavailable_semantics() {
        use crate::ui::bridge_security_platform::SystemAuthVerification;

        assert_eq!(
            bridge_system_auth_decision(SystemAuthVerification::Verified),
            BridgeAuthorizationDecision::SystemAuthVerified
        );
        assert_eq!(
            bridge_system_auth_decision(SystemAuthVerification::Canceled),
            BridgeAuthorizationDecision::SystemAuthCancelled
        );
        assert_eq!(
            bridge_system_auth_decision(SystemAuthVerification::Unavailable),
            BridgeAuthorizationDecision::SystemAuthUnavailable
        );
        for outcome in [
            SystemAuthVerification::Busy,
            SystemAuthVerification::RetriesExhausted,
            SystemAuthVerification::Failed,
        ] {
            assert_eq!(
                bridge_system_auth_decision(outcome),
                BridgeAuthorizationDecision::SystemAuthFailed
            );
        }
    }

    #[test]
    fn ssh_bridge_auth_guard_blocks_double_clicks_and_overlapping_prompts() {
        let mut in_flight = HashSet::new();
        assert!(begin_ssh_bridge_auth(&mut in_flight, "req-1"));
        assert!(!begin_ssh_bridge_auth(&mut in_flight, "req-1"));
        assert!(!begin_ssh_bridge_auth(&mut in_flight, "req-2"));

        assert!(in_flight.remove("req-1"));
        assert!(begin_ssh_bridge_auth(&mut in_flight, "req-2"));
    }

    #[test]
    fn portable_onboarding_inserts_security_before_import() {
        assert_eq!(
            OnboardingStep::steps(false),
            &[
                OnboardingStep::Welcome,
                OnboardingStep::Preferences,
                OnboardingStep::Import,
                OnboardingStep::Finish,
            ]
        );
        assert_eq!(
            OnboardingStep::steps(true),
            &[
                OnboardingStep::Welcome,
                OnboardingStep::Preferences,
                OnboardingStep::Security,
                OnboardingStep::Import,
                OnboardingStep::Finish,
            ]
        );
        assert_eq!(
            OnboardingStep::Preferences.next(false),
            Some(OnboardingStep::Import)
        );
        assert_eq!(
            OnboardingStep::Preferences.next(true),
            Some(OnboardingStep::Security)
        );
        assert_eq!(OnboardingStep::Welcome.previous(false), None);
        assert_eq!(
            OnboardingStep::Import.previous(false),
            Some(OnboardingStep::Preferences)
        );
        assert_eq!(
            OnboardingStep::Import.previous(true),
            Some(OnboardingStep::Security)
        );
    }

    #[test]
    fn portable_onboarding_blocks_steps_after_security_until_vault_is_unlocked() {
        for status in [LocalVaultStatus::Disabled, LocalVaultStatus::Locked] {
            assert!(onboarding_step_is_allowed(
                true,
                status,
                OnboardingStep::Security
            ));
            assert!(!onboarding_step_is_allowed(
                true,
                status,
                OnboardingStep::Import
            ));
            assert!(!onboarding_step_is_allowed(
                true,
                status,
                OnboardingStep::Finish
            ));
        }

        assert!(onboarding_step_is_allowed(
            true,
            LocalVaultStatus::Unlocked,
            OnboardingStep::Finish
        ));
        assert!(onboarding_step_is_allowed(
            false,
            LocalVaultStatus::Disabled,
            OnboardingStep::Finish
        ));
        assert!(!onboarding_step_is_allowed(
            false,
            LocalVaultStatus::Unlocked,
            OnboardingStep::Security
        ));
    }

    #[test]
    fn bridge_lifecycle_follows_open_ssh_integration_mode() {
        assert_eq!(
            ssh_bridge_lifecycle_action(OpenSshIntegrationMode::Bridge),
            SshBridgeLifecycleAction::Enable
        );
        for mode in [
            OpenSshIntegrationMode::Disabled,
            OpenSshIntegrationMode::Direct,
        ] {
            assert_eq!(
                ssh_bridge_lifecycle_action(mode),
                SshBridgeLifecycleAction::Disable
            );
        }
    }

    #[test]
    fn failed_mode_persistence_rolls_back_projection_and_in_memory_settings() {
        let runtime = Runtime::new().unwrap();
        let root = tempfile::tempdir().unwrap();
        let ssh = tempfile::tempdir().unwrap();
        let settings_directory = tempfile::tempdir().unwrap();
        let endpoint = SshBridgeEndpoint::derive(root.path()).unwrap();
        let instance_id = SshBridgeEndpoint::instance_id(root.path()).unwrap();
        let bridge = SshBridgeService::new_with_stores(
            runtime.handle().clone(),
            endpoint,
            instance_id.clone(),
            ssh.path()
                .join("miaominal")
                .join(&instance_id)
                .join("bridge_known_hosts"),
            SshBridgeConfig::default(),
            SecretStore::new_locked_vault(),
            KnownHostsStore::with_path(root.path().join("upstream_known_hosts")),
            BridgeSecuritySettingsStore::open(&root.path().join("settings.toml"))
                .map_err(|error| format!("{error:#}")),
            BridgeAuditLog::open(&root.path().join("ssh_bridge_audit.log"))
                .map_err(|error| format!("{error:#}")),
        );
        let integration =
            OpenSshIntegrationService::new(bridge, ssh.path().to_path_buf(), instance_id);
        let mut profile = SessionProfile::blank("production", 1);
        profile.name = "Production".into();
        profile.host = "example.com".into();
        profile.username = "akko".into();
        integration
            .sync(OpenSshIntegrationMode::Disabled, vec![profile], vec![])
            .unwrap();

        let settings_path = settings_directory.path().join("settings.toml");
        let mut settings_store = SettingsStore::load_with_path(settings_path.clone()).unwrap();
        std::fs::create_dir(&settings_path).unwrap();
        let error = apply_open_ssh_integration_mode_change(
            &mut settings_store,
            &integration,
            OpenSshIntegrationMode::Bridge,
        )
        .expect_err("a settings path occupied by a directory must fail persistence");

        assert!(error.to_string().contains("restored Disabled"));
        assert_eq!(
            settings_store.settings().open_ssh_integration_mode,
            OpenSshIntegrationMode::Disabled
        );
        assert_eq!(integration.mode(), OpenSshIntegrationMode::Disabled);
        assert!(!integration.config_path().exists());
        assert!(!ssh.path().join("config").exists());
    }

    #[test]
    fn failed_bridge_disable_persistence_restores_running_host_key_sidecar() {
        let runtime = Runtime::new().unwrap();
        let root = tempfile::tempdir().unwrap();
        let ssh = tempfile::tempdir().unwrap();
        let settings_directory = tempfile::tempdir().unwrap();
        let endpoint = SshBridgeEndpoint::derive(root.path()).unwrap();
        let instance_id = SshBridgeEndpoint::instance_id(root.path()).unwrap();
        let known_hosts_path = ssh
            .path()
            .join("miaominal")
            .join(&instance_id)
            .join("bridge_known_hosts");
        let bridge = SshBridgeService::new_with_stores(
            runtime.handle().clone(),
            endpoint,
            instance_id.clone(),
            known_hosts_path.clone(),
            SshBridgeConfig::default(),
            SecretStore::new_locked_vault(),
            KnownHostsStore::with_path(root.path().join("upstream_known_hosts")),
            BridgeSecuritySettingsStore::open(&root.path().join("settings.toml"))
                .map_err(|error| format!("{error:#}")),
            BridgeAuditLog::open(&root.path().join("ssh_bridge_audit.log"))
                .map_err(|error| format!("{error:#}")),
        );
        let integration =
            OpenSshIntegrationService::new(bridge.clone(), ssh.path().to_path_buf(), instance_id);
        let mut profile = SessionProfile::blank("production", 1);
        profile.name = "Production".into();
        profile.host = "example.com".into();
        profile.username = "akko".into();
        runtime.block_on(bridge.enable()).unwrap();
        integration
            .sync(OpenSshIntegrationMode::Bridge, vec![profile], vec![])
            .unwrap();
        let original_sidecar = std::fs::read(&known_hosts_path).unwrap();

        let settings_path = settings_directory.path().join("settings.toml");
        let mut settings_store = SettingsStore::load_with_path(settings_path.clone()).unwrap();
        let mut bridge_settings = settings_store.settings().clone();
        bridge_settings.open_ssh_integration_mode = OpenSshIntegrationMode::Bridge;
        settings_store.replace(bridge_settings).unwrap();
        std::fs::remove_file(&settings_path).unwrap();
        std::fs::create_dir(&settings_path).unwrap();

        let error = apply_open_ssh_integration_mode_change(
            &mut settings_store,
            &integration,
            OpenSshIntegrationMode::Disabled,
        )
        .expect_err("a settings path occupied by a directory must fail persistence");

        assert!(error.to_string().contains("restored Bridge"));
        assert_eq!(
            settings_store.settings().open_ssh_integration_mode,
            OpenSshIntegrationMode::Bridge
        );
        assert_eq!(integration.mode(), OpenSshIntegrationMode::Bridge);
        assert_eq!(std::fs::read(&known_hosts_path).unwrap(), original_sidecar);
        runtime.block_on(bridge.disable());
    }

    /// A WebDAV service with no ETag anywhere is exactly what the `missing`
    /// mode of `tools/dav_etag_mock.py` produces: the probe creates its file,
    /// then fails reading it back because no strong validator came back.
    ///
    /// Uses the `read-resource` step and `EtagKind::Missing` seen in the field
    /// trace, and covers the three inputs that matter: a toggle without consent
    /// must ask, a still-running probe must wait, and a recorded consent is the
    /// only thing that enables without asking.
    #[test]
    fn missing_etag_probe_asks_for_consent() {
        use miaominal_services::AutoSyncPhase;
        use miaominal_sync::capability::{CapabilityReport, CapabilityState, EtagKind};

        let report = CapabilityReport {
            state: CapabilityState::Unsupported,
            reason: Some(CapabilityReason::VersionUnavailable),
            step: "read-resource".into(),
            http_status: Some(200),
            etag_kind: EtagKind::Missing,
            checked_at: 0,
            cleanup_file: None,
        };

        // A toggle without consent, at either phase, must ask the user.
        assert_eq!(
            auto_sync_enable_decision(AutoSyncPhase::Disabled, false, &report),
            Some(AutoSyncEnableDecision::AskForConsent),
            "a toggle without consent must ask the user"
        );
        assert_eq!(
            auto_sync_enable_decision(AutoSyncPhase::Watching, false, &report),
            Some(AutoSyncEnableDecision::AskForConsent),
            "the phase must not let an unconsented enable slip through"
        );
        // Still probing: the dialog must wait for the real result.
        assert_eq!(
            auto_sync_enable_decision(AutoSyncPhase::CheckingCapability, false, &report),
            None
        );
        // Only a recorded consent enables without asking.
        assert_eq!(
            auto_sync_enable_decision(AutoSyncPhase::Disabled, true, &report),
            Some(AutoSyncEnableDecision::EnableWithConsent)
        );
    }

    /// A passing probe must not become a standing risk acceptance. The strict
    /// request already enabled automatic sync, so the UI stops waiting without
    /// re-requesting; otherwise it would persist consent for a server that never
    /// needed it and that the user was never asked about.
    #[test]
    fn supported_probe_never_grants_consent() {
        use miaominal_services::AutoSyncPhase;
        use miaominal_sync::capability::{CapabilityReport, CapabilityState};

        let supported = CapabilityReport::supported();
        assert_eq!(supported.state, CapabilityState::Supported);

        assert_eq!(
            auto_sync_enable_decision(AutoSyncPhase::Watching, false, &supported),
            Some(AutoSyncEnableDecision::AlreadyEnabled),
            "a successful check must resolve without re-requesting"
        );
        // Even if a consent somehow already exists, a passing probe still does
        // not re-request: there is nothing to fall back from.
        assert_eq!(
            auto_sync_enable_decision(AutoSyncPhase::Watching, true, &supported),
            Some(AutoSyncEnableDecision::AlreadyEnabled)
        );
    }

    /// A service that rejects conditional writes (`create-existing` is the step
    /// the ETag mock reports) is the other shape of the same fallback case.
    #[test]
    fn conditional_write_failure_asks_for_consent() {
        use miaominal_services::AutoSyncPhase;
        use miaominal_sync::capability::{CapabilityReport, CapabilityState, EtagKind};

        let report = CapabilityReport {
            state: CapabilityState::Unsupported,
            reason: Some(CapabilityReason::ConditionalWrite),
            step: "create-existing".into(),
            http_status: Some(200),
            etag_kind: EtagKind::Strong,
            checked_at: 0,
            cleanup_file: None,
        };
        assert_eq!(
            auto_sync_enable_decision(AutoSyncPhase::Disabled, false, &report),
            Some(AutoSyncEnableDecision::AskForConsent)
        );
    }

    /// A failure that is not about write preconditions keeps the existing
    /// notification and never offers the unsafe-write fallback.
    #[test]
    fn non_precondition_failures_never_offer_the_fallback() {
        use miaominal_services::AutoSyncPhase;
        use miaominal_sync::capability::{CapabilityReport, CapabilityState, EtagKind};

        for reason in [
            CapabilityReason::Network,
            CapabilityReason::Authentication,
            CapabilityReason::Permission,
            CapabilityReason::Redirect,
            CapabilityReason::Cleanup,
            CapabilityReason::Configuration,
            CapabilityReason::Cancelled,
        ] {
            let report = CapabilityReport {
                state: CapabilityState::Incomplete,
                reason: Some(reason),
                step: "probe".into(),
                http_status: Some(403),
                etag_kind: EtagKind::Missing,
                checked_at: 0,
                cleanup_file: None,
            };
            assert_eq!(
                auto_sync_enable_decision(AutoSyncPhase::Disabled, false, &report),
                Some(AutoSyncEnableDecision::ReportFailure),
                "{reason:?} must not offer the fallback"
            );
        }
    }

    #[test]
    fn provider_selection_preserves_each_provider_reasoning_effort() {
        let mut openai = AiProviderConfig::new(AiProviderKind::OpenAi);
        openai.id = "openai".to_string();
        let mut anthropic = AiProviderConfig::new(AiProviderKind::Anthropic);
        anthropic.id = "anthropic".to_string();
        let mut settings = AppSettings {
            ai_providers: vec![openai, anthropic],
            ..AppSettings::default()
        };

        assert!(select_ai_provider_setting(&mut settings, "openai"));
        assert!(set_ai_provider_reasoning_effort_setting(
            &mut settings,
            "openai",
            AiReasoningEffort::Low
        ));
        assert!(select_ai_provider_setting(&mut settings, "anthropic"));
        assert!(set_ai_provider_reasoning_effort_setting(
            &mut settings,
            "anthropic",
            AiReasoningEffort::High
        ));
        assert!(select_ai_provider_setting(&mut settings, "openai"));

        assert_eq!(settings.selected_ai_provider_id.as_deref(), Some("openai"));
        assert_eq!(
            settings.ai_providers[0].reasoning_effort,
            AiReasoningEffort::Low
        );
        assert_eq!(
            settings.ai_providers[1].reasoning_effort,
            AiReasoningEffort::High
        );
    }
}

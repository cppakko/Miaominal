#[cfg(feature = "desktop")]
#[path = "services/agent_service.rs"]
mod agent_service;
#[cfg(feature = "desktop")]
#[path = "services/app_services.rs"]
mod app_services;
#[cfg(feature = "embedded-rdp")]
#[path = "services/embedded_rdp.rs"]
pub mod embedded_rdp;
#[cfg(feature = "embedded-vnc")]
#[path = "services/embedded_vnc.rs"]
pub mod embedded_vnc;
#[cfg(feature = "embedded-vnc")]
#[path = "services/vnc_service.rs"]
mod vnc_service;
#[cfg(feature = "embedded-vnc")]
pub use vnc_service::VncService;
#[cfg(feature = "desktop")]
#[path = "services/rdp_service.rs"]
mod rdp_service;
#[cfg(feature = "desktop")]
pub use miaominal_rdp::{
    RdpClientInfo, detect_clients as detect_rdp_clients, resolve_client as resolve_rdp_client,
};
#[cfg(feature = "desktop")]
pub use rdp_service::{
    RdpConnectionMode, RdpLaunchOptions, RdpRuntimeState, RdpService, RdpSessionSnapshot,
    RdpSnapshot,
};
#[cfg(feature = "desktop")]
#[path = "services/auto_sync.rs"]
mod auto_sync;
#[cfg(feature = "desktop")]
#[path = "services/chat_service.rs"]
mod chat_service;
#[path = "services/keychain_service.rs"]
mod keychain_service;
#[cfg(feature = "desktop")]
#[path = "services/openssh_integration_service.rs"]
mod openssh_integration_service;
#[path = "services/port_forward_manager.rs"]
mod port_forward_manager;
#[path = "services/profile_service.rs"]
mod profile_service;
#[path = "services/proxy_service.rs"]
mod proxy_service;
#[cfg(feature = "desktop")]
#[path = "services/settings_service.rs"]
mod settings_service;
#[path = "services/sftp_service.rs"]
mod sftp_service;
#[cfg(feature = "desktop")]
#[path = "services/ssh_bridge_service.rs"]
mod ssh_bridge_service;
#[cfg(any(feature = "desktop", feature = "mobile"))]
#[path = "services/sync_executor.rs"]
mod sync_executor;
#[cfg(any(feature = "desktop", feature = "mobile"))]
#[path = "services/sync_service.rs"]
mod sync_service;
#[path = "services/telnet_session.rs"]
mod telnet_session;
#[path = "services/terminal_service.rs"]
mod terminal_service;

#[cfg(feature = "desktop")]
pub use agent_service::AgentService;
#[cfg(feature = "desktop")]
pub use app_services::{AppServices, LoadedAppData};
#[cfg(feature = "desktop")]
pub use auto_sync::{AutoSyncIntervention, AutoSyncPhase, AutoSyncService, AutoSyncSnapshot};
#[cfg(feature = "desktop")]
pub use chat_service::{ChatService, ChatTranscriptSink};
pub use keychain_service::KeychainService;
#[cfg(feature = "desktop")]
pub use openssh_integration_service::OpenSshIntegrationService;
pub use port_forward_manager::{
    PortForwardKey, PortForwardManager, PortForwardManagerSnapshot, PortForwardPrompt,
    PortForwardRuntimeSnapshot, PortForwardRuntimeState,
};
pub use profile_service::{ImportedProfilesResult, ProfileService};
pub use proxy_service::{ProxyPasswordUpdate, ProxyService, UpsertProxyOutcome};
#[cfg(feature = "desktop")]
pub use settings_service::{
    LocalVaultMode, LocalVaultPassphraseChangeOutcome, LocalVaultTransition, SettingsService,
};
pub use sftp_service::{PlannedSftpDownload, SftpService};
#[cfg(feature = "desktop")]
pub use ssh_bridge_service::{SshBridgeRouteRefresh, SshBridgeService};
#[cfg(any(feature = "desktop", feature = "mobile"))]
pub use sync_executor::SyncExecutor;
#[cfg(any(feature = "desktop", feature = "mobile"))]
pub use sync_service::{SyncReloadResult, SyncService, SyncTaskResult};
pub use terminal_service::TerminalService;

/// A durable write failed and its credential compensation also failed.
/// The UI must not rely on the previous in-memory snapshot in this case.
#[derive(Debug)]
pub struct CredentialRollbackFailed;

impl std::fmt::Display for CredentialRollbackFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("failed to restore credentials after a storage error")
    }
}

fn rollback_failure(error: anyhow::Error) -> anyhow::Error {
    #[cfg(feature = "desktop")]
    let error = error.context(CredentialRollbackFailed);
    error
}

#[cfg(all(test, feature = "desktop"))]
#[test]
fn failed_compensation_remains_identifiable_through_service_context() {
    let error = rollback_failure(anyhow::anyhow!("test backend failure")).context("saving host");
    assert!(error.is::<CredentialRollbackFailed>());
    assert!(!anyhow::anyhow!("ordinary failure").is::<CredentialRollbackFailed>());
}

#[cfg(feature = "desktop")]
#[path = "services/provider_service.rs"]
pub mod provider_service;

use crate::ui::contracts::keychain::{ManagedKeyDeployRequest, ManagedKeyImportRequest};
use crate::ui::contracts::navigation::{PageEditorSidebarKind, SidebarSection};
use crate::ui::contracts::overlay::OverlaySnapshot;
use crate::ui::contracts::preferences::SftpBrowserSide;
use crate::ui::contracts::session::{SessionEventOutcome, SessionNotificationRequest};
use crate::ui::contracts::settings::{
    AiProviderSaveDraft, LocalVaultActionRequest, ProxySaveDraft, SecretRevealRequest,
    SyncPassphraseSaveDraft, SyncProviderConfigSaveDraft, WebSearchSaveDraft,
};
use crate::ui::contracts::workspace::{PaneId, SplitDirection, TabId};
use miaominal_core::profile::SessionProfile;
use miaominal_sync::SyncProvider;
#[derive(Clone, Debug)]
pub(in crate::ui) enum AppCommand {
    OpenTab(TabOpenRequest),
    CloseTab(TabId),
    TabStatusChanged {
        tab_id: TabId,
        status: String,
    },
    TerminalScrolledToBottom(TabId),
    TerminalFocusReportingRequested,
    WindowActivationChanged {
        active: bool,
    },
    SaveSnippetRequested(Box<crate::ui::contracts::snippets::SnippetSaveSubmission>),
    ImportProfilesRequested(miaominal_core::profile::ImportSourceKind),
    Feedback(String),
    KnownHostsChanged,
    RefreshKnownHosts,
    OverlayDismissed(OverlaySnapshot),
    VaultUnlockRequested(Option<DeferredAppCommand>),
    VaultUnlockCancelled,
    CredentialsChanged,
    ProxiesChanged,
    ManagedKeysChanged(ManagedKeysChange),
    SessionMonitoringPreferenceChanged(bool),
    AgentModePreferenceChanged(miaominal_settings::AiAgentMode),
    SessionNotificationRequested(SessionNotificationRequest),
    SessionEventApplied {
        tab_id: TabId,
        outcome: SessionEventOutcome,
    },
    SidebarSectionRequested(SidebarSection),
    SidebarEditorStateChanged(Option<PageEditorSidebarKind>),
    EnsureSessionSftpRequested(TabId),
    TerminalMenuRequested {
        pane_id: Option<PaneId>,
        command: TerminalMenuCommand,
    },
    VaultActionRequested(LocalVaultActionRequest),
    LocalDataResetRequested,
    PersistSftpBrowserHiddenColumns {
        side: SftpBrowserSide,
        hidden_columns: Vec<usize>,
    },
    PersistRemotePathFavorites {
        profile_id: String,
        favorites: Vec<String>,
    },
    LocaleRefresh,
    RebuildApplication,
    ChatHistoryReopenRequested,
    /// A saved desktop's external client started. The RDP login itself is not observable.
    RdpClientStarted {
        profile_id: String,
    },
    /// The remote desktops listed by this window changed (state, prompts, or membership).
    RdpSessionsChanged,
}

impl AppCommand {
    pub(in crate::ui) fn vault_unlock(command: DeferredAppCommand) -> Self {
        Self::VaultUnlockRequested(Some(command))
    }

    pub(in crate::ui) fn vault_unlock_prompt() -> Self {
        Self::VaultUnlockRequested(None)
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::ui) enum TerminalMenuCommand {
    Copy,
    Paste,
    Split(SplitDirection),
    ToggleZoomPane,
    ToggleSyncPanes,
    OpenSftp,
    SyncSftpCwd,
    ClosePane,
    JumpPreviousCommand,
    JumpNextCommand,
    CopyCommandOutput(u64),
    DiagnoseCommandWithAi(u64),
}

#[derive(Clone, Debug)]
pub(in crate::ui) enum TabOpenRequest {
    Agent,
    NewProfileEditor,
    ProfileEditor {
        profile_id: String,
        open_hosts_tab: bool,
    },
    ProfileConnectionTest {
        profile: Box<SessionProfile>,
    },
    /// Open a saved host using its own protocol, including external remote desktops.
    Session {
        profile_id: String,
    },
    /// Show the temporary remote desktop options for an SSH host.
    Rdp {
        profile_id: String,
    },
    #[cfg(feature = "embedded-rdp")]
    EmbeddedDesktop {
        source: miaominal_services::embedded_rdp::DesktopSource,
        reuse: Option<miaominal_services::embedded_rdp::SshPasswordReuse>,
    },
    #[cfg(feature = "embedded-vnc")]
    VncShortcut {
        profile_id: String,
    },
    RdpConnect {
        profile_id: String,
        options: miaominal_services::RdpLaunchOptions,
    },
    Sftp {
        profile_id: String,
        owner: Option<TabId>,
    },
    PortForwarding {
        profile_id: String,
        rule_id: String,
    },
    NewPortForwardRule {
        profile_id: String,
    },
}

#[derive(Clone, Debug)]
pub(in crate::ui) enum DeferredAppCommand {
    SaveHostProfile,
    RevealHostPassword(u64),
    SaveSnippet,
    SavePortForwardRule,
    Session(SessionDeferredCommand),
    Agent(AgentDeferredCommand),
    Sftp(SftpDeferredCommand),
    Settings(SettingsDeferredCommand),
    Keychain(KeychainDeferredCommand),
}

#[derive(Clone, Debug)]
pub(in crate::ui) enum SessionDeferredCommand {
    OpenProfile(Box<SessionProfile>),
    RestartRdp(String),
    #[cfg(feature = "embedded-rdp")]
    EmbeddedRdp {
        reuse: Option<miaominal_services::embedded_rdp::SshPasswordReuse>,
        source: miaominal_services::embedded_rdp::DesktopSource,
        tab_id: Option<TabId>,
    },
    #[cfg(feature = "embedded-vnc")]
    EmbeddedVnc {
        tab_id: TabId,
        generation: u64,
        ask_password: bool,
    },
    OpenRdp {
        profile_id: String,
        options: miaominal_services::RdpLaunchOptions,
    },
}

#[derive(Clone, Debug)]
pub(in crate::ui) enum AgentDeferredCommand {
    ResumeRequest,
}

#[derive(Clone, Debug)]
pub(in crate::ui) enum SftpDeferredCommand {
    OpenProfile {
        profile_id: String,
        owner: Option<TabId>,
    },
}

#[derive(Clone, Debug)]
pub(in crate::ui) enum SettingsDeferredCommand {
    CheckAutoSync(bool),
    ResumeSync,
    SaveSyncPassphrase(SyncPassphraseSaveDraft),
    OpenSyncProviderConfig(SyncProvider),
    SaveSyncProviderConfig(SyncProviderConfigSaveDraft),
    OpenAiProvider(String),
    SaveAiProvider(AiProviderSaveDraft),
    OpenWebSearchConfig,
    SaveWebSearch(WebSearchSaveDraft),
    SaveProxy(ProxySaveDraft),
    ClearSyncPassphrase(u64),
    RevealSecret(SecretRevealRequest),
}

#[derive(Clone, Debug)]
pub(in crate::ui) enum KeychainDeferredCommand {
    ImportManagedKey(ManagedKeyImportRequest),
    DeployManagedKey(Box<ManagedKeyDeployRequest>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ManagedKeysChange {
    Reloaded,
    Added,
    Removed { key_id: String },
}

use gpui_kit::{App, AppContext as _, Context, Entity, Global, WeakEntity};
use miaominal_core::keychain::ManagedKeyRecord;
use miaominal_core::known_host::KnownHostEntry;
use miaominal_core::profile::SessionProfile;
use miaominal_core::proxy::ProxyProfile;
use miaominal_core::snippet::SnippetRecord;
use miaominal_core::ssh_bridge_security::BridgeSecuritySnapshot;
use miaominal_secrets::{ProtectedPassphrase, SecretStore, VaultCredentialBackend};
use miaominal_services::{
    AgentService, AppServices, AutoSyncService, AutoSyncSnapshot, ChatService, LoadedAppData,
    LocalVaultMode, LocalVaultTransition, PortForwardManagerSnapshot, SyncExecutor, SyncService,
    SyncTaskResult,
};
use miaominal_ssh::{SshBridgeStatus, SshBridgeSyncResult};
use miaominal_storage::SettingsStore;
use miaominal_storage::chat_store::ChatSessionRecord;
use miaominal_sync::SyncEngine;
use std::rc::Rc;
use std::time::Instant;
use tokio::runtime::Handle as TokioHandle;

use super::contracts::{
    CatalogQueryPort, ProfileCommitOperation, ProfileCommitPort, ProfileCommitter,
};
use super::i18n;

mod catalog;
mod refresh;
use refresh::Refresh;
mod metadata;
pub(crate) use metadata::ProfileMutation;
pub(crate) mod persistence;
pub(crate) mod preferences;
use persistence::PersistenceCoordinator;
mod managed_keys;
mod proxies;
mod runtime_persistence;
mod snippets;
use catalog::ConnectionCatalog;
use runtime_persistence::PendingRuntimePersistence;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ApplicationGenerations {
    pub(crate) catalogs: u64,
    pub(crate) proxies: u64,
    pub(crate) snippets: u64,
    pub(crate) managed_keys: u64,
    pub(crate) known_hosts: u64,
    pub(crate) settings: u64,
    pub(crate) vault: u64,
    pub(crate) chat: u64,
    pub(crate) port_forwards: u64,
    pub(crate) bridge: u64,
    pub(crate) auto_sync: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ApplicationVaultStatus {
    Disabled,
    Locked,
    Unlocked,
}

impl From<LocalVaultMode> for ApplicationVaultStatus {
    fn from(mode: LocalVaultMode) -> Self {
        match mode {
            LocalVaultMode::Disabled => Self::Disabled,
            LocalVaultMode::Locked => Self::Locked,
            LocalVaultMode::Unlocked => Self::Unlocked,
        }
    }
}

fn initial_application_vault_status(
    local_vault_enabled: bool,
    credential_policy: Option<miaominal_paths::CredentialPolicy>,
    vault_store_exists: Result<bool, ()>,
) -> ApplicationVaultStatus {
    if !local_vault_enabled {
        return ApplicationVaultStatus::Disabled;
    }

    if credential_policy == Some(miaominal_paths::CredentialPolicy::LocalVaultRequired)
        && vault_store_exists == Ok(false)
    {
        ApplicationVaultStatus::Disabled
    } else {
        ApplicationVaultStatus::Locked
    }
}

#[derive(Clone)]
pub(crate) struct ApplicationVaultSnapshot {
    pub(crate) secrets: SecretStore,
    pub(crate) agent_service: AgentService,
    pub(crate) sync_engine: SyncEngine,
    pub(crate) status: ApplicationVaultStatus,
    pub(crate) session_passphrase: Option<ProtectedPassphrase>,
    pub(crate) automatic_lock: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ApplicationVaultTransitionSource {
    User,
    AutoLock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VaultChatRefreshAction {
    Preserve,
    RefreshLocalVault,
    ClearUnavailable,
}

fn vault_chat_refresh_action(
    policy: Result<miaominal_paths::CredentialPolicy, ()>,
) -> VaultChatRefreshAction {
    match policy {
        Ok(miaominal_paths::CredentialPolicy::LocalVaultRequired) => {
            VaultChatRefreshAction::RefreshLocalVault
        }
        Ok(miaominal_paths::CredentialPolicy::SystemKeyring) => VaultChatRefreshAction::Preserve,
        Ok(miaominal_paths::CredentialPolicy::PlatformInjected) => VaultChatRefreshAction::Preserve,
        Err(()) => VaultChatRefreshAction::ClearUnavailable,
    }
}

#[derive(Clone)]
pub(crate) struct ApplicationBootstrapSnapshot {
    pub(crate) services: AppServices,
    pub(crate) settings_store: SettingsStore,
    pub(crate) profiles: Vec<SessionProfile>,
    pub(crate) proxies: Vec<ProxyProfile>,
    pub(crate) selected_profile: Option<usize>,
    pub(crate) known_hosts_entries: Vec<KnownHostEntry>,
    pub(crate) snippets: Vec<SnippetRecord>,
    pub(crate) managed_keys: Vec<ManagedKeyRecord>,
    pub(crate) chat_service: Option<Rc<ChatService>>,
    pub(crate) chat_sessions: Vec<ChatSessionRecord>,
    pub(crate) chat_status_message: Option<String>,
    pub(crate) status_message: String,
    pub(crate) vault: ApplicationVaultSnapshot,
    pub(crate) port_forwards: PortForwardManagerSnapshot,
    pub(crate) bridge_status: SshBridgeStatus,
    pub(crate) bridge_sync_result: Option<SshBridgeSyncResult>,
    pub(crate) bridge_security: BridgeSecuritySnapshot,
    pub(crate) sync_executor: Option<SyncExecutor>,
    pub(crate) auto_sync: AutoSyncSnapshot,
    pub(crate) generations: ApplicationGenerations,
}

pub(crate) struct ApplicationState {
    persistence: PersistenceCoordinator,
    preferences: preferences::Preferences,
    metadata: metadata::PendingMetadata,
    services: AppServices,
    settings_store: SettingsStore,
    catalog: Rc<ConnectionCatalog>,
    selected_profile: Option<usize>,
    known_hosts_entries: Vec<KnownHostEntry>,
    known_hosts_refresh: Option<gpui_kit::Task<()>>,
    snippets: Vec<SnippetRecord>,
    managed_keys: Vec<ManagedKeyRecord>,
    chat_service: Option<Rc<ChatService>>,
    chat_sessions: Vec<ChatSessionRecord>,
    chat_status_message: Option<String>,
    status_message: String,
    sync_engine: SyncEngine,
    credential_policy: Option<miaominal_paths::CredentialPolicy>,
    vault_status: ApplicationVaultStatus,
    session_passphrase: Option<ProtectedPassphrase>,
    last_vault_lock_was_automatic: bool,
    vault_unlocked_at: Option<Instant>,
    vault_auto_lock_task: Option<gpui_kit::Task<()>>,
    port_forward_snapshot: PortForwardManagerSnapshot,
    runtime_observer_task: Option<gpui_kit::Task<()>>,
    runtime_persistence: PendingRuntimePersistence,
    runtime_persisting: bool,
    projection_version: std::sync::Arc<std::sync::atomic::AtomicU64>,
    runtime_persistence_retry_task: Option<gpui_kit::Task<()>>,
    bridge_observer_task: Option<gpui_kit::Task<()>>,
    auto_sync_observer_task: Option<gpui_kit::Task<()>>,
    sync_executor: Option<SyncExecutor>,
    auto_sync: Option<AutoSyncService>,
    auto_sync_snapshot: AutoSyncSnapshot,
    last_auto_sync_revision: u64,
    last_applied_auto_sync_result_id: Option<u64>,
    last_auto_sync_intervention_id: Option<String>,
    last_capability_notice_id: Option<String>,
    bridge_status: SshBridgeStatus,
    bridge_sync_result: Option<SshBridgeSyncResult>,
    bridge_security: BridgeSecuritySnapshot,
    generations: ApplicationGenerations,
}

#[derive(Clone)]
struct GlobalApplicationState(Entity<ApplicationState>);

impl Global for GlobalApplicationState {}

struct ApplicationData {
    data: LoadedAppData,
    settings_store: SettingsStore,
    vault_status: ApplicationVaultStatus,
    credential_policy: Option<miaominal_paths::CredentialPolicy>,
    sync_engine: SyncEngine,
}

impl ApplicationState {
    /// Ask the auto-sync service to run the capability check for an enable
    /// request. `unsafe_write_consent` records the user's acceptance of
    /// unpreconditioned WebDAV uploads before the probe runs, so a failure the
    /// consent already covers enables automatic sync instead of blocking it.
    pub(crate) fn request_auto_sync_check(&self, enable: bool, unsafe_write_consent: bool) -> bool {
        self.auto_sync.as_ref().is_some_and(|service| {
            if enable {
                service.enable_checked(unsafe_write_consent)
            } else {
                service.recheck_capability()
            }
        })
    }

    pub(crate) fn cancel_auto_sync_check(&self) {
        if let Some(service) = &self.auto_sync {
            service.cancel_check();
        }
    }

    fn load(runtime: TokioHandle) -> Self {
        Self::from_data(Self::read_data(runtime))
    }

    fn read_data(runtime: TokioHandle) -> ApplicationData {
        let settings_store = match SettingsStore::load_unpublished() {
            Ok(store) => store,
            Err(error) => {
                log::warn!("settings unavailable, using defaults: {error:?}");
                SettingsStore::fallback_unpublished()
            }
        };

        let local_vault_enabled = settings_store.settings().local_vault_enabled;
        let credential_policy = match miaominal_paths::credential_policy() {
            Ok(policy) => Some(policy),
            Err(error) => {
                log::warn!("credential policy unavailable while resolving vault state: {error:?}");
                None
            }
        };
        let vault_store_exists = VaultCredentialBackend::default_store_exists().map_err(|error| {
            log::warn!("failed to inspect local vault file: {error:?}");
        });
        let vault_status = initial_application_vault_status(
            local_vault_enabled,
            credential_policy,
            vault_store_exists,
        );
        let data = AppServices::load(
            runtime.clone(),
            local_vault_enabled,
            settings_store.settings().open_ssh_integration_mode,
            settings_store.settings().ssh_bridge.clone(),
        );
        let sync_engine = if local_vault_enabled {
            SyncEngine::new_locked_vault()
        } else {
            SyncEngine::new()
        };
        ApplicationData {
            data,
            settings_store,
            vault_status,
            credential_policy,
            sync_engine,
        }
    }
    fn from_data(loaded: ApplicationData) -> Self {
        let ApplicationData {
            data,
            settings_store,
            vault_status,
            credential_policy,
            sync_engine,
        } = loaded;
        miaominal_settings::install(settings_store.settings().clone());
        i18n::set_language(settings_store.settings().language);
        let LoadedAppData {
            services,
            known_hosts_entries,
            managed_keys,
            chat_service,
            chat_sessions,
            sessions,
            proxies,
            snippets,
            selected_profile,
            status_message,
        } = data;
        let chat_service = chat_service.map(Rc::new);
        let runtime = services.runtime.clone();
        let port_forward_snapshot = services.port_forward_manager.snapshot();
        let bridge_status = services.ssh_bridge_service.status();
        let bridge_sync_result = services.open_ssh_integration_service.last_sync_result();
        let bridge_security = services.ssh_bridge_service.security_snapshot();
        let sync_executor = SyncService::new(
            runtime.clone(),
            services.session_store.clone(),
            services.proxy_store.clone(),
            services.snippet_store.clone(),
            services.keychain_store.clone(),
            services.secrets.clone(),
        )
        .map(SyncExecutor::new)
        .map_err(|error| log::warn!("sync service unavailable: {error:?}"))
        .ok();
        let auto_sync = sync_executor.as_ref().map(|executor| {
            AutoSyncService::new(
                runtime.clone(),
                executor.clone(),
                settings_store.clone(),
                sync_engine.clone(),
                vault_status == ApplicationVaultStatus::Locked,
            )
        });
        let auto_sync_snapshot = auto_sync
            .as_ref()
            .map(|service| service.subscribe().borrow().clone())
            .unwrap_or_else(|| AutoSyncSnapshot {
                capability: Default::default(),
                capability_notice_id: None,
                updated_config: None,
                revision: 0,
                enabled: false,
                phase: miaominal_services::AutoSyncPhase::Disabled,
                message: None,
                last_result: None,
                last_result_id: None,
                dirty: false,
                retry_at_unix: None,
                intervention: None,
            });

        Self {
            preferences: Default::default(),
            metadata: Default::default(),
            persistence: PersistenceCoordinator::new(runtime.clone()),
            services,
            settings_store,
            catalog: Rc::new(ConnectionCatalog::new(sessions, proxies)),
            selected_profile,
            known_hosts_entries,
            known_hosts_refresh: None,
            snippets,
            managed_keys,
            chat_service,
            chat_sessions,
            chat_status_message: None,
            status_message,
            sync_engine,
            credential_policy,
            vault_status,
            session_passphrase: None,
            last_vault_lock_was_automatic: false,
            vault_unlocked_at: None,
            vault_auto_lock_task: None,
            port_forward_snapshot,
            runtime_observer_task: None,
            runtime_persistence: Default::default(),
            runtime_persisting: false,
            projection_version: Default::default(),
            runtime_persistence_retry_task: None,
            bridge_observer_task: None,
            auto_sync_observer_task: None,
            sync_executor,
            auto_sync,
            auto_sync_snapshot,
            last_auto_sync_revision: 0,
            last_applied_auto_sync_result_id: None,
            last_auto_sync_intervention_id: None,
            last_capability_notice_id: None,
            generations: ApplicationGenerations {
                catalogs: 1,
                proxies: 1,
                snippets: 1,
                managed_keys: 1,
                known_hosts: 1,
                settings: 1,
                vault: 1,
                chat: 1,
                port_forwards: 1,
                bridge: 1,
                auto_sync: 1,
            },
            bridge_status,
            bridge_sync_result,
            bridge_security,
        }
    }

    fn reload(&mut self, data: ApplicationData, cx: &mut Context<Self>) {
        if let Some(auto_sync) = &self.auto_sync {
            auto_sync.shutdown();
        }
        self.persistence.invalidate_data();
        if let Some(passphrase) = self.session_passphrase.take() {
            persistence::revoke(&self.services.runtime, passphrase);
        }
        let mut replacement = Self::from_data(data);
        replacement.persistence = self.persistence.clone();
        replacement.generations = generations_after_reload(self.generations);
        self.catalog.replace(&replacement.catalog);
        replacement.catalog = self.catalog.clone();
        let previous = std::mem::replace(self, replacement);
        drop(previous);
        self.start_runtime_observers(cx);
        cx.notify();
    }

    pub(crate) fn catalog_query(&self) -> CatalogQueryPort {
        CatalogQueryPort::new(self.catalog.clone())
    }

    pub(crate) fn snapshot(&self) -> ApplicationBootstrapSnapshot {
        self.snapshot_since(ApplicationGenerations::default())
    }

    /// Window observers consume each collection only when its generation changed.
    /// Ordinary settings events must not clone the entire host and snippet catalogs.
    pub(crate) fn snapshot_since(
        &self,
        seen: ApplicationGenerations,
    ) -> ApplicationBootstrapSnapshot {
        ApplicationBootstrapSnapshot {
            services: self.services.clone(),
            settings_store: self.preferences.effective(&self.settings_store),
            profiles: if seen.catalogs != self.generations.catalogs {
                self.preview_profiles()
            } else {
                Vec::new()
            },
            proxies: if seen.proxies != self.generations.proxies {
                self.catalog.proxies()
            } else {
                Vec::new()
            },
            selected_profile: self.selected_profile,
            known_hosts_entries: if seen.known_hosts != self.generations.known_hosts {
                self.known_hosts_entries.clone()
            } else {
                Vec::new()
            },
            snippets: if seen.snippets != self.generations.snippets {
                self.snippets.clone()
            } else {
                Vec::new()
            },
            managed_keys: if seen.managed_keys != self.generations.managed_keys {
                self.managed_keys.clone()
            } else {
                Vec::new()
            },
            chat_service: self.chat_service.clone(),
            chat_sessions: if seen.chat != self.generations.chat {
                self.chat_sessions.clone()
            } else {
                Vec::new()
            },
            chat_status_message: self.chat_status_message.clone(),
            status_message: self.status_message.clone(),
            vault: ApplicationVaultSnapshot {
                secrets: self.services.secrets.clone(),
                agent_service: self.services.agent_service.clone(),
                sync_engine: self.sync_engine.clone(),
                status: self.vault_status,
                session_passphrase: self.session_passphrase.clone(),
                automatic_lock: self.last_vault_lock_was_automatic,
            },
            port_forwards: self.port_forward_snapshot.clone(),
            bridge_status: self.bridge_status.clone(),
            bridge_sync_result: self.bridge_sync_result.clone(),
            bridge_security: self.bridge_security.clone(),
            sync_executor: self.sync_executor.clone(),
            auto_sync: self.auto_sync_snapshot.clone(),
            generations: self.generations,
        }
    }

    pub(crate) fn publish_profiles(
        &mut self,
        profiles: Vec<SessionProfile>,
        cx: &mut Context<Self>,
    ) {
        let changes = Refresh::between(self.catalog.profiles(), &profiles);
        if !self.catalog.set_profiles(profiles) {
            return;
        }
        self.refresh_connection_catalog_services(changes, cx);
        self.generations.catalogs = next_generation(self.generations.catalogs);
        cx.notify();
    }

    pub(crate) fn publish_snippets(
        &mut self,
        snippets: Vec<SnippetRecord>,
        cx: &mut Context<Self>,
    ) {
        if self.snippets == snippets {
            return;
        }
        self.snippets = snippets;
        self.generations.snippets = next_generation(self.generations.snippets);
        cx.notify();
    }

    pub(crate) fn refresh_known_hosts(
        &mut self,
        cx: &mut Context<Self>,
        on_success: impl FnOnce(&mut App) + 'static,
    ) {
        // A newer read or an application reload cancels publication of stale entries.
        let store = self.services.known_hosts.clone();
        let read = cx.background_executor().spawn(async move { store.list() });
        self.known_hosts_refresh = Some(cx.spawn(async move |this, cx| match read.await {
            Ok(entries) => {
                let _ = this.update(cx, |app, cx| {
                    app.publish_known_hosts(entries, cx);
                    on_success(cx);
                });
            }
            Err(error) => log::warn!("failed to refresh trusted hosts: {error:?}"),
        }));
    }

    pub(crate) fn record_connection(&self, id: String, at: u64, cx: &mut Context<Self>) {
        let Some(store) = self.services.session_store.clone() else {
            log::warn!("failed to persist connection metadata: session storage unavailable");
            return;
        };
        let secrets = self.services.secrets.clone();
        let state = cx.entity().downgrade();
        self.persistence.submit(
            cx,
            false,
            move || {
                persist_connection_time(&store, &secrets, &id, at).map(|saved| saved.then_some(id))
            },
            move |r, cx| {
                if let Some(id) = r? {
                    state.update(cx, |app, cx| {
                        if app.catalog.record_connection(&id, at) {
                            app.generations.catalogs = next_generation(app.generations.catalogs);
                            cx.notify();
                        }
                    })?;
                }
                Ok(())
            },
        );
    }

    pub(crate) fn publish_known_hosts(
        &mut self,
        entries: Vec<KnownHostEntry>,
        cx: &mut Context<Self>,
    ) {
        if self.known_hosts_entries == entries {
            return;
        }
        self.known_hosts_entries = entries;
        self.generations.known_hosts = next_generation(self.generations.known_hosts);
        cx.notify();
    }

    pub(crate) fn publish_settings(
        &mut self,
        settings_store: SettingsStore,
        proxies: Vec<ProxyProfile>,
        sync_engine: SyncEngine,
        cx: &mut Context<Self>,
    ) {
        let settings_changed =
            miaominal_settings::changed(self.settings_store.settings(), settings_store.settings());
        let proxies_changed = self.catalog.set_proxies(proxies);
        let sync_changed = self.sync_engine.config_store.config != sync_engine.config_store.config;
        if !settings_changed && !proxies_changed && !sync_changed {
            return;
        }

        let auto_lock_duration_changed = self
            .settings_store
            .settings()
            .local_vault_auto_lock_duration
            != settings_store.settings().local_vault_auto_lock_duration;
        self.settings_store = settings_store;
        self.sync_engine = sync_engine;
        self.generations.settings = next_generation(self.generations.settings);
        if proxies_changed {
            self.generations.proxies = next_generation(self.generations.proxies);
            self.refresh_connection_catalog_services(Refresh::all(), cx);
        }
        if auto_lock_duration_changed {
            self.sync_vault_auto_lock_task(cx);
        }
        if sync_changed && let Some(auto_sync) = &self.auto_sync {
            auto_sync.set_engine(self.sync_engine.clone());
        }
        if settings_changed && let Some(auto_sync) = &self.auto_sync {
            auto_sync.set_settings_store(self.settings_store.clone());
        }
        cx.notify();
    }

    pub(crate) fn publish_managed_keys(
        &mut self,
        managed_keys: Vec<ManagedKeyRecord>,
        cx: &mut Context<Self>,
    ) {
        if self.managed_keys == managed_keys {
            return;
        }
        self.managed_keys = managed_keys;
        self.generations.managed_keys = next_generation(self.generations.managed_keys);
        cx.notify();
    }

    pub(in crate::ui) fn publish_proxies(
        &mut self,
        proxies: Vec<ProxyProfile>,
        cx: &mut Context<Self>,
    ) {
        if self.catalog.set_proxies(proxies) {
            self.refresh_connection_catalog_services(Refresh::all(), cx);
            self.generations.proxies = next_generation(self.generations.proxies);
            cx.notify();
        }
    }

    pub(in crate::ui) fn auto_sync_control_port(
        entity: &Entity<Self>,
    ) -> super::contracts::auto_sync::AutoSyncControlPort {
        let request = entity.downgrade();
        let cancel = request.clone();
        super::contracts::auto_sync::AutoSyncControlPort::new(
            move |cx, enable, consent| {
                request
                    .upgrade()
                    .is_some_and(|entity| entity.read(cx).request_auto_sync_check(enable, consent))
            },
            move |cx| {
                if let Some(entity) = cancel.upgrade() {
                    entity.read(cx).cancel_auto_sync_check();
                }
            },
        )
    }

    pub(in crate::ui) fn settings_persistence_port(
        entity: &Entity<Self>,
    ) -> super::contracts::settings::SettingsPersistencePort {
        let application = entity.downgrade();
        use super::contracts::settings::SettingsPublication;
        super::contracts::settings::SettingsPersistencePort::new(move |snapshot, cx| {
            let _ = application.update(cx, |app, cx| match snapshot {
                SettingsPublication::Settings(store) => {
                    app.publish_settings(
                        store.as_ref().clone(),
                        app.catalog.proxies(),
                        app.sync_engine.clone(),
                        cx,
                    );
                    miaominal_settings::install(
                        app.preferences
                            .effective(&app.settings_store)
                            .settings()
                            .clone(),
                    );
                }
                SettingsPublication::Sync(config)
                    if config.config_revision
                        >= app.sync_engine.config_store.config.config_revision =>
                {
                    let mut engine = app.sync_engine.clone();
                    engine.config_store.adopt(config.as_ref().clone());
                    app.publish_settings(
                        app.settings_store.clone(),
                        app.catalog.proxies(),
                        engine,
                        cx,
                    );
                }
                _ => {}
            });
        })
    }

    pub(crate) fn publish_chat_sessions(
        &mut self,
        chat_sessions: Vec<ChatSessionRecord>,
        cx: &mut Context<Self>,
    ) {
        if self.chat_sessions == chat_sessions {
            return;
        }
        self.chat_sessions = chat_sessions;
        self.generations.chat = next_generation(self.generations.chat);
        cx.notify();
    }

    pub(crate) fn apply_auto_sync_snapshot(
        &mut self,
        snapshot: AutoSyncSnapshot,
        cx: &mut Context<Self>,
    ) {
        if snapshot.revision == self.last_auto_sync_revision {
            return;
        }
        self.last_auto_sync_revision = snapshot.revision;
        if let Some(config) = &snapshot.updated_config
            && config.config_revision >= self.sync_engine.config_store.config.config_revision
        {
            self.sync_engine.config_store.adopt(config.clone());
        }
        if let Some(id) =
            newly_observed_capability_notice(&snapshot, &mut self.last_capability_notice_id)
        {
            crate::ui::components::notifications::publish_app_notification(
                crate::ui::components::notifications::AppNotification::new(
                    crate::ui::components::notifications::AppNotificationTone::Warning,
                    crate::ui::components::notifications::AppNotificationPriority::High,
                    i18n::string(if snapshot.enabled {
                        "settings.sync.capability.paused"
                    } else {
                        "settings.sync.capability.failed"
                    }),
                    webdav_capability_summary(&snapshot.capability, snapshot.enabled),
                )
                .stable_id(format!("webdav-capability:{id}"))
                .structured_action(
                    crate::ui::components::notifications::AppNotificationAction::OpenSyncSettings,
                    i18n::string("notifications.auto_sync_conflict.open_sync"),
                ),
                cx,
            );
        }
        if let Some(intervention) = newly_observed_auto_sync_intervention(
            &snapshot,
            &mut self.last_auto_sync_intervention_id,
        ) {
            let message_key = match intervention.reason {
                miaominal_sync::SyncInterventionReason::BothSidesChanged => {
                    "notifications.auto_sync_conflict.both_sides_changed"
                }
                miaominal_sync::SyncInterventionReason::RemoteChangedBeforePush => {
                    "notifications.auto_sync_conflict.remote_changed_before_push"
                }
                miaominal_sync::SyncInterventionReason::UnsafeProviderWrite => {
                    "notifications.auto_sync_conflict.unsafe_provider_write"
                }
                miaominal_sync::SyncInterventionReason::LocalChangedDuringPull => {
                    "notifications.auto_sync_conflict.local_changed_during_pull"
                }
                miaominal_sync::SyncInterventionReason::MissingSyncBaseline => {
                    "notifications.auto_sync_conflict.missing_sync_baseline"
                }
                miaominal_sync::SyncInterventionReason::SyncConfigurationChanged => {
                    "notifications.auto_sync_conflict.sync_configuration_changed"
                }
            };
            crate::ui::components::notifications::publish_app_notification(
                crate::ui::components::notifications::AppNotification::new(
                    crate::ui::components::notifications::AppNotificationTone::Warning,
                    crate::ui::components::notifications::AppNotificationPriority::High,
                    crate::ui::i18n::string("notifications.auto_sync_conflict.title"),
                    crate::ui::i18n::string(message_key),
                )
                .stable_id(format!("auto-sync-intervention:{}", intervention.id))
                .structured_action(
                    crate::ui::components::notifications::AppNotificationAction::OpenSyncSettings,
                    crate::ui::i18n::string("notifications.auto_sync_conflict.open_sync"),
                ),
                cx,
            );
        }

        if let Some(result) =
            newly_observed_auto_sync_result(&snapshot, &mut self.last_applied_auto_sync_result_id)
        {
            self.apply_sync_task_data(result, cx);
        }
        // The reload payload has been scheduled for reconciliation. Do not
        // retain its full catalog in every window's sync status.
        self.auto_sync_snapshot = snapshot;
        if let Some(result) = &mut self.auto_sync_snapshot.last_result {
            result.reload = None;
        }
        self.generations.auto_sync = next_generation(self.generations.auto_sync);
        cx.notify();
    }

    fn apply_sync_task_data(&mut self, result: &SyncTaskResult, cx: &mut Context<Self>) {
        self.schedule_catalog_read(Some(result), false, cx);
    }
    /// A failed credential rollback requires the same fresh disk snapshot as a pull.
    fn schedule_catalog_read(
        &mut self,
        result: Option<&SyncTaskResult>,
        manual: bool,
        cx: &mut Context<Self>,
    ) {
        let services = self.services.clone();
        let mut engine = self.sync_engine.clone();
        if result.is_some() && self.persistence.suspended() {
            return;
        }
        let config = result.map(|r| r.updated_config.clone());
        let reload = result.is_none_or(|r| r.reload.is_some());
        let state = cx.entity().downgrade();
        let status = result.filter(|_| manual).map(|r| r.status.clone());
        self.persistence.follow_up(
            cx,
            true,
            move || {
                let _guard = miaominal_secrets::lock_sync_data();
                if let Some(config) = config {
                    engine.config_store.adopt(config);
                }
                engine.config_store.sync_from_disk();
                Ok((
                    engine.config_store.config,
                    reload.then(|| Self::latest_sync_catalogs(&services)),
                ))
            },
            move |outcome, cx| {
                let (config, reload) = outcome?;
                state.update(cx, |app, cx| {
                    let mut engine = app.sync_engine.clone();
                    engine.config_store.adopt(config);
                    let settings = reload
                        .as_ref()
                        .and_then(|r| r.settings.as_ref().ok())
                        .cloned()
                        .unwrap_or_else(|| app.settings_store.clone());
                    app.publish_settings(settings, app.catalog.proxies(), engine, cx);
                    if let Some(reload) = reload {
                        miaominal_settings::install(
                            app.preferences
                                .effective(&app.settings_store)
                                .settings()
                                .clone(),
                        );
                        if reload.any_failed() {
                            persistence::warning(
                                "settings.sync.status.notifications.reload_failed_title",
                                cx,
                            );
                        }
                        if let Ok(profiles) = reload.sessions {
                            app.publish_profiles(profiles, cx);
                        }
                        app.reconcile_runtime_persistence(cx);
                        if let Ok(proxies) = reload.proxies {
                            app.publish_proxies(proxies, cx);
                        }
                        if let Ok(keys) = reload.managed_keys {
                            app.publish_managed_keys(keys, cx);
                        }
                        if let Ok(snippets) = reload.snippets {
                            app.publish_snippets(snippets, cx);
                        }
                    }
                    if let (Some(status), Some(auto_sync)) = (status, &app.auto_sync) {
                        auto_sync.reconcile_manual_sync(
                            status,
                            app.sync_engine.clone(),
                            app.settings_store.clone(),
                        );
                    }
                    cx.notify();
                })?;
                Ok(())
            },
        );
    }

    fn latest_sync_catalogs(services: &AppServices) -> miaominal_services::SyncReloadResult {
        let unavailable = || "catalog storage unavailable".to_owned();
        miaominal_services::SyncReloadResult {
            settings: SettingsStore::load_unpublished().map_err(|error| error.to_string()),
            sessions: services
                .session_store
                .as_ref()
                .ok_or_else(unavailable)
                .and_then(|store| {
                    store
                        .load(&services.secrets)
                        .map_err(|error| error.to_string())
                }),
            proxies: services
                .proxy_store
                .as_ref()
                .ok_or_else(unavailable)
                .and_then(|store| {
                    store
                        .load(&services.secrets)
                        .map_err(|error| error.to_string())
                }),
            snippets: services
                .snippet_store
                .as_ref()
                .ok_or_else(unavailable)
                .and_then(|store| store.load().map_err(|error| error.to_string())),
            managed_keys: services
                .keychain_store
                .as_ref()
                .ok_or_else(unavailable)
                .and_then(|store| store.load().map_err(|error| error.to_string())),
        }
    }

    pub(crate) fn apply_manual_sync_result(
        &mut self,
        result: SyncTaskResult,
        cx: &mut Context<Self>,
    ) {
        self.schedule_catalog_read(Some(&result), true, cx);
        cx.notify();
    }

    pub(crate) fn commit_local_vault_transition(
        &mut self,
        transition: LocalVaultTransition,
        cx: &mut Context<Self>,
    ) {
        self.commit_local_vault_transition_with_source(
            transition,
            ApplicationVaultTransitionSource::User,
            cx,
        );
    }

    fn commit_local_vault_transition_with_source(
        &mut self,
        transition: LocalVaultTransition,
        source: ApplicationVaultTransitionSource,
        cx: &mut Context<Self>,
    ) {
        self.persistence.invalidate_credentials();
        let was_unlocked = self.vault_status == ApplicationVaultStatus::Unlocked;
        let LocalVaultTransition {
            mode,
            secrets,
            sync_engine,
            session_passphrase,
        } = transition;
        let next_status = ApplicationVaultStatus::from(mode);

        self.services.secrets = secrets.clone();
        self.services.agent_service = AgentService::new(
            self.services.runtime.clone(),
            secrets.clone(),
            self.services.known_hosts.clone(),
        );
        self.services.ssh_bridge_service.replace_secrets(secrets);
        #[cfg(feature = "embedded-vnc")]
        self.services
            .vnc_service
            .replace_secrets(self.services.secrets.clone());
        self.services
            .rdp_service
            .replace_secrets(self.services.secrets.clone());
        self.services
            .port_forward_manager
            .replace_secrets(self.services.secrets.clone());
        if let Some(sync_executor) = &self.sync_executor {
            sync_executor.replace_secrets(self.services.secrets.clone());
        }
        self.sync_engine = sync_engine;
        if let Some(auto_sync) = &self.auto_sync {
            auto_sync.set_engine(self.sync_engine.clone());
            auto_sync.set_vault_locked(next_status == ApplicationVaultStatus::Locked);
        }
        self.vault_status = next_status;
        if let Some(old) = self.session_passphrase.take()
            && session_passphrase
                .as_ref()
                .is_none_or(|new| !old.shares_allocation_with(new))
        {
            persistence::revoke(&self.services.runtime, old);
        }
        self.session_passphrase = session_passphrase;
        self.last_vault_lock_was_automatic = next_status == ApplicationVaultStatus::Locked
            && source == ApplicationVaultTransitionSource::AutoLock;
        let chat_action = vault_chat_refresh_action(self.credential_policy.ok_or(()));
        if !matches!(chat_action, VaultChatRefreshAction::Preserve) {
            self.chat_service = None;
            self.chat_sessions.clear();
            self.chat_status_message =
                matches!(chat_action, VaultChatRefreshAction::ClearUnavailable)
                    .then(|| i18n::string("status.chat_history_unavailable"));
            self.generations.chat = next_generation(self.generations.chat);
        }
        if next_status != ApplicationVaultStatus::Locked {
            let secrets = self.services.secrets.clone();
            let proxy_store = self.services.proxy_store.clone();
            let state = cx.entity().downgrade();
            self.persistence.follow_up(
                cx,
                true,
                move || {
                    let proxies = proxy_store.map(|store| store.load(&secrets));
                    let chat = matches!(chat_action, VaultChatRefreshAction::RefreshLocalVault)
                        .then(|| {
                            let service = ChatService::open(&secrets.credentials())?;
                            let sessions = service.list_sessions()?;
                            anyhow::Ok((service, sessions))
                        });
                    Ok((proxies, chat))
                },
                move |result, cx| {
                    let (proxies, chat) = result?;
                    state.update(cx, |app, cx| {
                        if let Some(Ok(proxies)) = proxies {
                            app.publish_proxies(proxies, cx);
                        }
                        if let Some(chat) = chat {
                            match chat {
                                Ok((service, sessions)) => {
                                    app.chat_service = Some(Rc::new(service));
                                    app.chat_sessions = sessions;
                                }
                                Err(error) => {
                                    app.chat_status_message = Some(i18n::string(
                                        if error.chain().any(|e| {
                                            e.to_string().contains("encryption key is unavailable")
                                        }) {
                                            "status.chat_history_key_missing"
                                        } else {
                                            "status.chat_history_unavailable"
                                        },
                                    ))
                                }
                            }
                            app.generations.chat = next_generation(app.generations.chat);
                            cx.notify();
                        }
                    })?;
                    Ok(())
                },
            );
        }
        self.vault_unlocked_at = vault_unlocked_at_after_transition(
            was_unlocked,
            next_status,
            self.vault_unlocked_at,
            Instant::now(),
        );
        self.generations.vault = next_generation(self.generations.vault);
        self.sync_vault_auto_lock_task(cx);
        cx.notify();
    }

    fn reconcile_runtime_persistence(&mut self, cx: &mut Context<Self>) {
        if self.runtime_persisting || self.persistence.suspended() {
            return;
        }
        self.runtime_persisting = true;
        let snapshot = self.port_forward_snapshot.clone();
        let revision = snapshot.revision;
        let store = self.services.session_store.clone();
        let secrets = self.services.secrets.clone();
        let state = cx.entity().downgrade();
        self.persistence.submit(
            cx,
            false,
            move || {
                let _guard = miaominal_secrets::lock_sync_data();
                let store = store.ok_or_else(|| anyhow::anyhow!("session storage unavailable"))?;
                runtime_persistence::durable_runtime_candidate(&store, &secrets, &snapshot)
            },
            move |result, cx| {
                state.update(cx, |app, cx| {
                    app.runtime_persisting = false;
                    let r = match result {
                        Ok(profiles) => {
                            app.runtime_persistence.resolved();
                            app.publish_profiles(profiles, cx);
                            Ok(())
                        }
                        Err(e) => {
                            if app.runtime_persistence.failed() {
                                persistence::warning("forwarding.messages.persistence_pending", cx);
                            }
                            Err(e)
                        }
                    };
                    if app.port_forward_snapshot.revision != revision {
                        app.reconcile_runtime_persistence(cx);
                    }
                    app.ensure_runtime_persistence_retry(cx);
                    r
                })?
            },
        );
    }

    fn ensure_runtime_persistence_retry(&mut self, cx: &mut Context<Self>) {
        if !self.runtime_persistence.pending {
            self.runtime_persistence_retry_task = None;
            return;
        }
        if self.runtime_persistence_retry_task.is_some() {
            return;
        }
        self.runtime_persistence_retry_task = Some(cx.spawn(async move |this, cx| {
            let mut attempt = 0;
            loop {
                cx.background_executor()
                    .timer(runtime_persistence::retry_delay(attempt))
                    .await;
                let resolved = this.update(cx, |state, cx| {
                    if state.runtime_persistence.pending {
                        state.reconcile_runtime_persistence(cx);
                    }
                    let resolved = !state.runtime_persistence.pending;
                    if resolved {
                        state.runtime_persistence_retry_task = None;
                    }
                    resolved
                });
                match resolved {
                    Ok(true) | Err(_) => break,
                    Ok(false) => attempt = attempt.saturating_add(1),
                }
            }
        }));
    }

    fn start_runtime_observers(&mut self, cx: &mut Context<Self>) {
        if self.runtime_observer_task.is_some() {
            return;
        }
        let mut port_forwards = self.services.port_forward_manager.subscribe();
        self.runtime_observer_task = Some(cx.spawn(async move |this, cx| {
            loop {
                if port_forwards.changed().await.is_err() {
                    break;
                }
                let snapshot = port_forwards.borrow_and_update().clone();
                if this
                    .update(cx, |state, cx| {
                        if state.port_forward_snapshot.revision == snapshot.revision {
                            return;
                        }
                        state.port_forward_snapshot = snapshot;
                        state.reconcile_runtime_persistence(cx);
                        state.generations.port_forwards =
                            next_generation(state.generations.port_forwards);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));

        let bridge = self.services.ssh_bridge_service.clone();
        let integration = self.services.open_ssh_integration_service.clone();
        self.bridge_observer_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(500))
                    .await;
                let status = bridge.status();
                let sync_result = integration.last_sync_result();
                let security = bridge.security_snapshot();
                if this
                    .update(cx, |state, cx| {
                        if state.bridge_status == status
                            && state.bridge_sync_result == sync_result
                            && state.bridge_security == security
                        {
                            return;
                        }
                        state.bridge_status = status;
                        state.bridge_sync_result = sync_result;
                        state.bridge_security = security;
                        state.generations.bridge = next_generation(state.generations.bridge);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));

        let bridge = self.services.ssh_bridge_service.clone();

        if let Some(auto_sync) = &self.auto_sync {
            let mut auto_sync_rx = auto_sync.subscribe();
            self.auto_sync_observer_task = Some(cx.spawn(async move |this, cx| {
                loop {
                    if auto_sync_rx.changed().await.is_err() {
                        break;
                    }
                    let snapshot = auto_sync_rx.borrow_and_update().clone();
                    if this
                        .update(cx, |state, cx| {
                            state.apply_auto_sync_snapshot(snapshot, cx);
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
        cx.spawn(async move |_this, _cx| {
            let available = crate::ui::bridge_security_platform::system_auth_available().await;
            bridge.set_system_auth_available(available);
        })
        .detach();
    }

    fn sync_vault_auto_lock_task(&mut self, cx: &mut Context<Self>) {
        self.vault_auto_lock_task = None;
        if self.vault_status != ApplicationVaultStatus::Unlocked {
            return;
        }
        let Some(duration) = self
            .settings_store
            .settings()
            .local_vault_auto_lock_duration
            .duration()
        else {
            return;
        };
        let remaining =
            remaining_vault_auto_lock_duration(duration, self.vault_unlocked_at, Instant::now());

        self.vault_auto_lock_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(remaining).await;
            if let Err(error) = this.update(cx, |state, cx| {
                state.vault_auto_lock_task = None;
                if state.vault_status != ApplicationVaultStatus::Unlocked {
                    return;
                }
                let transition = persistence::lock_transition(state.sync_engine.clone());
                state.commit_local_vault_transition_with_source(
                    transition,
                    ApplicationVaultTransitionSource::AutoLock,
                    cx,
                );
            }) {
                log::debug!("failed to apply application vault auto-lock: {error:?}");
            }
        }));
    }
}

fn newly_observed_auto_sync_intervention<'a>(
    snapshot: &'a AutoSyncSnapshot,
    last_id: &mut Option<String>,
) -> Option<&'a miaominal_services::AutoSyncIntervention> {
    let current_id = snapshot
        .intervention
        .as_ref()
        .map(|intervention| intervention.id.clone());
    if *last_id == current_id {
        return None;
    }
    *last_id = current_id;
    snapshot.intervention.as_ref()
}

fn newly_observed_auto_sync_result<'a>(
    snapshot: &'a AutoSyncSnapshot,
    last_id: &mut Option<u64>,
) -> Option<&'a SyncTaskResult> {
    let result = snapshot.last_result.as_ref()?;
    let current_id = snapshot.last_result_id?;
    if *last_id == Some(current_id) {
        return None;
    }
    *last_id = Some(current_id);
    Some(result)
}

fn vault_unlocked_at_after_transition(
    was_unlocked: bool,
    next_status: ApplicationVaultStatus,
    current: Option<Instant>,
    now: Instant,
) -> Option<Instant> {
    match next_status {
        ApplicationVaultStatus::Unlocked if was_unlocked => current,
        ApplicationVaultStatus::Unlocked => Some(now),
        ApplicationVaultStatus::Disabled | ApplicationVaultStatus::Locked => None,
    }
}

fn remaining_vault_auto_lock_duration(
    duration: std::time::Duration,
    unlocked_at: Option<Instant>,
    now: Instant,
) -> std::time::Duration {
    let elapsed = unlocked_at
        .map(|unlocked_at| now.saturating_duration_since(unlocked_at))
        .unwrap_or_default();
    duration.saturating_sub(elapsed)
}

#[cfg(test)]
fn persist_port_forward_enabled(
    profiles: &mut Vec<SessionProfile>,
    snapshot: &PortForwardManagerSnapshot,
    persist: impl FnOnce(&[SessionProfile]) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let mut candidate = profiles.clone();
    if !reconcile_port_forward_enabled(&mut candidate, snapshot) {
        return Ok(false);
    }
    persist(&candidate)?;
    *profiles = candidate;
    Ok(true)
}

fn reconcile_port_forward_enabled(
    profiles: &mut [SessionProfile],
    snapshot: &PortForwardManagerSnapshot,
) -> bool {
    let mut changed = false;
    for profile in profiles {
        for rule in &mut profile.port_forwarding_rules {
            let enabled = snapshot
                .session(&profile.id, &rule.id)
                .is_some_and(|runtime| port_forward_runtime_should_enable(&runtime.state));
            if rule.enabled != enabled {
                rule.enabled = enabled;
                changed = true;
            }
        }
    }
    changed
}

fn port_forward_runtime_should_enable(state: &miaominal_services::PortForwardRuntimeState) -> bool {
    matches!(
        state,
        miaominal_services::PortForwardRuntimeState::Starting
            | miaominal_services::PortForwardRuntimeState::Running
            | miaominal_services::PortForwardRuntimeState::Reconnecting { .. }
    )
}

fn next_generation(current: u64) -> u64 {
    let next = current.wrapping_add(1);
    if next == 0 { 1 } else { next }
}

fn generations_after_reload(current: ApplicationGenerations) -> ApplicationGenerations {
    ApplicationGenerations {
        catalogs: next_generation(current.catalogs),
        proxies: next_generation(current.proxies),
        snippets: next_generation(current.snippets),
        managed_keys: next_generation(current.managed_keys),
        known_hosts: next_generation(current.known_hosts),
        settings: next_generation(current.settings),
        vault: next_generation(current.vault),
        chat: next_generation(current.chat),
        port_forwards: next_generation(current.port_forwards),
        bridge: next_generation(current.bridge),
        auto_sync: next_generation(current.auto_sync),
    }
}

pub fn initialize_application_state(runtime: TokioHandle, cx: &mut App) {
    #[cfg(not(test))]
    miaominal_agent::catalog::start(&runtime);
    if cx.has_global::<GlobalApplicationState>() {
        return;
    }
    crate::ui::components::prompt::install(cx);
    let state = cx.new(|_| ApplicationState::load(runtime));
    state.update(cx, |state, cx| state.start_runtime_observers(cx));
    cx.set_global(GlobalApplicationState(state));
    miaominal_settings::sync_component_theme(cx);
}

pub(crate) fn rebuild(
    cx: &mut App,
    runtime: TokioHandle,
    prepare: impl FnOnce(Option<AppServices>) -> anyhow::Result<()> + Send + 'static,
) -> persistence::Commit<()> {
    persistence::exclusive(
        cx,
        move |services| {
            prepare(services)?;
            Ok(Some(ApplicationState::read_data(runtime)))
        },
        |data, cx| {
            let data = data.take().expect("single rebuild completion");
            application_state(cx).update(cx, |app, cx| app.reload(data, cx));
            miaominal_settings::sync_component_theme(cx);
        },
    )
    .map(|_| Ok(()))
}

pub fn reload_application_state(runtime: TokioHandle, cx: &mut App) {
    if !cx.has_global::<GlobalApplicationState>() {
        initialize_application_state(runtime, cx);
        return;
    }
    let result = rebuild(cx, runtime, |_| Ok(()));
    cx.spawn(async move |cx| {
        if result.result().await.is_err() {
            cx.update(|cx| persistence::warning("persistence.failed", cx));
        }
    })
    .detach();
}

impl Drop for ApplicationState {
    fn drop(&mut self) {
        if let Some(auto_sync) = &self.auto_sync {
            auto_sync.shutdown();
        }
        self.services.port_forward_manager.stop_all();
        self.services.rdp_service.stop_all();
        #[cfg(feature = "embedded-vnc")]
        self.services.vnc_service.stop_all();
    }
}

pub(crate) fn application_state(cx: &App) -> Entity<ApplicationState> {
    cx.global::<GlobalApplicationState>().0.clone()
}

struct ApplicationProfileCommitter {
    state: WeakEntity<ApplicationState>,
}

impl ProfileCommitter for ApplicationProfileCommitter {
    fn commit(
        &self,
        cx: &mut App,
        operation: ProfileCommitOperation,
    ) -> persistence::Commit<Vec<SessionProfile>> {
        let state = self.state.clone();
        let Some(app) = state.upgrade() else {
            return persistence::Commit::ready(Err(anyhow::anyhow!("application unavailable")));
        };
        let app = app.read(cx);
        let queue = app.persistence.clone();
        let store = app.services.session_store.clone();
        let secrets = app.services.secrets.clone();
        queue.submit(
            cx,
            true,
            move || {
                let _guard = miaominal_secrets::lock_sync_data();
                let store = store.ok_or_else(|| anyhow::anyhow!("session storage unavailable"))?;
                operation(store.load(&secrets)?)
            },
            move |result, cx| {
                let profiles = result?;
                state.update(cx, |app, cx| {
                    app.publish_profiles(profiles, cx);
                    app.preview_profiles()
                })
            },
        )
    }
}

pub(crate) fn profile_commit_port(cx: &App) -> ProfileCommitPort {
    ProfileCommitPort::new(Rc::new(ApplicationProfileCommitter {
        state: application_state(cx).downgrade(),
    }))
}

fn newly_observed_capability_notice<'a>(
    snapshot: &'a AutoSyncSnapshot,
    previous: &mut Option<String>,
) -> Option<&'a str> {
    let id = snapshot.capability_notice_id.as_deref();
    let changed = id.is_some() && id != previous.as_deref();
    if id.is_some() {
        *previous = snapshot.capability_notice_id.clone();
    }
    changed.then_some(id).flatten()
}

pub(crate) fn webdav_capability_summary(
    report: &miaominal_sync::capability::CapabilityReport,
    enabled: bool,
) -> String {
    use miaominal_sync::capability::{CapabilityReason as Reason, CapabilityState as State};
    let key = match report.state {
        State::Unchecked => "settings.sync.capability.unchecked",
        State::Checking => "settings.sync.capability.checking",
        State::Supported => "settings.sync.capability.supported",
        State::Unsupported if enabled => "settings.sync.capability.unsupported_paused",
        State::Unsupported => "settings.sync.capability.unsupported",
        State::Incomplete => match report.reason {
            Some(Reason::Network) => "settings.sync.capability.network",
            Some(Reason::Authentication) => "settings.sync.capability.authentication",
            Some(Reason::Permission) => "settings.sync.capability.permission",
            Some(Reason::Redirect) => "settings.sync.capability.redirect",
            Some(Reason::Cleanup) => "settings.sync.capability.cleanup",
            Some(Reason::Cancelled) => "settings.sync.capability.cancelled",
            Some(Reason::Configuration) => "settings.sync.capability.configuration",
            _ => "settings.sync.capability.incomplete",
        },
    };
    let mut text = i18n::string(key);
    if report.state == State::Unsupported {
        use miaominal_sync::capability::EtagKind;
        let reason = match report.reason {
            Some(Reason::VersionUnavailable) => match report.etag_kind {
                EtagKind::Weak => "settings.sync.capability.reason_weak",
                EtagKind::Missing => "settings.sync.capability.reason_missing",
                _ => "settings.sync.capability.reason_invalid",
            },
            Some(Reason::ConditionalRead) => "settings.sync.capability.reason_read",
            _ => "settings.sync.capability.reason_write",
        };
        text = format!("{} {text}", i18n::string(reason));
    }
    if let Some(status) = report.http_status.filter(|status| *status != 0) {
        text.push_str(&format!(" (HTTP {status})"));
    }
    match &report.cleanup_file {
        Some(file) => format!("{text} {file}"),
        None => text,
    }
}

pub(crate) fn snippet_catalog_port(cx: &App) -> crate::ui::contracts::snippets::SnippetCatalogPort {
    snippets::port(cx)
}

fn persist_connection_time(
    store: &miaominal_storage::config_store::store::SessionStore,
    secrets: &SecretStore,
    id: &str,
    at: u64,
) -> anyhow::Result<bool> {
    let _guard = miaominal_secrets::lock_sync_data();
    let mut latest = store.load(secrets)?;
    let changed = catalog::update_connection_time(&mut latest, id, at);
    if changed {
        store.save(&latest)?;
    }
    Ok(changed)
}

#[cfg(feature = "embedded-vnc")]
pub(crate) fn vnc_service(cx: &App) -> miaominal_services::VncService {
    application_state(cx).read(cx).services.vnc_service.clone()
}

#[cfg(feature = "embedded-rdp")]
pub(crate) fn rdp_service(cx: &App) -> miaominal_services::RdpService {
    application_state(cx).read(cx).services.rdp_service.clone()
}

pub(crate) fn clear_managed_key_profile_references(
    profiles: &mut [SessionProfile],
    key_id: &str,
) -> bool {
    use miaominal_core::profile::AuthMethod;
    let mut changed = false;
    for profile in profiles {
        if profile.managed_key_id == key_id {
            profile.managed_key_id.clear();
            if profile.auth_method == Some(AuthMethod::ManagedKey) {
                profile.auth_method = Some(AuthMethod::Password);
            }
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use miaominal_core::profile::{PortForwardKind, PortForwardRule};
    use miaominal_services::{PortForwardKey, PortForwardRuntimeSnapshot, PortForwardRuntimeState};
    use std::time::Duration;

    #[test]
    fn connection_time_preserves_edits_and_ignores_stale_or_deleted_hosts() {
        let dir = tempfile::tempdir().unwrap();
        let store = miaominal_storage::config_store::store::SessionStore::with_path(
            dir.path().join("sessions.toml"),
        );
        let secrets = SecretStore::new_locked_vault();
        let mut profile = profile_with_enabled_forward();
        let id = profile.id.clone();
        profile.host = "edited.example".into();
        store.save(&[profile.clone()]).unwrap();
        assert!(persist_connection_time(&store, &secrets, &id, 42).unwrap());
        assert!(!persist_connection_time(&store, &secrets, &id, 37).unwrap());
        profile.last_connected_at = Some(42);
        assert_eq!(store.load(&secrets).unwrap(), vec![profile]);
        store.save(&[]).unwrap();
        assert!(!persist_connection_time(&store, &secrets, &id, 99).unwrap());
        assert!(store.load(&secrets).unwrap().is_empty());
    }

    #[test]
    fn capability_notices_are_deduplicated_across_snapshot_updates() {
        let mut snapshot = intervention_snapshot(None);
        snapshot.capability_notice_id = Some("pause-one".into());
        let mut previous = None;
        assert_eq!(
            newly_observed_capability_notice(&snapshot, &mut previous),
            Some("pause-one")
        );
        snapshot.revision += 1;
        assert_eq!(
            newly_observed_capability_notice(&snapshot, &mut previous),
            None
        );
        snapshot.capability_notice_id = None;
        assert_eq!(
            newly_observed_capability_notice(&snapshot, &mut previous),
            None
        );
        snapshot.capability_notice_id = Some("pause-one".into());
        assert_eq!(
            newly_observed_capability_notice(&snapshot, &mut previous),
            None
        );
        snapshot.capability_notice_id = Some("pause-two".into());
        assert_eq!(
            newly_observed_capability_notice(&snapshot, &mut previous),
            Some("pause-two")
        );
    }

    fn intervention_snapshot(id: Option<&str>) -> AutoSyncSnapshot {
        AutoSyncSnapshot {
            capability: Default::default(),
            capability_notice_id: None,
            updated_config: None,
            revision: 1,
            enabled: true,
            phase: if id.is_some() {
                miaominal_services::AutoSyncPhase::PullRequired
            } else {
                miaominal_services::AutoSyncPhase::Watching
            },
            message: None,
            last_result: None,
            last_result_id: None,
            dirty: id.is_some(),
            retry_at_unix: None,
            intervention: id.map(|id| miaominal_services::AutoSyncIntervention {
                id: id.into(),
                reason: miaominal_sync::SyncInterventionReason::BothSidesChanged,
                remote_at: Some(1),
            }),
        }
    }

    #[test]
    fn auto_sync_interventions_emit_once_per_lifecycle() {
        let mut last_id = None;
        let first = intervention_snapshot(Some("conflict-1"));
        assert!(newly_observed_auto_sync_intervention(&first, &mut last_id).is_some());
        assert!(newly_observed_auto_sync_intervention(&first, &mut last_id).is_none());

        let clear = intervention_snapshot(None);
        assert!(newly_observed_auto_sync_intervention(&clear, &mut last_id).is_none());
        assert!(last_id.is_none());

        let second = intervention_snapshot(Some("conflict-2"));
        assert!(newly_observed_auto_sync_intervention(&second, &mut last_id).is_some());
    }

    #[test]
    fn auto_sync_results_apply_once_per_result_id() {
        let result = SyncTaskResult {
            status: miaominal_sync::SyncStatus::Pulled { at: 1 },
            updated_config: miaominal_sync::SyncConfig::default(),
            reload: None,
        };
        let mut snapshot = intervention_snapshot(None);
        snapshot.last_result = Some(result.clone());
        snapshot.last_result_id = Some(1);
        let mut last_id = None;

        assert!(newly_observed_auto_sync_result(&snapshot, &mut last_id).is_some());
        snapshot.revision += 1;
        snapshot.phase = miaominal_services::AutoSyncPhase::Pulling;
        assert!(newly_observed_auto_sync_result(&snapshot, &mut last_id).is_none());

        snapshot.last_result = Some(result);
        snapshot.last_result_id = Some(2);
        assert!(newly_observed_auto_sync_result(&snapshot, &mut last_id).is_some());
    }

    fn profile_with_enabled_forward() -> SessionProfile {
        let mut profile = SessionProfile::blank("profile", 1);
        profile.port_forwarding_rules.push(PortForwardRule {
            icon: None,
            is_favorite: false,
            id: "rule".into(),
            label: "Forward".into(),
            kind: PortForwardKind::Local,
            listen_host: "127.0.0.1".into(),
            listen_port: 1000,
            target_host: "127.0.0.1".into(),
            target_port: 2000,
            enabled: true,
        });
        profile
    }

    fn port_forward_snapshot(state: PortForwardRuntimeState) -> PortForwardManagerSnapshot {
        PortForwardManagerSnapshot {
            sessions: vec![PortForwardRuntimeSnapshot {
                key: PortForwardKey::new("profile", "rule"),
                profile_name: "Profile".into(),
                rule: profile_with_enabled_forward()
                    .port_forwarding_rules
                    .remove(0),
                state,
                status_message: String::new(),
                bound_port: None,
                log: Vec::new(),
                prompt: None,
                revision: 1,
            }],
            revision: 1,
        }
    }

    #[test]
    fn vault_unlock_timestamp_is_fixed_until_the_vault_locks() {
        let first_unlock = Instant::now();
        let later = first_unlock + Duration::from_secs(60);

        assert_eq!(
            vault_unlocked_at_after_transition(
                true,
                ApplicationVaultStatus::Unlocked,
                Some(first_unlock),
                later,
            ),
            Some(first_unlock)
        );
        assert_eq!(
            vault_unlocked_at_after_transition(
                false,
                ApplicationVaultStatus::Unlocked,
                None,
                later,
            ),
            Some(later)
        );
        assert_eq!(
            vault_unlocked_at_after_transition(
                true,
                ApplicationVaultStatus::Locked,
                Some(first_unlock),
                later,
            ),
            None
        );
    }

    #[test]
    fn initial_vault_status_requires_creation_for_missing_portable_vault() {
        assert_eq!(
            initial_application_vault_status(
                true,
                Some(miaominal_paths::CredentialPolicy::LocalVaultRequired),
                Ok(false),
            ),
            ApplicationVaultStatus::Disabled
        );
    }

    #[test]
    fn initial_vault_status_locks_existing_portable_vault() {
        assert_eq!(
            initial_application_vault_status(
                true,
                Some(miaominal_paths::CredentialPolicy::LocalVaultRequired),
                Ok(true),
            ),
            ApplicationVaultStatus::Locked
        );
    }

    #[test]
    fn initial_vault_status_preserves_non_portable_behavior() {
        assert_eq!(
            initial_application_vault_status(
                false,
                Some(miaominal_paths::CredentialPolicy::SystemKeyring),
                Ok(false),
            ),
            ApplicationVaultStatus::Disabled
        );
        assert_eq!(
            initial_application_vault_status(
                true,
                Some(miaominal_paths::CredentialPolicy::SystemKeyring),
                Ok(false),
            ),
            ApplicationVaultStatus::Locked
        );
    }

    #[test]
    fn initial_vault_status_fails_closed_when_store_inspection_fails() {
        assert_eq!(
            initial_application_vault_status(
                true,
                Some(miaominal_paths::CredentialPolicy::LocalVaultRequired),
                Err(()),
            ),
            ApplicationVaultStatus::Locked
        );
    }

    #[test]
    fn auto_lock_reschedule_uses_time_remaining_from_first_unlock() {
        let unlocked_at = Instant::now();
        let now = unlocked_at + Duration::from_secs(90);

        assert_eq!(
            remaining_vault_auto_lock_duration(Duration::from_secs(300), Some(unlocked_at), now,),
            Duration::from_secs(210)
        );
    }

    #[test]
    fn failed_runtime_persistence_keeps_committed_catalog_and_retries_without_republishing() {
        let mut profiles = vec![profile_with_enabled_forward()];
        let original = profiles.clone();
        let snapshot = port_forward_snapshot(PortForwardRuntimeState::Stopped);
        assert!(
            persist_port_forward_enabled(&mut profiles, &snapshot, |_| Err(anyhow::anyhow!(
                "disk unavailable"
            )))
            .is_err()
        );
        assert_eq!(profiles, original);
        assert!(persist_port_forward_enabled(&mut profiles, &snapshot, |_| Ok(())).unwrap());
        assert!(!profiles[0].port_forwarding_rules[0].enabled);
        assert!(
            !persist_port_forward_enabled(&mut profiles, &snapshot, |_| panic!(
                "unchanged snapshot must not persist again"
            ))
            .unwrap()
        );
    }

    #[test]
    fn terminal_port_forward_state_clears_persisted_enabled_flag() {
        let mut profiles = vec![profile_with_enabled_forward()];
        let snapshot = port_forward_snapshot(PortForwardRuntimeState::Stopped);

        assert!(reconcile_port_forward_enabled(&mut profiles, &snapshot));
        assert!(!profiles[0].port_forwarding_rules[0].enabled);
    }

    #[test]
    fn active_port_forward_state_preserves_enabled_flag() {
        let mut profiles = vec![profile_with_enabled_forward()];
        let snapshot = port_forward_snapshot(PortForwardRuntimeState::Running);

        assert!(!reconcile_port_forward_enabled(&mut profiles, &snapshot));
        assert!(profiles[0].port_forwarding_rules[0].enabled);
    }

    #[test]
    fn active_port_forward_state_restores_enabled_flag_after_sync_reload() {
        let mut profile = profile_with_enabled_forward();
        profile.port_forwarding_rules[0].enabled = false;
        let mut profiles = vec![profile];
        let snapshot = port_forward_snapshot(PortForwardRuntimeState::Running);

        assert!(reconcile_port_forward_enabled(&mut profiles, &snapshot));
        assert!(profiles[0].port_forwarding_rules[0].enabled);
    }

    #[test]
    fn stopping_port_forward_state_does_not_restore_enabled_flag() {
        let mut profiles = vec![profile_with_enabled_forward()];
        let snapshot = port_forward_snapshot(PortForwardRuntimeState::Stopping);

        assert!(reconcile_port_forward_enabled(&mut profiles, &snapshot));
        assert!(!profiles[0].port_forwarding_rules[0].enabled);
    }

    #[test]
    fn reload_advances_every_application_generation() {
        let current = ApplicationGenerations {
            catalogs: 10,
            proxies: 10,
            snippets: 10,
            managed_keys: 10,
            known_hosts: 10,
            settings: 20,
            vault: 30,
            chat: 40,
            port_forwards: 50,
            bridge: 60,
            auto_sync: 70,
        };

        assert_eq!(
            generations_after_reload(current),
            ApplicationGenerations {
                catalogs: 11,
                proxies: 11,
                snippets: 11,
                managed_keys: 11,
                known_hosts: 11,
                settings: 21,
                vault: 31,
                chat: 41,
                port_forwards: 51,
                bridge: 61,
                auto_sync: 71,
            }
        );
    }

    #[test]
    fn credential_policy_errors_select_clear_unavailable_chat_action() {
        assert_eq!(
            vault_chat_refresh_action(Ok(miaominal_paths::CredentialPolicy::LocalVaultRequired)),
            VaultChatRefreshAction::RefreshLocalVault
        );
        assert_eq!(
            vault_chat_refresh_action(Ok(miaominal_paths::CredentialPolicy::SystemKeyring)),
            VaultChatRefreshAction::Preserve
        );
        assert_eq!(
            vault_chat_refresh_action(Err(())),
            VaultChatRefreshAction::ClearUnavailable
        );
    }
}

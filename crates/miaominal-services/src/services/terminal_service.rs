use miaominal_core::profile::SessionProfile;
use miaominal_core::proxy::ProxyProfile;
use miaominal_secrets::SecretStore;
use miaominal_ssh::{self as ssh, SessionConnection};
use miaominal_storage::known_hosts_store::KnownHostsStore;
use tokio::runtime::Handle as TokioHandle;

#[derive(Clone)]
pub struct TerminalService {
    runtime: TokioHandle,
    secrets: SecretStore,
    known_hosts: KnownHostsStore,
}

impl TerminalService {
    pub fn new(runtime: TokioHandle, secrets: SecretStore, known_hosts: KnownHostsStore) -> Self {
        Self {
            runtime,
            secrets,
            known_hosts,
        }
    }

    /// Remote terminals support only SSH and Telnet. Reject stale requests before
    /// hydrating secrets: a saved ID may now belong to a remote desktop.
    pub fn start_session(
        &self,
        profile: SessionProfile,
        mut all_profiles: Vec<SessionProfile>,
        all_proxies: Vec<ProxyProfile>,
        columns: usize,
        lines: usize,
        monitoring_enabled: bool,
    ) -> SessionConnection {
        if !(profile.is_ssh() || profile.is_telnet())
            || all_profiles
                .iter()
                .any(|saved| saved.id == profile.id && saved.kind != profile.kind)
        {
            let channels = ssh::session_channels();
            let _ = channels.events.try_send(ssh::SessionEvent::Error(
                "A remote terminal requires a matching SSH or Telnet profile".into(),
            ));
            let _ = channels.events.try_send(ssh::SessionEvent::Closed);
            return channels.connection;
        }
        if profile.is_telnet() {
            let profile = ssh::hydrate_profile_from_secrets(profile, &self.secrets);
            return crate::telnet_session::start_telnet_session(
                &self.runtime,
                profile,
                all_proxies,
                self.secrets.clone(),
                columns,
                lines,
            );
        }
        // SSH only needs the subset eligible as jump hosts.
        all_profiles.retain(SessionProfile::is_ssh);
        ssh::start_session(
            &self.runtime,
            profile,
            all_profiles,
            all_proxies,
            self.secrets.clone(),
            self.known_hosts.clone(),
            columns,
            lines,
            monitoring_enabled,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use miaominal_secrets::{
        APP_CREDENTIAL_SERVICE, CredentialStore, ProtectedPassphrase, VaultCredentialBackend,
        set_vault_test_parameters,
    };
    use miaominal_storage::known_hosts_store::KnownHostsStore;
    use std::fs;

    #[test]
    fn hydrate_profile_loads_stored_password_and_passphrase() {
        set_vault_test_parameters();
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime should start");
        let _runtime_guard = runtime.enter();
        let path = std::env::temp_dir().join(format!(
            "miaominal-terminal-service-{}.json",
            uuid::Uuid::new_v4()
        ));
        let credentials = CredentialStore::with_backend(
            APP_CREDENTIAL_SERVICE,
            VaultCredentialBackend::new_with_path(
                path.clone(),
                ProtectedPassphrase::try_from_string("passphrase".to_string())
                    .expect("test passphrase should use protected memory"),
            ),
        );
        let secrets = SecretStore::with_credentials(credentials);
        secrets
            .set(
                "session-1",
                miaominal_secrets::SecretKind::Password,
                "hunter2",
            )
            .expect("password should save");
        secrets
            .set(
                "session-1",
                miaominal_secrets::SecretKind::Passphrase,
                "secret",
            )
            .expect("passphrase should save");

        let _known_hosts =
            KnownHostsStore::with_path(std::env::temp_dir().join("terminal-service-known-hosts"));
        let mut profile = SessionProfile::blank("session-1", 1);
        profile.has_stored_password = true;
        profile.has_stored_passphrase = true;

        let hydrated = ssh::hydrate_profile_from_secrets(profile, &secrets);

        assert_eq!(hydrated.password, "hunter2");
        assert_eq!(hydrated.passphrase, "secret");

        cleanup_test_vault(&path);
    }

    fn cleanup_test_vault(path: &std::path::Path) {
        let _ = fs::remove_file(path);
        let mut lock_path = path.as_os_str().to_os_string();
        lock_path.push(".lock");
        let _ = fs::remove_file(std::path::PathBuf::from(lock_path));
    }
}

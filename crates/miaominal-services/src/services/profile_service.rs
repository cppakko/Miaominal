use anyhow::{Result, anyhow};
use miaominal_core::profile::{
    ImportIssue, ImportedBatch, RdpConnectionMode, SessionProfile, VncConnectionMode,
};
use miaominal_secrets::{SecretKind, SecretStore, StoredProfileSecrets};
use miaominal_storage::config_store::store::SessionStore;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpsertProfileOutcome {
    Inserted { index: usize },
    Updated { index: usize },
}

#[derive(Debug, Clone)]
pub struct DeleteProfileOutcome {
    pub removed: SessionProfile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedProfilesResult {
    pub imported_count: usize,
    pub issues: Vec<ImportIssue>,
}

impl ImportedProfilesResult {
    pub fn warning_count(&self) -> usize {
        self.issues.len()
    }
}

#[derive(Clone, Debug)]
pub struct ProfileService {
    session_store: Option<SessionStore>,
    secrets: SecretStore,
}

impl ProfileService {
    pub fn new(session_store: Option<SessionStore>, secrets: SecretStore) -> Self {
        Self {
            session_store,
            secrets,
        }
    }

    pub fn parse_tags(tags_text: &str) -> Vec<String> {
        let mut tags = Vec::new();

        for tag in tags_text
            .split(',')
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
        {
            if tags
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(tag))
            {
                continue;
            }

            tags.push(tag.to_string());
        }

        tags
    }

    pub fn commit_profile_secrets(&self, profile: &SessionProfile) -> Result<()> {
        let _sync_guard = miaominal_secrets::lock_sync_data();
        if !profile.is_local() && !profile.password.is_empty() {
            self.secrets
                .set(&profile.id, SecretKind::Password, &profile.password)?;
        }
        if profile.is_ssh() && !profile.passphrase.is_empty() {
            self.secrets
                .set(&profile.id, SecretKind::Passphrase, &profile.passphrase)?;
        }
        Ok(())
    }

    pub fn rollback_imported_profile_secrets(&self, profile_ids: &[String]) {
        for profile_id in profile_ids {
            self.secrets.delete_all(profile_id);
        }
    }

    pub fn persist_sessions(&self, sessions: &[SessionProfile]) -> Result<()> {
        let _sync_guard = miaominal_secrets::lock_sync_data();
        let store = self
            .session_store
            .as_ref()
            .ok_or_else(|| anyhow!("profile store unavailable"))?;
        store.save(sessions)
    }

    /// Commit a profile's credentials and session metadata as one local sync
    /// transaction. The outer gate prevents payload readers from observing a
    /// new credential paired with the previous sessions document.
    pub fn save_profile(
        &self,
        sessions: &mut Vec<SessionProfile>,
        selected_profile: &mut Option<usize>,
        mut profile: SessionProfile,
    ) -> Result<UpsertProfileOutcome> {
        let _sync_guard = miaominal_secrets::lock_sync_data();
        let previous_selection = *selected_profile;
        let previous = previous_selection.and_then(|index| sessions.get(index));
        if profile.id.trim().is_empty()
            || (previous_selection.is_some() && previous.is_none_or(|old| old.id != profile.id))
            || sessions.iter().enumerate().any(|(index, old)| {
                Some(index) != previous_selection && old.id.eq_ignore_ascii_case(&profile.id)
            })
        {
            return Err(anyhow!("invalid or conflicting host ID"));
        }
        if profile.is_vnc() {
            profile = prepare_vnc_profile(profile, sessions)?;
            if previous.is_none() {
                profile.id = format!("vnc-{}", uuid::Uuid::new_v4());
            }
        } else if profile.is_rdp() {
            profile = prepare_rdp_profile(profile, previous, sessions)?;
        } else {
            profile.rdp = None;
            profile.vnc = None;
        }
        let previous_secrets = self.secrets.get_profile_secrets(&profile.id)?;
        let same_protocol = previous.is_some_and(|old| old.kind == profile.kind);
        let changed_vnc_target = profile.is_vnc()
            && previous.is_some_and(|old| same_protocol && !old.same_vnc_target(&profile));
        if let Some(old) = previous.filter(|_| !same_protocol || changed_vnc_target) {
            // A revealed password or a hydrated profile may have been copied
            // into the new draft. Never silently reuse that value across protocols.
            for value in [&profile.password, &profile.passphrase] {
                if !value.is_empty()
                    && (value == &old.password
                        || value == &old.passphrase
                        || previous_secrets.password.as_ref() == Some(value)
                        || previous_secrets.passphrase.as_ref() == Some(value))
                {
                    return Err(anyhow!(
                        "clear the previous credentials before changing protocol or target"
                    ));
                }
            }
        }
        // A running SSH forward can retry with an old profile snapshot. Never put
        // a desktop password into the slot its worker can still read (or vice versa).
        let retired_id = previous
            .filter(|old| {
                !same_protocol && (old.is_remote_desktop() || profile.is_remote_desktop())
            })
            .map(|old| old.id.clone());
        let empty = StoredProfileSecrets::default();
        let destination = if let Some(old_id) = &retired_id {
            let prefix = if profile.is_vnc() {
                "vnc"
            } else if profile.is_rdp() {
                "rdp"
            } else {
                "session"
            };
            profile.id = format!("{prefix}-{}", uuid::Uuid::new_v4());
            profile.last_connected_at = None;
            if self.secrets.get_profile_secrets(&profile.id)? != empty {
                return Err(anyhow!("the new host credential slot is already in use"));
            }
            self.clear_profile_slots(old_id, &previous_secrets)?;
            &empty
        } else {
            &previous_secrets
        };

        let same_kind = previous.filter(|_| same_protocol && !changed_vnc_target);
        let mut updated = sessions.clone();
        let mut selection = previous_selection;
        let result = self
            .save_credentials(&mut profile, same_kind, destination)
            .and_then(|()| {
                let outcome = self.upsert_profile(&mut updated, &mut selection, profile.clone());
                self.persist_sessions(&updated)?;
                Ok(outcome)
            });
        match result {
            Ok(outcome) => {
                *sessions = updated;
                *selected_profile = selection;
                Ok(outcome)
            }
            Err(error) => {
                let cleanup = self.restore_profile_secrets(&profile.id, destination);
                let restore = match retired_id {
                    Some(id) => self.restore_profile_secrets(&id, &previous_secrets),
                    None => Ok(()),
                };
                match cleanup.and(restore) {
                    Ok(()) => Err(error),
                    Err(rollback_error) => Err(crate::rollback_failure(anyhow!(
                        "failed to save profile: {error:#}; credential rollback also failed: {rollback_error:#}"
                    ))),
                }
            }
        }
    }

    fn save_credentials(
        &self,
        profile: &mut SessionProfile,
        same_kind: Option<&SessionProfile>,
        stored: &StoredProfileSecrets,
    ) -> Result<()> {
        // Empty inputs can keep a slot only if the existing same-protocol host
        // actually owns it. Numeric IDs can have orphaned keyring entries.
        if profile.is_local() {
            profile.password.clear();
        }
        if !profile.is_ssh() {
            profile.passphrase.clear();
        }
        let keep_password = !profile.is_local()
            && same_kind.is_some_and(|old| old.has_stored_password)
            && stored.password.is_some();
        let keep_passphrase = profile.is_ssh()
            && same_kind.is_some_and(|old| old.has_stored_passphrase)
            && stored.passphrase.is_some();
        if (same_kind.is_none() || profile.is_local())
            && profile.password.is_empty()
            && stored.password.is_some()
        {
            self.secrets.delete(&profile.id, SecretKind::Password)?;
        }
        if (same_kind.is_none() || !profile.is_ssh())
            && profile.passphrase.is_empty()
            && stored.passphrase.is_some()
        {
            self.secrets.delete(&profile.id, SecretKind::Passphrase)?;
        }
        self.commit_profile_secrets(profile)?;
        profile.has_stored_password = keep_password || !profile.password.is_empty();
        profile.has_stored_passphrase = keep_passphrase || !profile.passphrase.is_empty();
        // The shared host catalog holds metadata only. Connections hydrate on demand.
        profile.password.clear();
        profile.passphrase.clear();
        Ok(())
    }

    fn restore_profile_secrets(
        &self,
        profile_id: &str,
        previous: &StoredProfileSecrets,
    ) -> Result<()> {
        let password = restore_secret(
            &self.secrets,
            profile_id,
            SecretKind::Password,
            previous.password.as_deref(),
        );
        let passphrase = restore_secret(
            &self.secrets,
            profile_id,
            SecretKind::Passphrase,
            previous.passphrase.as_deref(),
        );
        password.and(passphrase)
    }

    pub fn next_profile_id(&self, sessions: &[SessionProfile]) -> String {
        // A deleted SSH entry must not silently rebind a desktop tunnel to a
        // newly created, unrelated host that reused the same numeric ID.
        let existing_ids: HashSet<_> = sessions
            .iter()
            .map(|profile| profile.id.as_str())
            .chain(sessions.iter().filter_map(SessionProfile::desktop_ssh_id))
            .map(str::to_ascii_lowercase)
            .collect();
        let mut next = sessions.len() + 1;
        loop {
            let candidate = format!("session-{next}");
            if !existing_ids.contains(candidate.as_str()) {
                return candidate;
            }
            next += 1;
        }
    }

    pub fn upsert_profile(
        &self,
        sessions: &mut Vec<SessionProfile>,
        selected_profile: &mut Option<usize>,
        profile: SessionProfile,
    ) -> UpsertProfileOutcome {
        if let Some(index) = *selected_profile
            && index < sessions.len()
        {
            sessions[index] = profile;
            return UpsertProfileOutcome::Updated { index };
        }

        sessions.push(profile);
        let index = sessions.len() - 1;
        *selected_profile = Some(index);
        UpsertProfileOutcome::Inserted { index }
    }

    pub fn duplicate_profile(
        &self,
        sessions: &mut Vec<SessionProfile>,
        index: usize,
        duplicate_name: String,
    ) -> Option<SessionProfile> {
        if index >= sessions.len() {
            return None;
        }

        let mut duplicated = sessions[index].clone();
        // Duplicating is a metadata-only operation. Use a fresh slot even if a
        // deleted profile left credentials behind under a reusable numeric ID.
        let prefix = if duplicated.is_vnc() {
            "vnc"
        } else {
            "session"
        };
        duplicated.id = format!("{prefix}-{}", uuid::Uuid::new_v4());
        duplicated.password.clear();
        duplicated.passphrase.clear();
        duplicated.has_stored_password = false;
        duplicated.has_stored_passphrase = false;
        // Device access is granted to a single profile, not to its copies.
        if let Some(settings) = duplicated.rdp.as_mut().and_then(|r| r.desktop.as_mut()) {
            settings.microphone = false;
            settings.camera = false;
        }
        duplicated.name = duplicate_name;
        duplicated.is_favorite = false;
        duplicated.last_connected_at = None;

        let insert_at = index + 1;
        sessions.insert(insert_at, duplicated.clone());
        Some(duplicated)
    }

    pub fn delete_profile(
        &self,
        sessions: &mut Vec<SessionProfile>,
        selected_profile: &mut Option<usize>,
        index: usize,
    ) -> Option<DeleteProfileOutcome> {
        let _sync_guard = miaominal_secrets::lock_sync_data();
        let profile = sessions.get(index)?;
        if profile.is_remote_desktop() {
            // Keep the host if its password cannot be removed.
            self.delete_profile_credentials(&profile.id).ok()?;
        } else {
            self.secrets.delete_all(&profile.id);
        }
        Some(remove_profile(sessions, selected_profile, index))
    }

    fn delete_profile_credentials(&self, profile_id: &str) -> Result<StoredProfileSecrets> {
        let previous = self.secrets.get_profile_secrets(profile_id)?;
        self.clear_profile_slots(profile_id, &previous)?;
        Ok(previous)
    }

    fn clear_profile_slots(&self, profile_id: &str, previous: &StoredProfileSecrets) -> Result<()> {
        for (kind, stored) in [
            (SecretKind::Password, previous.password.is_some()),
            (SecretKind::Passphrase, previous.passphrase.is_some()),
        ] {
            if stored && let Err(error) = self.secrets.delete(profile_id, kind) {
                return match self.restore_profile_secrets(profile_id, previous) {
                    Ok(()) => Err(error),
                    Err(rollback_error) => Err(crate::rollback_failure(anyhow!(
                        "failed to delete profile credentials: {error:#}; restoring the previous credentials also failed: {rollback_error:#}"
                    ))),
                };
            }
        }
        Ok(())
    }

    /// Delete profile credentials and session metadata under one sync-data
    /// gate. Both the in-memory list and credentials are restored if the
    /// sessions document cannot be committed.
    pub fn delete_and_persist_profile(
        &self,
        sessions: &mut Vec<SessionProfile>,
        selected_profile: &mut Option<usize>,
        index: usize,
    ) -> Result<Option<DeleteProfileOutcome>> {
        if index >= sessions.len() {
            return Ok(None);
        }

        let _sync_guard = miaominal_secrets::lock_sync_data();
        let previous_sessions = sessions.clone();
        let previous_selection = *selected_profile;
        let profile_id = sessions[index].id.clone();
        let previous_secrets = self.delete_profile_credentials(&profile_id)?;
        let outcome = remove_profile(sessions, selected_profile, index);

        if let Err(error) = self.persist_sessions(sessions) {
            *sessions = previous_sessions;
            *selected_profile = previous_selection;
            return match self.restore_profile_secrets(&profile_id, &previous_secrets) {
                Ok(()) => Err(error),
                Err(rollback_error) => Err(crate::rollback_failure(anyhow!(
                    "failed to persist profile deletion: {error:#}; restoring the previous credentials also failed: {rollback_error:#}"
                ))),
            };
        }

        Ok(Some(outcome))
    }

    pub fn import_profiles(
        &self,
        existing_sessions: &mut Vec<SessionProfile>,
        batch: ImportedBatch,
    ) -> Result<ImportedProfilesResult> {
        let _sync_guard = miaominal_secrets::lock_sync_data();
        let ImportedBatch { sessions, issues } = batch;
        let imported_count = sessions.len();
        let mut staged_profiles = Vec::with_capacity(imported_count);

        for draft in sessions {
            let profile_id = format!("session-{}", uuid::Uuid::new_v4());
            staged_profiles.push(draft.into_session_profile(profile_id));
        }

        let mut committed_secret_ids = Vec::new();
        for profile in &mut staged_profiles {
            if profile.has_stored_password || profile.has_stored_passphrase {
                committed_secret_ids.push(profile.id.clone());
            }

            if let Err(error) = self.commit_profile_secrets(profile) {
                self.rollback_imported_profile_secrets(&committed_secret_ids);
                return Err(error);
            }
            profile.password.clear();
            profile.passphrase.clear();
        }

        let original_len = existing_sessions.len();
        existing_sessions.extend(staged_profiles);
        if let Err(error) = self.persist_sessions(existing_sessions) {
            existing_sessions.truncate(original_len);
            self.rollback_imported_profile_secrets(&committed_secret_ids);
            return Err(error);
        }

        Ok(ImportedProfilesResult {
            imported_count,
            issues,
        })
    }
}

fn remove_profile(
    sessions: &mut Vec<SessionProfile>,
    selected_profile: &mut Option<usize>,
    index: usize,
) -> DeleteProfileOutcome {
    let mut removed = sessions.remove(index);
    removed.password.clear();
    removed.passphrase.clear();
    *selected_profile = match *selected_profile {
        Some(selected) if selected == index => {
            sessions.len().checked_sub(1).map(|last| index.min(last))
        }
        Some(selected) if selected > index => Some(selected - 1),
        other => other,
    };
    DeleteProfileOutcome { removed }
}

fn prepare_vnc_profile(
    profile: SessionProfile,
    sessions: &[SessionProfile],
) -> Result<SessionProfile> {
    use miaominal_core::profile::VncAuthMode;
    let mut vnc = profile.vnc.ok_or_else(|| anyhow!("missing VNC settings"))?;
    let host = miaominal_core::profile::normalize_vnc_host(&profile.host)
        .ok_or_else(|| anyhow!("invalid VNC host"))?;
    let max_password = match vnc.auth_mode {
        VncAuthMode::Password => 8,
        VncAuthMode::AppleArd => 63,
    };
    let username = match vnc.auth_mode {
        VncAuthMode::Password => String::new(),
        VncAuthMode::AppleArd => profile.username.trim().to_owned(),
    };
    if profile.port == 0 || profile.password.len() > max_password || username.len() > 63 {
        return Err(anyhow!("invalid VNC address, port or credential length"));
    }
    if sessions.iter().any(|host| {
        host.id != profile.id
            && host
                .proxy_jump_profile_ids
                .iter()
                .any(|id| id.eq_ignore_ascii_case(&profile.id))
    }) {
        return Err(anyhow!(
            "remove this host from SSH jump chains before switching to VNC"
        ));
    }
    match vnc.connection_mode {
        VncConnectionMode::Direct => vnc.ssh_profile_id = None,
        VncConnectionMode::SshTunnel => {
            if !vnc.ssh_profile_id.as_ref().is_some_and(|id| {
                !id.trim().is_empty()
                    && !id.eq_ignore_ascii_case(&profile.id)
                    && sessions
                        .iter()
                        .any(|entry| entry.is_ssh() && entry.id == *id)
            }) {
                return Err(anyhow!("select an available SSH host for the VNC tunnel"));
            }
        }
    }
    Ok(SessionProfile {
        name: profile.name,
        group: profile.group,
        tags: profile.tags,
        host: host.to_owned(),
        port: profile.port,
        username,
        password: profile.password,
        vnc: Some(vnc),
        icon: profile.icon,
        is_favorite: profile.is_favorite,
        last_connected_at: profile.last_connected_at,
        ..SessionProfile::blank_vnc(profile.id, 1)
    })
}

fn prepare_rdp_profile(
    profile: SessionProfile,
    previous: Option<&SessionProfile>,
    sessions: &[SessionProfile],
) -> Result<SessionProfile> {
    if sessions
        .iter()
        .any(|host| host.id != profile.id && host.proxy_jump_profile_ids.contains(&profile.id))
    {
        return Err(anyhow!(
            "remove this host from SSH jump chains before switching to RDP"
        ));
    }
    let rdp = profile
        .rdp
        .or_else(|| {
            previous
                .filter(|old| old.is_rdp())
                .and_then(|old| old.rdp.clone())
        })
        .unwrap_or_default();
    if rdp.connection_mode == RdpConnectionMode::SshTunnel
        && !rdp.ssh_profile_id.as_deref().is_some_and(|id| {
            !id.trim().is_empty()
                && id != profile.id
                && sessions.iter().any(|host| host.id == id && host.is_ssh())
        })
    {
        return Err(anyhow!("select an available SSH host for the RDP tunnel"));
    }
    // Rebuild from common fields so switching protocols cannot carry over SSH
    // keys, forwarding rules, shell commands, environment or a key passphrase.
    Ok(SessionProfile {
        name: profile.name,
        group: profile.group,
        tags: profile.tags,
        host: profile.host,
        port: profile.port,
        username: profile.username,
        password: profile.password,
        rdp: Some(rdp),
        icon: profile.icon,
        is_favorite: profile.is_favorite,
        last_connected_at: profile.last_connected_at,
        ..SessionProfile::blank_rdp(profile.id, 1)
    })
}

fn restore_secret(
    secrets: &SecretStore,
    profile_id: &str,
    kind: SecretKind,
    previous: Option<&str>,
) -> Result<()> {
    match previous {
        Some(value) => secrets.set(profile_id, kind, value),
        None => secrets.delete(profile_id, kind),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use miaominal_core::profile::{
        AuthMethod, DEFAULT_SESSION_CHARSET, ImportSourceKind, ImportedSessionDraft,
    };
    use miaominal_secrets::credential_backend::CredentialBackend;
    use miaominal_secrets::{APP_CREDENTIAL_SERVICE, CredentialStore};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct FailPassphraseBackend {
        values: Arc<Mutex<HashMap<String, String>>>,
    }

    impl CredentialBackend for FailPassphraseBackend {
        fn name(&self) -> &'static str {
            "fail-passphrase"
        }

        fn get(&self, _service: &str, account: &str) -> Result<Option<String>> {
            Ok(self
                .values
                .lock()
                .expect("values lock")
                .get(account)
                .cloned())
        }

        fn set(&self, _service: &str, account: &str, value: &str) -> Result<()> {
            if account.ends_with(":passphrase") {
                return Err(anyhow!("simulated passphrase write failure"));
            }
            self.values
                .lock()
                .expect("values lock")
                .insert(account.to_string(), value.to_string());
            Ok(())
        }

        fn delete(&self, _service: &str, account: &str) -> Result<()> {
            self.values.lock().expect("values lock").remove(account);
            Ok(())
        }
    }

    fn profile(id: &str, name: &str) -> SessionProfile {
        let mut profile = SessionProfile::blank(id, 1);
        profile.name = name.to_string();
        profile.host = "example.com".into();
        profile.username = "akko".into();
        profile
    }

    #[test]
    fn rdp_copy_preserves_display_but_requires_new_capture_consent() {
        use miaominal_core::rdp::RdpPreferences;
        let service = ProfileService::new(None, SecretStore::new_locked_vault());
        let mut host = SessionProfile::blank_rdp("original", 1);
        let options = RdpPreferences {
            microphone: true,
            camera: true,
            fullscreen: true,
            ..Default::default()
        };
        host.rdp.as_mut().unwrap().desktop = Some(options);
        let mut profiles = vec![host];
        let copy = service
            .duplicate_profile(&mut profiles, 0, "copy".into())
            .unwrap();
        let copied = copy.rdp.unwrap().desktop.unwrap();
        assert!(copied.fullscreen && !copied.microphone && !copied.camera);
        assert_eq!(profiles[0].rdp.as_ref().unwrap().desktop, Some(options));
    }

    #[test]
    fn parse_tags_deduplicates_case_insensitively() {
        assert_eq!(
            ProfileService::parse_tags("prod, staging, PROD, qa"),
            vec!["prod", "staging", "qa"]
        );
    }

    #[test]
    fn next_profile_id_skips_existing_ids() {
        let service = ProfileService::new(None, SecretStore::new_locked_vault());
        let sessions = vec![profile("session-1", "A"), profile("session-3", "B")];

        assert_eq!(service.next_profile_id(&sessions), "session-4");
    }

    #[test]
    fn delete_profile_updates_selected_index() {
        let service = ProfileService::new(None, SecretStore::new_locked_vault());
        let mut sessions = vec![
            profile("session-1", "A"),
            profile("session-2", "B"),
            profile("session-3", "C"),
        ];
        let mut selected = Some(2);

        let outcome = service
            .delete_profile(&mut sessions, &mut selected, 1)
            .expect("profile should be removed");

        assert_eq!(outcome.removed.id, "session-2");
        assert_eq!(selected, Some(1));
        assert_eq!(sessions.len(), 2);
    }

    #[test]
    fn import_rolls_back_current_profile_when_passphrase_write_fails() {
        let backend = FailPassphraseBackend::default();
        let observed_values = backend.values.clone();
        let secrets = SecretStore::with_credentials(CredentialStore::with_backend(
            APP_CREDENTIAL_SERVICE,
            backend,
        ));
        let service = ProfileService::new(None, secrets);
        let mut sessions = vec![profile("session-1", "Existing")];
        let original = sessions.clone();
        let batch = ImportedBatch {
            sessions: vec![ImportedSessionDraft {
                source: ImportSourceKind::FinalShellJson,
                name: "Imported".into(),
                group: String::new(),
                host: "example.com".into(),
                port: 22,
                username: "root".into(),
                password: Some("secret".into()),
                auth_method: AuthMethod::Password,
                private_key_path: String::new(),
                certificate_path: String::new(),
                passphrase: Some("phrase".into()),
                agent_forwarding: false,
                startup_command: String::new(),
                charset: DEFAULT_SESSION_CHARSET.into(),
            }],
            issues: Vec::new(),
        };

        let error = service
            .import_profiles(&mut sessions, batch)
            .expect_err("passphrase write should fail");

        assert!(error.to_string().contains("passphrase"));
        assert_eq!(
            sessions
                .iter()
                .map(|profile| &profile.id)
                .collect::<Vec<_>>(),
            original
                .iter()
                .map(|profile| &profile.id)
                .collect::<Vec<_>>()
        );
        assert!(observed_values.lock().expect("values lock").is_empty());
    }

    #[test]
    fn desktop_conversion_rotates_credentials_and_rolls_back_both_slots() {
        let directory = tempfile::tempdir().unwrap();
        let backend = FailPassphraseBackend::default();
        let values = backend.values.clone();
        let secrets = SecretStore::with_credentials(CredentialStore::with_backend(
            APP_CREDENTIAL_SERVICE,
            backend,
        ));
        let mut ssh = profile("session-1", "Existing");
        ssh.has_stored_password = true;
        secrets
            .set(&ssh.id, SecretKind::Password, "old-password")
            .unwrap();
        let mut sessions = vec![ssh.clone()];
        let mut selected = Some(0);
        let mut desktop = SessionProfile::blank_rdp(&ssh.id, 1);
        desktop.host = "desktop.invalid".into();
        desktop.username = "demo".into();
        desktop.password = "new-password".into();

        let broken = ProfileService::new(
            Some(SessionStore::with_path(directory.path().to_path_buf())),
            secrets.clone(),
        );
        assert!(
            broken
                .save_profile(&mut sessions, &mut selected, desktop.clone())
                .is_err()
        );
        assert_eq!(sessions, [ssh.clone()]);
        assert_eq!(values.lock().unwrap().len(), 1);
        assert_eq!(
            secrets
                .get(&ssh.id, SecretKind::Password)
                .unwrap()
                .as_deref(),
            Some("old-password")
        );

        let store = SessionStore::with_path(directory.path().join("sessions.toml"));
        let service = ProfileService::new(Some(store), secrets.clone());
        service
            .save_profile(&mut sessions, &mut selected, desktop)
            .unwrap();
        let desktop_id = sessions[0].id.clone();
        assert_ne!(desktop_id, ssh.id);
        assert!(sessions[0].is_rdp() && sessions[0].password.is_empty());
        assert!(
            secrets
                .get(&ssh.id, SecretKind::Password)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            secrets
                .get(&desktop_id, SecretKind::Password)
                .unwrap()
                .as_deref(),
            Some("new-password")
        );
        let mut reverse = ssh;
        reverse.id = desktop_id.clone();
        service
            .save_profile(&mut sessions, &mut selected, reverse)
            .unwrap();
        assert_ne!(sessions[0].id, desktop_id);
        assert!(sessions[0].is_ssh() && !sessions[0].has_stored_password);
        assert!(values.lock().unwrap().is_empty());
    }

    #[test]
    fn save_profile_rolls_back_credentials_when_session_persist_fails() {
        let backend = FailPassphraseBackend::default();
        let observed_values = backend.values.clone();
        let secrets = SecretStore::with_credentials(CredentialStore::with_backend(
            APP_CREDENTIAL_SERVICE,
            backend,
        ));
        let service = ProfileService::new(
            Some(SessionStore::with_path(std::env::temp_dir())),
            secrets.clone(),
        );
        let mut sessions = vec![profile("session-1", "Existing")];
        let mut selected = Some(0);
        secrets
            .set("session-1", SecretKind::Password, "old-password")
            .unwrap();
        let mut replacement = profile("session-1", "Replacement");
        replacement.password = "new-password".into();
        replacement.has_stored_password = true;

        service
            .save_profile(&mut sessions, &mut selected, replacement)
            .expect_err("saving to a directory path should fail");

        assert_eq!(sessions[0].name, "Existing");
        assert_eq!(selected, Some(0));
        assert_eq!(
            observed_values
                .lock()
                .expect("values lock")
                .get("session-1:password")
                .map(String::as_str),
            Some("old-password")
        );
    }

    #[test]
    fn vnc_owns_only_desktop_metadata_and_retires_credentials_on_a_route_change() {
        let root = tempfile::tempdir().unwrap();
        let secrets = SecretStore::with_credentials(CredentialStore::with_backend(
            APP_CREDENTIAL_SERVICE,
            FailPassphraseBackend::default(),
        ));
        let store = SessionStore::with_path(root.path().join("sessions.toml"));
        let service = ProfileService::new(Some(store.clone()), secrets.clone());
        let mut sessions = vec![profile("ssh-1", "Gateway")];
        let mut selected = None;
        let mut vnc = SessionProfile::blank_vnc("draft", 1);
        vnc.host = "localhost".into();
        vnc.username = "ssh-user".into();
        vnc.password = "vnc-pass".into();
        vnc.passphrase = "private".into();
        vnc.private_key_path = "id_ecdsa".into();
        vnc.startup_command = "never run".into();
        vnc.proxy_jump_profile_ids.push("ssh-1".into());
        vnc.vnc.as_mut().unwrap().ssh_profile_id = Some("ssh-1".into());
        service
            .save_profile(&mut sessions, &mut selected, vnc)
            .unwrap();
        let first = sessions[1].clone();
        assert!(first.id.starts_with("vnc-") && first.has_stored_password);
        assert!(
            first.username.is_empty() && first.password.is_empty() && first.passphrase.is_empty()
        );
        assert!(
            first.proxy_jump_profile_ids.is_empty()
                && first.startup_command.is_empty()
                && first.private_key_path.is_empty()
        );
        assert!(first.desktop_ssh_id().is_none());
        let copy = service
            .duplicate_profile(&mut sessions, 1, "copy".into())
            .unwrap();
        assert!(copy.id.starts_with("vnc-") && copy.id != first.id && !copy.has_stored_password);
        let mut edit = first.clone();
        edit.vnc.as_mut().unwrap().view_only = true;
        service
            .save_profile(&mut sessions, &mut selected, edit.clone())
            .unwrap();
        assert!(sessions[1].has_stored_password);
        edit.vnc.as_mut().unwrap().connection_mode = VncConnectionMode::SshTunnel;
        assert!(
            service
                .save_profile(&mut sessions, &mut selected, edit.clone())
                .is_err()
        );
        edit.vnc.as_mut().unwrap().ssh_profile_id = Some("ssh-1".into());
        service
            .save_profile(&mut sessions, &mut selected, edit)
            .unwrap();
        assert!(!sessions[1].has_stored_password);
        assert!(
            secrets
                .get(&first.id, SecretKind::Password)
                .unwrap()
                .is_none()
        );
        assert_eq!(store.load(&secrets).unwrap(), sessions);
    }

    #[test]
    fn desktop_protocol_changes_and_failed_deletion_restore_or_rotate_the_right_slot() {
        let root = tempfile::tempdir().unwrap();
        let secrets = SecretStore::with_credentials(CredentialStore::with_backend(
            APP_CREDENTIAL_SERVICE,
            FailPassphraseBackend::default(),
        ));
        let store = SessionStore::with_path(root.path().join("sessions.toml"));
        let service = ProfileService::new(Some(store), secrets.clone());
        let broken = ProfileService::new(
            Some(SessionStore::with_path(root.path().to_owned())),
            secrets.clone(),
        );
        let mut sessions = vec![profile("session-1", "source")];
        let mut selected = Some(0);
        for mut draft in [
            SessionProfile::blank_vnc("draft", 1),
            SessionProfile::blank_rdp("draft", 1),
            SessionProfile::blank_vnc("draft", 1),
            SessionProfile::blank("draft", 1),
        ] {
            let old = sessions[0].clone();
            draft.id = old.id.clone();
            draft.host = "desktop.invalid".into();
            draft.password = if draft.is_vnc() { "vnc" } else { "other" }.into();
            assert!(
                broken
                    .save_profile(&mut sessions, &mut selected, draft.clone())
                    .is_err()
            );
            assert_eq!(sessions.as_slice(), std::slice::from_ref(&old));
            assert_eq!(selected, Some(0));
            service
                .save_profile(&mut sessions, &mut selected, draft.clone())
                .unwrap();
            assert_ne!(sessions[0].id, old.id);
            assert!(
                secrets
                    .get(&old.id, SecretKind::Password)
                    .unwrap()
                    .is_none()
            );
            let saved = sessions.clone();
            assert!(
                broken
                    .delete_and_persist_profile(&mut sessions, &mut selected, 0)
                    .is_err()
            );
            assert_eq!(selected, Some(0));
            assert_eq!(sessions, saved);
            assert_eq!(
                secrets
                    .get(&saved[0].id, SecretKind::Password)
                    .unwrap()
                    .as_deref(),
                Some(draft.password.as_str())
            );
        }
    }
}

use anyhow::{Context, Result};
use miaominal_core::profile::SessionProfile;
use miaominal_core::snippet::SnippetRecord;
use miaominal_paths::{self as paths, atomic_write};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionsDocument {
    #[serde(default)]
    pub sessions: Vec<SessionProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SnippetsDocument {
    #[serde(default)]
    pub snippets: Vec<SnippetRecord>,
}

#[derive(Debug, Clone)]
pub struct SessionStore {
    sessions_file: PathBuf,
}

impl SessionStore {
    pub fn new() -> Result<Self> {
        Ok(Self {
            sessions_file: paths::config_file("sessions.toml")?,
        })
    }

    #[doc(hidden)]
    pub fn with_path(sessions_file: PathBuf) -> Self {
        Self { sessions_file }
    }

    pub fn read_sessions_content(&self) -> Result<Option<String>> {
        if !self.sessions_file.exists() {
            return Ok(None);
        }

        fs::read_to_string(&self.sessions_file)
            .map(Some)
            .with_context(|| format!("failed to read {}", self.sessions_file.display()))
    }

    pub fn parse_sessions(&self, content: &str) -> Result<Vec<SessionProfile>> {
        let document: SessionsDocument = toml::from_str(content)
            .with_context(|| format!("failed to parse {}", self.sessions_file.display()))?;

        validate_desktop_isolation(&document.sessions)?;
        Ok(document.sessions)
    }

    /// Older clients cannot deserialize the VNC kind. Preserve one compatible
    /// document before the first write, without legacy inline credentials.
    fn backup_before_vnc(&self) -> Result<()> {
        let backup = self.sessions_file.with_extension("pre-vnc.toml");
        if backup.try_exists()? {
            return Ok(());
        }
        let Some(content) = self.read_sessions_content()? else {
            return Ok(());
        };
        if content.trim().is_empty() {
            return Ok(());
        }
        let sessions = self.parse_sessions(&content)?;
        if sessions.iter().any(SessionProfile::is_vnc) {
            return Ok(());
        }
        let clean = toml::to_string_pretty(&SessionsDocument { sessions })?;
        paths::atomic_write_user_only(backup, clean)
    }

    pub fn save(&self, sessions: &[SessionProfile]) -> Result<()> {
        let _sync_guard = miaominal_secrets::lock_sync_data();
        let start = std::time::Instant::now();
        validate_desktop_isolation(sessions)?;
        if let Some(parent) = self.sessions_file.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }

        let mut normalized_sessions = sessions.to_vec();
        for profile in &mut normalized_sessions {
            profile.ensure_auth_method();
        }

        let content = toml::to_string_pretty(&SessionsDocument {
            sessions: normalized_sessions,
        })
        .context("failed to serialize session profiles")?;

        if sessions.iter().any(SessionProfile::is_vnc) {
            self.backup_before_vnc()?;
        }
        let serialized = std::time::Instant::now();
        atomic_write(&self.sessions_file, content)?;
        log::debug!(
            "sessions serialize={:?} write={:?}",
            serialized - start,
            serialized.elapsed()
        );

        Ok(())
    }
}

// Profiles share credential slots by ID. Fail closed on ambiguous documents,
// including ID aliases on platforms with case-insensitive keyring accounts.
fn validate_desktop_isolation(sessions: &[SessionProfile]) -> Result<()> {
    use miaominal_core::profile::{VncConnectionMode, normalize_vnc_host};

    let desktop_ids: std::collections::HashSet<_> = sessions
        .iter()
        .filter(|profile| profile.is_remote_desktop())
        .map(|profile| profile.id.to_ascii_lowercase())
        .collect();
    let mut seen = std::collections::HashSet::new();
    for profile in sessions {
        if (profile.rdp.is_some() && !profile.is_rdp()) || profile.vnc.is_some() != profile.is_vnc()
        {
            anyhow::bail!("desktop settings do not match the host protocol");
        }
        let id = profile.id.to_ascii_lowercase();
        if desktop_ids.contains(&id) && (id.trim().is_empty() || !seen.insert(id)) {
            anyhow::bail!("desktop host IDs must be non-empty and unique");
        }
        if profile
            .proxy_jump_profile_ids
            .iter()
            .any(|id| desktop_ids.contains(&id.to_ascii_lowercase()))
            || profile
                .desktop_ssh_id()
                .is_some_and(|id| desktop_ids.contains(&id.to_ascii_lowercase()))
        {
            anyhow::bail!("a desktop host cannot be used as an SSH jump host");
        }
        if let Some(vnc) = &profile.vnc {
            let valid_route = match vnc.connection_mode {
                VncConnectionMode::Direct => vnc.ssh_profile_id.is_none(),
                // A deleted SSH host can leave an unresolved reference. Preserve
                // the ID so a sync or edit cannot silently make the route direct.
                VncConnectionMode::SshTunnel => vnc.ssh_profile_id.as_ref().is_some_and(|id| {
                    !id.trim().is_empty()
                        && sessions
                            .iter()
                            .filter(|p| p.id.eq_ignore_ascii_case(id))
                            .all(|p| p.is_ssh() && p.id == *id)
                }),
            };
            if !valid_route || normalize_vnc_host(&profile.host).is_none() || profile.port == 0 {
                anyhow::bail!("invalid VNC address or SSH route");
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct SnippetStore {
    snippets_file: PathBuf,
}

impl SnippetStore {
    pub fn new() -> Result<Self> {
        Ok(Self {
            snippets_file: paths::config_file("snippets.toml")?,
        })
    }

    #[doc(hidden)]
    pub fn with_path(snippets_file: PathBuf) -> Self {
        Self { snippets_file }
    }

    pub fn load(&self) -> Result<Vec<SnippetRecord>> {
        if !self.snippets_file.exists() {
            return Ok(Vec::new());
        }

        let content = fs::read_to_string(&self.snippets_file)
            .with_context(|| format!("failed to read {}", self.snippets_file.display()))?;

        if content.trim().is_empty() {
            return Ok(Vec::new());
        }

        let document: SnippetsDocument = toml::from_str(&content)
            .with_context(|| format!("failed to parse {}", self.snippets_file.display()))?;

        Ok(document.snippets)
    }

    pub fn save(&self, snippets: &[SnippetRecord]) -> Result<()> {
        let _sync_guard = miaominal_secrets::lock_sync_data();
        if let Some(parent) = self.snippets_file.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }

        let content = toml::to_string_pretty(&SnippetsDocument {
            snippets: snippets.to_vec(),
        })
        .context("failed to serialize snippets")?;

        atomic_write(&self.snippets_file, content)?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use miaominal_core::profile::{AuthMethod, PortForwardKind, PortForwardRule, ProfileKind};

    #[test]
    fn legacy_private_key_profiles_default_to_key_file_auth() {
        let document: SessionsDocument = toml::from_str(
            r#"
                [[sessions]]
                id = "session-1"
                name = "Legacy"
                host = "example.com"
                port = 22
                username = "akko"
                private_key_path = "C:/Users/akko/.ssh/id_ed25519"
            "#,
        )
        .expect("legacy profile should parse");

        let mut profile = document
            .sessions
            .into_iter()
            .next()
            .expect("profile exists");

        assert_eq!(profile.auth_method, None);
        assert_eq!(profile.effective_auth_method(), AuthMethod::KeyFile);

        profile.ensure_auth_method();
        assert_eq!(profile.auth_method, Some(AuthMethod::KeyFile));
    }

    #[test]
    fn legacy_profiles_default_to_empty_port_forwarding_rules() {
        let document: SessionsDocument = toml::from_str(
            r#"
                [[sessions]]
                id = "session-3"
                name = "Legacy"
                host = "example.com"
                port = 22
                username = "akko"
            "#,
        )
        .expect("legacy profile should parse");

        let profile = document
            .sessions
            .into_iter()
            .next()
            .expect("profile exists");

        assert!(profile.group.is_empty());
        assert_eq!(profile.kind, ProfileKind::Ssh);
        assert!(profile.port_forwarding_rules.is_empty());
    }

    #[test]
    fn session_profiles_round_trip_profile_kind() {
        let mut profile = SessionProfile::blank("session-5", 1);
        profile.name = "Jumpbox".into();
        profile.host = "example.com".into();
        profile.username = "akko".into();
        profile.kind = ProfileKind::Telnet;

        let content = toml::to_string_pretty(&SessionsDocument {
            sessions: vec![profile],
        })
        .expect("profile should serialize");
        let parsed: SessionsDocument =
            toml::from_str(&content).expect("profile should deserialize");

        assert_eq!(parsed.sessions.len(), 1);
        assert_eq!(parsed.sessions[0].kind, ProfileKind::Telnet);
    }

    #[test]
    fn session_profiles_round_trip_port_forwarding_rules() {
        let mut profile = SessionProfile::blank("session-4", 1);
        profile.name = "Forwarded".into();
        profile.group = "Production".into();
        profile.host = "example.com".into();
        profile.username = "akko".into();
        profile.port_forwarding_rules = vec![PortForwardRule {
            icon: None,
            is_favorite: false,
            id: "pf-1".into(),
            label: "Local API".into(),
            kind: PortForwardKind::Local,
            listen_host: "127.0.0.1".into(),
            listen_port: 15432,
            target_host: "10.0.0.5".into(),
            target_port: 5432,
            enabled: true,
        }];

        let content = toml::to_string_pretty(&SessionsDocument {
            sessions: vec![profile.clone()],
        })
        .expect("profile should serialize");
        let parsed: SessionsDocument =
            toml::from_str(&content).expect("profile should deserialize");

        assert_eq!(parsed.sessions.len(), 1);
        let parsed_profile = &parsed.sessions[0];
        assert_eq!(parsed_profile.id, profile.id);
        assert_eq!(parsed_profile.name, profile.name);
        assert_eq!(parsed_profile.group, profile.group);
        assert_eq!(parsed_profile.summary(), profile.summary());
        assert_eq!(
            parsed_profile.port_forwarding_rules,
            profile.port_forwarding_rules
        );
    }

    #[test]
    fn legacy_snippets_default_to_bash_language() {
        let document: SnippetsDocument = toml::from_str(
            r#"
                [[snippets]]
                id = "snippet-1"
                description = "Init"
                package = "ops"
                script = "echo hello"
            "#,
        )
        .expect("snippet should parse");

        let snippet = document
            .snippets
            .into_iter()
            .next()
            .expect("snippet exists");

        assert_eq!(snippet.language, "bash");
    }

    #[test]
    fn snippets_round_trip_package_and_script() {
        let snippet = SnippetRecord {
            id: "snippet-2".into(),
            description: "Rotate logs".into(),
            package: "maintenance".into(),
            language: "bash".into(),
            script: "logrotate -f /etc/logrotate.conf\n".into(),
        };

        let content = toml::to_string_pretty(&SnippetsDocument {
            snippets: vec![snippet.clone()],
        })
        .expect("snippet should serialize");
        let parsed: SnippetsDocument = toml::from_str(&content).expect("snippet should parse");

        assert_eq!(parsed.snippets, vec![snippet]);
    }

    #[test]
    fn vnc_first_write_keeps_one_compatible_backup_without_legacy_secrets() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("sessions.toml");
        let backup = path.with_extension("pre-vnc.toml");
        let store = SessionStore::with_path(path.clone());
        fs::write(
            &path,
            r#"[[sessions]]
id = "old"
name = "Legacy"
host = "ssh.invalid"
username = "ssh"
port = 22
password = "legacy-secret"
passphrase = "legacy-phrase"
"#,
        )
        .unwrap();
        let original = store
            .parse_sessions(&fs::read_to_string(&path).unwrap())
            .unwrap();
        let mut sessions = original.clone();
        let mut vnc = SessionProfile::blank_vnc("vnc-sample", 2);
        vnc.host = "::1".into();
        vnc.password = "new-pass".into();
        sessions.push(vnc);
        store.save(&sessions).unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("kind = \"vnc\"") && saved.contains("auth_mode = \"password\""));
        assert!(!saved.contains("new-pass"));
        let parsed = store.parse_sessions(&saved).unwrap();
        assert_eq!(parsed[1].port, 5900);
        let config = parsed[1].vnc.as_ref().unwrap();
        assert!(config.shared && !config.view_only && parsed[1].agent_suggests_only());
        let before = fs::read_to_string(&backup).unwrap();
        assert!(!before.contains("legacy-secret") && !before.contains("legacy-phrase"));
        assert_eq!(store.parse_sessions(&before).unwrap(), original);
        sessions[1].port = 5901;
        store.save(&sessions).unwrap();
        assert_eq!(before, fs::read_to_string(&backup).unwrap());
        fs::copy(&backup, &path).unwrap();
        assert_eq!(
            store
                .parse_sessions(&store.read_sessions_content().unwrap().unwrap())
                .unwrap(),
            original
        );
    }

    #[test]
    fn vnc_rejects_ambiguous_slots_invalid_routes_and_cross_protocol_blocks() {
        let mut vnc = SessionProfile::blank_vnc("vnc-1", 1);
        for host in ["desktop:1", "vnc://desktop", "[::1]:5900"] {
            vnc.host = host.into();
            assert!(validate_desktop_isolation(std::slice::from_ref(&vnc)).is_err());
        }
        vnc.host = "desktop".into();
        let mut ssh = SessionProfile::blank("VNC-1", 2);
        assert!(validate_desktop_isolation(&[vnc.clone(), ssh.clone()]).is_err());
        ssh.id = "ssh".into();
        ssh.proxy_jump_profile_ids.push("VNC-1".into());
        assert!(validate_desktop_isolation(&[vnc.clone(), ssh.clone()]).is_err());
        ssh.proxy_jump_profile_ids.clear();
        ssh.vnc = vnc.vnc.clone();
        assert!(validate_desktop_isolation(&[ssh]).is_err());
        vnc.rdp = Some(Default::default());
        assert!(validate_desktop_isolation(&[vnc.clone()]).is_err());
        vnc.rdp = None;
        vnc.vnc.as_mut().unwrap().connection_mode =
            miaominal_core::profile::VncConnectionMode::SshTunnel;
        vnc.vnc.as_mut().unwrap().ssh_profile_id = Some("VNC-1".to_string());
        assert!(validate_desktop_isolation(&[vnc]).is_err());
        assert!(
            toml::from_str::<miaominal_core::profile::VncProfile>("auth_mode = 'none'").is_err()
        );
    }
}

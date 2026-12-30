use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ProfileKind {
    #[default]
    Ssh,
    Telnet,
    Rdp,
    Local,
    Vnc,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum DesktopConnectionMode {
    #[default]
    Direct,
    SshTunnel,
}

pub type RdpConnectionMode = DesktopConnectionMode;
pub type VncConnectionMode = DesktopConnectionMode;
pub const DEFAULT_VNC_PORT: u16 = 5900;

/// VNC has a separate TCP port field. Keep DNS resolution on the chosen
/// route, but unwrap bracketed IPv6 and reject display numbers and URLs.
pub fn normalize_vnc_host(input: &str) -> Option<&str> {
    let host = input.trim();
    if host.is_empty()
        || host.chars().any(|c| c.is_control() || c.is_whitespace())
        || host.contains(['/', '\\', '@', '#', '?'])
    {
        return None;
    }
    if host.contains([':', '[', ']']) {
        let address = match host.strip_prefix('[') {
            Some(rest) => rest.strip_suffix(']')?,
            None => host,
        };
        let literal = match address.split_once('%') {
            Some((literal, zone)) if !zone.is_empty() && !zone.contains(['%', '[', ']', ':']) => {
                literal
            }
            Some(_) => return None,
            None => address,
        };
        literal.parse::<std::net::Ipv6Addr>().ok()?;
        return Some(address);
    }
    Some(host)
}

/// Other mechanisms (such as unauthenticated `none`) are deliberately rejected on deserialization.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum VncAuthMode {
    #[default]
    Password,
    AppleArd,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct VncProfile {
    pub connection_mode: VncConnectionMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh_profile_id: Option<String>,
    pub auth_mode: VncAuthMode,
    pub view_only: bool,
    pub shared: bool,
}

impl Default for VncProfile {
    fn default() -> Self {
        Self {
            connection_mode: VncConnectionMode::Direct,
            ssh_profile_id: None,
            auth_mode: VncAuthMode::Password,
            view_only: false,
            shared: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum RdpOpenMode {
    #[default]
    Default,
    Embedded,
    External,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct RdpProfile {
    pub domain: String,
    pub connection_mode: RdpConnectionMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh_profile_id: Option<String>,
    pub open_mode: RdpOpenMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desktop: Option<crate::rdp::RdpPreferences>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum AuthMethod {
    #[default]
    Password,
    KeyFile,
    ManagedKey,
    Agent,
    KeyboardInteractive,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum PortForwardKind {
    #[default]
    Local,
    Remote,
    Dynamic,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PortForwardRule {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<ProfileIcon>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_favorite: bool,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub kind: PortForwardKind,
    #[serde(default = "default_port_forward_host")]
    pub listen_host: String,
    pub listen_port: u16,
    #[serde(default = "default_port_forward_host")]
    pub target_host: String,
    pub target_port: u16,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct SessionEnvironmentVariable {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub value: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ShellType {
    #[default]
    Posix,
    Fish,
    PowerShell,
    Cmd,
}

pub const DEFAULT_SESSION_CHARSET: &str = "UTF-8";

fn default_port_forward_host() -> String {
    "127.0.0.1".into()
}

fn default_session_charset() -> String {
    DEFAULT_SESSION_CHARSET.into()
}

/// Portable identifiers only. Clients can preserve choices they do not render.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct ProfileIcon {
    pub shape: String,
    pub color: String,
    pub glyph: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub kind: ProfileKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rdp: Option<RdpProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vnc: Option<VncProfile>,
    pub host: String,
    pub port: u16,
    pub username: String,
    #[serde(default, skip_serializing, skip_deserializing)]
    pub password: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_method: Option<AuthMethod>,
    #[serde(default)]
    pub private_key_path: String,
    #[serde(default)]
    pub managed_key_id: String,
    #[serde(default)]
    pub agent_identity: String,
    #[serde(default)]
    pub agent_identity_label: String,
    #[serde(default)]
    pub certificate_path: String,
    #[serde(default, skip_serializing, skip_deserializing)]
    pub passphrase: String,
    #[serde(default)]
    pub agent_forwarding: bool,
    #[serde(default)]
    pub startup_command: String,
    #[serde(default = "default_session_charset")]
    pub charset: String,
    #[serde(default)]
    pub environment_variables: Vec<SessionEnvironmentVariable>,
    #[serde(default)]
    pub shell_type: ShellType,
    #[serde(default)]
    pub proxy_jump_profile_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_proxy_id: Option<String>,
    #[serde(default)]
    pub has_stored_password: bool,
    #[serde(default)]
    pub has_stored_passphrase: bool,
    #[serde(default)]
    pub port_forwarding_rules: Vec<PortForwardRule>,
    #[serde(default)]
    pub is_favorite: bool,
    /// Absent for automatic icons, including profiles saved by older versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<ProfileIcon>,
    /// Use Edit for this SSH host's primary card shortcut instead of SFTP.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edit_shortcut: bool,
    #[serde(default)]
    pub remote_path_favorites: Vec<String>,
    #[serde(default)]
    pub local_shell: String,
    #[serde(default)]
    pub local_shell_args: String,
    #[serde(default)]
    pub local_working_directory: String,
    /// Telnet only: let the AI assistant run commands by typing them into the
    /// terminal (needs a POSIX shell). Off by default: the assistant only
    /// suggests commands for the user to run.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub telnet_agent_exec: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_connected_at: Option<u64>,
}

// Drafts may contain credentials even though serialization skips them.
impl std::fmt::Debug for SessionProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionProfile")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl SessionProfile {
    pub fn blank(id: impl Into<String>, ordinal: usize) -> Self {
        Self {
            id: id.into(),
            name: format!("Session {}", ordinal),
            group: String::new(),
            tags: Vec::new(),
            kind: ProfileKind::Ssh,
            rdp: None,
            vnc: None,
            host: String::new(),
            port: 22,
            username: String::new(),
            password: String::new(),
            auth_method: Some(AuthMethod::Password),
            private_key_path: String::new(),
            managed_key_id: String::new(),
            agent_identity: String::new(),
            agent_identity_label: String::new(),
            certificate_path: String::new(),
            passphrase: String::new(),
            agent_forwarding: false,
            startup_command: String::new(),
            charset: default_session_charset(),
            environment_variables: Vec::new(),
            shell_type: ShellType::Posix,
            proxy_jump_profile_ids: Vec::new(),
            entry_proxy_id: None,
            has_stored_password: false,
            has_stored_passphrase: false,
            port_forwarding_rules: Vec::new(),
            is_favorite: false,
            icon: None,
            edit_shortcut: false,
            remote_path_favorites: Vec::new(),
            local_shell: String::new(),
            local_shell_args: String::new(),
            local_working_directory: String::new(),
            telnet_agent_exec: false,
            last_connected_at: None,
        }
    }

    pub fn blank_rdp(id: impl Into<String>, ordinal: usize) -> Self {
        Self {
            name: format!("RDP {ordinal}"),
            kind: ProfileKind::Rdp,
            rdp: Some(RdpProfile::default()),
            port: 3389,
            ..Self::blank(id, ordinal)
        }
    }

    pub fn blank_vnc(id: impl Into<String>, ordinal: usize) -> Self {
        Self {
            name: format!("VNC {ordinal}"),
            kind: ProfileKind::Vnc,
            vnc: Some(VncProfile::default()),
            port: DEFAULT_VNC_PORT,
            ..Self::blank(id, ordinal)
        }
    }

    pub fn blank_local(id: impl Into<String>, ordinal: usize) -> Self {
        let mut profile = Self::blank(id, ordinal);
        profile.kind = ProfileKind::Local;
        profile.auth_method = None;
        profile.name = format!("Local {}", ordinal);
        profile
    }

    pub fn is_local(&self) -> bool {
        self.kind == ProfileKind::Local
    }

    pub fn is_ssh(&self) -> bool {
        self.kind == ProfileKind::Ssh
    }

    pub fn is_telnet(&self) -> bool {
        self.kind == ProfileKind::Telnet
    }

    pub fn is_rdp(&self) -> bool {
        self.kind == ProfileKind::Rdp
    }

    pub fn is_vnc(&self) -> bool {
        self.kind == ProfileKind::Vnc
    }

    pub fn is_remote_desktop(&self) -> bool {
        self.is_rdp() || self.is_vnc()
    }

    pub fn desktop_ssh_id(&self) -> Option<&str> {
        self.rdp
            .as_ref()
            .and_then(|r| r.ssh_profile_id.as_deref())
            .or_else(|| self.vnc.as_ref().and_then(|v| v.ssh_profile_id.as_deref()))
    }

    /// Display and sharing preferences do not change credential ownership.
    pub fn same_vnc_target(&self, other: &Self) -> bool {
        self.is_vnc()
            && other.is_vnc()
            && self.id == other.id
            && self.host == other.host
            && self.port == other.port
            && self.username == other.username
            && self
                .vnc
                .as_ref()
                .zip(other.vnc.as_ref())
                .is_some_and(|(a, b)| {
                    a.connection_mode == b.connection_mode
                        && a.ssh_profile_id == b.ssh_profile_id
                        && a.auth_mode == b.auth_mode
                })
    }

    /// An explicitly qualified account takes precedence over the domain field.
    pub fn rdp_username(&self) -> String {
        let username = self.username.trim();
        let domain = self
            .rdp
            .as_ref()
            .map_or("", |rdp| rdp.domain.trim().trim_end_matches('\\'));
        if username.is_empty() || domain.is_empty() || username.contains(['\\', '@']) {
            username.to_owned()
        } else {
            format!("{domain}\\{username}")
        }
    }

    /// Remote desktops have no command channel. Telnet requires an explicit opt-in.
    pub fn agent_suggests_only(&self) -> bool {
        self.is_remote_desktop() || (self.is_telnet() && !self.telnet_agent_exec)
    }

    pub fn summary(&self) -> String {
        if self.is_local() {
            let shell = self.local_shell.trim();
            return if shell.is_empty() {
                "localhost".to_string()
            } else {
                shell.to_string()
            };
        }
        if self.username.trim().is_empty() {
            return format!("{}:{}", self.host, self.port);
        }
        if self.is_rdp() {
            return format!("{}@{}:{}", self.rdp_username(), self.host, self.port);
        }
        format!("{}@{}:{}", self.username, self.host, self.port)
    }

    pub fn connection_label(&self) -> String {
        if self.name.trim().is_empty() {
            self.summary()
        } else {
            self.name.clone()
        }
    }

    pub fn effective_auth_method(&self) -> AuthMethod {
        if self.is_remote_desktop() {
            return AuthMethod::Password;
        }
        self.auth_method.unwrap_or_else(|| {
            if !self.managed_key_id.trim().is_empty() {
                AuthMethod::ManagedKey
            } else if !self.agent_identity.trim().is_empty() {
                AuthMethod::Agent
            } else if !self.private_key_path.trim().is_empty() {
                AuthMethod::KeyFile
            } else {
                AuthMethod::Password
            }
        })
    }

    pub fn ensure_auth_method(&mut self) {
        self.auth_method = Some(self.effective_auth_method());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImportSourceKind {
    OpenSshConfig,
    PuttyRegistry,
    SecureCrtXml,
    FinalShellJson,
}

impl ImportSourceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::OpenSshConfig => "OpenSSH",
            Self::PuttyRegistry => "PuTTY",
            Self::SecureCrtXml => "SecureCRT",
            Self::FinalShellJson => "FinalShell",
        }
    }

    pub fn expected_extensions(self) -> &'static [&'static str] {
        match self {
            Self::OpenSshConfig => &["config"],
            Self::PuttyRegistry => &["reg"],
            Self::SecureCrtXml => &["xml"],
            Self::FinalShellJson => &["json"],
        }
    }

    pub fn accepts_path(self, path: &Path) -> bool {
        match self {
            Self::OpenSshConfig => true,
            _ => path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| {
                    self.expected_extensions()
                        .iter()
                        .any(|candidate| candidate.eq_ignore_ascii_case(extension))
                }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportIssueKind {
    UnsupportedProtocol,
    MissingRequiredField,
    UnsupportedCredential,
    UnsupportedFeature,
    InvalidEntry,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportField {
    Host,
    Username,
    Protocol,
}

impl std::fmt::Display for ImportField {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Host => "host",
            Self::Username => "username",
            Self::Protocol => "protocol",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportIssueReason {
    UnsupportedHostPattern,
    ProxyJumpNotImported,
    IncludeNotExpanded,
    MatchNotEvaluated { expression: String },
    MultipleIdentityFiles,
    NoLiteralHostAlias,
    MissingField { field: ImportField },
    UnsupportedProtocol { protocol: String },
    InvalidPort { value: String },
    CredentialProfileNotFound { profile: String },
    EncryptedPasswordNotImported,
    PasswordCouldNotBeDecoded,
    KeyReferenceNotImported,
    GlobalPublicKeyPathMissing,
    AgentForwardingUnresolved { value: String },
}

impl std::fmt::Display for ImportIssueReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedHostPattern => formatter.write_str(
                "OpenSSH wildcard or negated Host patterns are not imported as profiles",
            ),
            Self::ProxyJumpNotImported => formatter.write_str("ProxyJump is not imported yet"),
            Self::IncludeNotExpanded => {
                formatter.write_str("Include directives are not expanded during import")
            }
            Self::MatchNotEvaluated { expression } => write!(
                formatter,
                "OpenSSH Match condition `{expression}` was not evaluated"
            ),
            Self::MultipleIdentityFiles => formatter
                .write_str("multiple IdentityFile values matched; only the first one was imported"),
            Self::NoLiteralHostAlias => {
                formatter.write_str("no importable OpenSSH host aliases were found in this block")
            }
            Self::MissingField { field } => write!(formatter, "missing {field}"),
            Self::UnsupportedProtocol { protocol } => {
                write!(formatter, "protocol {protocol} is not supported")
            }
            Self::InvalidPort { value } => write!(formatter, "invalid port `{value}`"),
            Self::CredentialProfileNotFound { profile } => {
                write!(formatter, "credential profile {profile} was not found")
            }
            Self::EncryptedPasswordNotImported => {
                formatter.write_str("stored password is encrypted and was not imported")
            }
            Self::PasswordCouldNotBeDecoded => {
                formatter.write_str("stored password could not be decoded and was not imported")
            }
            Self::KeyReferenceNotImported => {
                formatter.write_str("key reference was not exported as a local key path")
            }
            Self::GlobalPublicKeyPathMissing => {
                formatter.write_str("global public key is enabled but no key path was exported")
            }
            Self::AgentForwardingUnresolved { value } => {
                write!(
                    formatter,
                    "agent forwarding setting {value} could not be resolved"
                )
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportIssue {
    pub kind: ImportIssueKind,
    pub entry_name: String,
    pub reason: ImportIssueReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedSessionDraft {
    pub source: ImportSourceKind,
    pub name: String,
    pub group: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: Option<String>,
    pub auth_method: AuthMethod,
    pub private_key_path: String,
    pub certificate_path: String,
    pub passphrase: Option<String>,
    pub agent_forwarding: bool,
    pub startup_command: String,
    pub charset: String,
}

impl ImportedSessionDraft {
    pub fn into_session_profile(self, id: String) -> SessionProfile {
        let mut profile = SessionProfile::blank(id, 1);
        let password = self.password.unwrap_or_default();
        let passphrase = self.passphrase.unwrap_or_default();

        profile.name = self.name;
        profile.group = if self.group.trim().is_empty() {
            self.source.label().to_string()
        } else {
            self.group
        };
        profile.host = self.host;
        profile.port = self.port;
        profile.username = self.username;
        profile.password = password.clone();
        profile.auth_method = Some(self.auth_method);
        profile.private_key_path = self.private_key_path;
        profile.certificate_path = self.certificate_path;
        profile.passphrase = passphrase.clone();
        profile.agent_forwarding = self.agent_forwarding;
        profile.startup_command = self.startup_command;
        profile.charset = if self.charset.trim().is_empty() {
            DEFAULT_SESSION_CHARSET.to_string()
        } else {
            self.charset
        };
        profile.shell_type = ShellType::Posix;
        profile.has_stored_password = !password.is_empty();
        profile.has_stored_passphrase = !passphrase.is_empty();
        profile.ensure_auth_method();
        profile
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportedBatch {
    pub sessions: Vec<ImportedSessionDraft>,
    pub issues: Vec<ImportIssue>,
}

impl ImportedBatch {
    pub fn push_issue(
        &mut self,
        kind: ImportIssueKind,
        entry_name: impl Into<String>,
        reason: ImportIssueReason,
    ) {
        self.issues.push(ImportIssue {
            kind,
            entry_name: entry_name.into(),
            reason,
        });
    }

    pub fn issue_count(&self, kind: ImportIssueKind) -> usize {
        self.issues
            .iter()
            .filter(|issue| issue.kind == kind)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vnc_hosts_keep_the_port_separate_and_preserve_ssh_exit_names() {
        for (input, host) in [
            (" desktop.lan ", "desktop.lan"),
            ("127.0.0.1", "127.0.0.1"),
            ("[::1]", "::1"),
            ("2001:db8::2", "2001:db8::2"),
            ("[fe80::1%en0]", "fe80::1%en0"),
        ] {
            assert_eq!(normalize_vnc_host(input), Some(host));
        }
        for input in [
            "",
            ":1",
            "host:1",
            "vnc://host",
            "a b",
            "[host]",
            "[::1]:5900",
            "::1%",
            "user@host",
        ] {
            assert!(normalize_vnc_host(input).is_none());
        }
    }

    #[test]
    fn connection_label_prefers_profile_name() {
        let mut profile = SessionProfile::blank("session-1", 1);
        profile.name = "Production".into();
        profile.host = "example.com".into();
        profile.username = "akko".into();

        assert_eq!(profile.connection_label(), "Production");
    }

    #[test]
    fn connection_label_falls_back_to_summary_when_name_is_blank() {
        let mut profile = SessionProfile::blank("session-1", 1);
        profile.name = "   ".into();
        profile.host = "example.com".into();
        profile.username = "akko".into();

        assert_eq!(profile.connection_label(), "akko@example.com:22");
    }

    #[test]
    fn explicit_password_auth_survives_with_key_path_present() {
        let mut profile = SessionProfile::blank("session-2", 1);
        profile.name = "Pinned".into();
        profile.host = "example.com".into();
        profile.username = "akko".into();
        profile.auth_method = Some(AuthMethod::Password);
        profile.private_key_path = "C:/Users/akko/.ssh/id_ed25519".into();
        profile.has_stored_password = true;

        assert_eq!(profile.effective_auth_method(), AuthMethod::Password);
    }

    #[test]
    fn desktop_qualification_and_metadata_do_not_expose_credentials() {
        let mut profile = SessionProfile::blank_rdp("desktop", 1);
        assert_eq!(profile.port, 3389);
        let config = profile.rdp.as_mut().unwrap();
        assert_eq!(config.connection_mode, RdpConnectionMode::Direct);
        config.domain = "LAB".into();
        config.open_mode = RdpOpenMode::Embedded;
        config.connection_mode = RdpConnectionMode::SshTunnel;
        config.ssh_profile_id = Some("gateway".into());
        for (account, qualified) in [
            ("demo", r"LAB\demo"),
            (r"OTHER\demo", r"OTHER\demo"),
            ("demo@example.invalid", "demo@example.invalid"),
        ] {
            profile.username = account.into();
            assert_eq!(profile.rdp_username(), qualified);
        }
        profile.password = "test-only-value".into();
        let document = serde_json::to_string(&profile).unwrap();
        assert!(!document.contains(&profile.password));
        assert!(!format!("{profile:?}").contains(&profile.password));
        profile.password.clear();
        assert_eq!(
            serde_json::from_str::<SessionProfile>(&document).unwrap(),
            profile
        );
    }

    #[test]
    fn blank_profiles_default_to_ssh_kind() {
        let profile = SessionProfile::blank("session-3", 1);

        assert_eq!(profile.kind, ProfileKind::Ssh);
    }

    #[test]
    fn legacy_profile_without_entry_proxy_defaults_to_direct() {
        let profile = SessionProfile::blank("session-legacy", 1);
        let mut value = serde_json::to_value(profile).expect("profile should serialize");
        value
            .as_object_mut()
            .expect("profile should be an object")
            .remove("entry_proxy_id");

        let profile: SessionProfile =
            serde_json::from_value(value).expect("legacy profile should deserialize");
        assert_eq!(profile.entry_proxy_id, None);
    }

    #[test]
    fn edit_shortcut_is_opt_in_and_survives_reload() {
        let mut profile = SessionProfile::blank("shortcut", 1);
        let legacy = serde_json::to_value(&profile).unwrap();
        assert!(legacy.get("edit_shortcut").is_none());
        assert!(
            !serde_json::from_value::<SessionProfile>(legacy)
                .unwrap()
                .edit_shortcut
        );
        profile.edit_shortcut = true;
        let saved = serde_json::to_value(profile).unwrap();
        assert!(
            serde_json::from_value::<SessionProfile>(saved)
                .unwrap()
                .edit_shortcut
        );
    }

    #[test]
    fn legacy_profile_without_remote_path_favorites_defaults_to_empty() {
        let profile = SessionProfile::blank("session-legacy", 1);
        let mut value = serde_json::to_value(profile).expect("profile should serialize");
        value
            .as_object_mut()
            .expect("profile should be an object")
            .remove("remote_path_favorites");

        let profile: SessionProfile =
            serde_json::from_value(value).expect("legacy profile should deserialize");
        assert!(profile.remote_path_favorites.is_empty());
    }

    #[test]
    fn remote_path_favorites_round_trip_with_profile() {
        let mut profile = SessionProfile::blank("session-favorites", 1);
        profile.remote_path_favorites = vec!["/srv/app".into(), "/var/log".into()];

        let json = serde_json::to_string(&profile).expect("profile should serialize");
        let restored: SessionProfile =
            serde_json::from_str(&json).expect("profile should deserialize");

        assert_eq!(
            restored.remote_path_favorites,
            profile.remote_path_favorites
        );
    }

    #[test]
    fn legacy_profile_without_kind_defaults_to_ssh() {
        let profile = SessionProfile::blank("session-legacy", 1);
        let mut value = serde_json::to_value(profile).expect("profile should serialize");
        value
            .as_object_mut()
            .expect("profile should be an object")
            .remove("kind");

        let profile: SessionProfile =
            serde_json::from_value(value).expect("legacy profile should deserialize");
        assert_eq!(profile.kind, ProfileKind::Ssh);
        assert!(!profile.is_local());
    }

    #[test]
    fn legacy_profile_without_local_fields_defaults_to_empty() {
        let profile = SessionProfile::blank("session-legacy", 1);
        let mut value = serde_json::to_value(profile).expect("profile should serialize");
        let object = value.as_object_mut().expect("profile should be an object");
        object.remove("local_shell");
        object.remove("local_shell_args");
        object.remove("local_working_directory");

        let profile: SessionProfile =
            serde_json::from_value(value).expect("legacy profile should deserialize");
        assert!(profile.local_shell.is_empty());
        assert!(profile.local_shell_args.is_empty());
        assert!(profile.local_working_directory.is_empty());
    }

    #[test]
    fn local_profile_round_trips() {
        let mut profile = SessionProfile::blank_local("session-local", 2);
        profile.name = "本机 PowerShell".into();
        profile.local_shell = "C:/Program Files/PowerShell/7/pwsh.exe".into();
        profile.local_shell_args = "-NoLogo".into();
        profile.local_working_directory = "C:/workspace".into();

        let json = serde_json::to_string(&profile).expect("profile should serialize");
        let restored: SessionProfile =
            serde_json::from_str(&json).expect("profile should deserialize");

        assert_eq!(restored.kind, ProfileKind::Local);
        assert!(restored.is_local());
        assert_eq!(restored.local_shell, profile.local_shell);
        assert_eq!(restored.local_shell_args, profile.local_shell_args);
        assert_eq!(
            restored.local_working_directory,
            profile.local_working_directory
        );
    }

    #[test]
    fn telnet_profile_round_trips_and_summarizes_without_username() {
        let mut profile = SessionProfile::blank("session-telnet", 1);
        profile.kind = ProfileKind::Telnet;
        profile.host = "switch.lan".into();
        profile.port = 23;

        assert!(profile.is_telnet());
        assert!(!profile.is_ssh());
        assert_eq!(profile.summary(), "switch.lan:23");

        let json = serde_json::to_string(&profile).expect("profile should serialize");
        assert!(json.contains("\"kind\":\"telnet\""));
        let restored: SessionProfile =
            serde_json::from_str(&json).expect("profile should deserialize");
        assert_eq!(restored.kind, ProfileKind::Telnet);

        profile.username = "admin".into();
        assert_eq!(profile.summary(), "admin@switch.lan:23");
    }

    #[test]
    fn telnet_agent_execution_is_opt_in_and_round_trips() {
        let mut profile = SessionProfile::blank("session-telnet", 1);
        assert!(!profile.agent_suggests_only());
        profile.kind = ProfileKind::Telnet;
        assert!(profile.agent_suggests_only());

        let json = serde_json::to_string(&profile).expect("profile should serialize");
        assert!(!json.contains("telnet_agent_exec"));

        profile.telnet_agent_exec = true;
        assert!(!profile.agent_suggests_only());
        let json = serde_json::to_string(&profile).expect("profile should serialize");
        let restored: SessionProfile =
            serde_json::from_str(&json).expect("profile should deserialize");
        assert!(restored.telnet_agent_exec);
    }

    #[test]
    fn local_profile_summary_reports_shell_or_localhost() {
        let mut profile = SessionProfile::blank_local("session-local", 1);
        assert_eq!(profile.summary(), "localhost");

        profile.local_shell = "/bin/zsh".into();
        assert_eq!(profile.summary(), "/bin/zsh");
        assert_eq!(profile.connection_label(), "Local 1");
    }
}

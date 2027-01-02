//! Desktop-only, transient sessions. No external client detection, persisted credentials or logs.
use crate::{RdpConnectionMode, RdpService};
use miaominal_core::profile::{AuthMethod, SessionProfile};
use miaominal_rdp::embedded::Connection;
use tokio::runtime::Handle;
use zeroize::Zeroizing;

pub use miaominal_rdp::embedded::{
    Button, CertificateIssue, CertificatePrompt, ClipboardAction, ClipboardError, ClipboardResult,
    ConnectionQuality, DownloadTarget, Failure, Frame, Input, PointerBitmap, PointerUpdate,
    Session, Stage, Status, TILE_SIZE, TilePatch, Update, Updates, Upload,
};

/// Safe to retain in a closed tab. SSH shortcuts never carry a password or consent to reuse one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopSource {
    pub profile_id: String,
    pub shortcut: Option<(RdpConnectionMode, u16)>,
}

/// One launch only. Bind consent to the SSH account shown before a vault unlock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshPasswordReuse {
    pub host: String,
    pub port: u16,
    pub username: String,
}

/// Only connection metadata crosses into the desktop view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopTarget {
    pub source: DesktopSource,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub mode: RdpConnectionMode,
    pub ssh_profile_id: Option<String>,
    pub has_stored_password: bool,
    pub(crate) reuse: Option<SshPasswordReuse>,
    pub preferences: miaominal_core::rdp::RdpPreferences,
}

impl DesktopSource {
    pub fn saved(profile_id: String) -> Self {
        Self {
            profile_id,
            shortcut: None,
        }
    }

    pub fn resolve(&self, profile: &SessionProfile) -> Option<DesktopTarget> {
        self.resolve_for_launch(profile, None)
    }

    pub fn resolve_for_launch(
        &self,
        profile: &SessionProfile,
        reuse: Option<&SshPasswordReuse>,
    ) -> Option<DesktopTarget> {
        if self.profile_id != profile.id {
            return None;
        }
        let (mode, port, username, ssh_profile_id) = match self.shortcut {
            Some((mode, port)) if profile.is_ssh() && port != 0 => {
                (mode, port, profile.username.clone(), None)
            }
            None if profile.is_rdp() => {
                let route = profile.rdp.as_ref();
                (
                    route.map(|r| r.connection_mode).unwrap_or_default(),
                    profile.port,
                    profile.rdp_username(),
                    route.and_then(|r| r.ssh_profile_id.clone()),
                )
            }
            _ => return None,
        };
        if let Some(account) = reuse
            && (self.shortcut.is_none()
                || profile.effective_auth_method() != AuthMethod::Password
                || account.host != profile.host
                || account.port != profile.port
                || account.username != profile.username
                || account.username.trim().is_empty())
        {
            return None;
        }
        Some(DesktopTarget {
            source: self.clone(),
            name: profile.connection_label(),
            host: profile.host.clone(),
            port,
            username,
            mode,
            ssh_profile_id,
            preferences: if profile.is_rdp() {
                profile
                    .rdp
                    .as_ref()
                    .and_then(|r| r.desktop)
                    .unwrap_or_default()
            } else {
                Default::default()
            },
            has_stored_password: (profile.is_rdp() || reuse.is_some())
                && profile.has_stored_password,
            reuse: reuse.cloned(),
        })
    }
}

/// Binds the credential-bearing request to its validated host and optional
/// tunnel. Only the service can construct or consume it.
pub struct PreparedDesktop {
    pub(crate) profile: DesktopTarget,
    pub(crate) connection: Connection,
    pub(crate) tunnel: Option<(String, std::net::SocketAddr)>,
}

impl PreparedDesktop {
    pub fn with_desktop_size(mut self, size: (u16, u16)) -> Self {
        self.connection = self.connection.with_desktop_size(size);
        self
    }

    pub fn with_desktop_scale_factor(mut self, scale_percent: u32) -> Self {
        self.connection = self.connection.with_desktop_scale_factor(scale_percent);
        self
    }
}

impl RdpService {
    /// Start a direct connection using credentials supplied for just this session.
    pub fn connect_direct(
        runtime: &Handle,
        host: &str,
        port: u16,
        username: &str,
        password: Zeroizing<String>,
    ) -> Result<(Session, Updates), Failure> {
        let target = Connection::new(host, port, username, password)?;
        Ok(Session::start(runtime, target))
    }

    pub fn connect_direct_with_size(
        runtime: &Handle,
        host: &str,
        port: u16,
        username: &str,
        password: Zeroizing<String>,
        desktop_size: Option<(u16, u16)>,
    ) -> Result<(Session, Updates), Failure> {
        Self::connect_direct_with_display(runtime, host, port, username, password, desktop_size, None)
    }

    pub fn connect_direct_with_display(
        runtime: &Handle,
        host: &str,
        port: u16,
        username: &str,
        password: Zeroizing<String>,
        desktop_size: Option<(u16, u16)>,
        scale_percent: Option<u32>,
    ) -> Result<(Session, Updates), Failure> {
        let mut target = Connection::new(host, port, username, password)?;
        if let Some(size) = desktop_size {
            target = target.with_desktop_size(size);
        }
        if let Some(scale) = scale_percent {
            target = target.with_desktop_scale_factor(scale);
        }
        Ok(Session::start(runtime, target))
    }
}

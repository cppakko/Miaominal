use super::*;
use crate::embedded_rdp::{DesktopTarget, Failure, PreparedDesktop, Session, Updates};
use std::net::SocketAddr;
use zeroize::Zeroizing;

impl RdpService {
    /// A delayed keyring read must never authorize a different protocol or endpoint.
    fn current_desktop(&self, expected: &DesktopTarget) -> Result<(), Failure> {
        let catalog = self.inner.catalog.read().map_err(|_| Failure::Changed)?;
        let current = catalog
            .profiles
            .iter()
            .find(|p| p.id == expected.source.profile_id)
            .ok_or(Failure::Changed)?;
        let mut resolved = expected
            .source
            .resolve_for_launch(current, expected.reuse.as_ref())
            .ok_or(Failure::Changed)?;
        // The tab title is presentation only.
        resolved.name.clone_from(&expected.name);
        if &resolved != expected {
            return Err(Failure::Changed);
        }
        Ok(())
    }

    async fn wait_for_listener(
        &self,
        id: &str,
        profile: &DesktopTarget,
    ) -> Result<SocketAddr, Failure> {
        let target = RdpEndpoint::new(
            if profile.source.shortcut.is_some() {
                "127.0.0.1"
            } else {
                &profile.host
            },
            profile.port,
        )
        .map_err(|_| Failure::InvalidTarget)?;
        let mut snapshots = self.subscribe();
        loop {
            {
                let snapshot = snapshots.borrow_and_update();
                let entry = snapshot.session(id).ok_or(Failure::Tunnel)?;
                if !entry.tunnel_only()
                    || entry.profile_id() != profile.source.profile_id
                    || entry.mode() != RdpConnectionMode::SshTunnel
                    || entry.remote_host() != target.host()
                    || entry.remote_port() != profile.port
                    || !entry.state().is_active()
                {
                    return Err(Failure::Tunnel);
                }
                if let Some(port) = entry.local_port() {
                    let ip = entry.local_host().parse().map_err(|_| Failure::Tunnel)?;
                    return Ok(SocketAddr::new(ip, port));
                }
            }
            snapshots.changed().await.map_err(|_| Failure::Tunnel)?;
        }
    }

    /// Run blocking vault work off the UI thread. Return an opaque request, never a password.
    pub async fn prepare_desktop(
        &self,
        expected: &DesktopTarget,
        entered: Option<Zeroizing<String>>,
        entered_user: Option<String>,
        tunnel: Option<String>,
    ) -> Result<PreparedDesktop, Failure> {
        self.current_desktop(expected)?;
        // An override belongs to this attempt only. Never pair an edited
        // username with a password fetched for the saved account.
        let username = match entered_user {
            Some(user) if entered.is_some() => user,
            None if expected.source.shortcut.is_none() || expected.reuse.is_some() => {
                expected.username.clone()
            }
            _ => return Err(Failure::Credentials),
        };
        let tunnel = match (expected.mode, tunnel) {
            (RdpConnectionMode::Direct, None) => None,
            (RdpConnectionMode::SshTunnel, Some(id)) => {
                let address = self.wait_for_listener(&id, expected).await?;
                Some((id, address))
            }
            _ => return Err(Failure::Changed),
        };
        let password = if let Some(password) = entered {
            password
        } else {
            if !expected.has_stored_password {
                return Err(Failure::Credentials);
            }
            let expected = expected.clone();
            let service = self.clone();
            self.inner
                .runtime
                .spawn_blocking(move || {
                    let _guard = miaominal_secrets::lock_sync_data();
                    service.current_desktop(&expected)?;
                    service
                        .stored_password(
                            &expected.source.profile_id,
                            expected.source.shortcut.is_none(),
                        )
                        .ok()
                        .flatten()
                        .ok_or(Failure::Credentials)
                })
                .await
                .map_err(|_| Failure::Credentials)??
        };
        let connection = miaominal_rdp::embedded::Connection::new(
            &expected.host,
            expected.port,
            &username,
            password,
        )?
        .with_preferences(expected.preferences);
        Ok(PreparedDesktop {
            profile: expected.clone(),
            connection,
            tunnel,
        })
    }

    /// Only the live owner may perform this step, after checking its connection generation.
    pub fn start_desktop(&self, request: PreparedDesktop) -> Result<(Session, Updates), Failure> {
        self.current_desktop(&request.profile)?;
        let mut connection = request.connection;
        if let Some((id, address)) = request.tunnel {
            // stop() clears the listener immediately, even before the SSH worker exits.
            let entries = self.inner.entries.lock().map_err(|_| Failure::Tunnel)?;
            let entry = entries.get(&id).ok_or(Failure::Tunnel)?;
            if entry.stopping
                || !entry.snapshot.tunnel_only()
                || !entry.snapshot.state().is_active()
                || entry.snapshot.profile_id() != request.profile.source.profile_id
                || entry.snapshot.local_port() != Some(address.port())
                || entry.snapshot.local_host().parse::<std::net::IpAddr>().ok()
                    != Some(address.ip())
            {
                return Err(Failure::Tunnel);
            }
            connection = connection.via_loopback(address)?;
        }
        Ok(Session::start(&self.inner.runtime, connection))
    }
}

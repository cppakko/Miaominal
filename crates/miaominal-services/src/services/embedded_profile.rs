use super::*;
use crate::embedded_rdp::{Failure, PreparedDesktop, Session, Updates};
use std::net::SocketAddr;
use zeroize::Zeroizing;

impl RdpService {
    /// A delayed keyring read must never authorize a different protocol or endpoint.
    fn current_desktop(&self, expected: &SessionProfile) -> Result<(), Failure> {
        let catalog = self.inner.catalog.read().map_err(|_| Failure::Changed)?;
        let current = catalog
            .profiles
            .iter()
            .find(|p| p.id == expected.id)
            .ok_or(Failure::Changed)?;
        if !current.is_rdp()
            || !expected.is_rdp()
            || current.host != expected.host
            || current.port != expected.port
            || current.username != expected.username
            || current.rdp != expected.rdp
            || current.has_stored_password != expected.has_stored_password
        {
            return Err(Failure::Changed);
        }
        Ok(())
    }

    async fn wait_for_listener(
        &self,
        id: &str,
        profile: &SessionProfile,
    ) -> Result<SocketAddr, Failure> {
        let target =
            RdpEndpoint::new(&profile.host, profile.port).map_err(|_| Failure::InvalidTarget)?;
        let mut snapshots = self.subscribe();
        loop {
            {
                let snapshot = snapshots.borrow_and_update();
                let entry = snapshot.session(id).ok_or(Failure::Tunnel)?;
                if !entry.tunnel_only()
                    || entry.profile_id() != profile.id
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
        expected: &SessionProfile,
        entered: Option<Zeroizing<String>>,
        tunnel: Option<String>,
    ) -> Result<PreparedDesktop, Failure> {
        self.current_desktop(expected)?;
        // Profile metadata is retained only for identity checks. One-shot credentials
        // must arrive separately and expire with the prepared request.
        if !expected.password.is_empty() || !expected.passphrase.is_empty() {
            return Err(Failure::Credentials);
        }
        let mode = expected
            .rdp
            .as_ref()
            .map(|rdp| rdp.connection_mode)
            .unwrap_or_default();
        let tunnel = match (mode, tunnel) {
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
                        .stored_password(&expected.id, true)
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
            &expected.rdp_username(),
            password,
        )?;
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
                || entry.snapshot.profile_id() != request.profile.id
                || entry.snapshot.local_port() != Some(address.port())
                || entry.snapshot.local_host() != address.ip().to_string()
            {
                return Err(Failure::Tunnel);
            }
            connection = connection.via_loopback(address)?;
        }
        Ok(Session::start(&self.inner.runtime, connection))
    }
}

use super::*;
use crate::embedded_rdp::{Failure, Session, Updates};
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
            || current
                .rdp
                .as_ref()
                .is_some_and(|rdp| rdp.connection_mode != RdpConnectionMode::Direct)
        {
            return Err(Failure::Changed);
        }
        Ok(())
    }

    /// Run blocking vault work off the UI thread. Return an opaque request, never a password.
    pub async fn prepare_desktop(
        &self,
        expected: &SessionProfile,
        entered: Option<Zeroizing<String>>,
    ) -> Result<miaominal_rdp::embedded::Connection, Failure> {
        self.current_desktop(expected)?;
        let password = if let Some(password) = entered {
            password
        } else {
            let secrets = self
                .inner
                .secrets
                .read()
                .map_err(|_| Failure::Credentials)?
                .clone();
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
                    secrets
                        .get(&expected.id, SecretKind::Password)
                        .ok()
                        .flatten()
                        .map(Zeroizing::new)
                        .ok_or(Failure::Credentials)
                })
                .await
                .map_err(|_| Failure::Credentials)??
        };
        self.current_desktop(expected)?;
        miaominal_rdp::embedded::Connection::new(
            &expected.host,
            expected.port,
            &expected.rdp_username(),
            password,
        )
    }

    /// Only the live owner may perform this step, after checking its connection generation.
    pub fn start_desktop(
        &self,
        expected: &SessionProfile,
        request: miaominal_rdp::embedded::Connection,
    ) -> Result<(Session, Updates), Failure> {
        self.current_desktop(expected)?;
        Ok(Session::start(&self.inner.runtime, request))
    }
}

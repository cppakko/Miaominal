//! IronRDP's verifier is synchronous. Decline the first untrusted handshake,
//! then await the UI without blocking the runtime or holding an idle socket.
use super::{Connection, Failure, Stage, Status, phase_with_error};
use rustls::CertificateError;
use sha2::{Digest, Sha256};
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot, watch},
    time::timeout,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertificateIssue {
    UnknownIssuer,
    CaAsServer,
    NameMismatch,
    Expired,
    NotYetValid,
}

impl CertificateIssue {
    fn from_error(error: &std::io::Error) -> Option<Self> {
        let rustls::Error::InvalidCertificate(issue) =
            error.get_ref()?.downcast_ref::<rustls::Error>()?
        else {
            return None;
        };
        Some(match issue {
            CertificateError::UnknownIssuer => Self::UnknownIssuer,
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                Self::NameMismatch
            }
            CertificateError::Expired | CertificateError::ExpiredContext { .. } => Self::Expired,
            CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                Self::NotYetValid
            }
            // Some self-signed server certificates carry the CA bit. Only the
            // exact leaf can be approved. Never install it as a trust anchor.
            CertificateError::Other(other)
                if matches!(
                    other.0.downcast_ref::<webpki::Error>(),
                    Some(webpki::Error::CaUsedAsEndEntity)
                ) =>
            {
                Self::CaAsServer
            }
            _ => return None,
        })
    }
}

/// The reply is single-use and bound to the original session. Dropping it rejects.
pub struct CertificatePrompt {
    pub endpoint: String,
    pub fingerprint: String,
    pub issue: CertificateIssue,
    approval: oneshot::Sender<()>,
}

impl CertificatePrompt {
    pub fn accept_once(self) {
        let _ = self.approval.send(());
    }
}

pub(super) struct Challenge {
    leaf: Arc<[u8]>,
    issue: CertificateIssue,
}

impl Challenge {
    pub(super) async fn confirm(
        self,
        target: &Connection,
        prompts: &mpsc::Sender<CertificatePrompt>,
    ) -> Result<Arc<[u8]>, Failure> {
        let endpoint = crate::RdpEndpoint::new(&target.host, target.port)
            .map_err(|_| Failure::InvalidTarget)?
            .address();
        let fingerprint = Sha256::digest(&self.leaf)
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(":");
        let (approval, response) = oneshot::channel();
        prompts
            .send(CertificatePrompt {
                endpoint,
                fingerprint,
                issue: self.issue,
                approval,
            })
            .await
            .map_err(|_| Failure::At(Stage::Verifying))?;
        timeout(Duration::from_secs(120), response)
            .await
            .map_err(|_| Failure::Timeout(Stage::Verifying))?
            .map_err(|_| Failure::At(Stage::Verifying))?;
        Ok(self.leaf)
    }
}

pub(super) enum Upgrade {
    Ready(Box<ironrdp_tls::TlsStream<TcpStream>>, Vec<u8>),
    Untrusted(Challenge),
}

pub(super) async fn upgrade(
    tcp: TcpStream,
    target: &Connection,
    state: &watch::Sender<Status>,
    approved: Option<Arc<[u8]>>,
) -> Result<Upgrade, Failure> {
    let rejected = Arc::new(OnceLock::new());
    let pin_mismatch = Arc::new(AtomicBool::new(false));
    let capture = rejected.clone();
    let mismatch = pin_mismatch.clone();
    let pin = approved.clone();
    let verify = Arc::new(move |der: &[u8], _: &str, _: &str| {
        if let Some(pin) = &pin {
            if pin.as_ref() == der {
                return true;
            }
            mismatch.store(true, Ordering::Relaxed);
            return false;
        }
        let _ = capture.set(Arc::from(der));
        false
    });
    phase_with_error(
        state,
        Stage::Verifying,
        async {
            let result = ironrdp_tls::upgrade_with_certificate_validation_callback(
                tcp,
                &target.host,
                verify,
            )
            .await;
            let (tls, cert) = match result {
                Ok(pair) => pair,
                Err(error) => {
                    if pin_mismatch.load(Ordering::Relaxed) {
                        return Err(Failure::CertificateChanged);
                    }
                    let issue = CertificateIssue::from_error(&error)
                        .ok_or(Failure::At(Stage::Verifying))?;
                    let leaf = rejected
                        .get()
                        .cloned()
                        .ok_or(Failure::At(Stage::Verifying))?;
                    return Ok(Upgrade::Untrusted(Challenge { leaf, issue }));
                }
            };
            // A replacement certificate might pass normal PKI validation, in which
            // case IronRDP never invokes the callback. Check the peer before NLA.
            if let Some(pin) = approved {
                let leaf = tls
                    .get_ref()
                    .1
                    .peer_certificates()
                    .and_then(|chain| chain.first())
                    .ok_or(Failure::At(Stage::Verifying))?;
                if leaf.as_ref() != pin.as_ref() {
                    return Err(Failure::CertificateChanged);
                }
            }
            let key = ironrdp_tls::extract_tls_server_public_key(&cert)
                .ok_or(Failure::At(Stage::Verifying))?
                .to_vec();
            Ok(Upgrade::Ready(Box::new(tls), key))
        },
        |error| error,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_recognized_trust_issues_offer_a_decision() {
        let issue = |error| {
            CertificateIssue::from_error(&std::io::Error::other(rustls::Error::InvalidCertificate(
                error,
            )))
        };
        assert_eq!(
            issue(CertificateError::Expired),
            Some(CertificateIssue::Expired)
        );
        assert_eq!(
            issue(CertificateError::NotValidYet),
            Some(CertificateIssue::NotYetValid)
        );
        assert_eq!(
            issue(CertificateError::NotValidForName),
            Some(CertificateIssue::NameMismatch)
        );
        for error in [
            CertificateError::Revoked,
            CertificateError::BadSignature,
            CertificateError::BadEncoding,
            CertificateError::Other(rustls::OtherError(Arc::new(
                webpki::Error::UnsupportedCertVersion,
            ))),
        ] {
            assert_eq!(issue(error), None);
        }
    }
}

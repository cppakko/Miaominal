//! VeNCrypt TLS (X509Vnc) certificate verification with one-shot user approval
//! for self-signed or mismatched certificates before any RFB credentials are sent.
use crate::Failure;
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, Error as RustlsError, RootCertStore,
    SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt},
    sync::{mpsc, oneshot},
    time::timeout,
};
use tokio_rustls::{TlsConnector, client::TlsStream};

const CERT_PROMPT_TIMEOUT: Duration = Duration::from_secs(120);
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertificateIssue {
    UnknownIssuer,
    CaAsServer,
    NameMismatch,
    Expired,
    NotYetValid,
}

impl CertificateIssue {
    fn from_rustls(issue: &CertificateError) -> Option<Self> {
        Some(match issue {
            CertificateError::UnknownIssuer => Self::UnknownIssuer,
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                Self::NameMismatch
            }
            CertificateError::Expired | CertificateError::ExpiredContext { .. } => Self::Expired,
            CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                Self::NotYetValid
            }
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

/// One-shot certificate decision bound to a single VNC connection attempt.
/// Dropping the prompt rejects the connection.
pub struct CertificatePrompt {
    pub endpoint: String,
    pub fingerprint: String,
    pub issue: CertificateIssue,
    approval: oneshot::Sender<bool>,
}

impl CertificatePrompt {
    pub fn accept_once(self) {
        let _ = self.approval.send(true);
    }

    pub fn reject(self) {
        let _ = self.approval.send(false);
    }
}

/// TLS verification context for VeNCrypt X509Vnc connections.
#[derive(Clone)]
pub struct TlsConfig {
    pub server_name: String,
    pub endpoint: String,
    pub prompts: mpsc::Sender<CertificatePrompt>,
}

#[derive(Debug)]
enum VerifyOutcome {
    Verified,
    Promptable {
        leaf: Arc<[u8]>,
        issue: CertificateIssue,
    },
    Fatal,
}

#[derive(Debug)]
struct CapturingVerifier {
    inner: Arc<WebPkiServerVerifier>,
    outcome: Arc<Mutex<Option<VerifyOutcome>>>,
}

impl ServerCertVerifier for CapturingVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        match self.inner.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        ) {
            Ok(verified) => {
                *self.outcome.lock().unwrap() = Some(VerifyOutcome::Verified);
                Ok(verified)
            }
            Err(RustlsError::InvalidCertificate(issue)) => {
                if let Some(mapped) = CertificateIssue::from_rustls(&issue) {
                    *self.outcome.lock().unwrap() = Some(VerifyOutcome::Promptable {
                        leaf: Arc::from(end_entity.as_ref()),
                        issue: mapped,
                    });
                    // Allow the TLS handshake to complete so we can inspect the
                    // leaf certificate and ask the user asynchronously BEFORE
                    // transmitting any RFB credentials or messages.
                    Ok(ServerCertVerified::assertion())
                } else {
                    *self.outcome.lock().unwrap() = Some(VerifyOutcome::Fatal);
                    Err(RustlsError::InvalidCertificate(issue))
                }
            }
            Err(other) => {
                *self.outcome.lock().unwrap() = Some(VerifyOutcome::Fatal);
                Err(other)
            }
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

pub(crate) async fn upgrade_vencrypt_x509<S>(
    stream: S,
    tls: &TlsConfig,
) -> Result<TlsStream<S>, Failure>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let inner = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build()
        .map_err(|_| Failure::Certificate)?;
    let outcome = Arc::new(Mutex::new(None));
    let verifier = Arc::new(CapturingVerifier {
        inner,
        outcome: outcome.clone(),
    });
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| Failure::Certificate)?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    let server_name =
        ServerName::try_from(tls.server_name.clone()).map_err(|_| Failure::Certificate)?;
    let connector = TlsConnector::from(Arc::new(config));
    let mut tls_stream = timeout(TLS_HANDSHAKE_TIMEOUT, connector.connect(server_name, stream))
        .await
        .map_err(|_| Failure::HandshakeTimeout)?
        .map_err(|err| {
            log::debug!("VNC VeNCrypt TLS handshake failed: {:?}", err.kind());
            Failure::Certificate
        })?;

    // Check certificate validation outcome BEFORE returning the stream so zero
    // RFB credentials or messages are ever transmitted to an unapproved peer.
    let recorded = outcome.lock().unwrap().take();
    match recorded {
        Some(VerifyOutcome::Verified) => Ok(tls_stream),
        Some(VerifyOutcome::Promptable { leaf, issue }) => {
            let fingerprint = Sha256::digest(&leaf)
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect::<Vec<_>>()
                .join(":");
            let (approval, response) = oneshot::channel();
            if tls
                .prompts
                .send(CertificatePrompt {
                    endpoint: tls.endpoint.clone(),
                    fingerprint,
                    issue,
                    approval,
                })
                .await
                .is_err()
            {
                let _ = tls_stream.shutdown().await;
                return Err(Failure::Certificate);
            }
            match timeout(CERT_PROMPT_TIMEOUT, response).await {
                Ok(Ok(true)) => Ok(tls_stream),
                Ok(Ok(false)) | Ok(Err(_)) => {
                    let _ = tls_stream.shutdown().await;
                    Err(Failure::Certificate)
                }
                Err(_) => {
                    let _ = tls_stream.shutdown().await;
                    Err(Failure::HandshakeTimeout)
                }
            }
        }
        Some(VerifyOutcome::Fatal) | None => {
            let _ = tls_stream.shutdown().await;
            Err(Failure::Certificate)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_recognized_certificate_issues_are_promptable() {
        assert_eq!(
            CertificateIssue::from_rustls(&CertificateError::UnknownIssuer),
            Some(CertificateIssue::UnknownIssuer)
        );
        assert_eq!(
            CertificateIssue::from_rustls(&CertificateError::Expired),
            Some(CertificateIssue::Expired)
        );
        assert_eq!(
            CertificateIssue::from_rustls(&CertificateError::NotValidYet),
            Some(CertificateIssue::NotYetValid)
        );
        assert_eq!(
            CertificateIssue::from_rustls(&CertificateError::NotValidForName),
            Some(CertificateIssue::NameMismatch)
        );
        assert_eq!(
            CertificateIssue::from_rustls(&CertificateError::Revoked),
            None
        );
        assert_eq!(
            CertificateIssue::from_rustls(&CertificateError::BadSignature),
            None
        );
    }
}

//! Exercise the real IronRDP verifier and CredSSP exchange over loopback.
mod nla;
use super::*;
use ironrdp::pdu::nego::SecurityProtocol;
use picky::{
    hash::HashAlgorithm,
    key::{EcCurve, PrivateKey},
    signature::SignatureAlgorithm,
    x509::{certificate::CertificateBuilder, date::UtcDate, name::DirectoryName},
};
use rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer};
use std::sync::Arc;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tokio_rustls::TlsAcceptor;

fn server(ca: bool) -> TlsAcceptor {
    server_with_key(ca).0
}

fn server_with_key(ca: bool) -> (TlsAcceptor, Vec<u8>) {
    let key = PrivateKey::generate_ec(EcCurve::NistP256).unwrap();
    let cert = CertificateBuilder::new()
        .validity(
            UtcDate::ymd(2020, 1, 1).unwrap(),
            UtcDate::ymd(2099, 1, 1).unwrap(),
        )
        .self_signed(DirectoryName::new_common_name("desktop.invalid"), &key)
        .ca(ca)
        .signature_hash_type(SignatureAlgorithm::Ecdsa(HashAlgorithm::SHA2_256))
        .build()
        .unwrap();
    let config = ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![cert.to_der().unwrap().into()],
        PrivatePkcs8KeyDer::from(key.to_pkcs8().unwrap()).into(),
    )
    .unwrap();
    // For this fixed P-256 fixture, the subjectPublicKey is a 65-byte
    // uncompressed point at the end of SubjectPublicKeyInfo.
    let spki = cert.public_key().to_der().unwrap();
    let point = spki.last_chunk::<65>().unwrap();
    assert_eq!(point[0], 4);
    (TlsAcceptor::from(Arc::new(config)), point.to_vec())
}

async fn accept_tls(
    listener: &TcpListener,
    server: &TlsAcceptor,
    protocol: SecurityProtocol,
) -> std::io::Result<tokio_rustls::server::TlsStream<tokio::net::TcpStream>> {
    let (mut tcp, _) = listener.accept().await.unwrap();
    let mut header = [0; 4];
    tcp.read_exact(&mut header).await.unwrap();
    let len = usize::from(u16::from_be_bytes([header[2], header[3]]));
    let mut request = vec![0; len - 4];
    tcp.read_exact(&mut request).await.unwrap();
    // X.224 Connection Confirm with the selected NLA protocol.
    let mut response = vec![3, 0, 0, 19, 14, 0xd0, 0, 0, 0, 0, 0, 2, 0, 8, 0];
    response.extend_from_slice(&protocol.bits().to_le_bytes());
    tcp.write_all(&response).await.unwrap();
    server.accept(tcp).await
}

async fn handshake(listener: &TcpListener, server: &TlsAcceptor) -> bool {
    let Ok(mut tls) = accept_tls(listener, server, SecurityProtocol::HYBRID).await else {
        return false;
    };
    tls.read_u8().await.is_ok()
}

async fn challenge(
    listener: &TcpListener,
    server: &TlsAcceptor,
    issue: CertificateIssue,
) -> (Session, Updates, CertificatePrompt) {
    let connection = desktop()
        .via_loopback(listener.local_addr().unwrap())
        .unwrap();
    let (session, mut updates) = Session::start(&Handle::current(), connection);
    assert!(!handshake(listener, server).await);
    loop {
        match updates.next().await.unwrap() {
            Update::Certificate(prompt) => {
                assert_eq!(prompt.issue, issue);
                assert_eq!(prompt.endpoint, "desktop.invalid:3391");
                assert_eq!(prompt.fingerprint.split(':').count(), 32);
                return (session, updates, prompt);
            }
            Update::State(Status::Active(
                Stage::Transport | Stage::Negotiating | Stage::Verifying,
            )) => {}
            Update::State(other) => panic!("Unexpected state before approval: {other:?}"),
            Update::Pointer(_) => {}
            Update::Image(_) => panic!("Unexpected image"),
        }
    }
}

async fn expect_failure(mut updates: Updates, expected: Failure) {
    loop {
        match updates.next().await.unwrap() {
            Update::State(Status::Active(
                Stage::Transport | Stage::Negotiating | Stage::Verifying,
            )) => {}
            Update::State(Status::Failed(actual)) if actual == expected => return,
            Update::State(other) => panic!("Expected {expected:?}, got {other:?}"),
            _ => panic!("Expected {expected:?}, got non-state update"),
        }
    }
}

#[tokio::test]
async fn one_time_approval_requires_the_very_same_leaf_before_nla() {
    timeout(Duration::from_secs(15), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let original = server(false);
        let (_session, _updates, prompt) =
            challenge(&listener, &original, CertificateIssue::UnknownIssuer).await;
        prompt.accept_once();
        assert!(handshake(&listener, &original).await);

        // A new session to the same endpoint requests approval again.
        let (_session, updates, prompt) =
            challenge(&listener, &original, CertificateIssue::UnknownIssuer).await;
        prompt.accept_once();
        assert!(!handshake(&listener, &server(false)).await);
        expect_failure(updates, Failure::CertificateChanged).await;

        let ca = server(true);
        let (_session, _updates, prompt) =
            challenge(&listener, &ca, CertificateIssue::CaAsServer).await;
        prompt.accept_once();
        assert!(handshake(&listener, &ca).await);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn rejection_and_cancellation_do_not_retry() {
    timeout(Duration::from_secs(15), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = server(false);
        let (_session, updates, prompt) =
            challenge(&listener, &server, CertificateIssue::UnknownIssuer).await;
        drop(prompt);
        expect_failure(updates, Failure::At(Stage::Verifying)).await;

        let (session, mut updates, prompt) =
            challenge(&listener, &server, CertificateIssue::UnknownIssuer).await;
        drop(session);
        assert!(matches!(
            updates.next().await,
            Some(Update::State(Status::Disconnected))
        ));
        prompt.accept_once();
        assert!(
            timeout(Duration::from_millis(50), listener.accept())
                .await
                .is_err()
        );
    })
    .await
    .unwrap();
}

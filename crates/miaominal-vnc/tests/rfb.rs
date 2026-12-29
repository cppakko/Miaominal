use miaominal_vnc::{Failure, Input, Session, Status, Update, Updates};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex},
    runtime::Handle,
    time::{Duration, timeout},
};
use zeroize::Zeroizing;

const V33: &[u8; 12] = b"RFB 003.003\n";
const V37: &[u8; 12] = b"RFB 003.007\n";
const V38: &[u8; 12] = b"RFB 003.008\n";

fn start() -> (Session, Updates, DuplexStream) {
    let (local, peer) = duplex(64);
    let (session, updates) =
        Session::over_stream(&Handle::current(), local, Zeroizing::new("testonly".into())).unwrap();
    (session, updates, peer)
}

async fn expect(peer: &mut DuplexStream, bytes: &[u8]) {
    let mut actual = vec![0; bytes.len()];
    peer.read_exact(&mut actual).await.unwrap();
    assert_eq!(actual, bytes);
}

async fn offer(peer: &mut DuplexStream, version: &[u8; 12], security: &[u8]) {
    for byte in version {
        peer.write_u8(*byte).await.unwrap();
        tokio::task::yield_now().await;
    }
    expect(peer, version).await;
    for byte in security {
        peer.write_u8(*byte).await.unwrap();
        tokio::task::yield_now().await;
    }
}

async fn authenticate(peer: &mut DuplexStream, version: &[u8; 12]) {
    if version == V33 {
        offer(peer, version, &[0, 0, 0, 2]).await;
    } else {
        offer(peer, version, &[4, 1, 19, 2, 30]).await;
        expect(peer, &[2]).await;
    }
    peer.write_all(&[42; 16]).await.unwrap();
    peer.read_exact(&mut [0; 16]).await.unwrap();
}

async fn state(updates: &mut Updates) -> Status {
    match updates.next().await.unwrap() {
        Update::State(status) => status,
        Update::Image(_) => panic!("unexpected frame"),
    }
}

async fn handshake_started(updates: &mut Updates) {
    assert_eq!(state(updates).await, Status::Connecting);
    assert_eq!(state(updates).await, Status::Handshaking);
}

#[tokio::test]
async fn password_only_fragmented_handshakes_and_idle_input() {
    for version in [V33, V37, V38] {
        timeout(Duration::from_secs(3), async {
            let (mut session, mut updates, mut peer) = start();
            handshake_started(&mut updates).await;
            authenticate(&mut peer, version).await;
            peer.write_u32(0).await.unwrap();
            expect(&mut peer, &[1]).await;
            peer.write_all(&[
                0, 2, 0, 1, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0, 0, 0, 0, 0,
            ])
            .await
            .unwrap();
            peer.read_exact(&mut [0; 20]).await.unwrap();
            expect(&mut peer, &[2, 0, 0, 1, 0, 0, 0, 0]).await;
            expect(&mut peer, &[3, 0, 0, 0, 0, 0, 0, 2, 0, 1]).await;
            assert_eq!(state(&mut updates).await, Status::Connected);
            peer.write_all(&[
                0, 0, 0, 1, 0, 0, 0, 0, 0, 2, 0, 1, 0, 0, 0, 0, 3, 2, 1, 0, 6, 5, 4, 9,
            ])
            .await
            .unwrap();
            let Some(Update::Image(frame)) = updates.next().await else {
                panic!("missing frame")
            };
            assert_eq!((frame.width, frame.height), (2, 1));
            assert_eq!(frame.bgra, [3, 2, 1, 255, 6, 5, 4, 255]);
            expect(&mut peer, &[3, 1, 0, 0, 0, 0, 0, 2, 0, 1]).await;
            assert!(
                timeout(Duration::from_millis(75), updates.next())
                    .await
                    .is_err()
            );
            session
                .send(Input::Pointer {
                    x: 1,
                    y: 0,
                    buttons: 1,
                })
                .unwrap();
            session
                .send(Input::Key {
                    keysym: 97,
                    down: true,
                })
                .unwrap();
            session.send(Input::Release).unwrap();
            session.send(Input::Refresh).unwrap();
            expect(
                &mut peer,
                &[
                    5, 1, 0, 1, 0, 0, 4, 1, 0, 0, 0, 0, 0, 97, 4, 0, 0, 0, 0, 0, 0, 97, 5, 0, 0, 1,
                    0, 0,
                ],
            )
            .await;
            expect(&mut peer, &[3, 0, 0, 0, 0, 0, 0, 2, 0, 1]).await;
            drop(session);
            assert_eq!(state(&mut updates).await, Status::Closed);
            assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn rejected_offers_send_neither_selection_nor_client_init() {
    for (version, offer_bytes) in [
        (V33, &[0, 0, 0, 1][..]),
        (V33, &[0, 0, 1, 2]),
        (V37, &[1, 1]),
        (V38, &[0]),
        (V38, &[1, 1]),
        (V38, &[3, 18, 19, 30]),
    ] {
        let (_session, mut updates, mut peer) = start();
        handshake_started(&mut updates).await;
        offer(&mut peer, version, offer_bytes).await;
        assert_eq!(
            state(&mut updates).await,
            Status::Failed(Failure::UnsupportedSecurity)
        );
        assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
    }
}

#[tokio::test]
async fn authentication_failure_discards_remote_reason() {
    for version in [V33, V37, V38] {
        let (_session, mut updates, mut peer) = start();
        handshake_started(&mut updates).await;
        authenticate(&mut peer, version).await;
        peer.write_u32(1).await.unwrap();
        if version == V38 {
            peer.write_u32(6).await.unwrap();
            peer.write_all(b"secret").await.unwrap();
        }
        assert_eq!(
            state(&mut updates).await,
            Status::Failed(Failure::Authentication)
        );
        assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn timeout_eof_and_cancel_during_handshake() {
    let (_session, mut updates, _peer) = start();
    handshake_started(&mut updates).await;
    assert_eq!(
        state(&mut updates).await,
        Status::Failed(Failure::HandshakeTimeout)
    );
    let (_session, mut updates, mut peer) = start();
    handshake_started(&mut updates).await;
    peer.write_all(b"RFB").await.unwrap();
    drop(peer);
    assert_eq!(
        state(&mut updates).await,
        Status::Failed(Failure::Handshake)
    );
    let (session, mut updates, mut peer) = start();
    handshake_started(&mut updates).await;
    drop(session);
    assert_eq!(state(&mut updates).await, Status::Closed);
    assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
}

#[tokio::test]
async fn queue_exhaustion_closes_session() {
    let (mut session, mut updates, _peer) = start();
    handshake_started(&mut updates).await;
    for _ in 0..256 {
        session.send(Input::Refresh).unwrap();
    }
    assert_eq!(session.send(Input::Release), Err(Failure::InputStalled));
    assert_eq!(
        state(&mut updates).await,
        Status::Failed(Failure::InputStalled)
    );
}

#[tokio::test]
async fn password_length_is_checked_in_bytes() {
    for value in ["", "123456789", "密码长"] {
        let (local, _) = duplex(32);
        assert!(matches!(
            Session::over_stream(&Handle::current(), local, Zeroizing::new(value.into())),
            Err(Failure::InvalidPassword)
        ));
    }
}

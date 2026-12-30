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
        Update::Cursor(_) => panic!("unexpected cursor"),
        Update::Clipboard(_) => panic!("unexpected clipboard"),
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
            assert_eq!(
                encodings(&mut peer).await,
                [1, 7, 16, 0, -239, -223, -308, -224]
            );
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
            assert_eq!(frame.to_bgra(), [3, 2, 1, 255, 6, 5, 4, 255]);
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
    for (version, offer_bytes, expected) in [
        (V33, &[0, 0, 0, 0][..], Failure::Rejected),
        (V33, &[0, 0, 0, 1], Failure::UnsupportedSecurity),
        (V33, &[0, 0, 1, 2], Failure::UnsupportedSecurity),
        (V37, &[0], Failure::Rejected),
        (V37, &[1, 1], Failure::UnsupportedSecurity),
        (V38, &[0], Failure::Rejected),
        (V38, &[1, 1], Failure::UnsupportedSecurity),
        (V38, &[3, 18, 19, 30], Failure::UnsupportedSecurity),
    ] {
        let (_session, mut updates, mut peer) = start();
        handshake_started(&mut updates).await;
        offer(&mut peer, version, offer_bytes).await;
        assert_eq!(state(&mut updates).await, Status::Failed(expected));
        assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
    }
}

#[tokio::test]
async fn rfc6143_version_downgrade_accepts_3_4_3_6_and_4_x_5_x_servers() {
    for (server_banner, expected_client) in [
        (b"RFB 003.004\n", V33),
        (b"RFB 003.006\n", V33),
        (b"RFB 004.000\n", V38),
        (b"RFB 004.001\n", V38),
        (b"RFB 005.000\n", V38),
    ] {
        let (_session, mut updates, mut peer) = start();
        handshake_started(&mut updates).await;
        peer.write_all(server_banner).await.unwrap();
        expect(&mut peer, expected_client).await;
        if expected_client == V33 {
            peer.write_all(&[0, 0, 0, 2]).await.unwrap();
        } else {
            peer.write_all(&[2, 1, 2]).await.unwrap();
            expect(&mut peer, &[2]).await;
        }
        peer.write_all(&[42; 16]).await.unwrap();
        peer.read_exact(&mut [0; 16]).await.unwrap();
        peer.write_u32(1).await.unwrap();
        if expected_client == V38 {
            peer.write_u32(0).await.unwrap();
        }
        assert_eq!(
            state(&mut updates).await,
            Status::Failed(Failure::Authentication)
        );
    }
    for bad in [b"RFB 003.002\n", b"RFB 002.008\n", b"HTTP/1.1 20\n"] {
        let (_session, mut updates, mut peer) = start();
        handshake_started(&mut updates).await;
        peer.write_all(bad).await.unwrap();
        assert_eq!(
            state(&mut updates).await,
            Status::Failed(Failure::Handshake)
        );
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

async fn encodings(peer: &mut DuplexStream) -> Vec<i32> {
    expect(peer, &[2, 0]).await;
    let count = peer.read_u16().await.unwrap();
    let mut list = Vec::new();
    for _ in 0..count {
        list.push(peer.read_i32().await.unwrap());
    }
    list
}

use miaominal_vnc::{Frame, SessionOptions};

async fn connected(options: SessionOptions) -> (Session, Updates, DuplexStream) {
    let (local, mut peer) = duplex(8192);
    let (session, mut updates) = Session::over_stream_with_options(
        &Handle::current(),
        local,
        Zeroizing::new("testonly".into()),
        options,
    )
    .unwrap();
    handshake_started(&mut updates).await;
    authenticate(&mut peer, V38).await;
    peer.write_u32(0).await.unwrap();
    expect(&mut peer, &[options.shared as u8]).await;
    peer.write_all(&[
        0, 5, 0, 1, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0, 0, 0, 0, 0,
    ])
    .await
    .unwrap();
    peer.read_exact(&mut [0; 20]).await.unwrap();
    assert_eq!(
        encodings(&mut peer).await,
        [1, 7, 16, 0, -239, -223, -308, -224]
    );
    expect(&mut peer, &[3, 0, 0, 0, 0, 0, 0, 5, 0, 1]).await;
    assert_eq!(state(&mut updates).await, Status::Connected);
    (session, updates, peer)
}

async fn next_frame(updates: &mut Updates) -> Frame {
    match updates.next().await {
        Some(Update::Image(frame)) => frame,
        Some(Update::Cursor(_)) => panic!("unexpected cursor"),
        Some(Update::Clipboard(_)) => panic!("unexpected clipboard"),
        Some(Update::State(state)) => panic!("unexpected state {state:?}"),
        None => panic!("connection closed without pixels"),
    }
}

fn rectangle(x: u16, w: u16, h: u16, encoding: i32, data: &[u8]) -> Vec<u8> {
    let mut rect = Vec::new();
    for n in [x, 0, w, h] {
        rect.extend(n.to_be_bytes());
    }
    rect.extend(encoding.to_be_bytes());
    rect.extend(data);
    rect
}

async fn update(peer: &mut DuplexStream, rectangles: &[Vec<u8>]) {
    let mut wire = vec![0, 0];
    wire.extend((rectangles.len() as u16).to_be_bytes());
    wire.extend(rectangles.concat());
    peer.write_all(&wire).await.unwrap();
}

const INCREMENTAL: &[u8] = &[3, 1, 0, 0, 0, 0, 0, 5, 0, 1];
const FULL: &[u8] = &[3, 0, 0, 0, 0, 0, 0, 5, 0, 1];

#[tokio::test(start_paused = true)]
async fn mixed_encodings_keep_wire_order_and_channels() {
    timeout(Duration::from_secs(3), async {
        let (_session, mut updates, mut peer) = connected(SessionOptions::default()).await;
        let mut zip = flate2::Compress::new(flate2::Compression::default(), true);
        let mut bytes = Vec::with_capacity(256);
        zip.compress_vec(&[1, 4, 5, 6], &mut bytes, flate2::FlushCompress::Sync)
            .unwrap();
        let mut zrle = (bytes.len() as u32).to_be_bytes().to_vec();
        zrle.extend(bytes);
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 100)
            .encode(&[255, 0, 0], 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        let mut tight = vec![
            0x90,
            (jpeg.len() & 127) as u8 | 128,
            (jpeg.len() >> 7) as u8,
        ];
        tight.extend(jpeg);
        update(
            &mut peer,
            &[
                rectangle(0, 1, 1, 0, &[1, 2, 3, 0]),
                rectangle(1, 1, 1, 1, &[0, 0, 0, 0]),
                rectangle(2, 1, 1, 16, &zrle),
                rectangle(3, 1, 1, 7, &[0x80, 9, 8, 7]),
                rectangle(4, 1, 1, 7, &tight),
            ],
        )
        .await;
        let frame = next_frame(&mut updates).await;
        let bgra = frame.to_bgra();
        assert_eq!(
            &bgra[..16],
            &[1, 2, 3, 255, 1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255]
        );
        assert!(bgra[16] < 4 && bgra[17] < 4 && bgra[18] > 250 && bgra[19] == 255);
        expect(&mut peer, INCREMENTAL).await;
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_layout_only_reply_to_a_full_request_keeps_the_pixel_stream_moving() {
    timeout(Duration::from_secs(3), async {
        let (mut session, mut updates, mut peer) = connected(SessionOptions::default()).await;
        for retry in [false, true] {
            if retry {
                session.send(Input::Refresh).unwrap();
                expect(&mut peer, FULL).await;
            }
            // TigerVNC separates ExtendedDesktopSize and the first pixels
            // into two responses, even when the layout has not changed.
            let layout = [1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 5, 0, 1, 0, 0, 0, 0];
            update(&mut peer, &[rectangle(0, 5, 1, -308, &layout)]).await;
            expect(&mut peer, INCREMENTAL).await;
            assert!(
                timeout(Duration::from_millis(100), updates.next())
                    .await
                    .is_err()
            );
            update(&mut peer, &[rectangle(0, 5, 1, 0, &[9; 20])]).await;
            assert_eq!(
                next_frame(&mut updates).await.to_bgra(),
                [9, 9, 9, 255].repeat(5)
            );
            expect(&mut peer, INCREMENTAL).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn resizing_invalidates_stale_snapshots_but_same_size_preserves_pixels() {
    timeout(Duration::from_secs(3), async {
        let (_session, mut updates, mut peer) = connected(SessionOptions::default()).await;
        update(&mut peer, &[rectangle(0, 1, 1, 0, &[4, 5, 6, 0])]).await;
        expect(&mut peer, INCREMENTAL).await;
        update(&mut peer, &[rectangle(0, 5, 1, -308, &[0; 4])]).await;
        expect(&mut peer, INCREMENTAL).await;
        assert!(
            timeout(Duration::from_millis(100), peer.read_u8())
                .await
                .is_err()
        );
        update(&mut peer, &[rectangle(1, 1, 1, 1, &[0, 0, 0, 0])]).await;
        expect(&mut peer, INCREMENTAL).await;
        let f = next_frame(&mut updates).await;
        assert_eq!(&f.to_bgra()[..8], &[4, 5, 6, 255, 4, 5, 6, 255]);
        update(&mut peer, &[rectangle(0, 1, 1, 0, &[9, 8, 7, 0])]).await;
        expect(&mut peer, INCREMENTAL).await;
        update(&mut peer, &[rectangle(0, 2, 2, -223, &[])]).await;
        expect(&mut peer, &[3, 0, 0, 0, 0, 0, 0, 2, 0, 2]).await;
        assert!(
            timeout(Duration::from_millis(100), updates.next())
                .await
                .is_err()
        );
        update(&mut peer, &[rectangle(0, 2, 2, 0, &[5; 16])]).await;
        let f = next_frame(&mut updates).await;
        assert_eq!((f.width, f.height), (2, 2));
        assert_eq!(f.to_bgra(), [5, 5, 5, 255].repeat(4));
        expect(&mut peer, &[3, 1, 0, 0, 0, 0, 0, 2, 0, 2]).await;
        update(&mut peer, &[rectangle(0, 3, 1, -308, &[0; 4])]).await;
        expect(&mut peer, &[3, 0, 0, 0, 0, 0, 0, 3, 0, 1]).await;
    })
    .await
    .unwrap();
}

fn held_input(session: &mut Session) {
    session
        .send(Input::Key {
            keysym: 65,
            down: true,
        })
        .unwrap();
    session
        .send(Input::Pointer {
            x: 9,
            y: 4,
            buttons: 5,
        })
        .unwrap();
}
const PRESSED: &[u8] = &[4, 1, 0, 0, 0, 0, 0, 65, 5, 5, 0, 4, 0, 0];
const RELEASED: &[u8] = &[4, 0, 0, 0, 0, 0, 0, 65, 5, 0, 0, 4, 0, 0];

#[tokio::test(start_paused = true)]
async fn view_only_and_hidden_sessions_release_and_suppress_input() {
    timeout(Duration::from_secs(3), async {
        let (mut session, mut updates, mut peer) = connected(SessionOptions {
            shared: false,
            view_only: true,
            visible: true,
        })
        .await;
        held_input(&mut session);
        session.send(Input::Refresh).unwrap();
        expect(&mut peer, FULL).await;
        session.set_view_only(false).unwrap();
        held_input(&mut session);
        expect(&mut peer, PRESSED).await;
        session.set_view_only(true).unwrap();
        expect(&mut peer, RELEASED).await;
        held_input(&mut session);
        session.set_view_only(false).unwrap();
        session.send(Input::Refresh).unwrap();
        expect(&mut peer, FULL).await;
        held_input(&mut session);
        expect(&mut peer, PRESSED).await;
        session.set_visible(false).unwrap();
        expect(&mut peer, RELEASED).await;
        held_input(&mut session);
        update(&mut peer, &[rectangle(0, 1, 1, 0, &[1, 2, 3, 4])]).await;
        assert!(
            timeout(Duration::from_millis(100), updates.next())
                .await
                .is_err()
        );
        assert!(
            timeout(Duration::from_millis(100), peer.read_u8())
                .await
                .is_err()
        );
        session.set_visible(true).unwrap();
        expect(&mut peer, FULL).await;
        assert_eq!(
            &next_frame(&mut updates).await.to_bgra()[..4],
            &[1, 2, 3, 255]
        );
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn independent_consumers_disconnect_and_release_on_drop() {
    timeout(Duration::from_secs(3), async {
        let (mut a, mut events_a, mut peer_a) = connected(SessionOptions::default()).await;
        let (mut b, events_b, mut peer_b) = connected(SessionOptions::default()).await;
        held_input(&mut a);
        expect(&mut peer_a, PRESSED).await;
        drop(a);
        expect(&mut peer_a, RELEASED).await;
        assert_eq!(state(&mut events_a).await, Status::Closed);
        assert_eq!(peer_a.read(&mut [0]).await.unwrap(), 0);
        held_input(&mut b);
        expect(&mut peer_b, PRESSED).await;
        drop(events_b);
        expect(&mut peer_b, RELEASED).await;
        assert_eq!(peer_b.read(&mut [0]).await.unwrap(), 0);
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn invalid_geometry_and_compressed_rectangles_end_session() {
    for rect in [
        rectangle(0, 8193, 1, -223, &[]),
        rectangle(0, 3840, 2161, -308, &[0; 4]),
        rectangle(5, 1, 1, 0, &[0; 4]),
        rectangle(0, 1, 1, 1, &[0, 5, 0, 0]),
        rectangle(0, 1, 1, 7, &[0x90, 2, 1, 2]),
        rectangle(0, 1, 1, 16, &u32::MAX.to_be_bytes()),
    ] {
        timeout(Duration::from_secs(3), async {
            let (_session, mut updates, mut peer) = connected(SessionOptions::default()).await;
            update(&mut peer, &[rect]).await;
            assert_eq!(state(&mut updates).await, Status::Failed(Failure::Display));
            assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn apple_banner_only_allows_standard_password_mode() {
    for offered in [2_u8, 30] {
        let (_session, mut updates, mut peer) = start();
        handshake_started(&mut updates).await;
        peer.write_all(b"RFB 003.889\n").await.unwrap();
        expect(&mut peer, V38).await;
        peer.write_all(&[2, 1, offered]).await.unwrap();
        if offered == 2 {
            expect(&mut peer, &[2]).await;
        } else {
            assert_eq!(
                state(&mut updates).await,
                Status::Failed(Failure::UnsupportedSecurity)
            );
            assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn close_flushes_releases_on_worker_threads() {
    timeout(Duration::from_secs(10), async {
        for _ in 0..50 {
            let (mut session, mut events, mut peer) = connected(SessionOptions::default()).await;
            held_input(&mut session);
            expect(&mut peer, PRESSED).await;
            drop(session);
            expect(&mut peer, RELEASED).await;
            assert_eq!(state(&mut events).await, Status::Closed);
            assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
        }
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn pointer_motion_coalesces_without_stalling_queue() {
    let (mut session, mut updates, mut peer) = connected(SessionOptions::default()).await;
    // Queue 1000 pure motion events without draining; coalescing keeps only the latest.
    for i in 0..1000_u16 {
        session
            .send(Input::Pointer {
                x: i % 5,
                y: 0,
                buttons: 0,
            })
            .unwrap();
    }
    session
        .send(Input::Pointer {
            x: 4,
            y: 0,
            buttons: 1,
        })
        .unwrap();
    // Latest coalesced move (999 % 5 == 4) followed by button-down click.
    expect(&mut peer, &[5, 0, 0, 4, 0, 0, 5, 1, 0, 4, 0, 0]).await;
    drop(session);
    expect(&mut peer, &[5, 0, 0, 4, 0, 0]).await;
    assert_eq!(state(&mut updates).await, Status::Closed);
}

#[tokio::test(start_paused = true)]
async fn cursor_pseudo_encoding_decodes_bitmap_hotspot_and_empty_cursor() {
    timeout(Duration::from_secs(3), async {
        let (_session, mut updates, mut peer) = connected(SessionOptions::default()).await;
        // 2x1 cursor at hotspot (1, 0): first pixel opaque (mask bit 7 = 1),
        // second pixel transparent (mask bit 6 = 0).
        let mut cursor_rect = Vec::new();
        for n in [1_u16, 0, 2, 1] {
            cursor_rect.extend(n.to_be_bytes());
        }
        cursor_rect.extend((-239_i32).to_be_bytes());
        cursor_rect.extend([10, 20, 30, 0, 40, 50, 60, 0, 0x80]);
        update(&mut peer, &[cursor_rect]).await;
        let Some(Update::Cursor(cursor)) = updates.next().await else {
            panic!("missing cursor update")
        };
        assert_eq!((cursor.width, cursor.height), (2, 1));
        assert_eq!((cursor.hotspot_x, cursor.hotspot_y), (1, 0));
        assert_eq!(cursor.bgra, [10, 20, 30, 255, 40, 50, 60, 0]);
        expect(&mut peer, INCREMENTAL).await;

        // 0x0 cursor signals hidden cursor.
        let mut empty = Vec::new();
        for n in [0_u16, 0, 0, 0] {
            empty.extend(n.to_be_bytes());
        }
        empty.extend((-239_i32).to_be_bytes());
        update(&mut peer, &[empty]).await;
        let Some(Update::Cursor(hidden)) = updates.next().await else {
            panic!("missing empty cursor update")
        };
        assert_eq!((hidden.width, hidden.height), (0, 0));
        assert!(hidden.bgra.is_empty());
        expect(&mut peer, INCREMENTAL).await;
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn clipboard_text_transfers_both_ways_and_respects_view_only() {
    timeout(Duration::from_secs(3), async {
        let (mut session, mut updates, mut peer) = connected(SessionOptions::default()).await;
        // ClientCutText -> wire message type 6.
        session
            .send(Input::Clipboard(Zeroizing::new("hello".into())))
            .unwrap();
        expect(&mut peer, &[6, 0, 0, 0, 0, 0, 0, 5, b'h', b'e', b'l', b'l', b'o']).await;

        // ServerCutText (message type 3) -> Update::Clipboard.
        peer.write_all(&[3, 0, 0, 0, 0, 0, 0, 4, b'p', b'o', b'n', b'g'])
            .await
            .unwrap();
        let Some(Update::Clipboard(received)) = updates.next().await else {
            panic!("missing server clipboard text")
        };
        assert_eq!(received.as_str(), "pong");

        // View-only mode blocks ClientCutText.
        session.set_view_only(true).unwrap();
        session
            .send(Input::Clipboard(Zeroizing::new("blocked".into())))
            .unwrap();
        assert!(
            timeout(Duration::from_millis(50), peer.read_u8())
                .await
                .is_err()
        );
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn dynamic_resize_sends_set_desktop_size_after_extended_layout_announcement() {
    timeout(Duration::from_secs(3), async {
        let (mut session, mut updates, mut peer) = connected(SessionOptions::default()).await;
        // Announce ExtendedDesktopSize support with 1 screen (5x1).
        let layout = [
            1, 0, 0, 0, // 1 screen + 3 padding
            0, 0, 0, 7, // screen id = 7
            0, 0, 0, 0, // x=0, y=0
            0, 5, 0, 1, // w=5, h=1
            0, 0, 0, 0, // flags
        ];
        update(&mut peer, &[rectangle(0, 5, 1, -308, &layout)]).await;
        expect(&mut peer, INCREMENTAL).await;

        // Request dynamic resize to 800x600; debounced by 250ms.
        session.set_resolution(Some((800, 600))).unwrap();
        // Expect SetDesktopSize (msg 251): [251, 0, w(800), h(600), 1, 0, id(7), 0,0, 800,600, 0]
        // plus trailing 1x1 incremental FramebufferUpdateRequest.
        let mut expected = vec![251, 0];
        expected.extend(800_u16.to_be_bytes());
        expected.extend(600_u16.to_be_bytes());
        expected.extend([1, 0]);
        expected.extend(7_u32.to_be_bytes());
        expected.extend(0_u16.to_be_bytes());
        expected.extend(0_u16.to_be_bytes());
        expected.extend(800_u16.to_be_bytes());
        expected.extend(600_u16.to_be_bytes());
        expected.extend(0_u32.to_be_bytes());
        expected.extend([3, 1, 0, 0, 0, 0, 0, 1, 0, 1]);
        expect(&mut peer, &expected).await;

        // Server confirms the 800x600 layout (reason=1 ThisClient, status=0).
        let mut reply_rect = Vec::new();
        reply_rect.extend(1_u16.to_be_bytes()); // reason = ThisClient
        reply_rect.extend(0_u16.to_be_bytes()); // status = Success
        reply_rect.extend(800_u16.to_be_bytes());
        reply_rect.extend(600_u16.to_be_bytes());
        reply_rect.extend((-308_i32).to_be_bytes());
        reply_rect.extend([1, 0, 0, 0]);
        reply_rect.extend(7_u32.to_be_bytes());
        reply_rect.extend(0_u16.to_be_bytes());
        reply_rect.extend(0_u16.to_be_bytes());
        reply_rect.extend(800_u16.to_be_bytes());
        reply_rect.extend(600_u16.to_be_bytes());
        reply_rect.extend(0_u32.to_be_bytes());
        update(&mut peer, &[reply_rect]).await;
        // FullRefresh for the new 800x600 screen.
        let mut full_800 = vec![3, 0, 0, 0, 0, 0];
        full_800.extend(800_u16.to_be_bytes());
        full_800.extend(600_u16.to_be_bytes());
        expect(&mut peer, &full_800).await;

        // Tight solid fill for 800x600 confirms the resized framebuffer works.
        update(&mut peer, &[rectangle(0, 800, 600, 7, &[0x80, 1, 2, 3])]).await;
        let frame = next_frame(&mut updates).await;
        assert_eq!(frame.size(), (800, 600));
        assert_eq!(&frame.tiles()[0].bgra()[..4], &[3, 2, 1, 255]);
    })
    .await
    .unwrap();
}

#[path = "rfb/endurance.rs"]
mod endurance;

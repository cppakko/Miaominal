use super::*;

fn desktop() -> Connection {
    Connection::new(
        "desktop.invalid",
        3391,
        r"LAB\demo",
        Zeroizing::new("fixture".into()),
    )
    .unwrap()
}

#[test]
fn forwarding_preserves_server_identity_and_requires_loopback() {
    for endpoint in ["127.0.0.1:49200", "127.77.3.4:49200", "[::1]:49200"] {
        let address = endpoint.parse().unwrap();
        let target = desktop().via_loopback(address).unwrap();
        assert_eq!(target.host, "desktop.invalid");
        assert_eq!(target.port, 3391);
        assert_eq!(target.listener, Some(address));
    }
    for endpoint in ["127.0.0.1:0", "0.0.0.0:3389", "192.0.2.1:3389"] {
        assert!(matches!(
            desktop().via_loopback(endpoint.parse().unwrap()),
            Err(Failure::Tunnel)
        ));
    }
}

#[test]
fn display_control_preserves_supported_sizes_and_bounds_large_requests() {
    assert_eq!(driver::display_size((0, 1080)), None);
    assert_eq!(driver::display_size((1921, 1080)), Some((1920, 1080)));
    for size in [(65535, 65535), (2160, 4096), (7680, 4320), (4320, 7680)] {
        let (width, height) = driver::display_size(size).unwrap();
        assert!(width.is_multiple_of(2));
        assert!(width.max(height) <= 4096);
        assert!(u32::from(width) * u32::from(height) <= 4096 * 2160);
    }
    assert_eq!(driver::display_scale_factor(0), None);
    assert_eq!(driver::display_scale_factor(100), Some(100));
    assert_eq!(driver::display_scale_factor(125), Some(125));
    assert_eq!(driver::display_scale_factor(148), Some(150));
    assert_eq!(driver::display_scale_factor(200), Some(200));
    assert_eq!(driver::display_scale_factor(600), Some(500));

    let auto = desktop().with_desktop_scale_factor(200);
    assert_eq!(auto.scale_factor, 200);
    let fixed = desktop()
        .with_preferences(miaominal_core::rdp::RdpPreferences {
            display: miaominal_core::rdp::RdpDisplayMode::Fit,
            resolution: miaominal_core::rdp::RdpResolution::FullHd,
            ..Default::default()
        })
        .with_desktop_scale_factor(200);
    assert_eq!(fixed.scale_factor, 0);
}

#[tokio::test]
async fn pointer_channel_keeps_latest_appearance_and_position_without_dropping_newest() {
    let (tx, mut rx) = pointer_channel();
    for i in 0..100u16 {
        tx.send(if i % 2 == 0 {
            PointerUpdate::Default
        } else {
            PointerUpdate::Hidden
        });
        tx.send(PointerUpdate::Position { x: i, y: i + 1 });
    }
    // Latest appearance (`Hidden`, i=99) and latest position (99, 100) are preserved.
    assert!(matches!(rx.recv().await, Some(PointerUpdate::Hidden)));
    assert!(matches!(
        rx.recv().await,
        Some(PointerUpdate::Position { x: 99, y: 100 })
    ));
    drop(tx);
    assert!(rx.recv().await.is_none());
}

#[test]
fn wheel_and_move_shed_under_backpressure_without_failing_discrete_keys() {
    let (input, mut rx) = mpsc::channel(512);
    let (quality_tx, quality) = watch::channel(ConnectionQuality::default());
    let _keep_quality = quality_tx;
    let (clipboard, _c_rx) = watch::channel(None);
    let (resolution, _r_rx) = watch::channel(None);
    let (visible, _v_rx) = watch::channel(true);
    let session = Session {
        quality,
        input,
        clipboard,
        grant: None,
        resolution,
        visible,
        stop: None,
    };
    for _ in 0..1000 {
        session.send(Input::Wheel(120, true, 10, 10)).unwrap();
        session.send(Input::Move(10, 10)).unwrap();
    }
    // Discrete key transitions still have reserved capacity and succeed.
    session.send(Input::Key(0x2a, true)).unwrap();
    session.send(Input::Key(9, true)).unwrap();
    assert!(rx.try_recv().is_ok());
}

mod certificates;

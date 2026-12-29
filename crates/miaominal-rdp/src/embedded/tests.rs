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
}

mod certificates;

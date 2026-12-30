use super::*;
use miaominal_core::profile::{AuthMethod, VncConnectionMode};
use miaominal_services::{
    VncService,
    embedded_vnc::{
        ConnectionFailure as Error, DesktopSource, Event, Events, Failure, Input, Prompt, Stage,
    },
};
use miaominal_ssh::HostKeyDecision;
use tokio::time::timeout;
use zeroize::Zeroizing;

fn fixture(runtime: &Runtime, secrets: SecretStore) -> (VncService, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let known = KnownHostsStore::with_path(directory.path().join("known_hosts"));
    (
        VncService::new(runtime.handle().clone(), secrets, known),
        directory,
    )
}

fn saved(port: u16) -> SessionProfile {
    let mut vnc = SessionProfile::blank_vnc("vnc-saved", 1);
    vnc.host = "127.0.0.1".into();
    vnc.port = port;
    vnc
}

fn source() -> DesktopSource {
    DesktopSource::saved("vnc-saved")
}

async fn prompt(events: &mut Events) -> Prompt {
    loop {
        match events.next().await.unwrap() {
            Event::Stage(stage) => assert_ne!(stage, Stage::Connected),
            Event::Prompt(prompt) => return prompt,
            Event::Failed(error) => panic!("unexpected error {error:?}"),
            _ => panic!("unexpected event before prompt"),
        }
    }
}

async fn finish(events: &mut Events) -> Option<Error> {
    loop {
        match events.next().await.unwrap() {
            Event::Failed(error) => return Some(error),
            Event::Closed => return None,
            Event::Stage(_) => {}
            _ => panic!("unexpected event before close"),
        }
    }
}

async fn pixels(listener: &TcpListener, events: &mut Events, shared: bool) -> TcpStream {
    let (mut peer, _) = listener.accept().await.unwrap();
    peer.write_all(b"RFB 003.008\n").await.unwrap();
    peer.read_exact(&mut [0; 12]).await.unwrap();
    peer.write_all(&[2, 1, 2]).await.unwrap();
    assert_eq!(peer.read_u8().await.unwrap(), 2);
    peer.write_all(&[42; 16]).await.unwrap();
    peer.read_exact(&mut [0; 16]).await.unwrap();
    peer.write_u32(0).await.unwrap();
    assert_eq!(peer.read_u8().await.unwrap(), shared as u8);
    peer.write_all(&[
        0, 1, 0, 1, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0, 0, 0, 0, 0,
    ])
    .await
    .unwrap();
    peer.read_exact(&mut [0; 22]).await.unwrap();
    let encodings = peer.read_u16().await.unwrap();
    peer.read_exact(&mut vec![0; usize::from(encodings) * 4 + 10])
        .await
        .unwrap();
    peer.write_all(&[0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 1, 2, 3, 0])
        .await
        .unwrap();
    let mut connected = false;
    loop {
        match events.next().await.unwrap() {
            Event::Stage(Stage::Connected) => connected = true,
            Event::Stage(_) => {}
            Event::Image(frame) => {
                assert!(connected);
                assert_eq!(frame.to_bgra(), [1, 2, 3, 255]);
                break;
            }
            Event::Failed(error) => panic!("desktop failed {error:?}"),
            _ => panic!("unexpected desktop event"),
        }
    }
    peer.read_exact(&mut [0; 10]).await.unwrap();
    peer
}

fn run(test: impl AsyncFnOnce(&Runtime)) {
    let runtime = Runtime::new().unwrap();
    runtime.block_on(async {
        timeout(Duration::from_secs(15), test(&runtime))
            .await
            .expect("VNC service stalled");
    });
}

#[test]
fn ssh_shortcut_authenticates_each_hop_and_never_reuses_ssh_credentials() {
    run(async |runtime| {
        let jump = TestForwardServer::start(runtime).await;
        let exit = TestForwardServer::start(runtime).await;
        let proxy = HttpProxy::start(runtime, Some(("proxy-user", "secret"))).await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut proxy_config = ProxyProfile::blank("proxy", 1);
        proxy_config.host = "127.0.0.1".into();
        proxy_config.port = proxy.port;
        proxy_config.protocol = ProxyProtocol::HttpConnect;
        proxy_config.auth_mode = ProxyAuthMode::UsernamePassword;
        proxy_config.username = "proxy-user".into();
        proxy_config.has_stored_password = true;
        let secrets = memory_secrets();
        secrets
            .set("proxy", SecretKind::ProxyPassword, "secret")
            .unwrap();
        secrets
            .set("exit", SecretKind::Password, "ssh-only")
            .unwrap();
        let (service, _dir) = fixture(runtime, secrets);
        let first = password_profile("jump", "jump", jump.port);
        let mut ssh = password_profile("exit", "exit", exit.port);
        ssh.auth_method = Some(AuthMethod::KeyboardInteractive);
        ssh.has_stored_password = true;
        ssh.proxy_jump_profile_ids = vec![first.id.clone()];
        ssh.entry_proxy_id = Some(proxy_config.id.clone());
        service.replace_catalogs(vec![first, ssh], vec![proxy_config]);
        let mut source = DesktopSource::ssh("exit");
        assert_eq!(source.shortcut, Some(("127.0.0.1".into(), 5900)));
        source.shortcut.as_mut().unwrap().1 = port;
        let target = service.resolve(&source).unwrap();
        assert!(!target.has_stored_password);
        assert_eq!(target.options.connection_mode, VncConnectionMode::SshTunnel);
        let (mut connection, mut events) = service.connect(&target, true, false).unwrap();
        for (index, expected_port) in [(1, jump.port), (2, exit.port)] {
            let Prompt::HostKey(request, reply) = prompt(&mut events).await else {
                panic!("missing fingerprint")
            };
            assert_eq!((request.hop.index, request.hop.total), (index, 2));
            assert_eq!(request.prompt.port, expected_port);
            reply.send(HostKeyDecision::AcceptOnce).unwrap();
        }
        let Prompt::KeyboardInteractive(request, reply) = prompt(&mut events).await else {
            panic!("missing SSH interaction")
        };
        assert_eq!(request.hop.index, 2);
        assert!(!request.challenge.prompts[0].echo);
        reply.send(vec!["fixture-answer".into()]).unwrap();
        let Prompt::Password(reply) = prompt(&mut events).await else {
            panic!("missing VNC password")
        };
        assert_eq!(
            exit.state
                .authentications
                .load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        assert!(
            timeout(Duration::from_millis(80), listener.accept())
                .await
                .is_err()
        );
        reply.send(Zeroizing::new("desktop".into())).unwrap();
        let mut peer = pixels(&listener, &mut events, true).await;
        connection
            .send(Input::Key {
                keysym: 97,
                down: true,
            })
            .unwrap();
        let mut key = [0; 8];
        peer.read_exact(&mut key).await.unwrap();
        assert_eq!(key, [4, 1, 0, 0, 0, 0, 0, 97]);
        drop(connection);
        peer.read_exact(&mut key).await.unwrap();
        assert_eq!(key, [4, 0, 0, 0, 0, 0, 0, 97]);
        assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
        assert_eq!(finish(&mut events).await, None);
        assert_eq!(service.active_count(), 0);
    });
}

#[test]
fn saved_tunnel_rejection_and_disconnect_never_fall_back_to_direct() {
    run(async |runtime| {
        let exit = TestForwardServer::start(runtime).await;
        let ssh = password_profile("exit", "exit", exit.port);
        let secrets = memory_secrets();
        secrets
            .set("vnc-saved", SecretKind::Password, "desktop")
            .unwrap();
        let (service, _dir) = fixture(runtime, secrets);
        for reject in [true, false] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut vnc = saved(listener.local_addr().unwrap().port());
            vnc.has_stored_password = true;
            let route = vnc.vnc.as_mut().unwrap();
            route.ssh_profile_id = Some(ssh.id.clone());
            route.connection_mode = VncConnectionMode::SshTunnel;
            service.replace_catalogs(vec![ssh.clone(), vnc], vec![]);
            let target = service.resolve(&source()).unwrap();
            let (_connection, mut events) = service.connect(&target, true, false).unwrap();
            let Prompt::HostKey(_, reply) = prompt(&mut events).await else {
                panic!("missing trust")
            };
            if reject {
                reply.send(HostKeyDecision::Reject).unwrap();
                assert_eq!(finish(&mut events).await, Some(Error::Ssh));
                assert!(
                    timeout(Duration::from_millis(100), listener.accept())
                        .await
                        .is_err()
                );
            } else {
                reply.send(HostKeyDecision::AcceptOnce).unwrap();
                let mut peer = pixels(&listener, &mut events, true).await;
                let client = exit.state.clients.lock().unwrap().last().unwrap().clone();
                client
                    .disconnect(
                        russh::Disconnect::ByApplication,
                        "bye".into(),
                        String::new(),
                    )
                    .await
                    .unwrap();
                assert_eq!(
                    finish(&mut events).await,
                    Some(Error::Protocol(Failure::Disconnected))
                );
                assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
                assert!(
                    timeout(Duration::from_millis(100), listener.accept())
                        .await
                        .is_err()
                );
            }
            assert_eq!(service.active_count(), 0);
        }
    });
}

#[test]
fn refused_channel_and_cancelled_prompt_release_ssh_route() {
    run(async |runtime| {
        let exit = TestForwardServer::start(runtime).await;
        let ssh = password_profile("exit", "exit", exit.port);
        let (service, _dir) = fixture(runtime, memory_secrets());
        service.replace_catalogs(vec![ssh], vec![]);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut source = DesktopSource::ssh("exit");
        source.shortcut.as_mut().unwrap().1 = listener.local_addr().unwrap().port();
        drop(listener);
        let target = service.resolve(&source).unwrap();
        let (conn, mut events) = service.connect(&target, true, false).unwrap();
        let Prompt::HostKey(_, late_answer) = prompt(&mut events).await else {
            panic!("missing host key")
        };
        drop(conn);
        assert_eq!(finish(&mut events).await, None);
        assert!(late_answer.send(HostKeyDecision::AcceptOnce).is_err());
        let (_conn, mut events) = service.connect(&target, true, false).unwrap();
        let Prompt::HostKey(_, answer) = prompt(&mut events).await else {
            panic!("missing host key")
        };
        answer.send(HostKeyDecision::AcceptOnce).unwrap();
        let Prompt::Password(reply) = prompt(&mut events).await else {
            panic!("missing password")
        };
        reply.send(Zeroizing::new("abcd".into())).unwrap();
        assert_eq!(finish(&mut events).await, Some(Error::ForwardDenied));
        assert_eq!(service.active_count(), 0);
    });
}

#[test]
fn consent_precedes_credentials_and_is_scoped_to_one_attempt() {
    run(async |runtime| {
        let (service, _dir) = fixture(runtime, memory_secrets());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut vnc = saved(listener.local_addr().unwrap().port());
        vnc.host = "localhost".into();
        service.replace_catalogs(vec![vnc.clone()], vec![]);
        let target = service.resolve(&source()).unwrap();
        let (_conn, mut events) = service.connect(&target, true, false).unwrap();
        let Prompt::Confirm(reply) = prompt(&mut events).await else {
            panic!("missing consent")
        };
        reply.send(false).unwrap();
        assert_eq!(finish(&mut events).await, None);
        vnc.host = "127.0.0.1".into();
        vnc.vnc.as_mut().unwrap().shared = false;
        service.replace_catalogs(vec![vnc], vec![]);
        assert!(matches!(
            service.connect(&target, true, false),
            Err(Error::Changed)
        ));
        let target = service.resolve(&source()).unwrap();
        let (conn, mut events) = service.connect(&target, true, false).unwrap();
        let Prompt::Confirm(reply) = prompt(&mut events).await else {
            panic!("missing exclusive warning")
        };
        reply.send(true).unwrap();
        let Prompt::Password(reply) = prompt(&mut events).await else {
            panic!("missing password")
        };
        reply.send(Zeroizing::new("12345678".into())).unwrap();
        let mut peer = pixels(&listener, &mut events, false).await;
        drop(conn);
        assert_eq!(finish(&mut events).await, None);
        assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
    });
}

#[test]
fn changing_route_or_backend_invalidates_inflight_prompts_and_handshakes() {
    run(async |runtime| {
        let (service, _dir) = fixture(runtime, memory_secrets());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut vnc = saved(listener.local_addr().unwrap().port());
        service.replace_catalogs(vec![vnc.clone()], vec![]);
        let target = service.resolve(&source()).unwrap();
        let (_conn, mut events) = service.connect(&target, true, false).unwrap();
        let Prompt::Password(late) = prompt(&mut events).await else {
            panic!("password required")
        };
        vnc.name = "Renamed".into();
        vnc.is_favorite = true;
        service.replace_catalogs(vec![vnc.clone()], vec![]);
        assert!(target.same_destination(&service.resolve(&source()).unwrap()));
        vnc.port = vnc.port.saturating_sub(1);
        service.replace_catalogs(vec![vnc.clone()], vec![]);
        assert_eq!(finish(&mut events).await, Some(Error::Changed));
        assert!(late.send(Zeroizing::new("unused".into())).is_err());
        assert!(matches!(
            service.connect(&target, true, false),
            Err(Error::Changed)
        ));
        assert!(
            timeout(Duration::from_millis(50), listener.accept())
                .await
                .is_err()
        );
        vnc.port = target.port;
        service.replace_catalogs(vec![vnc.clone()], vec![]);
        let (_conn, mut events) = service.connect(&target, true, false).unwrap();
        let Prompt::Password(reply) = prompt(&mut events).await else {
            panic!("password required")
        };
        reply.send(Zeroizing::new("fixture".into())).unwrap();
        let (mut peer, _) = listener.accept().await.unwrap();
        peer.write_all(b"RFB 003.008\n").await.unwrap();
        peer.read_exact(&mut [0; 12]).await.unwrap();
        peer.write_all(&[1, 2]).await.unwrap();
        assert_eq!(peer.read_u8().await.unwrap(), 2);
        service.replace_secrets(SecretStore::new_locked_vault());
        let _ = peer.write_all(&[0; 16]).await;
        assert_eq!(finish(&mut events).await, Some(Error::Changed));
        assert!(!matches!(peer.read(&mut [0]).await, Ok(1)));
        vnc.has_stored_password = true;
        service.replace_catalogs(vec![vnc], vec![]);
        let target = service.resolve(&source()).unwrap();
        let (_conn, mut events) = service.connect(&target, true, false).unwrap();
        assert_eq!(finish(&mut events).await, Some(Error::Locked));
        assert_eq!(service.active_count(), 0);
    });
}

#[test]
fn ssh_and_proxy_identity_is_revalidated_after_delayed_unlock() {
    run(async |runtime| {
        let (service, _dir) = fixture(runtime, memory_secrets());
        let mut entry = password_profile("exit", "entry", 22);
        entry.proxy_jump_profile_ids = vec!["jump".into()];
        entry.entry_proxy_id = Some("proxy".into());
        let mut jump = password_profile("jump", "jump", 22);
        let mut proxy = ProxyProfile::blank("proxy", 1);
        proxy.host = "127.0.0.1".into();
        let mut vnc = saved(5900);
        let settings = vnc.vnc.as_mut().unwrap();
        settings.ssh_profile_id = Some(entry.id.clone());
        settings.connection_mode = VncConnectionMode::SshTunnel;
        service.replace_catalogs(
            vec![vnc.clone(), entry.clone(), jump.clone()],
            vec![proxy.clone()],
        );
        let target = service.resolve(&source()).unwrap();
        let shortcut = service.resolve(&DesktopSource::ssh("exit")).unwrap();
        assert!(!format!("{target:?}").contains("secret"));
        entry.name = "New name".into();
        proxy.name = "Renamed proxy".into();
        service.replace_catalogs(
            vec![vnc.clone(), entry.clone(), jump.clone()],
            vec![proxy.clone()],
        );
        assert!(target.same_destination(&service.resolve(&source()).unwrap()));
        proxy.port += 1;
        service.replace_catalogs(
            vec![vnc.clone(), entry.clone(), jump.clone()],
            vec![proxy.clone()],
        );
        assert!(matches!(
            service.connect(&target, true, false),
            Err(Error::Changed)
        ));
        assert!(matches!(
            service.connect(&shortcut, true, false),
            Err(Error::Changed)
        ));
        proxy.port -= 1;
        jump.host = "other.invalid".into();
        service.replace_catalogs(vec![vnc.clone(), entry.clone(), jump], vec![proxy.clone()]);
        assert!(matches!(
            service.connect(&target, true, false),
            Err(Error::Changed)
        ));
        service.replace_catalogs(vec![vnc.clone(), entry], vec![proxy]);
        assert!(matches!(
            service.resolve(&source()),
            Err(Error::MissingRoute)
        ));
        let mut alias = SessionProfile::blank("VNC-SAVED", 2);
        alias.host = "other.invalid".into();
        service.replace_catalogs(vec![vnc, alias], vec![]);
        assert!(matches!(service.resolve(&source()), Err(Error::Changed)));
    });
}

#[test]
fn stop_all_and_receiver_drop_cancel_separate_connect_attempts() {
    run(async |runtime| {
        let (service, _dir) = fixture(runtime, memory_secrets());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        service.replace_catalogs(vec![saved(listener.local_addr().unwrap().port())], vec![]);
        let target = service.resolve(&source()).unwrap();
        let (a, mut events_a) = service.connect(&target, true, false).unwrap();
        let (b, mut events_b) = service.connect(&target, true, false).unwrap();
        assert_ne!(a.id(), b.id());
        let Prompt::Password(late) = prompt(&mut events_a).await else {
            panic!("password required")
        };
        let Prompt::Password(reply) = prompt(&mut events_b).await else {
            panic!("password required")
        };
        reply.send(Zeroizing::new("fixture".into())).unwrap();
        let mut peer = pixels(&listener, &mut events_b, true).await;
        assert_eq!(service.active_count(), 2);
        drop(events_a);
        while service.active_count() != 1 {
            tokio::task::yield_now().await;
        }
        assert!(late.send(Zeroizing::new("unused".into())).is_err());
        service.stop_all();
        assert_eq!(finish(&mut events_b).await, None);
        assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
        assert_eq!(service.active_count(), 0);
    });
}

#[test]
fn cancelling_vnc_password_after_ssh_auth_disconnects_ssh_route_cleanly() {
    run(async |runtime| {
        let exit = TestForwardServer::start(runtime).await;
        let ssh = password_profile("exit", "exit", exit.port);
        let (service, _dir) = fixture(runtime, memory_secrets());
        service.replace_catalogs(vec![ssh], vec![]);
        let source = DesktopSource::ssh("exit");
        let target = service.resolve(&source).unwrap();
        let (conn, mut events) = service.connect(&target, true, false).unwrap();
        let Prompt::HostKey(_, answer) = prompt(&mut events).await else {
            panic!("missing host key")
        };
        answer.send(HostKeyDecision::AcceptOnce).unwrap();
        let Prompt::Password(password_reply) = prompt(&mut events).await else {
            panic!("missing VNC password after SSH auth")
        };
        assert_eq!(
            exit.state
                .authentications
                .load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        // Dropping the password reply simulates cancelling the prompt after SSH connected.
        drop(password_reply);
        drop(conn);
        assert_eq!(finish(&mut events).await, None);
        assert_eq!(service.active_count(), 0);
    });
}

#[tokio::test(start_paused = true)]
async fn unanswered_prompts_expire_without_connecting() {
    let directory = tempfile::tempdir().unwrap();
    let known = KnownHostsStore::with_path(directory.path().join("known_hosts"));
    let service = VncService::new(tokio::runtime::Handle::current(), memory_secrets(), known);
    service.replace_catalogs(vec![saved(5900)], vec![]);
    let target = service.resolve(&source()).unwrap();
    let (_connection, mut events) = service.connect(&target, true, false).unwrap();
    let Prompt::Password(late) = prompt(&mut events).await else {
        panic!("missing prompt")
    };
    tokio::time::advance(Duration::from_secs(121)).await;
    assert_eq!(finish(&mut events).await, Some(Error::PromptTimeout));
    assert!(late.send(Zeroizing::new("unused".into())).is_err());
    assert_eq!(service.active_count(), 0);
}

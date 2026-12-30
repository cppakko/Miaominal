use super::*;
use crate::ui::{application::application_state, windowing::open_test_window};
use gpui_kit::{
    TestAppContext, WindowOptions,
    test::{TestEventExt as _, TestWindowExt as _},
};
use russh::{
    Channel,
    keys::{Algorithm, PrivateKey},
    server::{self, Auth, Msg},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    runtime::Runtime,
    time::timeout,
};

// Drive an actual workspace and its application services without using the
// developer's config, credentials, or changing other tests' process globals.
#[gpui_kit::test]
fn isolated_vnc_workspace(cx: &mut TestAppContext) {
    const CHILD: &str = "MIAOMINAL_TEST_VNC_WORKSPACE";
    if std::env::var_os(CHILD).is_none() {
        let home = tempfile::tempdir().unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("shell::vnc::tests::isolated_vnc_workspace")
            .arg("--nocapture")
            .env(CHILD, "1")
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        return;
    }
    // This integration test receives real Tokio completion notifications.
    cx.executor().allow_parking();
    let directory = tempfile::tempdir().unwrap();
    miaominal_paths::initialize_embedded_runtime(
        directory.path().join("data"),
        directory.path().join("cache"),
    )
    .unwrap();
    std::fs::write(
        miaominal_paths::config_file("settings.toml").unwrap(),
        format!(
            "completed_onboarding_version = {}\nlocal_vault_enabled = true\n",
            miaominal_settings::CURRENT_ONBOARDING_VERSION,
        ),
    )
    .unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let listener = runtime
        .block_on(TcpListener::bind(("127.0.0.1", 0)))
        .unwrap();
    let mut saved = SessionProfile::blank_vnc("vnc-fixture", 1);
    saved.host = "127.0.0.1".into();
    saved.port = listener.local_addr().unwrap().port();
    let mut ssh = SessionProfile::blank("entry", 1);
    ssh.host = "127.0.0.1".into();
    ssh.username = "test".into();
    let (ssh_port, channel) = start_ssh(&runtime);
    ssh.port = ssh_port;
    ssh.auth_method = Some(AuthMethod::KeyboardInteractive);
    let profiles = vec![saved.clone(), ssh.clone()];
    miaominal_storage::config_store::store::SessionStore::new()
        .unwrap()
        .save(&profiles)
        .unwrap();
    cx.update(gpui_kit::init);
    let (handle, app) = open_test_window(WindowOptions::default(), cx, |window, cx| {
        cx.set_reduce_motion(true);
        cx.new(|cx| AppView::new(runtime.handle().clone(), window, cx))
    });
    let service = cx.update(|cx| vnc_service(cx));
    let first = cx
        .update_window(handle, |_, window, cx| {
            window.activate_window();
            app.update(cx, |app, cx| {
                app.open_session_tab(saved.clone(), window, cx);
                app.active_desktop_tab_id().unwrap()
            })
        })
        .unwrap();
    tick(&runtime, cx);
    let old_prompt = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let tab = &app.read(cx).shell.desktops[&first];
            assert!(tab.desktop.needs_attention(cx));
            let prompt = tab.desktop.prompt_overlay(cx).unwrap();
            window.input("fixture", cx);
            assert!(prompt.submit(window, cx));
            prompt
        })
        .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.find(("desktop-opening", first.raw()));
        window.find("vnc-cancel");
        assert!(
            window
                .try_find(("connection-opening-failure", first.raw()))
                .is_none()
        );
    })
    .unwrap();
    let mut peer = runtime.block_on(async {
        timeout(Duration::from_secs(4), async {
            let (peer, _) = listener.accept().await.unwrap();
            peer.set_nodelay(true).unwrap();
            send_frame(peer).await
        })
        .await
        .unwrap()
    });
    tick(&runtime, cx);
    // Recording a successful connection is a durable background transaction.
    // Pump the UI until publication, without assuming a particular disk speed.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while cx.update(|cx| {
        application_state(cx)
            .read(cx)
            .catalog_query()
            .profile(&saved.id)
            .unwrap()
            .last_connected_at
            .is_none()
    }) {
        assert!(
            std::time::Instant::now() < deadline,
            "VNC connection time was not published"
        );
        tick(&runtime, cx);
    }
    let second = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                app.read(cx).shell.desktops[&first].desktop.resolution(cx),
                Some((2, 1))
            );
            let (view, _) = app.read(cx).vnc_tab(first).unwrap();
            assert!(
                application_state(cx)
                    .read(cx)
                    .catalog_query()
                    .profile(&saved.id)
                    .unwrap()
                    .last_connected_at
                    .is_some()
            );
            assert!(window.try_find(("desktop-opening", first.raw())).is_none());
            assert!(window.try_find("vnc-toolbar").is_none());
            window.click(("vnc-display", view.entity_id()), cx);
            window.key_down("a", false, cx);
            app.update(cx, |app, cx| {
                app.open_session_tab(saved.clone(), window, cx);
                let id = app.active_desktop_tab_id().unwrap();
                assert_ne!(first, id);
                assert_eq!(app.shell.desktops.len(), 2);
                assert!(app.desktop_activity(&cx.entity(), cx).is_some());
                id
            })
        })
        .unwrap();
    tick(&runtime, cx);
    assert_eq!(service.active_count(), 2);
    runtime.block_on(async {
        timeout(Duration::from_secs(3), async {
            let mut keys = vec![];
            while keys.len() < 2 {
                match peer.read_u8().await.unwrap() {
                    3 => {
                        peer.read_exact(&mut [0; 9]).await.unwrap();
                    }
                    4 => {
                        let down = peer.read_u8().await.unwrap();
                        peer.read_u16().await.unwrap();
                        keys.push((peer.read_u32().await.unwrap(), down));
                    }
                    5 => {
                        peer.read_exact(&mut [0; 5]).await.unwrap();
                    }
                    _ => panic!("unexpected RFB client message"),
                }
            }
            assert_eq!(keys, [(97, 1), (97, 0)]);
        })
        .await
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        app.update(cx, |app, cx| {
            assert!(app.shell.desktops[&second].desktop.needs_attention(cx));
            let index = app.workspace.tabs.index_of(second).unwrap();
            app.close_tab(index, window, cx);
            assert!(app.vnc_tab(second).is_none());
            app.reopen_last_closed_tab(window, cx);
            assert_ne!(app.active_desktop_tab_id(), Some(second));
        });
    })
    .unwrap();
    tick(&runtime, cx);
    cx.update_window(handle, |_, window, cx| {
        let reopened = app.read(cx).active_desktop_tab_id().unwrap();
        let (view, source) = app.read(cx).vnc_tab(reopened).unwrap();
        assert_eq!(source, VncSource::saved(&saved.id));
        assert!(view.read(cx).needs_attention());
        old_prompt.dismiss(window, cx);
        assert!(view.read(cx).needs_attention());
        app.update(cx, |app, cx| {
            app.close_tab(app.workspace.tabs.index_of(reopened).unwrap(), window, cx);
            let index = app.workspace.tabs.index_of(first).unwrap();
            app.activate_tab(index, window, cx);
            let tab = &app.shell.desktops[&first];
            tab.desktop.disconnect(window, cx);
            assert!(!tab.desktop.is_running(cx));
            app.open_desktop_source(tab.source.clone(), Some(first), window, cx);
        });
    })
    .unwrap();
    tick(&runtime, cx);
    cx.update_window(handle, |_, window, cx| {
        let (view, _) = app.read(cx).vnc_tab(first).unwrap();
        old_prompt.dismiss(window, cx);
        assert!(view.read(cx).needs_attention());
        app.update(cx, |app, cx| {
            app.close_tab(app.workspace.tabs.index_of(first).unwrap(), window, cx);
            app.open_vnc_profile(VncSource::ssh(&ssh.id), None, VncOpen::Shortcut, window, cx);
            let shortcut = app.active_desktop_tab_id().unwrap();
            let (view, source) = app.vnc_tab(shortcut).unwrap();
            assert_eq!(source.shortcut, Some(("127.0.0.1".into(), 5900)));
            assert!(view.read(cx).needs_attention() && !view.read(cx).is_running());
            assert_eq!(
                application_state(cx)
                    .read(cx)
                    .catalog_query()
                    .profile(&ssh.id)
                    .unwrap()
                    .kind,
                ssh.kind
            );
        });
        window.render_frame(cx);
        window.click("connect", cx);
    })
    .unwrap();
    let shortcut = cx.update(|cx| app.read(cx).active_desktop_tab_id().unwrap());
    let wait_for_question = |cx: &mut TestAppContext, status: &str| {
        for _ in 0..50 {
            tick(&runtime, cx);
            if cx.update(|cx| {
                let view = app.read(cx);
                let tab = view.workspace.tabs.get(shortcut).unwrap();
                tab.status == i18n::string(status)
                    && view.shell.desktops[&shortcut].desktop.needs_attention(cx)
            }) {
                return;
            }
        }
        panic!("missing VNC prompt {status}");
    };
    wait_for_question(cx, "session.status.verify_host_key");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let tab = &app.read(cx).shell.desktops[&shortcut];
        let prompt = tab.desktop.prompt_overlay(cx).unwrap();
        assert!(!prompt.submit(window, cx));
        window.click("host-key-once", cx);
    })
    .unwrap();
    for (status, value) in [
        ("vnc.authenticating_ssh", "ssh-only-answer"),
        ("vnc.enter_password", "fixture"),
    ] {
        wait_for_question(cx, status);
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.input(value, cx);
            window.click("vnc-prompt-submit", cx);
        })
        .unwrap();
    }
    let mut tunnel = runtime.block_on(async {
        timeout(Duration::from_secs(5), async {
            send_frame(channel.await.unwrap().into_stream()).await
        })
        .await
        .unwrap()
    });
    tick(&runtime, cx);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        app.update(cx, |app, cx| {
            let tab = &app.shell.desktops[&shortcut];
            assert_eq!(tab.desktop.resolution(cx), Some((2, 1)));
            assert_eq!(
                app.workspace.tabs.get(shortcut).unwrap().status,
                i18n::string("rdp.desktop.connected")
            );
            let original = application_state(cx)
                .read(cx)
                .catalog_query()
                .profile(&ssh.id)
                .unwrap();
            assert!(original.is_ssh() && !original.has_stored_password && original.vnc.is_none());
            assert_eq!(original.last_connected_at, ssh.last_connected_at);
            app.close_tab(app.workspace.tabs.index_of(shortcut).unwrap(), window, cx);
        });
    })
    .unwrap();
    // The server's ChannelStream spawns an SSH close on drop. Keep teardown
    // inside the runtime and verify the client's EOF before replying.
    runtime.block_on(async move {
        timeout(Duration::from_secs(3), async move {
            let mut trailing = Vec::new();
            tunnel.read_to_end(&mut trailing).await.unwrap();
            tunnel.shutdown().await.unwrap();
        })
        .await
        .unwrap();
    });
    for _ in 0..30 {
        tick(&runtime, cx);
        if service.active_count() == 0 {
            break;
        }
    }
    assert_eq!(service.active_count(), 0);
    assert!(cx.update(|cx| app.read(cx).shell.desktops.is_empty()));

    // A warning cannot be accepted with Enter. Retargeting also invalidates
    // the old prompt and removes the stale status-center reconnect action.
    let mut exclusive = saved.clone();
    exclusive.vnc.as_mut().unwrap().shared = false;
    service.replace_catalogs(vec![exclusive.clone()], vec![]);
    let consent = cx
        .update_window(handle, |_, window, cx| {
            app.update(cx, |app, cx| {
                app.open_session_tab(exclusive.clone(), window, cx);
                app.active_desktop_tab_id().unwrap()
            })
        })
        .unwrap();
    tick(&runtime, cx);
    let warning = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let tab = &app.read(cx).shell.desktops[&consent];
            let warning = tab.desktop.prompt_overlay(cx).unwrap();
            assert!(!warning.submit(window, cx));
            warning
        })
        .unwrap();
    service.replace_catalogs(vec![saved.clone()], vec![]);
    tick(&runtime, cx);
    cx.update_window(handle, |_, window, cx| {
        warning.dismiss(window, cx);
        window.render_frame(cx);
        window.find(("connection-opening-failure", consent.raw()));
        assert!(window.try_find("vnc-reconnect").is_none());
        window.click("vnc-copy-error", cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|entry| entry.text()),
            Some(i18n::string("vnc.changed")),
        );
        app.update(cx, |app, cx| {
            let desktop = &app.shell.desktops[&consent].desktop;
            assert_eq!(
                desktop.failure_message(cx),
                Some(i18n::string("vnc.changed"))
            );
            assert!(!desktop.can_reconnect(cx));
            app.close_tab(app.workspace.tabs.index_of(consent).unwrap(), window, cx);
        });
    })
    .unwrap();

    // A cancelled vault unlock cannot connect later, even if it completed on
    // another thread in the meantime. Closing the tab also drops the command.
    saved.has_stored_password = true;
    service.replace_catalogs(vec![saved.clone()], vec![]);
    let (id, generation) = cx
        .update_window(handle, |_, window, cx| {
            app.update(cx, |app, cx| {
                app.controllers.session.update(cx, |controller, cx| {
                    controller.credentials_changed(
                        miaominal_secrets::SecretStore::new_locked_vault(),
                        LocalVaultStatus::Locked,
                        cx,
                    );
                });
                app.open_session_tab(saved.clone(), window, cx);
                let Some(DeferredAppCommand::Session(SessionDeferredCommand::EmbeddedVnc {
                    tab_id,
                    generation,
                    ..
                })) = app.shell.deferred_app_command
                else {
                    panic!("a saved VNC password requires the vault")
                };
                assert!(!app.shell.desktops[&tab_id].desktop.can_reconnect(cx));
                (tab_id, generation)
            })
        })
        .unwrap();
    cx.update_window(handle, |_, window, cx| {
        let settings = app.read(cx).controllers.settings.clone();
        assert!(settings.update(cx, |controller, cx| {
            controller.close_local_vault_passphrase_popup(window, cx)
        }));
    })
    .unwrap();
    tick(&runtime, cx);
    cx.update_window(handle, |_, window, cx| {
        app.update(cx, |app, cx| {
            assert!(app.shell.deferred_app_command.is_none());
            app.resume_vnc(id, generation, false, window, cx);
            let tab = &app.shell.desktops[&id];
            assert!(tab.desktop.can_reconnect(cx));
            assert_eq!(service.active_count(), 0);
        });
        window.render_frame(cx);
        window.find("vnc-ask");
        assert!(window.try_find("vnc-copy-error").is_none());
        window.click("vnc-reconnect", cx);
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.find(("desktop-opening", id.raw()));
        assert!(
            window
                .try_find(("connection-opening-failure", id.raw()))
                .is_none()
        );
        app.update(cx, |app, cx| {
            assert!(app.shell.deferred_app_command.is_some());
            app.close_tab(app.workspace.tabs.index_of(id).unwrap(), window, cx);
            assert!(app.shell.deferred_app_command.is_none());
        });
    })
    .unwrap();
    tick(&runtime, cx);
    assert_eq!(service.active_count(), 0);
    assert!(cx.update(|cx| app.read(cx).shell.desktops.is_empty()));
}

fn tick(runtime: &Runtime, cx: &mut TestAppContext) {
    runtime.block_on(async { tokio::time::sleep(Duration::from_millis(55)).await });
    cx.run_until_parked();
}

async fn send_frame<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(mut peer: S) -> S {
    peer.write_all(b"RFB 003.008\n").await.unwrap();
    peer.read_exact(&mut [0; 12]).await.unwrap();
    peer.write_all(&[2, 1, 2]).await.unwrap();
    assert_eq!(peer.read_u8().await.unwrap(), 2);
    peer.write_all(&[42; 16]).await.unwrap();
    peer.read_exact(&mut [0; 16]).await.unwrap();
    peer.write_u32(0).await.unwrap();
    assert_eq!(peer.read_u8().await.unwrap(), 1);
    peer.write_all(&[
        0, 2, 0, 1, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0, 0, 0, 0, 0,
    ])
    .await
    .unwrap();
    peer.read_exact(&mut [0; 22]).await.unwrap();
    let encodings = peer.read_u16().await.unwrap();
    peer.read_exact(&mut vec![0; usize::from(encodings) * 4 + 10])
        .await
        .unwrap();
    peer.write_all(&[
        0, 0, 0, 1, 0, 0, 0, 0, 0, 2, 0, 1, 0, 0, 0, 0, 1, 2, 3, 0, 4, 5, 6, 0,
    ])
    .await
    .unwrap();
    peer
}

// The test exit host serves RFB directly on the forwarded channel. No
// listener is created for the destination, so TCP fallback cannot succeed.
struct Exit(Option<tokio::sync::oneshot::Sender<Channel<Msg>>>);

impl server::Handler for Exit {
    type Error = anyhow::Error;

    async fn auth_keyboard_interactive(
        &mut self,
        _: &str,
        _: &str,
        response: Option<server::Response<'_>>,
    ) -> Result<Auth, Self::Error> {
        if let Some(mut response) = response {
            return Ok(
                if response
                    .next()
                    .is_some_and(|v| v.as_ref() == b"ssh-only-answer")
                    && response.next().is_none()
                {
                    Auth::Accept
                } else {
                    Auth::reject()
                },
            );
        }
        Ok(Auth::Partial {
            name: "Test".into(),
            instructions: "One reply".into(),
            prompts: vec![("SSH token".into(), false)].into(),
        })
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        _: &mut server::Session,
    ) -> Result<(), Self::Error> {
        assert_eq!((host, port), ("127.0.0.1", 5900));
        reply.accept().await;
        assert!(self.0.take().unwrap().send(channel).is_ok());
        Ok(())
    }
}

fn start_ssh(runtime: &Runtime) -> (u16, tokio::sync::oneshot::Receiver<Channel<Msg>>) {
    let listener = runtime
        .block_on(TcpListener::bind(("127.0.0.1", 0)))
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::oneshot::channel();
    runtime.spawn(async move {
        let config = server::Config {
            methods: russh::MethodSet::from(&[russh::MethodKind::KeyboardInteractive][..]),
            auth_rejection_time: Duration::ZERO,
            auth_rejection_time_initial: Some(Duration::ZERO),
            keys: vec![PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap()],
            ..Default::default()
        };
        let (stream, _) = listener.accept().await.unwrap();
        let connection = server::run_stream(config.into(), stream, Exit(Some(tx)))
            .await
            .unwrap();
        let _ = connection.await;
    });
    (port, rx)
}

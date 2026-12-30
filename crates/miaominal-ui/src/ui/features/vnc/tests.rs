use super::Desktop;
use gpui_kit::{AppContext as _, TestAppContext};
#[gpui_kit::test]
fn direct_confirmation_tracks_target(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut view = None;
    let handle = cx.add_window(|window, cx| {
        let viewer = cx.new(|cx| Desktop::new(runtime.handle().clone(), window, cx));
        view = Some(viewer.clone());
        gpui_kit::component::Root::new(viewer, window, cx)
    });
    let view = view.unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        for host in ["192.0.2.1", "192.0.2.2"] {
            view.read(cx)
                .host
                .clone()
                .update(cx, |state, cx| state.set_value(host, window, cx));
            window.render_frame(cx);
            window.click("connect", cx);
            assert_eq!(view.read(cx).confirm, Some((host.into(), 5900)));
            // Repeating Enter must never approve transmission on its own.
            let input = view.read(cx).host.clone();
            input.update(cx, |state, cx| state.focus(window, cx));
            window.key_down("enter", false, cx);
            window.key_up("enter", cx);
            assert_eq!(view.read(cx).confirm, Some((host.into(), 5900)));
            assert!(view.read(cx).session.is_none());
        }
        window.render_frame(cx);
        window.click("back", cx);
        assert!(view.read(cx).confirm.is_none());
    })
    .unwrap();
}

use super::{Session, Status, Updates, desktop};
use gpui_kit::{
    InputHandler, Modifiers, ScrollDelta, WindowOptions, point,
    test::{TestEventExt as _, TestWindowExt as _},
};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex},
    runtime::{Handle, Runtime},
    time::timeout,
};
use zeroize::Zeroizing;

async fn server() -> (Session, Updates, DuplexStream) {
    let (client, mut peer) = duplex(4096);
    let (session, updates) =
        Session::over_stream(&Handle::current(), client, Zeroizing::new("fixture".into())).unwrap();
    peer.write_all(b"RFB 003.008\n").await.unwrap();
    peer.write_all(&[2, 1, 2]).await.unwrap();
    peer.write_all(&[4; 16]).await.unwrap();
    peer.write_u32(0).await.unwrap();
    peer.write_all(&[
        0, 2, 0, 1, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0, 0, 0, 0, 0,
    ])
    .await
    .unwrap();
    peer.write_all(&[
        0, 0, 0, 1, 0, 0, 0, 0, 0, 2, 0, 1, 0, 0, 0, 0, 1, 2, 3, 0, 4, 5, 6, 0,
    ])
    .await
    .unwrap();
    peer.read_exact(&mut [0; 12 + 1 + 16 + 1 + 20 + 2])
        .await
        .unwrap();
    let n = peer.read_u16().await.unwrap();
    peer.read_exact(&mut vec![0; n as usize * 4 + 20])
        .await
        .unwrap();
    (session, updates, peer)
}

fn running(
    cx: &mut TestAppContext,
    runtime: &Runtime,
) -> (
    gpui_kit::AnyWindowHandle,
    gpui_kit::Entity<Desktop>,
    DuplexStream,
) {
    cx.update(gpui_kit::init);
    let (session, updates, peer) =
        runtime.block_on(async { timeout(Duration::from_secs(3), server()).await.unwrap() });
    let (handle, view) =
        crate::ui::windowing::open_test_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Desktop::new(runtime.handle().clone(), window, cx))
        });
    cx.update_window(handle, |_, window, cx| {
        window.activate_window();
        // Input tests start on the revealed desktop, after the first frame.
        cx.set_reduce_motion(true);
        view.update(cx, |this, cx| this.attach(session, updates, window, cx));
        window.render_frame(cx);
        window.find((
            "desktop-opening",
            crate::ui::contracts::TabId::default().raw(),
        ));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(view.read(cx).status, Status::Connected);
        assert!(view.read(cx).opening.finished.is_some());
        assert!(view.read(cx).viewport.get().is_some());
    })
    .unwrap();
    (handle, view, peer)
}

fn read_events(runtime: &Runtime, peer: &mut DuplexStream) -> (Vec<(u32, bool)>, Vec<u8>) {
    runtime.block_on(async {
        let mut keys = vec![];
        let mut buttons = vec![];
        while let Ok(Ok(kind)) = timeout(Duration::from_millis(30), peer.read_u8()).await {
            match kind {
                4 => {
                    let down = peer.read_u8().await.unwrap() != 0;
                    peer.read_u16().await.unwrap();
                    keys.push((peer.read_u32().await.unwrap(), down));
                }
                5 => {
                    buttons.push(peer.read_u8().await.unwrap());
                    assert!(peer.read_u16().await.unwrap() < 2);
                    assert_eq!(peer.read_u16().await.unwrap(), 0);
                }
                _ => panic!("unexpected input"),
            }
        }
        (keys, buttons)
    })
}

#[gpui_kit::test]
fn capture_read_only_and_special_keys_reach_the_wire(cx: &mut TestAppContext) {
    use xkeysym::key;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (handle, view, mut peer) = running(cx, &runtime);
    let id = view.entity_id();
    cx.update_window(handle, |_, window, cx| {
        window.click(("vnc-display", id), cx);
        assert!(view.read(cx).captured);
        window.key_down("a", false, cx);
        window.key_down("a", true, cx);
        window.key_up("a", cx);
        window.scroll(("vnc-display", id), ScrollDelta::Lines(point(0., 1.)), cx);
        window.change_modifiers(
            Modifiers {
                platform: true,
                ..Default::default()
            },
            cx,
        );
        window.click(("vnc-view-only", id), cx);
        assert!(view.read(cx).view_only);
        assert!(!view.read(cx).captured);
    })
    .unwrap();
    let (keys, buttons) = read_events(&runtime, &mut peer);
    assert_eq!(
        keys,
        [
            (key::a, true),
            (key::a, true),
            (key::a, false),
            (key::Super_L, true),
            (key::Super_L, false)
        ]
    );
    assert!(buttons.starts_with(&[1, 0]));
    assert!(buttons.windows(2).any(|b| b == [8, 0]));
    cx.update_window(handle, |_, window, cx| {
        window.change_modifiers(Modifiers::default(), cx);
        window.click(("vnc-display", id), cx);
        window.press("b", cx);
        window.scroll(("vnc-display", id), ScrollDelta::Lines(point(0., 1.)), cx);
        view.update(cx, |this, cx| this.ctrl_alt_del(window, cx));
        assert!(!view.read(cx).captured);
    })
    .unwrap();
    assert_eq!(read_events(&runtime, &mut peer), (vec![], vec![]));
    cx.update_window(handle, |_, window, cx| {
        window.click(("vnc-view-only", id), cx);
        assert!(!view.read(cx).captured);
        view.update(cx, |this, cx| this.ctrl_alt_del(window, cx));
    })
    .unwrap();
    assert_eq!(
        read_events(&runtime, &mut peer).0,
        [
            (key::Control_L, true),
            (key::Alt_L, true),
            (key::Delete, true),
            (key::Delete, false),
            (key::Alt_L, false),
            (key::Control_L, false),
        ]
    );
}

#[gpui_kit::test]
fn composition_focus_and_fullscreen_obey_session_lifetime(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (handle, view, mut peer) = running(cx, &runtime);
    let id = view.entity_id();
    cx.update_window(handle, |_, window, cx| {
        window.click(("vnc-display", id), cx);
        let mut ime = desktop::Ime {
            owner: view.downgrade(),
            generation: view.read(cx).generation,
            bounds: window.find(("vnc-display", id)).bounds(),
        };
        ime.replace_and_mark_text_in_range(None, "zhong", None, window, cx);
        assert_eq!(ime.marked_text_range(window, cx), Some(0..5));
        window.key_down("z", false, cx);
        ime.replace_text_in_range(None, "中", window, cx);
        assert!(view.read(cx).ime_marked.is_empty());
        ime.generation -= 1;
        ime.replace_text_in_range(None, "x", window, cx);
        window.focus(&view.read(cx).pan_focus.clone(), cx);
        window.render_frame(cx);
        assert!(!view.read(cx).captured);
        window.click(("vnc-fullscreen", id), cx);
        assert!(view.read(cx).fullscreen.is_some());
        window.hover("vnc-fullscreen-edge", cx);
        window.render_frame(cx);
        assert!(window.find("vnc-toolbar").visible());
        window.press("ctrl-alt-escape", cx);
        assert!(!view.read(cx).captured);
        assert!(view.read(cx).fullscreen.is_none());
    })
    .unwrap();
    let sym = xkeysym::Keysym::from_char('中').raw();
    assert_eq!(
        read_events(&runtime, &mut peer).0,
        [(sym, true), (sym, false)]
    );
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |this, cx| this.end(Status::Closed, window, cx));
        assert!(view.read(cx).screen.is_none());
        assert!(view.read(cx).viewport.get().is_none());
    })
    .unwrap();
}

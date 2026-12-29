//! Standalone password-only VNC prototype. No credentials in arguments or logs.
use gpui_kit::{
    component::{
        ActiveTheme,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputState},
        v_flex,
    },
    prelude::*,
    *,
};
use miaominal_services::embedded_vnc::{Failure, Input as RemoteInput, Session, Status, Update};
use std::{cell::Cell, collections::HashMap, net::IpAddr, rc::Rc, sync::Arc};
use tokio::runtime::Handle;
use xkeysym::{Keysym, key};
use zeroize::Zeroizing;

fn main() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let handle = runtime.handle().clone();
    gpui_kit::application()
        .with_assets(miaominal_ui::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            miaominal_ui::i18n::init();
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1100.), px(720.)),
                    cx,
                ))),
                window_min_size: Some(size(px(580.), px(480.))),
                ..Default::default()
            };
            let opening = gpui_kit::open_window(options, cx, move |window, cx| {
                window.set_window_title("Miaominal · VNC");
                cx.new(|cx| Viewer::new(handle, window, cx))
            });
            cx.spawn(async move |cx| match opening.await {
                Ok(_) => cx.update(|cx| cx.activate(true)),
                Err(error) => {
                    eprintln!("Unable to open VNC window: {error}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
    Ok(())
}

struct Viewer {
    runtime: Handle,
    host: Entity<InputState>,
    port: Entity<InputState>,
    password: Entity<InputState>,
    confirm: Option<(String, u16)>,
    status: Status,
    session: Option<Session>,
    receive: Option<Task<()>>,
    image: Option<Arc<RenderImage>>,
    viewport: Rc<Cell<Option<Viewport>>>,
    focus: FocusHandle,
    captured: bool,
    modifiers: Modifiers,
    keys: HashMap<String, u32>,
    buttons: u8,
    _subscriptions: Vec<Subscription>,
}

impl Viewer {
    fn new(runtime: Handle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let host = cx.new(|cx| InputState::new(window, cx).default_value("127.0.0.1"));
        let port = cx.new(|cx| InputState::new(window, cx).default_value("5900"));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.on_blur(&focus, window, Self::release),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.release(window, cx);
                }
            }),
            cx.on_release(|this, cx| {
                this.session.take();
                if let Some(image) = this.image.take() {
                    cx.drop_image(image, None);
                }
            }),
        ];
        window.focus(&host.focus_handle(cx), cx);
        Self {
            runtime,
            host,
            port,
            password,
            focus,
            confirm: None,
            status: Status::Closed,
            session: None,
            receive: None,
            image: None,
            viewport: Default::default(),
            captured: false,
            modifiers: Modifiers::default(),
            keys: HashMap::new(),
            buttons: 0,
            _subscriptions: subscriptions,
        }
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.host.read(cx).value().trim().to_string();
        let port = self
            .port
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .unwrap_or(0);
        if host.is_empty() || port == 0 {
            self.status = Status::Failed(Failure::InvalidTarget);
            cx.notify();
            return;
        }
        let target = (host, port);
        if !target.0.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
            && self.confirm.as_ref() != Some(&target)
        {
            self.confirm = Some(target);
            self.status = Status::Closed;
            cx.notify();
            return;
        }
        self.confirm = None;
        let password = Zeroizing::new(self.password.read(cx).text().to_string());
        self.password
            .update(cx, |s, cx| s.set_value("", window, cx));
        let (session, mut updates) = match Session::direct(&self.runtime, &target.0, port, password)
        {
            Ok(result) => result,
            Err(err) => {
                self.status = Status::Failed(err);
                cx.notify();
                return;
            }
        };
        self.session = Some(session);
        self.status = Status::Connecting;
        cx.notify();
        // Owning this task scopes the receiver to one connection attempt.
        self.receive = Some(cx.spawn_in(window, async move |view, cx| {
            loop {
                let update = updates
                    .next()
                    .await
                    .unwrap_or(Update::State(Status::Failed(Failure::Disconnected)));
                let keep = view
                    .update_in(cx, |this, window, cx| {
                        match update {
                            Update::State(status @ (Status::Failed(_) | Status::Closed)) => {
                                this.end(status, window, cx);
                                return false;
                            }
                            Update::State(status) => this.status = status,
                            Update::Image(frame) => {
                                // GPUI uploads the image buffer as BGRA.
                                let Some(data) = image::RgbaImage::from_raw(
                                    frame.width.into(),
                                    frame.height.into(),
                                    frame.bgra,
                                ) else {
                                    this.end(Status::Failed(Failure::Display), window, cx);
                                    return false;
                                };
                                let image = Arc::new(RenderImage::new([image::Frame::new(data)]));
                                if let Some(old) = this.image.replace(image) {
                                    let _ = window.drop_image(old);
                                }
                            }
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    fn end(&mut self, status: Status, window: &mut Window, cx: &mut Context<Self>) {
        self.session.take();
        self.receive.take();
        self.release(window, cx);
        self.viewport.set(None);
        if let Some(old) = self.image.take() {
            let _ = window.drop_image(old);
        }
        self.status = status;
        cx.notify();
    }

    fn login(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let field = |label: &'static str, state: &Entity<InputState>| {
            v_flex()
                .gap_1()
                .text_sm()
                .child(label)
                .child(Input::new(state))
        };
        let confirm = self.confirm.is_some();
        let action = if confirm {
            "Allow and connect"
        } else {
            "Connect"
        };
        let actions = h_flex()
            .justify_end()
            .gap_2()
            .when(confirm, |row| {
                row.child(Button::new("back").label("Cancel").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.confirm = None;
                        cx.notify();
                    },
                )))
            })
            .child(
                Button::new("connect")
                    .primary()
                    .label(action)
                    .on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))),
            );
        let warning = match (&self.confirm, self.status) {
            (Some((host, port)), _) => Some(format!(
                "Allow unencrypted traffic to {host} on port {port}?"
            )),
            (_, Status::Failed(e)) => Some(e.to_string()),
            _ => None,
        };
        let notice = "Direct VNC leaves the desktop and input unencrypted. Use a trusted network or a local SSH tunnel.";
        let form = v_flex()
            .w_full()
            .max_w(rems(30.))
            .p_6()
            .gap_4()
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("VNC desktop"),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(field("Host", &self.host).flex_1().min_w_0())
                    .child(field("TCP port", &self.port).w(rems(7.))),
            )
            .child(field("VNC password · 1–8 UTF-8 bytes", &self.password))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(notice),
            )
            .when_some(warning, |form, text| {
                form.child(div().text_sm().text_color(cx.theme().danger).child(text))
            })
            .child(actions);
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(form)
    }

    fn send(&mut self, input: RemoteInput, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.session
            && let Err(err) = session.send(input)
        {
            self.end(Status::Failed(err), window, cx);
        }
    }

    fn release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.captured {
            self.captured = false;
            self.buttons = 0;
            self.modifiers = Modifiers::default();
            self.keys.clear();
            self.send(RemoteInput::Release, window, cx);
            cx.notify();
        }
    }

    fn modifiers(&mut self, m: Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        if !self.captured {
            return;
        }
        let old = std::mem::replace(&mut self.modifiers, m);
        for (keysym, was, down) in [
            (key::Shift_L, old.shift, m.shift),
            (key::Control_L, old.control, m.control),
            (key::Alt_L, old.alt, m.alt),
            (key::Super_L, old.platform, m.platform),
        ] {
            if down != was {
                self.send(RemoteInput::Key { keysym, down }, window, cx);
            }
        }
    }

    fn key(&mut self, k: &Keystroke, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.captured {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        if down && k.key == "escape" && k.modifiers.control && k.modifiers.alt {
            self.release(window, cx);
            return;
        }
        self.modifiers(k.modifiers, window, cx);
        let code = if down {
            keysym(k).map(|sym| *self.keys.entry(k.key.to_string()).or_insert(sym))
        } else {
            self.keys.remove(k.key.as_str())
        };
        if let Some(keysym) = code {
            self.send(RemoteInput::Key { keysym, down }, window, cx);
        }
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.captured && self.buttons & button(e.button) != 0 {
            self.buttons &= !button(e.button);
            self.pointer(e.position, true, window, cx);
        }
    }

    fn pointer(
        &mut self,
        p: Point<Pixels>,
        clamp: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.captured
            && let Some((x, y)) = self.viewport.get().and_then(|v| v.remote(p, clamp))
        {
            self.send(
                RemoteInput::Pointer {
                    x,
                    y,
                    buttons: self.buttons,
                },
                window,
                cx,
            );
        }
    }

    fn surface(&self, image: Arc<RenderImage>, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = self.viewport.clone();
        let dimensions = image.size(0);
        let bitmap = canvas(
            move |area, window, _| {
                let view = Viewport::fit(
                    area,
                    u32::from(dimensions.width) as u16,
                    u32::from(dimensions.height) as u16,
                    window.scale_factor(),
                );
                viewport.set(view);
                view
            },
            move |_, view, window, _| {
                if let Some(v) = view {
                    let _ =
                        window.paint_image(v.bounds, v.bounds, Default::default(), image, 0, false);
                }
            },
        )
        .size_full();
        let mut area = div()
            .id("surface")
            .test_support()
            .size_full()
            .flex_1()
            .min_h_0()
            .track_focus(&self.focus)
            .child(bitmap);
        for btn in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
            area = area
                .on_mouse_down(
                    btn,
                    cx.listener(|this, e: &MouseDownEvent, window, cx| {
                        if this
                            .viewport
                            .get()
                            .and_then(|v| v.remote(e.position, false))
                            .is_some()
                        {
                            window.focus(&this.focus, cx);
                            this.captured = true;
                            this.buttons |= button(e.button);
                            this.pointer(e.position, false, window, cx);
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_up(btn, cx.listener(Self::mouse_up))
                .on_mouse_up_out(btn, cx.listener(Self::mouse_up));
        }
        area.on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
            this.pointer(e.position, this.buttons != 0, window, cx)
        }))
        .on_modifiers_changed(cx.listener(|this, e: &ModifiersChangedEvent, window, cx| {
            this.modifiers(e.modifiers, window, cx)
        }))
        .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
            this.key(&e.keystroke, true, window, cx)
        }))
        .on_key_up(
            cx.listener(|this, e: &KeyUpEvent, window, cx| {
                this.key(&e.keystroke, false, window, cx)
            }),
        )
    }
}

impl Render for Viewer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.session.is_none() {
            return self.login(cx).into_any_element();
        }
        let text = match self.status {
            Status::Connecting => "Connecting…",
            Status::Handshaking => "Authenticating…",
            _ if self.image.is_none() => "Waiting for the desktop…",
            _ if self.captured => "Ctrl + Alt + Esc to release input",
            _ => "Click the desktop to control it",
        };
        v_flex()
            .size_full()
            .bg(rgb(0x111318))
            .when_some(self.image.clone(), |col, image| {
                col.child(self.surface(image, cx))
            })
            .child(
                h_flex()
                    .p_2()
                    .gap_2()
                    .bg(cx.theme().background)
                    .text_color(cx.theme().foreground)
                    .child(div().flex_1().text_sm().child(text))
                    .when(self.image.is_some(), |row| {
                        row.child(
                            Button::new("refresh")
                                .label("Refresh")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.send(RemoteInput::Refresh, window, cx)
                                })),
                        )
                    })
                    .child(Button::new("disconnect").label("Disconnect").on_click(
                        cx.listener(|this, _, window, cx| this.end(Status::Closed, window, cx)),
                    )),
            )
            .into_any_element()
    }
}

fn button(btn: MouseButton) -> u8 {
    match btn {
        MouseButton::Left => 1,
        MouseButton::Middle => 2,
        MouseButton::Right => 4,
        _ => 0,
    }
}

fn keysym(k: &Keystroke) -> Option<u32> {
    Some(match k.key.as_str() {
        "enter" => key::Return,
        "escape" => key::Escape,
        "tab" => key::Tab,
        "space" => key::space,
        "backspace" => key::BackSpace,
        "delete" => key::Delete,
        "insert" => key::Insert,
        "left" => key::Left,
        "right" => key::Right,
        "up" => key::Up,
        "down" => key::Down,
        "home" => key::Home,
        "end" => key::End,
        "pageup" => key::Page_Up,
        "pagedown" => key::Page_Down,
        name => {
            if let Some(n) = name
                .strip_prefix('f')
                .and_then(|n| n.parse::<u32>().ok())
                .filter(|n| (1..=12).contains(n))
            {
                return Some(key::F1 + n - 1);
            }
            let single_char = |s: &str| {
                let mut chars = s.chars();
                let ch = chars.next()?;
                (chars.next().is_none() && !ch.is_control()).then_some(ch)
            };
            let ch = k
                .key_char
                .as_deref()
                .and_then(single_char)
                .or_else(|| single_char(name))?;
            Keysym::from_char(ch).raw()
        }
    })
}

#[derive(Clone, Copy)]
struct Viewport {
    bounds: Bounds<Pixels>,
    width: u16,
    height: u16,
}
impl Viewport {
    fn fit(area: Bounds<Pixels>, width: u16, height: u16, dpi: f32) -> Option<Self> {
        let w = (f32::from(area.size.width) * dpi).round();
        let h = (f32::from(area.size.height) * dpi).round();
        if w <= 0. || h <= 0. {
            return None;
        }
        let scale = (w / f32::from(width)).min(h / f32::from(height));
        let iw = (f32::from(width) * scale).round().max(1.);
        let ih = (f32::from(height) * scale).round().max(1.);
        let x = (f32::from(area.left()) * dpi).round() + ((w - iw) / 2.).floor();
        let y = (f32::from(area.top()) * dpi).round() + ((h - ih) / 2.).floor();
        let bounds = Bounds::new(
            point(px(x / dpi), px(y / dpi)),
            size(px(iw / dpi), px(ih / dpi)),
        );
        Some(Self {
            bounds,
            width,
            height,
        })
    }
    fn remote(self, p: Point<Pixels>, clamp: bool) -> Option<(u16, u16)> {
        if !clamp && !self.bounds.contains(&p) {
            return None;
        }
        let x = f32::from(p.x - self.bounds.left()) / f32::from(self.bounds.size.width);
        let y = f32::from(p.y - self.bounds.top()) / f32::from(self.bounds.size.height);
        Some((
            ((x * f32::from(self.width)) as u16).min(self.width - 1),
            ((y * f32::from(self.height)) as u16).min(self.height - 1),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Keystroke, Viewer, Viewport, key, keysym};
    use gpui_kit::{AppContext as _, Bounds, TestAppContext, point, px, size};

    #[test]
    fn fit_excludes_bars_and_clamps_drags() {
        let area = Bounds::new(point(px(4.), px(8.)), size(px(800.), px(600.)));
        for dpi in [1., 1.25, 1.5, 2.] {
            let v = Viewport::fit(area, 1920, 1080, dpi).unwrap();
            assert_eq!(v.remote(v.bounds.origin, false), Some((0, 0)));
            assert_eq!(v.remote(v.bounds.center(), false), Some((960, 540)));
            assert_eq!(v.remote(area.origin, false), None);
            assert_eq!(
                v.remote(point(px(820.), px(700.)), true),
                Some((1919, 1079))
            );
        }
    }

    #[test]
    fn special_and_printable_keys() {
        for (name, expected) in [
            ("a", key::a),
            ("left", key::Left),
            ("f12", key::F12),
            ("enter", key::Return),
        ] {
            assert_eq!(keysym(&Keystroke::parse(name).unwrap()), Some(expected));
        }
        let mut k = Keystroke::parse("a").unwrap();
        k.key_char = Some("ä".into());
        assert_eq!(keysym(&k), Some(key::adiaeresis));
    }

    #[gpui_kit::test]
    fn direct_confirmation_tracks_target(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        cx.update(gpui_kit::init);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut view = None;
        let handle = cx.add_window(|window, cx| {
            let viewer = cx.new(|cx| Viewer::new(runtime.handle().clone(), window, cx));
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
                assert!(view.read(cx).session.is_none());
            }
            window.render_frame(cx);
            window.click("back", cx);
            assert!(view.read(cx).confirm.is_none());
        })
        .unwrap();
    }
}

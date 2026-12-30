//! The tab owns its control channel, display and connection generation.
mod authentication;
mod input;
mod surface;
#[cfg(test)]
mod tests;
mod toolbar;
mod workspace;

use crate::ui::i18n::{string as tr, string_args};
use crate::ui::{
    components::desktop::{self, Viewport},
    contracts::desktop::DesktopEvent,
};
use authentication::Challenge;
use gpui_kit::{
    component::{
        ActiveTheme,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement,
        v_flex,
    },
    prelude::*,
    *,
};
use miaominal_services::embedded_vnc::{
    ConnectionFailure, DesktopSource, DesktopTarget, Event, Failure, Input as RemoteInput, Prompt,
    Session, SessionOptions, Stage, Status, Update, Updates, VncConnectionMode,
};
use std::{cell::Cell, collections::HashMap, net::IpAddr, rc::Rc};
use surface::Screen;
use tokio::runtime::Handle;
use toolbar::Fullscreen;
pub(in crate::ui) use workspace::connection_error;
use workspace::{Control, Incoming};
use zeroize::Zeroizing;

impl EventEmitter<DesktopEvent> for Desktop {}

pub struct Desktop {
    profile: Option<DesktopTarget>,
    editing_shortcut: bool,
    stage: Stage,
    failure: Option<ConnectionFailure>,
    prompt: Option<Challenge>,
    prompt_revision: u64,
    runtime: Handle,
    host: Entity<InputState>,
    port: Entity<InputState>,
    password: Entity<InputState>,
    confirm: Option<(String, u16)>,
    status: Status,
    session: Option<Control>,
    receive: Option<Task<()>>,
    generation: u64,
    active: bool,
    view_only: bool,
    display: desktop::Scale,
    screen: Option<Screen>,
    pointer: desktop::RemotePointer,
    remote_clipboard: Option<Zeroizing<String>>,
    metrics: Option<Rc<std::cell::RefCell<surface::Metrics>>>,
    pan: ScrollHandle,
    pan_focus: FocusHandle,
    fullscreen: Option<Fullscreen>,
    ime_marked: String,
    ime_pending: Option<Task<()>>,
    last_pointer: Option<Point<Pixels>>,
    last_remote_pointer: Option<(u16, u16, u8)>,
    wheel: Point<f32>,
    viewport: Rc<Cell<Option<Viewport>>>,
    focus: FocusHandle,
    captured: bool,
    modifiers: Modifiers,
    keys: HashMap<String, u32>,
    buttons: u8,
    _subscriptions: Vec<Subscription>,
}

impl Desktop {
    pub fn new(runtime: Handle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let host = cx.new(|cx| InputState::new(window, cx).default_value("127.0.0.1"));
        let port = cx.new(|cx| InputState::new(window, cx).default_value("5900"));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let focus = cx.focus_handle();
        let mut subscriptions = desktop::observe_capture(
            &focus,
            window,
            cx,
            Self::release,
            |this, window, cx| {
                this.release(window, cx);
                this.hide_password(window, cx);
            },
            |this, visible, window, cx| this.visibility(visible, window, cx),
        );
        subscriptions.extend([
            cx.observe_window_bounds(window, Self::sync_fullscreen),
            cx.on_release(|this, cx| {
                this.session.take();
                this.remote_clipboard = None;
                this.pointer.drop_app(cx);
                if let Some(mut screen) = this.screen.take() {
                    screen.drop_all_app(cx);
                }
            }),
        ]);
        for field in [&host, &port, &password] {
            subscriptions.push(
                cx.subscribe_in(field, window, |this, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } if this.confirm.is_none() => {
                        this.connect(window, cx);
                    }
                    InputEvent::Change if this.confirm.take().is_some() => cx.notify(),
                    _ => {}
                }),
            );
        }
        window.focus(&host.focus_handle(cx), cx);
        Self {
            profile: None,
            editing_shortcut: false,
            stage: Stage::Preparing,
            failure: None,
            prompt: None,
            prompt_revision: 0,
            runtime,
            host,
            port,
            password,
            focus,
            confirm: None,
            status: Status::Closed,
            session: None,
            receive: None,
            generation: 0,
            active: true,
            view_only: false,
            display: desktop::Scale::Fit,
            screen: None,
            pointer: desktop::RemotePointer::default(),
            remote_clipboard: None,
            metrics: None,
            pan: ScrollHandle::new(),
            pan_focus: cx.focus_handle().tab_stop(true),
            fullscreen: None,
            ime_marked: String::new(),
            ime_pending: None,
            last_pointer: None,
            last_remote_pointer: None,
            wheel: point(0., 0.),
            viewport: Default::default(),
            captured: false,
            modifiers: Modifiers::default(),
            keys: HashMap::new(),
            buttons: 0,
            _subscriptions: subscriptions,
        }
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active
            || self.session.is_some()
            || (self.profile.is_some() && !self.editing_shortcut)
        {
            return;
        }
        let host = self.host.read(cx).value().trim().to_string();
        let port = self
            .port
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .unwrap_or(0);
        let Some(host) = miaominal_core::profile::normalize_vnc_host(&host).filter(|_| port != 0)
        else {
            self.confirm = None;
            self.status = Status::Failed(Failure::InvalidTarget);
            cx.notify();
            return;
        };
        let target = (host.to_owned(), port);
        if self.editing_shortcut {
            self.request_connection(Some(target), false, cx);
            return;
        }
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
        let options = SessionOptions {
            view_only: self.view_only,
            visible: window.visibility() != WindowVisibility::Hidden,
            ..Default::default()
        };
        let (session, updates) =
            match Session::direct_with_options(&self.runtime, &target.0, port, password, options) {
                Ok(result) => result,
                Err(err) => {
                    self.status = Status::Failed(err);
                    cx.notify();
                    return;
                }
            };
        self.attach(session, updates, window, cx);
    }

    fn attach(
        &mut self,
        session: Session,
        updates: Updates,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.receive(
            Control::Direct(session),
            Incoming::Direct(updates),
            window,
            cx,
        );
    }

    fn end(&mut self, status: Status, window: &mut Window, cx: &mut Context<Self>) {
        let error = match status {
            Status::Failed(e) => Some(e.into()),
            _ => None,
        };
        self.finish(status, error, window, cx);
    }

    fn finish(
        &mut self,
        status: Status,
        error: Option<ConnectionFailure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.generation += 1;
        self.session.take();
        self.receive.take();
        self.remove_prompt(window, cx);
        self.exit_fullscreen(window, cx);
        self.release(window, cx);
        self.viewport.set(None);
        self.pan = ScrollHandle::new();
        self.metrics = None;
        self.remote_clipboard = None;
        self.pointer.clear_window(window);
        if let Some(mut old) = self.screen.take() {
            old.drop_all_window(window);
        }
        self.status = if let Some(ConnectionFailure::Protocol(e)) = error {
            Status::Failed(e)
        } else {
            status
        };
        self.failure = error;
        if self.profile.is_some() {
            self.update_status(cx);
            if let Some(message) = self.failure_message() {
                cx.emit(DesktopEvent::Interrupted(message));
            }
        } else if self.active {
            window.focus(&self.password.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn visibility(&mut self, visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.session
            && let Err(error) = session.set_visible(self.active && visible)
        {
            self.end(Status::Failed(error), window, cx);
        }
    }

    fn login(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let field = |label: String, state: &Entity<InputState>| {
            v_flex()
                .gap_1()
                .text_sm()
                .child(label)
                .child(Input::new(state))
        };
        let confirm = self.confirm.is_some();
        let action = if confirm {
            tr("vnc.allow")
        } else {
            tr("rdp.connect")
        };
        let actions = h_flex()
            .justify_end()
            .gap_2()
            .when(self.editing_shortcut, |row| {
                row.child(
                    Button::new("vnc-cancel-shortcut")
                        .label(tr("vnc.cancel"))
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DesktopEvent::Close))),
                )
            })
            .when(confirm, |row| {
                row.child(
                    Button::new("back")
                        .label(tr("vnc.cancel"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::new("connect")
                    .primary()
                    .label(action)
                    .on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))),
            );
        let warning = match (&self.confirm, self.status) {
            (Some((host, port)), _) => Some(string_args(
                "vnc.warning",
                &[("host", host), ("port", &port.to_string())],
            )),
            (_, Status::Failed(e)) => Some(error_text(e)),
            _ => None,
        };
        let notice = if let Some(target) = &self.profile {
            string_args("vnc.shortcut_hint", &[("name", &target.name)])
        } else {
            tr("vnc.direct_notice")
        };
        let form = v_flex()
            .w_full()
            .max_w(rems(30.))
            .p_6()
            .gap_4()
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("vnc.title")),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        field(tr("placeholders.host_editor.host"), &self.host)
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(field(tr("vnc.port"), &self.port).w(rems(7.))),
            )
            .when(!self.editing_shortcut, |form| {
                form.child(field(tr("vnc.password"), &self.password))
            })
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
            .overflow_y_scrollbar()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(form.my_auto())
    }

    fn send(&mut self, input: RemoteInput, window: &mut Window, cx: &mut Context<Self>) {
        if (!self.active || self.view_only)
            && !matches!(input, RemoteInput::Release | RemoteInput::Refresh)
        {
            return;
        }
        if let Some(session) = &mut self.session
            && let Err(err) = session.send(input)
        {
            self.end(Status::Failed(err), window, cx);
        }
    }
}

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.editing_shortcut || (self.session.is_none() && self.profile.is_none()) {
            return self.login(cx).into_any_element();
        }
        if self.screen.is_none()
            && let Some(target) = &self.profile
        {
            return self.connection_state(target, cx);
        }
        let immersive = self.fullscreen.is_some();
        let mut col = v_flex()
            .relative()
            .size_full()
            .min_h_0()
            .min_w_0()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground);
        if let Some(screen) = &self.screen {
            col = col.child(self.surface(screen, window, cx));
            if immersive {
                col = col.child(self.fullscreen_controls(window, cx));
            } else if self.profile.is_none() {
                col = col.child(self.toolbar(cx));
            }
        } else {
            let message = match self.status {
                Status::Connecting => tr("rdp.desktop.transport"),
                Status::Handshaking => tr("vnc.handshaking"),
                _ => tr("rdp.desktop.waiting"),
            };
            col = col.child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(message)
                    .child(Button::new("disconnect").label(tr("vnc.cancel")).on_click(
                        cx.listener(|this, _, window, cx| this.end(Status::Closed, window, cx)),
                    )),
            );
        }
        col.track_focus(&self.pan_focus)
            .on_key_down(cx.listener(Self::pan_key))
            .into_any_element()
    }
}

fn error_text(e: Failure) -> String {
    tr(match e {
        Failure::InvalidTarget => "vnc.invalid_target",
        Failure::InvalidPassword => "vnc.invalid_password",
        Failure::InvalidCredentials => "vnc.invalid_credentials",
        Failure::Connect => "rdp.desktop.network_error",
        Failure::ConnectTimeout => "vnc.connect_timeout",
        Failure::HandshakeTimeout => "vnc.handshake_timeout",
        Failure::Handshake => "vnc.handshake",
        Failure::Rejected => "vnc.rejected",
        Failure::UnsupportedSecurity => "vnc.unsupported",
        Failure::Certificate => "vnc.certificate",
        Failure::Authentication => "vnc.authentication",
        Failure::Display => "vnc.display_error",
        Failure::Disconnected => "rdp.desktop.stream_error",
        Failure::InputStalled => "rdp.desktop.input_error",
    })
}

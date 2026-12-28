//! The window or tab owns this entity. A connection never owns its view.
mod clipboard;
mod ime;
mod input;
mod profile;
mod surface;
mod toolbar;
mod tunnel;

use crate::ui::i18n::{string as tr, string_args};
use gpui_kit::{
    component::{
        ActiveTheme, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement,
        v_flex,
    },
    prelude::*,
    *,
};
use miaominal_services::{
    RdpService,
    embedded_rdp::{Failure, Session, Stage, Status, Update, Updates},
};
use std::{cell::Cell, rc::Rc, sync::Arc};
use surface::{Screen, Viewport};
use tokio::runtime::Handle;
use zeroize::Zeroizing;

pub(in crate::ui) enum DesktopEvent {
    Status(String),
    Reconnect,
    External,
}
impl EventEmitter<DesktopEvent> for Desktop {}

pub struct Desktop {
    profile: Option<miaominal_core::profile::SessionProfile>,
    prompts: Option<tunnel::PromptOwner>,
    tunnel: Option<tunnel::Tunnel>,
    preparation: Option<Task<()>>,
    active: bool,
    runtime: Handle,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    focus: FocusHandle,
    session: Option<Session>,
    generation: u64,
    status: Status,
    screen: Option<Screen>,
    metrics: Option<Rc<std::cell::RefCell<surface::Metrics>>>,
    viewport: Rc<Cell<Option<Viewport>>>,
    display: surface::DisplayMode,
    pan: ScrollHandle,
    toolbar_focus: FocusHandle,
    transfer: Option<clipboard::Transfer>,
    captured: bool,
    modifiers: Modifiers,
    buttons: u8,
    _subscriptions: Vec<Subscription>,
}

impl Desktop {
    pub fn new(runtime: Handle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let host = cx.new(|cx| InputState::new(window, cx));
        let port = cx.new(|cx| InputState::new(window, cx).default_value("3389"));
        let user = cx.new(|cx| InputState::new(window, cx).placeholder(r"DOMAIN\user"));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let focus = cx.focus_handle();
        let mut subscriptions = vec![
            cx.on_blur(&focus, window, Self::release),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.release(window, cx);
                }
            }),
            cx.observe_window_visibility(window, |this, visibility, window, cx| {
                let visible = visibility != WindowVisibility::Hidden;
                if let Some(session) = &this.session {
                    session.set_visible(visible && this.active);
                }
                if !visible {
                    this.release(window, cx);
                }
            }),
            cx.on_release(|this, cx| {
                this.preparation.take();
                this.session.take();
                this.close_tunnel(cx);
                if let Some(screen) = this.screen.take() {
                    cx.drop_image(screen.image, None);
                }
            }),
        ];
        for field in [&host, &port, &user, &password] {
            subscriptions.push(
                cx.subscribe_in(field, window, |this, _, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.connect(window, cx);
                    }
                }),
            );
        }
        window.focus(&host.focus_handle(cx), cx);
        Self {
            profile: None,
            prompts: None,
            tunnel: None,
            preparation: None,
            active: true,
            runtime,
            host,
            port,
            user,
            password,
            focus,
            session: None,
            generation: 0,
            status: Status::Disconnected,
            screen: None,
            metrics: None,
            viewport: Default::default(),
            display: Default::default(),
            pan: ScrollHandle::new(),
            toolbar_focus: cx.focus_handle().tab_stop(true),
            transfer: None,
            captured: false,
            modifiers: Default::default(),
            buttons: 0,
            _subscriptions: subscriptions,
        }
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.status, Status::Active(_)) {
            return;
        }
        if self.profile.is_some() {
            let password = Zeroizing::new(self.password.read(cx).text().to_string());
            if password.is_empty() && !self.profile.as_ref().is_some_and(|p| p.has_stored_password)
            {
                self.status = Status::Failed(Failure::InvalidTarget);
                cx.notify();
            } else if password.is_empty() {
                cx.emit(DesktopEvent::Reconnect);
            } else {
                self.password
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.prepare(Some(password), window, cx);
            }
            return;
        }
        let port = self
            .port
            .read(cx)
            .value()
            .trim()
            .parse()
            .unwrap_or_default();
        let result = RdpService::connect_direct(
            &self.runtime,
            &self.host.read(cx).value(),
            port,
            &self.user.read(cx).value(),
            Zeroizing::new(self.password.read(cx).text().to_string()),
        );
        match result {
            Ok((session, updates)) => {
                self.password
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.attach(session, updates, window, cx);
            }
            Err(error) => {
                self.status = Status::Failed(error);
                cx.notify();
            }
        }
    }

    fn attach(
        &mut self,
        session: Session,
        mut updates: Updates,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_clipboard();
        self.generation += 1;
        let generation = self.generation;
        self.metrics = (std::env::var_os("MIAOMINAL_RDP_METRICS").as_deref()
            == Some(std::ffi::OsStr::new("1")))
        .then(|| Rc::new(std::cell::RefCell::new(surface::Metrics::new())));
        session.set_visible(self.active && window.visibility() != WindowVisibility::Hidden);
        self.session = Some(session);
        self.status = Status::Active(Stage::Transport);
        if self.active && self.profile.is_none() {
            window.focus(&self.focus, cx);
        }
        cx.notify();
        cx.spawn_in(window, async move |view, cx| {
            loop {
                let update = updates
                    .next()
                    .await
                    .unwrap_or(Update::State(Status::Disconnected));
                let keep = view
                    .update_in(cx, |this, window, cx| {
                        if this.generation != generation {
                            return false;
                        }
                        match update {
                            Update::State(status @ (Status::Failed(_) | Status::Disconnected)) => {
                                this.end(status, window, cx);
                                return false;
                            }
                            Update::State(Status::Active(stage)) => {
                                this.status = Status::Active(stage);
                                cx.emit(DesktopEvent::Status(step_text(stage)));
                            }
                            Update::Image(frame) => {
                                let Some(screen) = Screen::new(frame) else {
                                    this.end(
                                        Status::Failed(Failure::UnsupportedDisplay),
                                        window,
                                        cx,
                                    );
                                    return false;
                                };
                                if let Some(previous) = this.screen.replace(screen) {
                                    let _ = window.drop_image(previous.image);
                                } else {
                                    this.first_image(cx);
                                    if this.focus.is_focused(window) && window.is_window_active() {
                                        this.capture(window, cx);
                                    }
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
        })
        .detach();
    }

    fn end(&mut self, status: Status, window: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        self.cancel_clipboard();
        self.preparation.take();
        self.session.take();
        self.close_tunnel(cx);
        self.pan = ScrollHandle::new();
        self.status = status;
        self.captured = false;
        self.buttons = 0;
        self.modifiers = Modifiers::default();
        self.viewport.set(None);
        if let Some(screen) = self.screen.take() {
            let _ = window.drop_image(screen.image);
        }
        if self.active && self.focus.is_focused(window) {
            window.focus(&self.password.focus_handle(cx), cx);
        }
        cx.emit(DesktopEvent::Status(tr(
            if matches!(status, Status::Failed(_)) {
                "session.status.error"
            } else {
                "rdp.stopped"
            },
        )));
        cx.notify();
    }

    fn login(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let field = |label: &str, state: &Entity<InputState>| {
            v_flex()
                .gap_1()
                .text_sm()
                .child(tr(label))
                .child(Input::new(state))
        };
        v_flex()
            .items_center()
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .max_w(rems(29.))
                    .my_auto()
                    .p_6()
                    .gap_4()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr("rdp.title")),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                field("placeholders.host_editor.host", &self.host)
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .child(field("rdp.port_label", &self.port).w(rems(7.))),
                    )
                    .child(field("placeholders.host_editor.username", &self.user))
                    .child(field("placeholders.host_editor.password", &self.password))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("rdp.desktop.trust")),
                    )
                    .when_some(
                        match self.status {
                            Status::Failed(e) => Some(e),
                            _ => None,
                        },
                        |form, e| {
                            form.child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().danger)
                                    .child(error_text(e)),
                            )
                        },
                    )
                    .child(
                        h_flex().justify_end().child(
                            Button::new("rdp-connect")
                                .primary()
                                .label(tr("rdp.connect"))
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.connect(window, cx)),
                                ),
                        ),
                    ),
            )
    }
}

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Status::Active(stage) = self.status else {
            if let Some(profile) = &self.profile {
                return self.profile_login(profile, cx);
            }
            return self.login(cx).into_any_element();
        };
        let stop = Button::new("rdp-disconnect")
            .small()
            .outline()
            .label(tr(if self.screen.is_some() {
                "rdp.disconnect"
            } else {
                "dialogs.common.cancel"
            }))
            .on_click(
                cx.listener(|this, _, window, cx| this.end(Status::Disconnected, window, cx)),
            );
        let Some(screen) = &self.screen else {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_4()
                .track_focus(&self.focus)
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        this.end(Status::Disconnected, window, cx)
                    }
                }))
                .child(if self.session.is_none() && self.tunnel.is_some() {
                    tr("rdp.connecting_tunnel")
                } else if self.session.is_none() {
                    tr("rdp.desktop.preparing")
                } else {
                    step_text(stage)
                })
                .child(stop)
                .into_any_element();
        };
        let control = Button::new("rdp-control")
            .small()
            .ghost()
            .label(tr(if self.captured {
                "rdp.desktop.release"
            } else {
                "rdp.desktop.capture"
            }))
            .on_click(cx.listener(|this, _, window, cx| {
                if this.captured {
                    this.release(window, cx);
                    if this.screen.is_some() {
                        window.focus(&this.toolbar_focus, cx);
                    }
                } else {
                    this.capture(window, cx);
                }
            }));
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().text_sm().flex_1().min_w_0().truncate().child(
                        match &self.transfer {
                            Some(transfer) => transfer.label(),
                            None => format!("{} × {}", screen.width, screen.height),
                        },
                    ))
                    .on_key_down(cx.listener(Self::pan_key))
                    .child(self.display_menu(cx))
                    .child(self.fullscreen_button(window, cx))
                    .child(self.desktop_commands(cx))
                    .child(control)
                    .when(self.profile.is_some(), |row| {
                        row.child(
                            Button::new("rdp-external")
                                .small()
                                .ghost()
                                .label(tr("rdp.desktop.external"))
                                .on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(DesktopEvent::External)),
                                ),
                        )
                    })
                    .child(stop),
            )
            .child(self.remote_surface(screen, window, cx))
            .into_any_element()
    }
}

fn step_text(stage: Stage) -> String {
    tr(match stage {
        Stage::Transport => "rdp.desktop.transport",
        Stage::Negotiating => "rdp.desktop.negotiating",
        Stage::Verifying => "rdp.desktop.verifying",
        Stage::Authenticating => "rdp.desktop.authenticating",
        Stage::Activating => "rdp.desktop.activating",
        Stage::Connected => "rdp.desktop.waiting",
    })
}
fn error_text(error: Failure) -> String {
    tr(match error {
        Failure::InvalidTarget => "rdp.desktop.invalid",
        Failure::Credentials => "rdp.desktop.credentials",
        Failure::Changed => "rdp.desktop.changed",
        Failure::Tunnel => "rdp.desktop.tunnel_error",
        Failure::At(Stage::Transport) => "rdp.desktop.network_error",
        Failure::At(Stage::Negotiating) => "rdp.desktop.security_error",
        Failure::At(Stage::Verifying) => "rdp.desktop.certificate_error",
        Failure::At(Stage::Authenticating) => "rdp.desktop.auth_error",
        Failure::At(Stage::Activating) => "rdp.desktop.activation_error",
        Failure::At(Stage::Connected) | Failure::Stream => "rdp.desktop.stream_error",
        Failure::Timeout(stage) => {
            return string_args("rdp.desktop.timeout", &[("step", &step_text(stage))]);
        }
        Failure::Redirect => "rdp.desktop.redirect",
        Failure::UnsupportedInput | Failure::UnsupportedDisplay => "rdp.desktop.unsupported",
        Failure::InputOverflow => "rdp.desktop.input_error",
    })
}

//! The window or tab owns this entity. A connection never owns its view.
mod authentication;
mod clipboard;
mod fullscreen;
mod input;
mod opening;
mod pointer;
mod profile;
mod quality;
mod surface;
mod toolbar;
mod tunnel;

use crate::ui::i18n::{string as tr, string_args};
use crate::ui::{
    components::desktop::{self, Viewport},
    contracts::desktop::DesktopEvent,
};
use authentication::Prompt;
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
use std::{cell::Cell, rc::Rc};
use surface::Screen;
use tokio::runtime::Handle;
use zeroize::Zeroizing;

impl EventEmitter<DesktopEvent> for Desktop {}

pub struct Desktop {
    profile: Option<miaominal_services::embedded_rdp::DesktopTarget>,
    workspace: Option<tunnel::DesktopWorkspace>,
    tunnel: Option<String>,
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
    prompt: Option<Prompt>,
    opening: opening::Opening,
    screen: Option<Screen>,
    pointer: pointer::RemotePointer,
    metrics: Option<Rc<std::cell::RefCell<surface::Metrics>>>,
    viewport: Rc<Cell<Option<Viewport>>>,
    display: surface::DisplayMode,
    fullscreen: Option<fullscreen::Fullscreen>,
    pan: ScrollHandle,
    pan_focus: FocusHandle,
    clipboard: clipboard::Clipboard,
    transfer: Option<clipboard::Transfer>,
    captured: bool,
    last_pointer: Option<Point<Pixels>>,
    physical_modifiers: Modifiers,
    modifiers: Modifiers,
    capslock: Option<bool>,
    pressed_keys: std::collections::HashSet<u16>,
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
        let mut subscriptions = desktop::observe_capture(
            &focus,
            window,
            cx,
            Self::release,
            |this, window, cx| {
                this.hide_password(window, cx);
                this.release(window, cx);
            },
            |this, visible, _, _| {
                if let Some(session) = &this.session {
                    session.set_visible(visible && this.active);
                }
            },
        );
        subscriptions.extend([
            cx.observe_window_bounds(window, Self::sync_fullscreen),
            cx.on_release(|this, cx| {
                this.preparation.take();
                this.session.take();
                this.close_tunnel(cx);
                this.pointer.drop_app(cx);
                if let Some(mut screen) = this.screen.take() {
                    screen.drop_all_app(cx);
                }
            }),
        ]);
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
            workspace: None,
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
            prompt: None,
            opening: opening::Opening::new(false),
            screen: None,
            pointer: pointer::RemotePointer::default(),
            metrics: None,
            viewport: Default::default(),
            display: Default::default(),
            fullscreen: None,
            pan: ScrollHandle::new(),
            pan_focus: cx.focus_handle().tab_stop(true),
            clipboard: Default::default(),
            transfer: None,
            captured: false,
            last_pointer: None,
            physical_modifiers: Default::default(),
            modifiers: Default::default(),
            capslock: None,
            pressed_keys: Default::default(),
            buttons: 0,
            _subscriptions: subscriptions,
        }
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.status, Status::Active(_)) {
            return;
        }
        if self.profile.is_some() {
            if !self.active || !matches!(self.prompt, Some(Prompt::Password)) {
                return;
            }
            if self.user.read(cx).value().trim().is_empty() {
                window.focus(&self.user.focus_handle(cx), cx);
                return;
            }
            let password = Zeroizing::new(self.password.read(cx).text().to_string());
            if password.is_empty() {
                window.focus(&self.password.focus_handle(cx), cx);
                return;
            }
            self.password
                .update(cx, |state, cx| state.set_value("", window, cx));
            self.hide_password(window, cx);
            self.take_prompt(cx);
            self.prepare(Some(password), window, cx);
            return;
        }
        let port = self
            .port
            .read(cx)
            .value()
            .trim()
            .parse()
            .unwrap_or_default();
        let initial_size = self.initial_desktop_size(window);
        let initial_scale = surface::desktop_scale_percent(window);
        let result = RdpService::connect_direct_with_display(
            &self.runtime,
            &self.host.read(cx).value(),
            port,
            &self.user.read(cx).value(),
            Zeroizing::new(self.password.read(cx).text().to_string()),
            initial_size,
            Some(initial_scale),
        );
        match result {
            Ok((session, updates)) => {
                self.password
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.opening = opening::Opening::new(false);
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
        self.cancel_clipboard(cx);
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
                    .unwrap_or(Update::State(Status::Failed(Failure::Stream)));
                let keep = view
                    .update_in(cx, |this, window, cx| {
                        if this.generation != generation {
                            return false;
                        }
                        match update {
                            Update::State(Status::Disconnected) => {
                                // Local cancellation retires this generation before dropping the session.
                                this.end(Status::Failed(Failure::RemoteDisconnect), window, cx);
                                return false;
                            }
                            Update::State(status @ Status::Failed(_)) => {
                                this.end(status, window, cx);
                                return false;
                            }
                            Update::State(Status::Active(stage)) => {
                                this.status = Status::Active(stage);
                                cx.emit(DesktopEvent::Status(step_text(stage)));
                            }
                            Update::Certificate(prompt) => {
                                this.prompt = Some(Prompt::Certificate(prompt));
                                cx.emit(DesktopEvent::Status(tr("rdp.desktop.verify_certificate")));
                            }
                            Update::Pointer(update) => {
                                let changed = this.pointer.apply(update, window);
                                this.pointer.sync_host_cursor(this.captured, window);
                                if !changed {
                                    return true;
                                }
                            }
                            Update::Image(frame) => {
                                let previous = this.resolution();
                                let applied = if let Some(screen) = this.screen.as_mut() {
                                    screen.apply(frame, window)
                                } else if let Some(screen) = Screen::new(frame) {
                                    this.screen = Some(screen);
                                    true
                                } else {
                                    false
                                };
                                if !applied {
                                    this.end(
                                        Status::Failed(Failure::UnsupportedDisplay),
                                        window,
                                        cx,
                                    );
                                    return false;
                                }
                                if previous.is_none() {
                                    this.opening.finished = Some(std::time::Instant::now());
                                    if this.profile.is_some() {
                                        cx.emit(DesktopEvent::Connected);
                                        cx.emit(DesktopEvent::Status(tr("rdp.desktop.connected")));
                                    }
                                    this.opening.capture_on_reveal =
                                        this.focus.is_focused(window) && window.is_window_active();
                                } else if previous != this.resolution() {
                                    cx.emit(DesktopEvent::ChromeChanged);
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
        let prompt = self.take_prompt(cx);
        self.generation += 1;
        self.cancel_clipboard(cx);
        self.opening.finished = Some(std::time::Instant::now());
        self.opening.capture_on_reveal = false;
        if matches!(prompt, Some(Prompt::Password)) {
            self.hide_password(window, cx);
            self.password
                .update(cx, |field, cx| field.set_value("", window, cx));
        }
        self.preparation.take();
        self.session.take();
        self.exit_fullscreen(window, cx);
        self.close_tunnel(cx);
        self.pan = ScrollHandle::new();
        self.status = status;
        self.captured = false;
        self.last_pointer = None;
        self.buttons = 0;
        self.physical_modifiers = Modifiers::default();
        self.modifiers = Modifiers::default();
        self.capslock = None;
        self.pressed_keys.clear();
        self.viewport.set(None);
        self.pointer.clear_window(window);
        if let Some(mut screen) = self.screen.take() {
            screen.drop_all_window(window);
        }
        if self.active && self.profile.is_none() && self.focus.is_focused(window) {
            window.focus(&self.password.focus_handle(cx), cx);
        }
        if let Status::Failed(error) = status {
            if self.interrupted() {
                cx.emit(DesktopEvent::Status(tr("rdp.stopped")));
                if !self.active || !window.is_window_active() {
                    cx.emit(DesktopEvent::Interrupted(error_text(error)));
                }
            } else {
                cx.emit(DesktopEvent::Status(tr("session.status.error")));
            }
        }
        cx.notify();
    }

    fn interrupted(&self) -> bool {
        matches!(
            self.status,
            Status::Failed(
                Failure::SessionReplaced
                    | Failure::RemoteDisconnect
                    | Failure::Stream
                    | Failure::At(Stage::Connected)
            )
        )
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
        if self.profile.is_none() && !self.is_running() {
            return self.login(cx).into_any_element();
        }
        let opening = self.opening_layer(window, cx);
        if opening.is_none()
            && std::mem::take(&mut self.opening.capture_on_reveal)
            && self.focus.is_focused(window)
            && window.is_window_active()
        {
            if self.preferences().fullscreen {
                self.enter_fullscreen(window, cx);
            } else {
                self.capture(window, cx);
            }
        }
        let mut page = div().relative().size_full();
        if let Some(screen) = &self.screen {
            let desktop = v_flex()
                .size_full()
                .track_focus(&self.pan_focus)
                .on_key_down(cx.listener(Self::pan_key))
                .child(self.remote_surface(screen, window, cx));
            if self.workspace.is_some() && !self.is_immersive() {
                use crate::ui::components::shell_tokens::{ShellColors, ShellMetrics, space};
                page = page.bg(ShellColors::current().chrome).child(
                    div()
                        .absolute()
                        .inset_0()
                        .mx(space(ShellMetrics::WORKSPACE_MARGIN))
                        .rounded_t(space(ShellMetrics::WORKSPACE_RADIUS))
                        .overflow_hidden()
                        .child(desktop),
                );
            } else {
                page = page.child(desktop.when(!self.is_immersive(), |column| {
                    column.child(self.example_footer(screen, cx))
                }));
            }
            if self.is_immersive() {
                page = page.child(self.fullscreen_controls(screen, window, cx));
            }
        } else {
            page = page.track_focus(&self.focus).on_key_down(cx.listener(
                |this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        this.disconnect(window, cx);
                    }
                },
            ));
        }
        page = page.children(opening);
        // The standalone example has no workspace overlay manager.
        if self.workspace.is_none()
            && let Some(prompt) = self.prompt_overlay(cx.entity(), cx)
        {
            page = page.child(prompt.render(None, f32::from(window.bounds().size.height), cx));
        }
        page.into_any_element()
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
        Failure::CertificateChanged => "rdp.desktop.certificate_changed",
        Failure::Changed => "rdp.desktop.changed",
        Failure::Tunnel => "rdp.desktop.tunnel_error",
        Failure::At(Stage::Transport) => "rdp.desktop.network_error",
        Failure::At(Stage::Negotiating) => "rdp.desktop.security_error",
        Failure::At(Stage::Verifying) => "rdp.desktop.certificate_error",
        Failure::NlaStatus(code) => {
            let reason = tr(match code {
                0xC000_0064 => "rdp.desktop.auth_unknown_user",
                0xC000_006A => "rdp.desktop.auth_wrong_password",
                0xC000_006D => "rdp.desktop.auth_logon_failed",
                0xC000_0071 | 0xC000_0224 => "rdp.desktop.auth_change_password",
                0xC000_0072 => "rdp.desktop.auth_disabled",
                0xC000_0234 => "rdp.desktop.auth_locked",
                0xC000_015B | 0xC000_0155 | 0xC00A_0037 => "rdp.desktop.auth_denied",
                _ => "rdp.desktop.auth_rejected",
            });
            return format!("{reason} (NTSTATUS 0x{code:08X})");
        }
        Failure::NlaPackage(code) => {
            return format!("{} (SSPI 0x{code:08X})", tr("rdp.desktop.auth_package"));
        }
        Failure::NlaDenied => "rdp.desktop.auth_denied",
        Failure::NlaDisconnected => "rdp.desktop.auth_disconnected",
        Failure::At(Stage::Authenticating) => "rdp.desktop.auth_error",
        Failure::At(Stage::Activating) => "rdp.desktop.activation_error",
        Failure::SessionReplaced => "rdp.desktop.session_replaced",
        Failure::RemoteDisconnect => "rdp.desktop.remote_disconnect",
        Failure::At(Stage::Connected) | Failure::Stream => "rdp.desktop.stream_error",
        Failure::Timeout(stage) => {
            return string_args("rdp.desktop.timeout", &[("step", &step_text(stage))]);
        }
        Failure::Redirect => "rdp.desktop.redirect",
        Failure::DevicePermission => "rdp.desktop.permission_error",
        Failure::CameraUnavailable => "rdp.desktop.camera_error",
        Failure::UnsupportedInput | Failure::UnsupportedDisplay => "rdp.desktop.unsupported",
        Failure::InputOverflow => "rdp.desktop.input_error",
    })
}

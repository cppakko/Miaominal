//! The example and workspace share one receive loop. The service resolves
//! credentials and SSH routes. Only the workspace receives interactive prompts.
use super::*;
use miaominal_services::{
    VncService,
    embedded_vnc::{Connection, Events},
};

pub(super) enum Control {
    Direct(Session),
    Managed(Connection),
}

impl Control {
    pub(super) fn send(&mut self, input: RemoteInput) -> Result<(), Failure> {
        match self {
            Self::Direct(s) => s.send(input),
            Self::Managed(s) => s.send(input),
        }
    }
    pub(super) fn set_visible(&mut self, value: bool) -> Result<(), Failure> {
        match self {
            Self::Direct(s) => s.set_visible(value),
            Self::Managed(s) => s.set_visible(value),
        }
    }
    pub(super) fn set_view_only(&mut self, value: bool) -> Result<(), Failure> {
        match self {
            Self::Direct(s) => s.set_view_only(value),
            Self::Managed(s) => s.set_view_only(value),
        }
    }
    pub(super) fn set_resolution(&mut self, size: Option<(u16, u16)>) -> Result<(), Failure> {
        match self {
            Self::Direct(s) => s.set_resolution(size),
            Self::Managed(s) => s.set_resolution(size),
        }
    }
}

pub(super) enum Incoming {
    Direct(Updates),
    Managed(Events),
}

impl Incoming {
    async fn next(&mut self) -> Option<Event> {
        let updates = match self {
            Self::Direct(updates) => updates,
            Self::Managed(events) => return events.next().await,
        };
        Some(match updates.next().await? {
            Update::State(Status::Connecting) => Event::Stage(Stage::Connecting),
            Update::State(Status::Handshaking) => Event::Stage(Stage::Handshaking),
            Update::State(Status::Connected) => Event::Stage(Stage::Connected),
            Update::State(Status::Failed(e)) => Event::Failed(e.into()),
            Update::State(Status::Closed) => Event::Closed,
            Update::Image(frame) => Event::Image(frame),
            Update::Cursor(cursor) => Event::Cursor(cursor),
            Update::Clipboard(text) => Event::Clipboard(text),
        })
    }
}

pub(in crate::ui) fn connection_error(failure: ConnectionFailure) -> String {
    use ConnectionFailure::*;
    tr(match failure {
        Protocol(error) => return error_text(error),
        Changed => "vnc.changed",
        MissingRoute => "vnc.missing_route",
        Ssh => "vnc.ssh_failure",
        ForwardDenied => "vnc.forward_denied",
        Credentials => "vnc.credentials",
        Locked => "vnc.locked",
        RouteTimeout => "vnc.route_timeout",
        PromptTimeout => "vnc.prompt_timeout",
        Cancelled => "rdp.stopped",
    })
}

impl Desktop {
    pub(in crate::ui) fn current(&self, generation: u64) -> bool {
        self.generation == generation && self.profile.is_some()
    }

    pub(in crate::ui) fn accepts_source(
        &self,
        source: &DesktopSource,
        previous: &DesktopSource,
    ) -> bool {
        self.profile
            .as_ref()
            .is_some_and(|target| &target.source == previous)
            && (source == previous
                || (self.editing_shortcut
                    && source.profile_id == previous.profile_id
                    && source.shortcut.is_some()
                    && previous.shortcut.is_some()))
    }

    pub(in crate::ui) fn accepts_target(&self, target: &DesktopTarget) -> bool {
        self.profile.as_ref().is_some_and(|previous| {
            previous.same_destination(target)
                || (self.editing_shortcut && previous.same_shortcut_route(target))
        })
    }

    pub(in crate::ui) fn prepare(
        &mut self,
        target: DesktopTarget,
        editing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        let retry = self.profile.is_some() && !self.editing_shortcut;
        if self.profile.is_some() {
            self.end(Status::Closed, window, cx);
        } else {
            self.generation += 1;
        }
        let settings = miaominal_settings::current_settings();
        if !retry {
            self.display = if settings.vnc_actual_size {
                desktop::Scale::Actual
            } else {
                desktop::Scale::Fit
            };
        }
        // A manual reconnect never turns off a user's live read-only choice.
        self.view_only =
            target.options.view_only || settings.vnc_view_only || (retry && self.view_only);
        self.editing_shortcut = editing;
        if editing {
            self.host
                .update(cx, |s, cx| s.set_value(target.host.clone(), window, cx));
            self.port
                .update(cx, |s, cx| s.set_value(target.port.to_string(), window, cx));
            if self.active {
                window.focus(&self.host.focus_handle(cx), cx);
            }
        }
        self.profile = Some(target);
        self.status = if editing {
            Status::Closed
        } else {
            Status::Connecting
        };
        self.stage = Stage::Preparing;
        self.update_status(cx);
        cx.notify();
        self.generation
    }

    // A pending vault unlock has no protocol session yet. Invalidate its
    // generation so a late callback cannot resume a cancelled connection.
    pub(in crate::ui) fn cancel_unlock(&mut self, generation: u64, cx: &mut Context<Self>) {
        if self.current(generation) && !self.is_running() && self.status == Status::Connecting {
            self.generation += 1;
            self.status = Status::Closed;
            self.update_status(cx);
            cx.notify();
        }
    }

    pub(in crate::ui) fn start(
        &mut self,
        service: &VncService,
        source: &DesktopSource,
        generation: u64,
        ask_password: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.generation != generation || self.session.is_some() || self.editing_shortcut {
            return;
        }
        let Some(target) = self.profile.as_ref().filter(|p| p.source == *source) else {
            return;
        };
        let visible = self.active && window.visibility() != WindowVisibility::Hidden;
        match service.connect(target, visible, ask_password) {
            Ok((mut control, events)) => {
                if let Err(error) = control.set_view_only(self.view_only) {
                    self.fail(error.into(), window, cx);
                    return;
                }
                self.receive(
                    Control::Managed(control),
                    Incoming::Managed(events),
                    window,
                    cx,
                );
            }
            Err(error) => self.fail(error, window, cx),
        }
    }

    pub(super) fn request_connection(
        &self,
        destination: Option<(String, u16)>,
        ask_password: bool,
        cx: &mut Context<Self>,
    ) {
        cx.emit(DesktopEvent::ConnectVnc {
            generation: self.generation,
            destination,
            ask_password,
        });
    }

    pub(super) fn receive(
        &mut self,
        session: Control,
        mut events: Incoming,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.generation += 1;
        let generation = self.generation;
        self.session = Some(session);
        self.status = Status::Connecting;
        self.stage = Stage::Preparing;
        self.failure = None;
        self.update_status(cx);
        self.receive = Some(cx.spawn_in(window, async move |view, cx| {
            loop {
                let event = events
                    .next()
                    .await
                    .unwrap_or(Event::Failed(Failure::Disconnected.into()));
                let keep = view
                    .update_in(cx, |this, window, cx| {
                        if this.generation != generation {
                            return false;
                        }
                        this.handle_event(event, window, cx);
                        this.generation == generation
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn handle_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Closed => self.end(Status::Closed, window, cx),
            Event::Failed(error) => self.fail(error, window, cx),
            Event::Stage(stage) => {
                self.stage = stage;
                self.status = match stage {
                    Stage::Connected => {
                        self.metrics = surface::Metrics::configured();
                        // A shortcut borrows the SSH route without editing its host.
                        if self
                            .profile
                            .as_ref()
                            .is_some_and(|p| p.source.shortcut.is_none())
                        {
                            cx.emit(DesktopEvent::Connected);
                        }
                        Status::Connected
                    }
                    Stage::Handshaking => Status::Handshaking,
                    _ => Status::Connecting,
                };
                self.update_status(cx);
            }
            Event::Prompt(prompt) => self.ask(prompt, window, cx),
            Event::RequestExpired(id) => {
                if self.prompt.as_ref().and_then(Challenge::ssh_id) == Some(id) {
                    self.fail(ConnectionFailure::PromptTimeout, window, cx);
                }
            }
            Event::Image(frame) => {
                if !self.active || window.visibility() == WindowVisibility::Hidden {
                    return;
                }
                if !self.update_screen(frame, window, cx) {
                    self.fail(Failure::Display.into(), window, cx);
                }
            }
            Event::Cursor(cursor) => {
                if !self.active || window.visibility() == WindowVisibility::Hidden {
                    return;
                }
                self.pointer.set_bitmap(
                    cursor.width,
                    cursor.height,
                    cursor.hotspot_x,
                    cursor.hotspot_y,
                    cursor.bgra,
                    window,
                );
            }
            Event::Clipboard(text) => {
                self.remote_clipboard = Some(text);
            }
        }
        cx.notify();
    }

    pub(in crate::ui) fn fail(
        &mut self,
        error: ConnectionFailure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing_shortcut = false;
        self.finish(Status::Closed, Some(error), window, cx);
    }

    pub(in crate::ui) fn set_active(
        &mut self,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active == active {
            return;
        }
        if !active {
            self.exit_fullscreen(window, cx);
            self.release(window, cx);
            self.hide_password(window, cx);
        }
        self.active = active;
        self.visibility(window.visibility() != WindowVisibility::Hidden, window, cx);
        cx.notify();
    }

    pub(in crate::ui) fn disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end(Status::Closed, window, cx);
    }

    pub(in crate::ui) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active = false;
        self.end(Status::Closed, window, cx);
        self.profile.take();
    }

    pub(in crate::ui) fn is_running(&self) -> bool {
        self.session.is_some()
    }
    pub(in crate::ui) fn needs_attention(&self) -> bool {
        self.prompt.is_some() || self.editing_shortcut
    }
    pub(in crate::ui) fn can_reconnect(&self) -> bool {
        !self.is_running()
            && !self.needs_attention()
            && self.status != Status::Connecting
            && self.failure != Some(ConnectionFailure::Changed)
    }
    pub(in crate::ui) fn is_immersive(&self) -> bool {
        self.fullscreen.is_some()
    }
    pub(in crate::ui) fn is_opening(&self) -> bool {
        self.is_running() && self.screen.is_none() && self.prompt.is_none()
    }
    pub(in crate::ui) fn resolution(&self) -> Option<(u16, u16)> {
        self.screen.as_ref().map(|s| (s.width, s.height))
    }

    pub(in crate::ui) fn display_hint(&self) -> String {
        let mode = tr(match self.display {
            desktop::Scale::Fit => "rdp.desktop.fit_hint",
            desktop::Scale::Actual => "rdp.desktop.pan_hint",
            desktop::Scale::Dynamic => "rdp.desktop.dynamic_hint",
        });
        format!("{mode} · {}", self.input_hint())
    }

    pub(in crate::ui) fn input_hint(&self) -> String {
        tr(if self.view_only {
            "vnc.view_only"
        } else if self.captured {
            "vnc.release"
        } else {
            "vnc.control"
        })
    }

    pub(in crate::ui) fn failure_message(&self) -> Option<String> {
        self.failure.map(connection_error)
    }

    fn status_text(&self) -> String {
        if self.editing_shortcut {
            return tr("vnc.shortcut");
        }
        if self.failure.is_some() {
            return tr("session.status.error");
        }
        if let Some(prompt) = &self.prompt {
            return prompt.label();
        }
        if !self.is_running() && self.status != Status::Connecting {
            return tr("rdp.stopped");
        }
        tr(match self.stage {
            Stage::Preparing => "rdp.desktop.preparing",
            Stage::ConnectingSsh => "vnc.connecting_ssh",
            Stage::AuthenticatingSsh => "vnc.authenticating_ssh",
            Stage::OpeningChannel => "vnc.opening_channel",
            Stage::Connecting => "rdp.desktop.transport",
            Stage::Handshaking => "vnc.handshaking",
            Stage::Connected if self.screen.is_none() => "rdp.desktop.waiting",
            Stage::Connected => "rdp.desktop.connected",
        })
    }

    pub(super) fn update_status(&self, cx: &mut Context<Self>) {
        if self.profile.is_some() {
            cx.emit(DesktopEvent::Status(self.status_text()));
        }
    }

    pub(super) fn connection_state(
        &self,
        target: &DesktopTarget,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let endpoint = target.endpoint();
        let message = self.failure_message().unwrap_or_else(|| self.status_text());
        let generation = self.generation;
        let running = self.is_running();
        let cancel = Button::new("vnc-cancel")
            .label(tr(if running {
                "vnc.cancel"
            } else {
                "dialogs.common.close"
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.generation != generation || !this.active {
                    return;
                }
                if running {
                    this.disconnect(window, cx);
                } else {
                    cx.emit(DesktopEvent::Close);
                }
            }));
        let retry = |id, label, ask| {
            Button::new(id)
                .label(tr(label))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.active && this.generation == generation && this.can_reconnect() {
                        this.request_connection(None, ask, cx);
                    }
                }))
        };
        let actions = h_flex()
            .gap_2()
            .flex_wrap()
            .justify_center()
            .child(cancel)
            .when(self.can_reconnect(), |row| {
                row.when(target.has_stored_password, |row| {
                    row.child(retry("vnc-ask", "vnc.enter_password", true))
                })
                .child(retry("vnc-reconnect", "rdp.reconnect", false).primary())
            });
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .p_4()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(target.name.clone()),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("VNC · {endpoint}")),
            )
            .child(
                div()
                    .max_w(rems(34.))
                    .text_sm()
                    .when(self.failure.is_some(), |e| e.text_color(cx.theme().danger))
                    .child(message),
            )
            .child(actions)
            .into_any_element()
    }
}

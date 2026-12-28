use super::*;
use crate::ui::application;
use miaominal_core::profile::SessionProfile;

impl Desktop {
    pub(in crate::ui) fn is_running(&self) -> bool {
        matches!(self.status, Status::Active(_))
    }

    pub(in crate::ui) fn disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end(Status::Disconnected, window, cx);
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
        self.active = active;
        if let Some(session) = &self.session {
            session.set_visible(active && window.visibility() != WindowVisibility::Hidden);
        }
        if !active {
            self.release(window, cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active = false;
        self.end(Status::Disconnected, window, cx);
        self.profile.take();
    }

    pub(in crate::ui) fn open_profile(
        &mut self,
        mut profile: SessionProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use zeroize::Zeroize;
        let entered = (!profile.password.is_empty())
            .then(|| Zeroizing::new(std::mem::take(&mut profile.password)));
        profile.passphrase.zeroize();
        let ready = entered.is_some() || profile.has_stored_password;
        self.password
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.profile = Some(profile);
        if ready {
            self.prepare(entered, window, cx);
        } else {
            self.end(Status::Disconnected, window, cx);
            cx.emit(DesktopEvent::Status(tr("rdp.credentials_label")));
            if self.active {
                window.focus(&self.password.focus_handle(cx), cx);
            }
        }
    }

    pub(super) fn prepare(
        &mut self,
        entered: Option<Zeroizing<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.profile.clone() else {
            return;
        };
        self.end(Status::Disconnected, window, cx);
        let generation = self.generation;
        self.status = Status::Active(Stage::Transport);
        cx.emit(DesktopEvent::Status(tr("rdp.desktop.preparing")));
        if self.active {
            window.focus(&self.focus, cx);
        }
        let service = application::rdp_service(cx);
        let tunnel = match self.open_tunnel(&profile, &service, cx) {
            Ok(tunnel) => tunnel,
            Err(error) => {
                self.end(Status::Failed(error), window, cx);
                return;
            }
        };
        let timeout = cx
            .background_executor()
            .timer(std::time::Duration::from_secs(120));
        self.preparation = Some(cx.spawn_in(window, async move |owner, cx| {
            let pending = Box::pin(service.prepare_desktop(&profile, entered, tunnel));
            let prepared = match futures::future::select(pending, Box::pin(timeout)).await {
                futures::future::Either::Left((request, _)) => request,
                futures::future::Either::Right(_) => Err(Failure::Timeout(Stage::Transport)),
            };
            let _ = owner.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                match prepared.and_then(|request| service.start_desktop(request)) {
                    Ok((session, updates)) => this.attach(session, updates, window, cx),
                    Err(error) => this.end(Status::Failed(error), window, cx),
                }
            });
        }));
    }

    pub(super) fn first_image(&self, cx: &mut Context<Self>) {
        if let Some(profile) = &self.profile {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            application::application_state(cx).update(cx, |app, cx| {
                app.record_connection(profile.id.clone(), now, cx)
            });
            cx.emit(DesktopEvent::Status(tr("rdp.desktop.connected")));
        }
    }

    pub(super) fn profile_login(
        &self,
        profile: &SessionProfile,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = format!(
            "{} · {} · {}",
            profile.name,
            profile.rdp_username(),
            profile.host
        );
        v_flex()
            .items_center()
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .max_w(rems(32.))
                    .gap_3()
                    .my_auto()
                    .p_5()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(string_args("rdp.desktop.sign_in", &[("target", &target)])),
                    )
                    .child(tr("placeholders.host_editor.password"))
                    .child(Input::new(&self.password))
                    .when_some(
                        match self.status {
                            Status::Failed(error) => Some(error),
                            _ => None,
                        },
                        |panel, error| {
                            panel.child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().danger)
                                    .child(error_text(error)),
                            )
                        },
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("rdp.desktop.trust")),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("rdp-external")
                                    .ghost()
                                    .label(tr("rdp.desktop.external"))
                                    .on_click(
                                        cx.listener(|_, _, _, cx| cx.emit(DesktopEvent::External)),
                                    ),
                            )
                            .child(
                                Button::new("rdp-reconnect")
                                    .primary()
                                    .label(tr(if profile.has_stored_password {
                                        "rdp.reconnect"
                                    } else {
                                        "rdp.connect"
                                    }))
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.connect(window, cx)),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}

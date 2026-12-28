use super::*;
use crate::ui::{RdpDesktop, application::application_state, i18n};
use miaominal_services::RdpLaunchOptions;

impl AppView {
    /// The status center operates on the same view as the tab. Look up the stable ID
    /// again when an action fires because the user may have reordered or closed it.
    pub(super) fn desktop_activity(&self, owner: &Entity<Self>, cx: &App) -> Option<AnyElement> {
        use gpui_kit::component::scroll::ScrollableElement as _;
        if self.shell.desktops.is_empty() {
            return None;
        }
        let mut rows = v_flex().gap_2().w_full();
        for tab in self.workspace.tabs.iter() {
            let id = tab.id;
            let Some(record) = self.shell.desktops.get(&id) else {
                continue;
            };
            let activate = owner.downgrade();
            let toggle = owner.downgrade();
            let running = record.desktop.read(cx).is_running();
            let name = tab.title.clone();
            rows = rows.child(
                h_flex()
                    .gap_2()
                    .w_full()
                    .child(
                        v_flex()
                            .min_w_0()
                            .flex_1()
                            .child(div().truncate().child(name))
                            .child(div().text_sm().truncate().child(tab.status.clone())),
                    )
                    .child(
                        Button::new(("rdp-show", id.raw()))
                            .ghost()
                            .compact()
                            .label(i18n::string("rdp.desktop.show"))
                            .on_click(move |_, window, cx| {
                                let _ = activate.update(cx, |this, cx| {
                                    if let Some(index) = this.workspace.tabs.index_of(id) {
                                        this.controllers.session.update(cx, |session, cx| {
                                            session.set_rdp_panel_open(false, cx)
                                        });
                                        this.activate_tab(index, window, cx);
                                    }
                                });
                            }),
                    )
                    .child(
                        Button::new(("rdp-toggle", id.raw()))
                            .ghost()
                            .compact()
                            .label(i18n::string(if running {
                                "rdp.disconnect"
                            } else {
                                "rdp.reconnect"
                            }))
                            .on_click(move |_, window, cx| {
                                let _ = toggle.update(cx, |this, cx| {
                                    let Some(tab) = this.shell.desktops.get(&id) else {
                                        return;
                                    };
                                    if running != tab.desktop.read(cx).is_running() {
                                        return;
                                    }
                                    if running {
                                        tab.desktop.update(cx, |desktop, cx| {
                                            desktop.disconnect(window, cx)
                                        });
                                    } else {
                                        let profile_id = tab.profile_id.clone();
                                        this.reconnect_rdp_tab(id, profile_id, window, cx);
                                    }
                                });
                            }),
                    ),
            );
        }
        Some(
            div()
                .id("rdp-tab-activity")
                .w_full()
                .max_h(gpui_kit::rems(10.))
                .overflow_y_scrollbar()
                .child(rows)
                .into_any_element(),
        )
    }

    /// Resolve by ID again after unlock and reopen. Never reuse a closed view's credentials.
    pub(super) fn open_embedded_profile(
        &mut self,
        profile_id: String,
        tab_id: Option<TabId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = application_state(cx)
            .read(cx)
            .catalog_query()
            .profile(&profile_id)
            .filter(SessionProfile::is_rdp)
        else {
            self.shell.status_message = i18n::string("trusted.messages.profile_not_found");
            cx.notify();
            return;
        };
        if let Some(route) = profile.rdp.as_ref()
            && route.connection_mode == miaominal_services::RdpConnectionMode::SshTunnel
            && !route.ssh_profile_id.as_ref().is_some_and(|id| {
                application_state(cx)
                    .read(cx)
                    .catalog_query()
                    .profile(id)
                    .is_some_and(|p| p.is_ssh())
            })
        {
            self.shell.status_message = i18n::string("rdp.ssh_entry_unavailable");
            super::session::push_session_notification(
                SessionNotificationTone::Error,
                i18n::string("rdp.failed_title"),
                self.shell.status_message.clone(),
                format!("rdp-route-{profile_id}"),
                window,
                cx,
            );
            cx.notify();
            return;
        }
        if self
            .controllers
            .session
            .read(cx)
            .rdp_profile_requires_unlock(&profile_id)
        {
            self.prompt_local_vault_unlock_for_action(
                DeferredAppCommand::Session(SessionDeferredCommand::EmbeddedRdp {
                    profile_id,
                    tab_id,
                }),
                window,
                cx,
            );
            return;
        }
        let desktop = if let Some(tab_id) = tab_id {
            let Some(tab) = self
                .shell
                .desktops
                .get(&tab_id)
                .filter(|tab| tab.profile_id == profile_id)
            else {
                return;
            };
            tab.desktop.clone()
        } else {
            let runtime = self.controllers.settings.read(cx).runtime();
            let desktop = cx.new(|cx| RdpDesktop::new(runtime, window, cx));
            self.insert_rdp_tab(
                profile_id,
                profile.connection_label(),
                desktop.clone(),
                window,
                cx,
            );
            desktop
        };
        let session = self.controllers.session.downgrade();
        let prompt_id = self.workspace.allocate_tab_id();
        desktop.update(cx, |desktop, cx| {
            desktop.set_prompt_owner(session, prompt_id);
            desktop.open_profile(profile, window, cx)
        });
    }

    pub(super) fn reopen_rdp_profile(
        &mut self,
        profile_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_embedded_profile(profile_id, None, window, cx);
    }

    pub(super) fn reconnect_rdp_tab(
        &mut self,
        tab_id: TabId,
        profile_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_embedded_profile(profile_id, Some(tab_id), window, cx);
    }

    pub(super) fn external_rdp_profile(
        &mut self,
        profile_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = application_state(cx)
            .read(cx)
            .catalog_query()
            .profile(&profile_id)
            .filter(SessionProfile::is_rdp)
        else {
            self.shell.status_message = i18n::string("trusted.messages.profile_not_found");
            cx.notify();
            return;
        };
        let mode = profile
            .rdp
            .as_ref()
            .map(|rdp| rdp.connection_mode)
            .unwrap_or_default();
        let options = RdpLaunchOptions::new(
            mode,
            miaominal_settings::current_settings().rdp_client.clone(),
        )
        .with_profile_kind(profile.kind)
        .with_port(profile.port)
        .explicit_external();
        self.start_rdp_connection(profile_id, options, window, cx);
    }
}

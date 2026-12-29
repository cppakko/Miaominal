use super::*;
use crate::ui::{RdpDesktop, application::application_state, i18n};
use miaominal_services::{RdpConnectionMode, RdpLaunchOptions, embedded_rdp::DesktopSource};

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
            let retry = owner.downgrade();
            let view = record.desktop.read(cx);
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
                    .when(!view.is_running() && !view.needs_attention(), |row| {
                        row.child(
                            Button::new(("rdp-reconnect", id.raw()))
                                .ghost()
                                .compact()
                                .label(i18n::string("rdp.reconnect"))
                                .on_click(move |_, window, cx| {
                                    let _ = retry.update(cx, |this, cx| {
                                        let Some(tab) = this.shell.desktops.get(&id) else {
                                            return;
                                        };
                                        let view = tab.desktop.read(cx);
                                        if !view.is_running() && !view.needs_attention() {
                                            this.open_embedded_profile(
                                                tab.source.clone(),
                                                Some(id),
                                                window,
                                                cx,
                                            );
                                        }
                                    });
                                }),
                        )
                    }),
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
        source: DesktopSource,
        tab_id: Option<TabId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((mut profile, target)) = application_state(cx)
            .read(cx)
            .catalog_query()
            .profile(&source.profile_id)
            .and_then(|profile| source.resolve(&profile).map(|target| (profile, target)))
        else {
            self.shell.status_message = i18n::string("trusted.messages.profile_not_found");
            cx.notify();
            return;
        };
        use zeroize::{Zeroize, Zeroizing};
        let entered = (profile.is_rdp() && !profile.password.is_empty())
            .then(|| Zeroizing::new(std::mem::take(&mut profile.password)));
        profile.password.zeroize();
        profile.passphrase.zeroize();
        let profile_id = &source.profile_id;
        if source.shortcut.is_none()
            && target.mode == RdpConnectionMode::SshTunnel
            && !target.ssh_profile_id.as_ref().is_some_and(|id| {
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
            .rdp_profile_requires_unlock(&source)
        {
            self.prompt_local_vault_unlock_for_action(
                DeferredAppCommand::Session(SessionDeferredCommand::EmbeddedRdp { source, tab_id }),
                window,
                cx,
            );
            return;
        }
        let (id, desktop) = if let Some(tab_id) = tab_id {
            let Some(tab) = self
                .shell
                .desktops
                .get(&tab_id)
                .filter(|tab| tab.source == source)
            else {
                return;
            };
            (tab_id, tab.desktop.clone())
        } else {
            let runtime = self.controllers.settings.read(cx).runtime();
            let desktop = cx.new(|cx| RdpDesktop::new(runtime, window, cx));
            let id = self.insert_rdp_tab(
                source.clone(),
                target.name.clone(),
                desktop.clone(),
                window,
                cx,
            );
            (id, desktop)
        };
        let track = self.controllers.session.downgrade();
        let release = track.clone();
        let prompt_id = self.workspace.allocate_tab_id();
        let service = crate::ui::application::rdp_service(cx);
        desktop.update(cx, |desktop, cx| {
            desktop.bind_workspace(
                id,
                service,
                move |snapshot, cx| {
                    track
                        .update(cx, |session, cx| {
                            session.track_desktop_tunnel(prompt_id, snapshot, cx)
                        })
                        .unwrap_or(false)
                },
                move |id, cx| {
                    let _ = release.update(cx, |session, cx| session.forget_desktop_tunnel(id, cx));
                },
                cx,
            );
            desktop.open_profile(target, entered, window, cx)
        });
    }

    pub(super) fn external_rdp_profile(
        &mut self,
        source: DesktopSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((kind, target)) = application_state(cx)
            .read(cx)
            .catalog_query()
            .profile(&source.profile_id)
            .and_then(|profile| {
                source
                    .resolve(&profile)
                    .map(|target| (profile.kind, target))
            })
        else {
            self.shell.status_message = i18n::string("trusted.messages.profile_not_found");
            cx.notify();
            return;
        };
        let options = RdpLaunchOptions::new(
            target.mode,
            miaominal_settings::current_settings().rdp_client.clone(),
        )
        .with_profile_kind(kind)
        .with_port(target.port)
        .explicit_external();
        self.start_rdp_connection(source.profile_id, options, window, cx);
    }
}

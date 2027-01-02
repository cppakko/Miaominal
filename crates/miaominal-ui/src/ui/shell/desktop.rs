#[cfg(feature = "embedded-rdp")]
use super::desktop_tabs::DesktopView;
use super::*;
#[cfg(feature = "embedded-rdp")]
use crate::ui::contracts::workspace::DesktopSource;
use crate::ui::i18n;
#[cfg(feature = "embedded-rdp")]
use crate::ui::{RdpDesktop, application::application_state};
#[cfg(feature = "embedded-rdp")]
use miaominal_services::{
    RdpConnectionMode, RdpLaunchOptions, embedded_rdp::DesktopSource as RdpSource,
};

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
            let view = &record.desktop;
            let disconnect = owner.downgrade();
            let name = tab.title.clone();
            let failure = view.failure_message(cx);
            let failed = failure.is_some();
            let detail = failure.unwrap_or_else(|| tab.status.clone());
            let roles = miaominal_settings::current_theme().material.roles;
            rows = rows.child(
                h_flex()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .rounded(crate::ui::components::shell_tokens::space(17.))
                    .bg(rgb(roles.surface_container_high))
                    .w_full()
                    .child(crate::ui::components::notifications::desktop_summary(
                        name,
                        detail,
                        failed,
                        view.is_running(cx),
                    ))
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
                    .when(view.is_running(cx), |row| {
                        row.child(
                            Button::new(("desktop-disconnect", id.raw()))
                                .ghost()
                                .compact()
                                .label(i18n::string("rdp.disconnect"))
                                .on_click(move |_, window, cx| {
                                    let _ = disconnect.update(cx, |this, cx| {
                                        if let Some(tab) = this.shell.desktops.get(&id)
                                            && tab.desktop.is_running(cx)
                                        {
                                            tab.desktop.disconnect(window, cx);
                                        }
                                    });
                                }),
                        )
                    })
                    .when(view.can_reconnect(cx), |row| {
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
                                        let view = &tab.desktop;
                                        if view.can_reconnect(cx) {
                                            this.open_desktop_source(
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
    #[cfg(feature = "embedded-rdp")]
    pub(super) fn open_embedded_profile(
        &mut self,
        source: RdpSource,
        reuse: Option<miaominal_services::embedded_rdp::SshPasswordReuse>,
        tab_id: Option<TabId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((mut profile, target)) = application_state(cx)
            .read(cx)
            .catalog_query()
            .profile(&source.profile_id)
            .and_then(|profile| {
                source
                    .resolve_for_launch(&profile, reuse.as_ref())
                    .map(|target| (profile, target))
            })
        else {
            self.shell.status_message = i18n::string(if reuse.is_some() {
                "rdp.desktop.changed"
            } else {
                "trusted.messages.profile_not_found"
            });
            cx.notify();
            return;
        };
        use zeroize::{Zeroize, Zeroizing};
        let entered = ((profile.is_rdp() || reuse.is_some()) && !profile.password.is_empty())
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
            .rdp_profile_requires_unlock(&target)
        {
            self.prompt_local_vault_unlock_for_action(
                DeferredAppCommand::Session(SessionDeferredCommand::EmbeddedRdp {
                    source,
                    reuse,
                    tab_id,
                }),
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
                .filter(|tab| tab.source == DesktopSource::Rdp(source.clone()))
            else {
                return;
            };
            match &tab.desktop {
                DesktopView::Rdp(view) => (tab_id, view.clone()),
                #[cfg(feature = "embedded-vnc")]
                DesktopView::Vnc(_) => return,
            }
        } else {
            let runtime = self.controllers.settings.read(cx).runtime();
            let desktop = cx.new(|cx| RdpDesktop::new(runtime, window, cx));
            let id = self.insert_desktop_tab(
                DesktopSource::Rdp(source.clone()),
                target.name.clone(),
                DesktopView::Rdp(desktop.clone()),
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

    #[cfg(feature = "embedded-rdp")]
    pub(super) fn external_rdp_profile(
        &mut self,
        source: RdpSource,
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

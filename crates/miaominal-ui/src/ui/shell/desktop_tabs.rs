//! Each embedded desktop belongs to one window and one top-level tab.
use super::*;
use crate::ui::{RdpDesktop, features::rdp::DesktopEvent, i18n};
use gpui_kit::{Keystroke, component::WindowExt as _};
use miaominal_services::embedded_rdp::DesktopSource;

pub(super) struct DesktopTab {
    pub(super) desktop: Entity<RdpDesktop>,
    pub(super) source: DesktopSource,
    events: Subscription,
}

impl AppView {
    pub(super) fn insert_rdp_tab(
        &mut self,
        source: DesktopSource,
        title: String,
        desktop: Entity<RdpDesktop>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabId {
        let id = self.workspace.allocate_tab_id();
        let title = self.unique_topbar_tab_title(&title, None);
        let events = cx.subscribe_in(
            &desktop,
            window,
            move |this, source, event: &DesktopEvent, window, cx| {
                let Some(tab) = this.shell.desktops.get(&id) else {
                    return;
                };
                if tab.desktop.entity_id() != source.entity_id() {
                    return;
                }
                match event {
                    DesktopEvent::Status(status) => {
                        if let Some(mut tab) = this.workspace.tabs.get_mut(id)
                            && &tab.status != status
                        {
                            tab.status.clone_from(status);
                        }
                        if this.active_rdp_tab_id() == Some(id) {
                            this.sync_window_overlays(window, cx);
                        }
                        cx.notify();
                    }
                    DesktopEvent::OverlayDismissed(snapshot) => {
                        this.start_dialog_exit(snapshot.clone(), cx);
                    }
                    DesktopEvent::ChromeChanged => {
                        if this.active_rdp_tab_id() == Some(id) {
                            cx.notify();
                        }
                    }
                    DesktopEvent::Close => {
                        if let Some(index) = this.workspace.tabs.index_of(id) {
                            this.close_tab(index, window, cx);
                        }
                    }
                    DesktopEvent::Interrupted(message) => {
                        if let Some(tab) = this.workspace.tabs.get(id) {
                            super::session::push_session_notification(
                                SessionNotificationTone::Error,
                                format!("{} · {}", tab.title, i18n::string("rdp.stopped")),
                                message.clone(),
                                format!("rdp-interrupted-{id}"),
                                window,
                                cx,
                            );
                        }
                    }
                    DesktopEvent::Feedback(message) => {
                        this.shell.status_message.clone_from(message);
                        cx.notify();
                    }
                    DesktopEvent::Connected => {
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs();
                        crate::ui::application::application_state(cx).update(cx, |app, cx| {
                            app.record_connection(tab.source.profile_id.clone(), now, cx)
                        });
                    }
                    DesktopEvent::Reconnect => {
                        this.open_embedded_profile(tab.source.clone(), Some(id), window, cx);
                    }
                    DesktopEvent::External => {
                        this.external_rdp_profile(tab.source.clone(), window, cx);
                    }
                }
            },
        );
        self.shell.topbar_tab_focus.insert(id, cx.focus_handle());
        self.shell.desktops.insert(
            id,
            DesktopTab {
                desktop,
                source,
                events,
            },
        );
        self.workspace.tabs.push(TabState::new(
            id,
            title,
            i18n::string("rdp.desktop.preparing"),
            TabKindTag::Rdp,
            TabPlacement::TopLevel,
        ));
        self.activate_tab(self.workspace.tabs.len() - 1, window, cx);
        id
    }

    pub(super) fn active_rdp_tab_id(&self) -> Option<TabId> {
        self.workspace
            .active_topbar_tab
            .filter(|id| self.shell.desktops.contains_key(id))
    }

    pub(super) fn sync_rdp_desktop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self
            .active_rdp_tab_id()
            .filter(|_| !self.controllers.settings.read(cx).show_onboarding());
        let blocked = next.is_some() && self.rdp_input_blocked(window, cx);
        if next != self.shell.visible_desktop {
            if let Some(previous) = self.shell.visible_desktop
                && let Some(tab) = self.shell.desktops.get(&previous)
            {
                tab.desktop
                    .update(cx, |desktop, cx| desktop.set_active(false, window, cx));
            }
            self.shell.visible_desktop = next;
            if let Some(id) = next {
                // Switching back must not recapture input or keep a hidden
                // terminal's focus. The desktop handles explicit capture.
                if !blocked && let Some(focus) = self.shell.topbar_tab_focus.get(&id) {
                    window.focus(focus, cx);
                }
                self.shell.desktops[&id].desktop.update(cx, |desktop, cx| {
                    desktop.set_active(true, window, cx);
                });
            }
        }
        if blocked {
            self.release_rdp_input(window, cx);
        }
    }

    fn rdp_input_blocked(&self, window: &mut Window, cx: &mut App) -> bool {
        !window.is_window_active()
            || window.has_active_prompt()
            || self.shell.overlay_state.top().is_some()
            || self.workspace.renaming_tab.is_some()
            || self.controllers.session.read(cx).rdp_panel_open()
            || window.has_active_dialog(cx)
            || window.has_active_sheet(cx)
    }

    pub(super) fn release_rdp_input(&self, window: &mut Window, cx: &mut App) {
        if let Some(id) = self.shell.visible_desktop
            && let Some(tab) = self.shell.desktops.get(&id)
        {
            tab.desktop
                .update(cx, |desktop, cx| desktop.release(window, cx));
        }
    }

    pub(super) fn intercept_rdp_key(
        &self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(id) = self.active_rdp_tab_id() else {
            return false;
        };
        if self.shell.visible_desktop != Some(id) || self.rdp_input_blocked(window, cx) {
            self.release_rdp_input(window, cx);
            return false;
        }
        self.shell.desktops[&id]
            .desktop
            .update(cx, |desktop, cx| desktop.intercept(key, window, cx))
    }

    pub(super) fn close_rdp_tab(&mut self, id: TabId, window: &mut Window, cx: &mut App) -> bool {
        let Some(tab) = self.shell.desktops.remove(&id) else {
            return false;
        };
        if self.shell.visible_desktop == Some(id) {
            self.shell.visible_desktop = None;
        }
        drop(tab.events);
        tab.desktop.update(cx, |desktop, cx| {
            desktop.release(window, cx);
            desktop.close(window, cx);
        });
        true
    }
}

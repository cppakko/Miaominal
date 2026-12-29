//! Each embedded desktop belongs to one window and one top-level tab.
use super::*;
use crate::ui::{
    contracts::{overlay::OverlaySnapshot, workspace::DesktopSource},
    features::desktop::DesktopEvent,
    i18n,
};
use gpui_kit::{Keystroke, component::WindowExt as _};

#[derive(Clone)]
pub(super) enum DesktopView {
    #[cfg(feature = "embedded-rdp")]
    Rdp(Entity<crate::ui::RdpDesktop>),
    #[cfg(feature = "embedded-vnc")]
    Vnc(Entity<crate::ui::VncDesktop>),
}

// Keep GPUI's typed entity and Context at each call site, even in a build
// with only one of the two viewers.
macro_rules! with_view {
    ($desktop:expr, $view:ident => $body:expr) => {
        match $desktop {
            #[cfg(feature = "embedded-rdp")]
            DesktopView::Rdp($view) => $body,
            #[cfg(feature = "embedded-vnc")]
            DesktopView::Vnc($view) => $body,
        }
    };
}

impl DesktopView {
    pub(super) fn element(&self) -> AnyElement {
        with_view!(self, view => view.clone().into_any_element())
    }
    pub(super) fn resolution(&self, cx: &App) -> Option<(u16, u16)> {
        with_view!(self, view => view.read(cx).resolution())
    }
    pub(super) fn is_running(&self, cx: &App) -> bool {
        with_view!(self, view => view.read(cx).is_running())
    }
    pub(super) fn is_opening(&self, cx: &App) -> bool {
        with_view!(self, view => view.read(cx).is_opening())
    }
    pub(super) fn is_immersive(&self, cx: &App) -> bool {
        with_view!(self, view => view.read(cx).is_immersive())
    }
    pub(super) fn needs_attention(&self, cx: &App) -> bool {
        with_view!(self, view => view.read(cx).needs_attention())
    }
    pub(super) fn can_reconnect(&self, cx: &App) -> bool {
        match self {
            #[cfg(feature = "embedded-vnc")]
            Self::Vnc(view) => view.read(cx).can_reconnect(),
            #[cfg(feature = "embedded-rdp")]
            Self::Rdp(_) => !self.is_running(cx) && !self.needs_attention(cx),
        }
    }
    pub(super) fn failure_message(&self, cx: &App) -> Option<String> {
        match self {
            #[cfg(feature = "embedded-vnc")]
            Self::Vnc(view) => view.read(cx).failure_message(),
            #[cfg(feature = "embedded-rdp")]
            Self::Rdp(view) => {
                let _ = (view, cx);
                None
            }
        }
    }
    pub(super) fn display_hint(&self, cx: &App) -> String {
        with_view!(self, view => view.read(cx).display_hint())
    }
    pub(super) fn footer_tools(&self, cx: &App) -> AnyElement {
        with_view!(self, view => view.read(cx).footer_tools(view, cx))
    }
    pub(super) fn prompt_overlay(&self, cx: &App) -> Option<OverlaySnapshot> {
        with_view!(self, view => view.read(cx).prompt_overlay(view.clone(), cx))
    }
    pub(super) fn display_menu(
        &self,
        menu: PopupMenu,
        _window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        match self {
            #[cfg(feature = "embedded-rdp")]
            Self::Rdp(view) => crate::ui::RdpDesktop::display_menu(view, menu, _window, cx),
            #[cfg(feature = "embedded-vnc")]
            Self::Vnc(view) => crate::ui::VncDesktop::display_menu(view, menu, cx),
        }
    }
    fn set_active(&self, active: bool, window: &mut Window, cx: &mut App) {
        with_view!(self, view => view.update(cx, |desktop, cx| desktop.set_active(active, window, cx)));
    }
    pub(super) fn disconnect(&self, window: &mut Window, cx: &mut App) {
        with_view!(self, view => view.update(cx, |desktop, cx| desktop.disconnect(window, cx)));
    }
}

pub(super) struct DesktopTab {
    pub(super) desktop: DesktopView,
    pub(super) source: DesktopSource,
    events: Subscription,
}

impl AppView {
    pub(super) fn insert_desktop_tab(
        &mut self,
        source: DesktopSource,
        title: String,
        desktop: DesktopView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabId {
        let id = self.workspace.allocate_tab_id();
        let title = self.unique_topbar_tab_title(&title, None);
        let events = with_view!(&desktop, view => cx.subscribe_in(
            view,
            window,
            move |this, sender, event: &DesktopEvent, window, cx| {
                if let Some(tab) = this.shell.desktops.get(&id)
                    && with_view!(&tab.desktop, view => view.entity_id()) == sender.entity_id()
                {
                    this.handle_desktop_event(id, event, window, cx);
                }
            },
        ));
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
            TabKindTag::Desktop,
            TabPlacement::TopLevel,
        ));
        self.activate_tab(self.workspace.tabs.len() - 1, window, cx);
        id
    }

    fn handle_desktop_event(
        &mut self,
        id: TabId,
        event: &DesktopEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = &self.shell.desktops[&id];
        match event {
            DesktopEvent::Status(status) => {
                if let Some(mut tab) = self.workspace.tabs.get_mut(id)
                    && &tab.status != status
                {
                    tab.status.clone_from(status);
                }
                if self.active_desktop_tab_id() == Some(id) {
                    self.sync_window_overlays(window, cx);
                }
                cx.notify();
            }
            #[cfg(feature = "embedded-rdp")]
            DesktopEvent::OverlayDismissed(snapshot) => {
                self.start_dialog_exit(snapshot.clone(), cx);
            }
            DesktopEvent::ChromeChanged => {
                if self.active_desktop_tab_id() == Some(id) {
                    cx.notify();
                }
            }
            DesktopEvent::Close => {
                if let Some(index) = self.workspace.tabs.index_of(id) {
                    self.close_tab(index, window, cx);
                }
            }
            DesktopEvent::Interrupted(message) => {
                if let Some(tab) = self.workspace.tabs.get(id) {
                    super::session::push_session_notification(
                        SessionNotificationTone::Error,
                        format!("{} · {}", tab.title, i18n::string("rdp.stopped")),
                        message.clone(),
                        format!("desktop-interrupted-{id}"),
                        window,
                        cx,
                    );
                }
            }
            #[cfg(feature = "embedded-rdp")]
            DesktopEvent::Feedback(message) => {
                self.shell.status_message.clone_from(message);
                cx.notify();
            }
            DesktopEvent::Connected => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                crate::ui::application::application_state(cx).update(cx, |app, cx| {
                    app.record_connection(tab.source.profile_id().to_owned(), now, cx)
                });
            }
            #[cfg(feature = "embedded-rdp")]
            DesktopEvent::Reconnect => {
                self.open_desktop_source(tab.source.clone(), Some(id), window, cx);
            }
            #[cfg(feature = "embedded-rdp")]
            DesktopEvent::External => match &tab.source {
                DesktopSource::Rdp(source) => self.external_rdp_profile(source.clone(), window, cx),
                #[cfg(feature = "embedded-vnc")]
                DesktopSource::Vnc(_) => {}
            },
            #[cfg(feature = "embedded-vnc")]
            DesktopEvent::ConnectVnc {
                generation,
                destination,
                ask_password,
            } => {
                self.retry_vnc(
                    id,
                    *generation,
                    destination.clone(),
                    *ask_password,
                    window,
                    cx,
                );
            }
        }
    }

    pub(super) fn open_desktop_source(
        &mut self,
        source: DesktopSource,
        tab_id: Option<TabId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match source {
            #[cfg(feature = "embedded-rdp")]
            DesktopSource::Rdp(source) => self.open_embedded_profile(source, tab_id, window, cx),
            #[cfg(feature = "embedded-vnc")]
            DesktopSource::Vnc(source) => {
                self.open_vnc_profile(source, tab_id, VncOpen::Connect, window, cx)
            }
        }
    }

    pub(super) fn active_desktop_tab_id(&self) -> Option<TabId> {
        self.workspace
            .active_topbar_tab
            .filter(|id| self.shell.desktops.contains_key(id))
    }

    pub(super) fn sync_desktop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self
            .active_desktop_tab_id()
            .filter(|_| !self.controllers.settings.read(cx).show_onboarding());
        let blocked = next.is_some() && self.desktop_input_blocked(window, cx);
        if next != self.shell.visible_desktop {
            if let Some(previous) = self.shell.visible_desktop
                && let Some(tab) = self.shell.desktops.get(&previous)
            {
                tab.desktop.set_active(false, window, cx);
            }
            self.shell.visible_desktop = next;
            if let Some(id) = next {
                // Switching back must not recapture input or keep a hidden
                // terminal's focus. The desktop handles explicit capture.
                if !blocked && let Some(focus) = self.shell.topbar_tab_focus.get(&id) {
                    window.focus(focus, cx);
                }
                self.shell.desktops[&id]
                    .desktop
                    .set_active(true, window, cx);
            }
        }
        if blocked {
            self.release_desktop_input(window, cx);
        }
    }

    fn desktop_input_blocked(&self, window: &mut Window, cx: &mut App) -> bool {
        !window.is_window_active()
            || window.has_active_prompt()
            || self.shell.overlay_state.top().is_some()
            || self.workspace.renaming_tab.is_some()
            || self.controllers.session.read(cx).rdp_panel_open()
            || window.has_active_dialog(cx)
            || window.has_active_sheet(cx)
    }

    pub(super) fn release_desktop_input(&self, window: &mut Window, cx: &mut App) {
        if let Some(id) = self.shell.visible_desktop
            && let Some(tab) = self.shell.desktops.get(&id)
        {
            with_view!(&tab.desktop, view => view.update(cx, |desktop, cx| desktop.release(window, cx)));
        }
    }

    pub(super) fn intercept_desktop_key(
        &self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(id) = self.active_desktop_tab_id() else {
            return false;
        };
        if self.shell.visible_desktop != Some(id) || self.desktop_input_blocked(window, cx) {
            self.release_desktop_input(window, cx);
            return false;
        }
        with_view!(&self.shell.desktops[&id].desktop, view => view.update(cx, |desktop, cx| desktop.intercept(key, window, cx)))
    }

    pub(super) fn close_desktop_tab(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(tab) = self.shell.desktops.remove(&id) else {
            return false;
        };
        if self.shell.visible_desktop == Some(id) {
            self.shell.visible_desktop = None;
        }
        #[cfg(feature = "embedded-vnc")]
        if matches!(
            self.shell.deferred_app_command,
            Some(DeferredAppCommand::Session(SessionDeferredCommand::EmbeddedVnc { tab_id, .. }))
                if tab_id == id
        ) {
            self.shell.deferred_app_command = None;
        }
        drop(tab.events);
        with_view!(tab.desktop, view => view.update(cx, |desktop, cx| {
            desktop.release(window, cx);
            desktop.close(window, cx);
        }));
        true
    }
}

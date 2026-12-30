//! A deferred unlock retains only the tab and its generation. The tab keeps
//! the endpoint it displayed and the service checks it against the live route.
use super::{desktop_tabs::DesktopView, *};
use crate::ui::{
    VncDesktop, application::vnc_service, contracts::workspace::DesktopSource,
    features::vnc::connection_error, i18n,
};
use miaominal_services::embedded_vnc::{ConnectionFailure, DesktopSource as VncSource};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum VncOpen {
    Shortcut,
    Connect,
    AskPassword,
}

impl AppView {
    pub(super) fn vnc_tab(&self, id: TabId) -> Option<(Entity<VncDesktop>, VncSource)> {
        let tab = self.shell.desktops.get(&id)?;
        match (&tab.desktop, &tab.source) {
            (DesktopView::Vnc(view), DesktopSource::Vnc(source)) => {
                Some((view.clone(), source.clone()))
            }
            #[cfg(feature = "embedded-rdp")]
            _ => None,
        }
    }

    pub(super) fn open_vnc_profile(
        &mut self,
        source: VncSource,
        tab_id: Option<TabId>,
        mode: VncOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = if let Some(id) = tab_id {
            let Some((view, previous)) = self.vnc_tab(id) else {
                return;
            };
            if !view.read(cx).accepts_source(&source, &previous) {
                return;
            }
            Some((id, view))
        } else {
            None
        };
        let target = vnc_service(cx).resolve(&source).and_then(|target| {
            if let Some((_, view)) = &current
                && !view.read(cx).accepts_target(&target)
            {
                return Err(ConnectionFailure::Changed);
            }
            Ok(target)
        });
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                if let Some((_, view)) = current {
                    view.update(cx, |view, cx| view.fail(error, window, cx));
                } else {
                    self.shell.status_message = connection_error(error);
                    super::session::push_session_notification(
                        SessionNotificationTone::Error,
                        i18n::string("vnc.title"),
                        self.shell.status_message.clone(),
                        format!("vnc-{}", source.profile_id),
                        window,
                        cx,
                    );
                }
                cx.notify();
                return;
            }
        };
        let (id, view) = if let Some((id, view)) = current {
            if let Some(tab) = self.shell.desktops.get_mut(&id) {
                tab.source = DesktopSource::Vnc(source);
            }
            (id, view)
        } else {
            let runtime = self.controllers.settings.read(cx).runtime();
            let view = cx.new(|cx| VncDesktop::new(runtime, window, cx));
            let id = self.insert_desktop_tab(
                DesktopSource::Vnc(source),
                format!("{} · VNC", target.name),
                DesktopView::Vnc(view.clone()),
                window,
                cx,
            );
            (id, view)
        };
        let ask_password = mode == VncOpen::AskPassword;
        let unlock = self
            .controllers
            .session
            .read(cx)
            .vnc_requires_unlock(&target, ask_password);
        let generation = view.update(cx, |view, cx| {
            view.prepare(id, target, mode == VncOpen::Shortcut, window, cx)
        });
        if mode == VncOpen::Shortcut {
            return;
        }
        if unlock {
            self.prompt_local_vault_unlock_for_action(
                DeferredAppCommand::Session(SessionDeferredCommand::EmbeddedVnc {
                    tab_id: id,
                    generation,
                    ask_password,
                }),
                window,
                cx,
            );
            return;
        }
        self.resume_vnc(id, generation, ask_password, window, cx);
    }

    pub(super) fn resume_vnc(
        &mut self,
        id: TabId,
        generation: u64,
        ask_password: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((view, source)) = self.vnc_tab(id) {
            let service = vnc_service(cx);
            view.update(cx, |view, cx| {
                view.start(&service, &source, generation, ask_password, window, cx);
            });
        }
    }

    pub(super) fn retry_vnc(
        &mut self,
        id: TabId,
        generation: u64,
        destination: Option<(String, u16)>,
        ask_password: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((view, mut source)) = self.vnc_tab(id) else {
            return;
        };
        if !view.read(cx).current(generation) {
            return;
        }
        if let Some(destination) = destination {
            if source.shortcut.is_none() {
                return;
            }
            source.shortcut = Some(destination);
        }
        let mode = if ask_password {
            VncOpen::AskPassword
        } else {
            VncOpen::Connect
        };
        self.open_vnc_profile(source, Some(id), mode, window, cx);
    }
}

#[cfg(test)]
mod tests;

use super::*;
use miaominal_services::embedded_rdp::DesktopTarget;

impl Desktop {
    pub(super) fn preferences(&self) -> miaominal_core::rdp::RdpPreferences {
        self.profile
            .as_ref()
            .map(|profile| profile.preferences)
            .unwrap_or_default()
    }

    pub(in crate::ui) fn is_running(&self) -> bool {
        matches!(self.status, Status::Active(_))
    }

    pub(in crate::ui) fn disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end(Status::Disconnected, window, cx);
        if self.workspace.is_some() {
            cx.emit(DesktopEvent::Close);
        }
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
            self.opening.capture_on_reveal = false;
            self.exit_fullscreen(window, cx);
            self.hide_password(window, cx);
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
        target: DesktopTarget,
        entered: Option<Zeroizing<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let retry = self.profile.is_some();
        self.end(Status::Disconnected, window, cx);
        self.opening = opening::Opening::new(retry);
        self.user.update(cx, |field, cx| {
            field.set_value(target.username.clone(), window, cx)
        });
        let ready = entered.is_some() || target.has_stored_password;
        self.password
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.display = target.preferences.display;
        self.profile = Some(target);
        if ready {
            self.prepare(entered, window, cx);
        } else {
            self.ask_password(window, cx);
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
        let generation = self.generation;
        self.status = Status::Active(Stage::Transport);
        cx.emit(DesktopEvent::Status(tr("rdp.desktop.preparing")));
        if self.active {
            window.focus(&self.focus, cx);
        }
        let Some(service) = self
            .workspace
            .as_ref()
            .map(|workspace| workspace.service.clone())
        else {
            self.end(Status::Failed(Failure::Changed), window, cx);
            return;
        };
        let tunnel = match self.open_tunnel(&profile, cx) {
            Ok(tunnel) => tunnel,
            Err(error) => {
                self.end(Status::Failed(error), window, cx);
                return;
            }
        };
        let entered_user = entered
            .as_ref()
            .map(|_| self.user.read(cx).value().trim().to_owned());
        let initial_size = self.initial_desktop_size(window);
        let initial_scale = surface::desktop_scale_percent(window);
        let timeout = cx
            .background_executor()
            .timer(std::time::Duration::from_secs(120));
        self.preparation = Some(cx.spawn_in(window, async move |owner, cx| {
            let pending =
                Box::pin(service.prepare_desktop(&profile, entered, entered_user, tunnel));
            let prepared = match futures::future::select(pending, Box::pin(timeout)).await {
                futures::future::Either::Left((request, _)) => request,
                futures::future::Either::Right(_) => Err(Failure::Timeout(Stage::Transport)),
            };
            let _ = owner.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                match prepared.and_then(|request| {
                    let request = match initial_size {
                        Some(size) => request.with_desktop_size(size),
                        None => request,
                    }
                    .with_desktop_scale_factor(initial_scale);
                    service.start_desktop(request)
                }) {
                    Ok((session, updates)) => this.attach(session, updates, window, cx),
                    Err(error) => this.end(Status::Failed(error), window, cx),
                }
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::{Desktop, DesktopEvent, Failure, Stage, Status};
    use gpui_kit::{AppContext as _, TestAppContext, WindowOptions, test::TestWindowExt as _};
    use miaominal_core::profile::{ProfileKind, SessionProfile};
    use miaominal_services::{RdpConnectionMode, embedded_rdp::DesktopSource};
    use std::{cell::Cell, rc::Rc, time::Duration};

    #[gpui_kit::test]
    fn cancel_closes_the_desktop_but_retry_and_failure_do_not(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let service = miaominal_services::RdpService::new(
            runtime.handle().clone(),
            miaominal_secrets::SecretStore::new_locked_vault(),
            miaominal_storage::KnownHostsStore::with_path(directory.path().join("known_hosts")),
        );
        let (handle, desktop) =
            crate::ui::windowing::open_test_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Desktop::new(runtime.handle().clone(), window, cx))
            });
        let closed = Rc::new(Cell::new(0));
        let count = closed.clone();
        let _events = cx.update(|cx| {
            cx.subscribe(&desktop, move |_, event: &DesktopEvent, _| {
                if matches!(event, DesktopEvent::Close) {
                    count.set(count.get() + 1);
                }
            })
        });
        cx.update_window(handle, |_, window, cx| {
            let mut profile = SessionProfile::blank_rdp("windows", 1);
            profile.host = "desktop.invalid".into();
            let target = DesktopSource::saved(profile.id.clone())
                .resolve(&profile)
                .unwrap();
            desktop.update(cx, |view, cx| {
                view.bind_workspace(
                    crate::ui::contracts::TabId::new(1),
                    service,
                    |_, _| false,
                    |_, _| {},
                    cx,
                );
                view.open_profile(target.clone(), None, window, cx);
                view.end(Status::Failed(Failure::Stream), window, cx);
                view.open_profile(target, None, window, cx);
            });
        })
        .unwrap();
        assert_eq!(closed.get(), 0);
        cx.update_window(handle, |_, window, cx| {
            let prompt = desktop
                .read(cx)
                .prompt_overlay(desktop.clone(), cx)
                .unwrap();
            prompt.dismiss(window, cx);
            assert!(desktop.update(cx, |view, cx| view.opening_layer(window, cx).is_none()));
        })
        .unwrap();
        assert_eq!(closed.get(), 1);
    }

    #[gpui_kit::test]
    fn remote_takeover_keeps_the_tab_and_offers_reconnect(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let (handle, desktop) =
            crate::ui::windowing::open_test_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Desktop::new(runtime.handle().clone(), window, cx))
            });
        let notified = Rc::new(Cell::new(false));
        let reconnected = Rc::new(Cell::new(false));
        let notice = notified.clone();
        let retry = reconnected.clone();
        let _events = cx.update(|cx| {
            cx.subscribe(&desktop, move |_, event: &DesktopEvent, _| match event {
                DesktopEvent::Close => panic!("remote takeover closed the tab"),
                DesktopEvent::Interrupted(message) => {
                    assert_eq!(message, &super::tr("rdp.desktop.session_replaced"));
                    notice.set(true);
                }
                DesktopEvent::Reconnect => retry.set(true),
                _ => {}
            })
        });
        cx.update_window(handle, |_, window, cx| {
            let mut profile = SessionProfile::blank_rdp("windows", 1);
            profile.host = "desktop.invalid".into();
            profile.username = "demo".into();
            profile.has_stored_password = true;
            desktop.update(cx, |view, cx| {
                view.profile = DesktopSource::saved(profile.id.clone()).resolve(&profile);
                view.set_active(false, window, cx);
                view.end(Status::Failed(Failure::SessionReplaced), window, cx);
                view.opening.started -= Duration::from_secs(3);
                view.opening.finished = Some(view.opening.started + Duration::from_secs(1));
                view.set_active(true, window, cx);
            });
            window.render_frame(cx);
            assert!(window.try_find("rdp-enter-credentials").is_none());
            window.click("rdp-reconnect", cx);
        })
        .unwrap();
        assert!(notified.get());
        assert!(reconnected.get());
    }

    #[gpui_kit::test]
    fn unsaved_password_uses_the_current_connection_overlay(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let (window, desktop) =
            crate::ui::windowing::open_test_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Desktop::new(runtime.handle().clone(), window, cx))
            });
        cx.update_window(window, |_, window, cx| {
            let mut profile = SessionProfile::blank("windows", 1);
            profile.kind = ProfileKind::Rdp;
            profile.host = "desktop.invalid".into();
            profile.port = 3389;
            profile.username = "tester".into();
            let target = DesktopSource::saved(profile.id.clone())
                .resolve(&profile)
                .unwrap();
            desktop.update(cx, |view, cx| {
                view.open_profile(target.clone(), None, window, cx)
            });
            window.render_frame(cx);
            let first = desktop
                .read(cx)
                .prompt_overlay(desktop.clone(), cx)
                .unwrap();
            assert!(first.keyboard_focus().is_some());
            assert!(first.submit(window, cx));
            assert!(desktop.read(cx).needs_attention());
            desktop.update(cx, |view, cx| {
                view.password
                    .update(cx, |field, cx| field.set_value("test", window, cx));
            });
            first.dismiss(window, cx);
            assert!(!desktop.read(cx).needs_attention());
            assert!(desktop.read(cx).password.read(cx).value().is_empty());
            desktop.update(cx, |view, cx| view.open_profile(target, None, window, cx));
            first.dismiss(window, cx);
            let second = desktop
                .read(cx)
                .prompt_overlay(desktop.clone(), cx)
                .unwrap();
            assert_ne!(first.revision(), second.revision());
            desktop.update(cx, |view, cx| {
                view.password
                    .update(cx, |field, cx| field.set_value("test", window, cx));
            });
            first.submit(window, cx);
            assert!(desktop.read(cx).needs_attention());
            second.submit(window, cx);
            // This isolated test has no workspace to start a network request.
            assert_eq!(desktop.read(cx).status, Status::Failed(Failure::Changed));
            assert!(desktop.read(cx).password.read(cx).value().is_empty());
            assert!(!desktop.read(cx).needs_attention());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rejected_saved_login_allows_one_time_credentials_on_the_opening_screen(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let (window, desktop) =
            crate::ui::windowing::open_test_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Desktop::new(runtime.handle().clone(), window, cx))
            });
        cx.update_window(window, |_, window, cx| {
            let mut profile = SessionProfile::blank_rdp("windows", 1);
            profile.host = "desktop.invalid".into();
            profile.username = "demo".into();
            profile.has_stored_password = true;
            let target = DesktopSource::saved(profile.id.clone())
                .resolve(&profile)
                .unwrap();
            desktop.update(cx, |view, cx| {
                view.open_profile(target.clone(), None, window, cx);
                view.end(Status::Failed(Failure::NlaStatus(0xC000_006D)), window, cx);
                view.opening.started -= Duration::from_secs(3);
                view.opening.finished = Some(view.opening.started + Duration::from_secs(1));
            });
            window.render_frame(cx);
            window.click("rdp-enter-credentials", cx);
            let prompt = desktop
                .read(cx)
                .prompt_overlay(desktop.clone(), cx)
                .unwrap();
            desktop.update(cx, |view, cx| {
                assert_eq!(view.user.read(cx).value().as_ref(), "demo");
                assert!(view.password.read(cx).value().is_empty());
                assert_eq!(view.summary(cx), "desktop.invalid:3389");
                view.user
                    .update(cx, |field, cx| field.set_value(r"WIN-PC\other", window, cx));
            });
            prompt.submit(window, cx);
            assert!(desktop.read(cx).needs_attention());
            desktop.update(cx, |view, cx| {
                view.password
                    .update(cx, |field, cx| field.set_value(" 临时! ", window, cx));
            });
            window.render_frame(cx);
            window.click("toggle-mask", cx);
            desktop.update(cx, |view, cx| {
                assert!(!view.password.read(cx).presentation().is_masked());
                view.set_active(false, window, cx);
                assert!(view.password.read(cx).presentation().is_masked());
                assert_eq!(view.password.read(cx).text().to_string(), " 临时! ");
                view.set_active(true, window, cx);
            });
            prompt.submit(window, cx);
            let view = desktop.read(cx);
            assert!(!view.needs_attention());
            assert!(view.password.read(cx).value().is_empty());
            assert!(view.password.read(cx).presentation().is_masked());
            assert_eq!(view.summary(cx), r"WIN-PC\other@desktop.invalid:3389");
            assert_eq!(view.profile.as_ref(), Some(&target));
            desktop.update(cx, |view, cx| view.open_profile(target, None, window, cx));
            assert_eq!(desktop.read(cx).user.read(cx).value().as_ref(), "demo");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn failed_shortcut_offers_external_only_on_explicit_click(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let (window, desktop) =
            crate::ui::windowing::open_test_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Desktop::new(runtime.handle().clone(), window, cx))
            });
        let external = Rc::new(Cell::new(0));
        let count = external.clone();
        let _events = cx.update(|cx| {
            cx.subscribe(&desktop, move |_, event: &DesktopEvent, _| {
                if matches!(event, DesktopEvent::External) {
                    count.set(count.get() + 1);
                }
            })
        });
        cx.update_window(window, |_, window, cx| {
            let mut ssh = SessionProfile::blank("ssh", 1);
            ssh.host = "desktop.invalid".into();
            ssh.username = "ssh-user".into();
            ssh.has_stored_password = true;
            let source = DesktopSource {
                profile_id: ssh.id.clone(),
                shortcut: Some((RdpConnectionMode::Direct, 3391)),
            };
            desktop.update(cx, |view, cx| {
                view.open_profile(source.resolve(&ssh).unwrap(), None, window, cx);
                assert!(!view.is_running());
                assert_eq!(view.user.read(cx).value().as_ref(), "ssh-user");
                assert!(view.password.read(cx).value().is_empty());
                view.end(Status::Failed(Failure::At(Stage::Verifying)), window, cx);
                view.opening.started -= Duration::from_secs(3);
                view.opening.finished = Some(view.opening.started + Duration::from_secs(1));
            });
            window.render_frame(cx);
            assert_eq!(external.get(), 0);
            window.click("rdp-external", cx);
        })
        .unwrap();
        assert_eq!(external.get(), 1);
    }
}

use gpui_kit::Context;
use std::time::Duration;

use super::{
    AppCommand, MAX_RECONNECT_ATTEMPTS, SessionConnectionState, SessionController, SessionPurpose,
    SessionTabOwnerRoute, reconnect_delay,
};
use crate::ui::contracts::workspace::TabId;
use crate::ui::i18n;
use miaominal_core::profile::SessionProfile;

impl SessionController {
    fn connection_test_tab_ids(&self) -> Vec<TabId> {
        self.tabs
            .borrow()
            .iter()
            .filter_map(|(tab_id, session)| {
                (session.purpose == SessionPurpose::ConnectionTest).then_some(*tab_id)
            })
            .collect()
    }

    pub(in crate::ui) fn connection_test_in_progress(&self) -> bool {
        !self.connection_test_tab_ids().is_empty()
    }

    pub(super) fn retire_connection_tests(&self) -> Vec<TabId> {
        let tab_ids = self.connection_test_tab_ids();
        for tab_id in tab_ids.iter().copied() {
            let _ = self.retire_tab_resources(tab_id);
            let _ = self.remove_tab(tab_id);
        }
        tab_ids
    }

    pub(in crate::ui) fn cancel_profile_connection_test(&self, cx: &mut Context<Self>) -> bool {
        let tab_ids = self.retire_connection_tests();
        if tab_ids.is_empty() {
            return false;
        }

        for tab_id in tab_ids {
            cx.emit(AppCommand::CloseTab(tab_id));
        }
        cx.emit(AppCommand::Feedback(i18n::string(
            "session.messages.connection_test_cancelled",
        )));
        cx.notify();
        true
    }

    pub(in crate::ui) fn tab_purpose(&self, tab_id: TabId) -> Option<SessionPurpose> {
        self.tab(tab_id).map(|session| session.purpose)
    }

    pub(in crate::ui) fn resolved_profile_for_tab(&self, tab_id: TabId) -> Option<SessionProfile> {
        let session = self.tab(tab_id)?;
        let profile_id = session.profile_id.clone();
        let pending_profile = session.pending_profile.clone();
        drop(session);

        self.profiles
            .borrow()
            .iter()
            .find(|profile| profile.id == profile_id)
            .cloned()
            .or(pending_profile)
            .filter(|profile| !profile.is_remote_desktop())
    }

    pub(in crate::ui) fn reopen_profile_for_tab(&self, tab_id: TabId) -> Option<SessionProfile> {
        let session = self.tab(tab_id)?;
        if session.purpose == SessionPurpose::Rdp {
            return None;
        }
        let profile_id = session.profile_id.clone();
        let pending_profile = session.pending_profile.clone();
        drop(session);

        pending_profile.or_else(|| {
            self.profiles
                .borrow()
                .iter()
                .find(|profile| profile.id == profile_id && !profile.is_remote_desktop())
                .cloned()
        })
    }

    pub(in crate::ui) fn clear_tab_activity(&self, tab_id: TabId) -> bool {
        let Some(mut session) = self.tab_mut(tab_id) else {
            return false;
        };
        let changed = session.has_activity;
        session.has_activity = false;
        changed
    }

    pub(in crate::ui) fn retire_tab_resources(
        &self,
        tab_id: TabId,
    ) -> Option<(SessionPurpose, String)> {
        let mut session = self.tab_mut(tab_id)?;
        let purpose = session.purpose;
        let profile_id = session.profile_id.clone();
        let commands = session.commands.take();
        let reconnect = session.reconnect_task.take();
        drop(session);
        drop(reconnect);

        self.terminal_port().close_session(tab_id);
        if should_close_commands_when_retiring(purpose)
            && let Some(commands) = commands
            && let Err(error) = commands.close()
        {
            log::debug!("failed to close tab {tab_id} cleanly: {error:?}");
        }
        Some((purpose, profile_id))
    }

    pub(in crate::ui) fn schedule_reconnect(
        &mut self,
        tab_id: TabId,
        error: String,
        cx: &mut Context<Self>,
    ) {
        let Some(next_attempt) = self
            .tab(tab_id)
            .map(|session| session.reconnect_attempt.saturating_add(1))
        else {
            return;
        };

        if next_attempt > MAX_RECONNECT_ATTEMPTS {
            if let Some(mut session) = self.tab_mut(tab_id) {
                session.set_connection_state(SessionConnectionState::Failed {
                    error,
                    status: None,
                });
                session.reconnect_attempt = 0;
            }
            cx.notify();
            return;
        }

        if let Some(mut session) = self.tab_mut(tab_id) {
            session.reconnect_attempt = next_attempt;
            session.set_connection_state(SessionConnectionState::Reconnecting {
                error: error.clone(),
                attempt: next_attempt,
            });
        }

        let delay = reconnect_delay(next_attempt);
        let Some(route) = self.ensure_tab_owner_route(tab_id, cx) else {
            return;
        };
        let reconnect_task = route.update(cx, |route, cx| {
            route.spawn_reconnect_timer(tab_id, next_attempt, error, delay, cx)
        });

        if let Some(mut session) = self.tab_mut(tab_id) {
            session.reconnect_task = Some(reconnect_task);
        }
        cx.notify();
    }

    pub(in crate::ui::features::session) fn cancel_ssh_reconnect(
        &self,
        tab_id: TabId,
        cx: &mut Context<Self>,
    ) {
        let Some(mut session) = self.tab_mut(tab_id) else {
            return;
        };
        if !session.ssh_reconnect_in_progress() {
            return;
        }
        session.reconnect_task = None;
        session.reconnect_attempt = 0;
        session.pending_profile = None;
        session.pending_host_key = None;
        session.pending_keyboard_interactive = None;
        if let Some(route) = &session.owner_route {
            route.update(cx, |route, _| route.event_task = None);
        }
        if let Some(commands) = session.commands.take() {
            let _ = commands.close();
        }
        session.set_connection_state(SessionConnectionState::Disconnected);
        session.hide_preserved_history_popup();
        drop(session);
        self.terminal_port().close_session(tab_id);
        cx.emit(AppCommand::TabStatusChanged {
            tab_id,
            status: i18n::string("session.status.disconnected"),
        });
        cx.notify();
    }

    fn handle_reconnect_timer(
        &mut self,
        tab_id: TabId,
        next_attempt: u32,
        error: String,
        cx: &mut Context<Self>,
    ) {
        let profile_id = {
            let Some(session) = self.tab(tab_id) else {
                return;
            };
            if !matches!(session.connection_state,
                SessionConnectionState::Reconnecting { attempt, .. } if attempt == next_attempt
            ) {
                return;
            }
            session.profile_id.clone()
        };
        let profile = self
            .profiles
            .borrow()
            .iter()
            .find(|profile| profile.id == profile_id)
            .cloned();
        if let Some(mut session) = self.tab_mut(tab_id) {
            if let Some(profile) = profile.filter(|profile| !profile.is_remote_desktop()) {
                session.commands = None;
                session.pending_profile = Some(profile);
                session.set_connection_state(SessionConnectionState::Connecting);
                if !session.is_ssh_reconnect() {
                    session.terminal.push_text(&i18n::string_args(
                        "session.terminal.reconnecting_attempt_marker",
                        &[("attempt", &next_attempt.to_string())],
                    ));
                }
            } else {
                session.set_connection_state(SessionConnectionState::Failed {
                    error,
                    status: None,
                });
                session.reconnect_attempt = 0;
                if session.is_ssh_reconnect() {
                    cx.emit(AppCommand::TabStatusChanged {
                        tab_id,
                        status: i18n::string("session.workspace.reconnect_failed"),
                    });
                }
            }
            session.reconnect_task = None;
        }
        cx.notify();
    }
}

impl SessionTabOwnerRoute {
    fn spawn_reconnect_timer(
        &mut self,
        tab_id: TabId,
        next_attempt: u32,
        error: String,
        delay: Duration,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Task<()> {
        let deadline = cx.background_executor().now() + delay;
        cx.spawn(async move |this, cx| {
            // The deadline stays fixed, even if the UI stalls or the machine sleeps.
            loop {
                let remaining = deadline.saturating_duration_since(cx.background_executor().now());
                cx.background_executor()
                    .timer(remaining.min(Duration::from_secs(1)))
                    .await;
                let Ok(owner) = this.update(cx, |route, _| route.owner.clone()) else {
                    return;
                };
                if cx.background_executor().now() >= deadline {
                    let _ = owner.update(cx, |controller, cx| {
                        controller.handle_reconnect_timer(tab_id, next_attempt, error, cx)
                    });
                    return;
                }
                if owner.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
    }
}

fn should_close_commands_when_retiring(purpose: SessionPurpose) -> bool {
    purpose != SessionPurpose::PortForwarding
}

#[cfg(test)]
mod tests {
    use super::*;

    use gpui_kit::AppContext as _;
    use miaominal_ssh::{SessionEvent, SessionPhase, session_channels};
    use miaominal_terminal::TerminalState;

    fn ready_ssh() -> (SessionController, TabId) {
        let profile = SessionProfile::blank("studio", 0);
        let controller = SessionController::new_for_test_with_profiles(vec![profile.clone()]);
        let id = TabId::new(2);
        let (_, tab) =
            SessionController::build_pending_tab(id, profile, TerminalState::default(), false);
        controller.insert_tab(id, tab);
        controller.tab_mut(id).unwrap().pending_profile = None;
        controller
            .apply_session_event(
                id,
                SessionEvent::Connected("studio".into()),
                false,
                "studio",
            )
            .unwrap();
        (controller, id)
    }

    #[gpui_kit::test]
    fn network_loss_preserves_history_through_all_attempts_and_manual_recovery(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        cx.update(|cx| {
            let (controller, id) = ready_ssh();
            let owner = cx.new(|_| controller);
            owner.update(cx, |controller, cx| {
                for attempt in 1..=MAX_RECONNECT_ATTEMPTS {
                    let outcome = controller.apply_session_event(id, SessionEvent::Error("offline".into()), false, "studio").unwrap();
                    controller.schedule_reconnect(id, outcome.schedule_reconnect_error.unwrap(), cx);
                    let closed = controller.apply_session_event(id, SessionEvent::Closed, false, "studio").unwrap();
                    assert_eq!(closed.tab_status, Some(i18n::string("session.workspace.reconnecting")));
                    let session = controller.tab(id).unwrap();
                    assert!(session.ssh_reconnect_in_progress());
                    assert!(session.is_terminal_read_only());
                    assert!(!session.uses_blocking_placeholder());
                    assert_eq!(session.reconnect_attempt, attempt);
                    drop(session);
                    controller.handle_reconnect_timer(id, attempt, "offline".into(), cx);
                    assert!(!controller.is_opening_terminal(id));
                    assert!(controller.tab(id).unwrap().is_terminal_read_only());
                }
                controller.schedule_reconnect(id, "last error".into(), cx);
                let session = controller.tab(id).unwrap();
                assert!(matches!(&session.connection_state, SessionConnectionState::Failed { error, .. } if error == "last error"));
                assert!(session.reconnect_task.is_none());
                assert!(session.is_ssh_reconnect());
                assert_eq!(session.ssh_progress.as_ref().unwrap().label(), i18n::string("session.workspace.reconnect_failed"));
                drop(session);
                controller.reconnect_session_tab(id, "studio", true, cx);
                assert!(!controller.is_opening_terminal(id));
                controller.apply_session_event(id, SessionEvent::Connected("studio".into()), false, "studio").unwrap();
                let session = controller.tab(id).unwrap();
                assert!(!session.is_terminal_read_only());
                assert_eq!(session.reconnect_attempt, 0);
                let progress = session.ssh_progress.as_ref().unwrap();
                assert_eq!(progress.stage.phase, SessionPhase::Ready);
                assert!(progress.reconnecting);
            });
        });
    }

    #[gpui_kit::test]
    fn cancelling_backoff_or_handshake_leaves_only_manual_retry(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            for in_flight in [false, true] {
                let (controller, id) = ready_ssh();
                let owner = cx.new(|_| controller);
                owner.update(cx, |controller, cx| {
                    controller.schedule_reconnect(id, "lost".into(), cx);
                    let channel = session_channels();
                    let cancelled = channel.connection.commands.cancellation();
                    if in_flight {
                        controller.handle_reconnect_timer(id, 1, "lost".into(), cx);
                        let mut session = controller.tab_mut(id).unwrap();
                        session.pending_profile = None;
                        session.commands = Some(channel.connection.commands);
                    }
                    controller.cancel_ssh_reconnect(id, cx);
                    controller.handle_reconnect_timer(id, 1, "stale".into(), cx);
                    let session = controller.tab(id).unwrap();
                    assert_eq!(
                        session.connection_state,
                        SessionConnectionState::Disconnected
                    );
                    assert!(
                        session.is_terminal_read_only() && session.preserved_history_popup_hidden()
                    );
                    assert!(session.reconnect_task.is_none() && session.pending_profile.is_none());
                    assert_eq!(cancelled.is_cancelled(), in_flight);
                });
            }
        });
    }

    #[test]
    fn retiring_port_forward_status_tab_preserves_shared_connection() {
        assert!(!should_close_commands_when_retiring(
            SessionPurpose::PortForwarding
        ));
        assert!(should_close_commands_when_retiring(
            SessionPurpose::Terminal
        ));
    }
}

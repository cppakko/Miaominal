use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::StreamExt as _;
use gpui_kit::Context;
use miaominal_ssh::{SessionEvent, SessionEventReceiver, SessionPhase};

use super::{
    AppCommand, SessionConnectionState, SessionController, SessionEventOutcome,
    SessionEventTabRemoval, SessionFailureStatus, SessionNotificationRequest,
    SessionNotificationTone, SessionPurpose, SessionTabOwnerRoute,
};
use crate::ui::contracts::workspace::TabId;
use crate::ui::i18n;

const TERMINAL_OUTPUT_BATCH_MAX_CHUNKS: usize = 64;
const TERMINAL_OUTPUT_BATCH_MAX_BYTES: usize = 256 * 1024;
const TERMINAL_OUTPUT_WAKEUP_INTERVAL: Duration = Duration::from_millis(4);

fn coalesce_session_output(
    mut chunk: Vec<u8>,
    events: &mut SessionEventReceiver,
) -> (Vec<u8>, Option<SessionEvent>) {
    let mut chunks = 1usize;

    while chunks < TERMINAL_OUTPUT_BATCH_MAX_CHUNKS && chunk.len() < TERMINAL_OUTPUT_BATCH_MAX_BYTES
    {
        match events.try_recv() {
            Ok(SessionEvent::Output(next)) => {
                chunk.extend_from_slice(&next);
                chunks += 1;
            }
            Ok(event) => return (chunk, Some(event)),
            Err(_) => break,
        }
    }

    (chunk, None)
}

impl SessionController {
    pub(in crate::ui) fn spawn_session_event_loop(
        &self,
        tab_id: TabId,
        events: SessionEventReceiver,
        cx: &mut Context<Self>,
    ) {
        if self
            .tab(tab_id)
            .is_some_and(|session| session.purpose == SessionPurpose::PortForwarding)
        {
            log::warn!("refusing to attach the terminal event loop to port-forward tab {tab_id}");
            return;
        }
        let Some(terminal) = self.terminal_state(tab_id) else {
            return;
        };

        let Some(route) = self.ensure_tab_owner_route(tab_id, cx) else {
            return;
        };
        route.update(cx, |route, cx| {
            route.spawn_event_loop(tab_id, terminal, events, cx);
        });
    }

    fn handle_session_event_from_worker(
        &mut self,
        tab_id: TabId,
        event: SessionEvent,
        cx: &mut Context<Self>,
    ) {
        let (tab_title, inactive_tab) = {
            let ports = self.ports.borrow();
            let snapshot = &ports.snapshot;
            let Some(session) = snapshot.sessions.get(&tab_id) else {
                return;
            };
            (
                session.title.clone(),
                snapshot.active_terminal_tab_id != Some(tab_id),
            )
        };
        // AcceptAndSave is delivered to the SSH worker asynchronously. Reconcile
        // after authentication progresses, when the worker has finished learning the key.
        let authentication_progressed = matches!(
            event,
            SessionEvent::Connected(_)
                | SessionEvent::Error(_)
                | SessionEvent::Closed
                | SessionEvent::KeyboardInteractivePrompt(_)
        );
        let Some(mut outcome) = self.apply_session_event(tab_id, event, inactive_tab, &tab_title)
        else {
            return;
        };

        if authentication_progressed {
            self.publish_authenticated_known_hosts(cx);
        }

        if let Some(error) = outcome.schedule_reconnect_error.take() {
            self.schedule_reconnect(tab_id, error, cx);
            if let Some(session) = self.tab(tab_id)
                && session.progress.reconnecting
            {
                if session.terminal_reconnect_in_progress() {
                    outcome.tab_status = Some(i18n::string("session.workspace.reconnecting"));
                    // One alert per interruption, even if several retries fail.
                    if session.reconnect_attempt > 1 {
                        outcome.notification = None;
                    }
                } else {
                    outcome.tab_status = Some(i18n::string("session.workspace.reconnect_failed"));
                }
            }
        }
        if let Some(profile_id) = outcome.refresh_monitoring_profile.take() {
            let ordered_tab_ids = self.ordered_terminal_tab_ids();
            self.refresh_profile_monitoring(
                &profile_id,
                Some(tab_id),
                &ordered_tab_ids,
                self.services.auto_collect_session_monitoring.get(),
            );
        }

        if outcome.removal.is_some() {
            self.remove_tab(tab_id);
        }

        cx.emit(AppCommand::SessionEventApplied { tab_id, outcome });
        cx.notify();
    }
}

impl SessionTabOwnerRoute {
    fn spawn_event_loop(
        &mut self,
        tab_id: TabId,
        terminal: miaominal_terminal::TerminalState,
        mut events: SessionEventReceiver,
        cx: &mut Context<Self>,
    ) {
        // Dropping this task on cancellation or replacement prevents late
        // events from an old worker closing the newly connected session.
        self.event_task = Some(cx.spawn(async move |this, cx| {
            let mut pending_event = None;

            loop {
                let event = if let Some(event) = pending_event.take() {
                    event
                } else {
                    let Some(event) = events.next().await else {
                        break;
                    };
                    event
                };
                let event = match event {
                    SessionEvent::Output(chunk) => {
                        let (chunk, pending) = coalesce_session_output(chunk, &mut events);
                        pending_event = pending;
                        terminal.push_bytes(&chunk);
                        cx.background_executor()
                            .timer(TERMINAL_OUTPUT_WAKEUP_INTERVAL)
                            .await;
                        while terminal.has_pending_input() {
                            cx.background_executor()
                                .timer(TERMINAL_OUTPUT_WAKEUP_INTERVAL)
                                .await;
                        }
                        SessionEvent::Output(chunk)
                    }
                    event => event,
                };

                let owner = match this.update(cx, |route, _| route.owner.clone()) {
                    Ok(owner) => owner,
                    Err(_) => break,
                };
                if owner
                    .update(cx, |controller, cx| {
                        controller.handle_session_event_from_worker(tab_id, event, cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
}

impl SessionController {
    pub(in crate::ui) fn apply_session_event(
        &self,
        tab_id: TabId,
        event: SessionEvent,
        inactive_tab: bool,
        tab_title: &str,
    ) -> Option<SessionEventOutcome> {
        if self
            .tab(tab_id)
            .is_some_and(|session| session.purpose == SessionPurpose::PortForwarding)
        {
            return None;
        }
        let terminal_port = self.terminal_port();
        let mut outcome = SessionEventOutcome {
            connected_profile: None,
            tab_status: None,
            clipboard_writes: Vec::new(),
            notification: None,
            removal: None,
            schedule_reconnect_error: None,
            refresh_monitoring_profile: None,
            should_notify: true,
        };
        let mut close_connection_test_commands = None;
        let mut record_connected_profile_id = None;
        let mut monitor_snapshot = None;
        let mut monitor_error = None;

        {
            let mut session = self.tab_mut(tab_id)?;
            let is_connection_test = session.purpose == SessionPurpose::ConnectionTest;

            match event {
                SessionEvent::Connected(connection_label) => {
                    // Reconcile once the backend is ready, even if the local grid did not
                    // change: a pre-shell resize may have been consumed during setup.
                    if !is_connection_test
                        && let Some(commands) = session.commands.as_ref()
                        && let Err(error) = commands
                            .resize(session.terminal.columns(), session.terminal.screen_lines())
                    {
                        log::debug!("failed to synchronize ready terminal PTY size: {error:?}");
                    }
                    session.set_connection_state(SessionConnectionState::Ready);
                    session.reconnect_attempt = 0;
                    if session.progress.reconnecting {
                        session.terminal.push_text(&format!(
                            "[{}]\r\n",
                            i18n::string("session.workspace.reconnected")
                        ));
                    }
                    if is_connection_test {
                        outcome.tab_status = Some(i18n::string_args(
                            "session.status.test_succeeded",
                            &[("connection", &connection_label)],
                        ));
                        outcome.notification = Some(SessionNotificationRequest {
                            tone: SessionNotificationTone::Success,
                            title: i18n::string("session.notifications.connection_succeeded_title"),
                            message: i18n::string_args(
                                "session.messages.connection_succeeded_body",
                                &[("connection", &connection_label)],
                            ),
                            id: format!("connection-test-success-{tab_id}"),
                        });
                        close_connection_test_commands = session.commands.clone();
                        outcome.removal = Some(SessionEventTabRemoval::ConnectionTest {
                            status_message: i18n::string_args(
                                "session.messages.test_connection_succeeded_for",
                                &[("connection", &connection_label)],
                            ),
                        });
                    } else if session.local_terminal {
                        outcome.tab_status = Some(i18n::string("session.status.local_running"));
                        record_connected_profile_id = Some(session.profile_id.clone());
                    } else {
                        outcome.tab_status = Some(i18n::string_args(
                            "session.status.connected",
                            &[("connection", &connection_label)],
                        ));
                        record_connected_profile_id = Some(session.profile_id.clone());
                    }
                    if inactive_tab {
                        session.has_activity = true;
                    }
                }
                SessionEvent::PortForwardReconnecting {
                    error: _,
                    attempt: _,
                    max_attempts: _,
                    retry_after_secs: _,
                } => {
                    log::debug!("ignoring port-forward reconnect event in terminal event loop");
                    outcome.should_notify = false;
                }
                SessionEvent::Output(chunk) => {
                    session.bytes_in = session.bytes_in.saturating_add(chunk.len() as u64);
                    let _ = terminal_port.forward_output(tab_id, chunk);
                    if inactive_tab {
                        outcome.should_notify = !session.has_activity;
                        session.has_activity = true;
                    }
                }
                SessionEvent::Status(message) => {
                    outcome.tab_status = Some(message);
                    if inactive_tab {
                        session.has_activity = true;
                    }
                }
                SessionEvent::MonitorUpdated(snapshot) => {
                    monitor_snapshot = Some((
                        session.profile_id.clone(),
                        session.monitoring.auto_collect_enabled,
                        snapshot,
                    ));
                }
                SessionEvent::MonitorFailed(error) => {
                    monitor_error = Some((
                        session.profile_id.clone(),
                        session.monitoring.auto_collect_enabled,
                        error,
                    ));
                }
                SessionEvent::Error(error) => {
                    let was_ready =
                        matches!(session.connection_state, SessionConnectionState::Ready);
                    let is_in_reconnect_cycle = session.reconnect_attempt > 0;
                    outcome.tab_status = Some(i18n::string("session.status.error"));
                    if !is_connection_test && (was_ready || is_in_reconnect_cycle) {
                        if session.local_terminal {
                            session.set_connection_state(SessionConnectionState::Failed {
                                error: error.clone(),
                                status: None,
                            });
                        } else {
                            outcome.schedule_reconnect_error = Some(error.clone());
                        }
                    } else if !is_connection_test && !was_ready {
                        session.set_connection_state(SessionConnectionState::Failed {
                            error: error.clone(),
                            status: None,
                        });
                        if session.terminal_attempt_failed() {
                            outcome.tab_status = Some(session.opening_label());
                        }
                    }
                    if !is_connection_test {
                        outcome.refresh_monitoring_profile = Some(session.profile_id.clone());
                    }
                    if was_ready
                        && session.purpose == SessionPurpose::Terminal
                        && !session.local_terminal
                    {
                        session.terminal.push_text(&format!(
                            "\r\n[{}]\r\n",
                            i18n::string("session.workspace.interrupted")
                        ));
                    } else if !session.terminal_opening_failed() && !is_in_reconnect_cycle {
                        session.terminal.push_text(&i18n::string_args(
                            "session.terminal.error_line",
                            &[("error", &error)],
                        ));
                    }
                    let notification_title = if is_connection_test {
                        i18n::string("session.notifications.test_connection_failed_title")
                    } else if session.progress.reconnecting && !was_ready {
                        i18n::string("session.workspace.reconnect_failed")
                    } else if was_ready {
                        i18n::string("session.notifications.session_error_title")
                    } else {
                        i18n::string("session.notifications.connection_failed_title")
                    };
                    let notification_message = if tab_title.trim().is_empty() {
                        error.clone()
                    } else {
                        format!("{tab_title}: {error}")
                    };
                    outcome.notification = Some(SessionNotificationRequest {
                        tone: SessionNotificationTone::Error,
                        title: notification_title,
                        message: notification_message,
                        id: format!("session-failure-{tab_id}"),
                    });
                    if is_connection_test {
                        close_connection_test_commands = session.commands.clone();
                        outcome.removal = Some(SessionEventTabRemoval::ConnectionTest {
                            status_message: i18n::string_args(
                                "session.messages.test_connection_failed_for",
                                &[("profile", &session.profile_id)],
                            ),
                        });
                    }
                    if inactive_tab {
                        session.has_activity = true;
                    }
                }
                SessionEvent::PortForwardConnections { .. } => {
                    outcome.should_notify = false;
                }
                SessionEvent::PortForwardNotice(message) => {
                    log::debug!("ignoring port-forward notice in terminal event loop: {message}");
                    outcome.should_notify = false;
                }
                SessionEvent::PortForwardActive(binding) => {
                    log::debug!(
                        "ignoring port-forward binding in terminal event loop: {}:{}",
                        binding.listen_host,
                        binding.bound_port
                    );
                    outcome.should_notify = false;
                }
                SessionEvent::PortForwardFailed(failure) => {
                    log::debug!(
                        "ignoring port-forward failure in terminal event loop: {}",
                        failure.message
                    );
                    outcome.should_notify = false;
                }
                SessionEvent::HostKeyPrompt(request) => {
                    let prompt = request.prompt;
                    outcome.tab_status = Some(if prompt.previous_fingerprint.is_some() {
                        i18n::string("session.status.host_key_mismatch")
                    } else {
                        i18n::string("session.status.verify_host_key")
                    });
                    if prompt.previous_fingerprint.is_some() {
                        session.terminal.push_text(&format!(
                            "{} {} {} {}\r\n",
                            i18n::string("session.terminal.host_key_prefix"),
                            prompt.host,
                            prompt.algorithm,
                            prompt.fingerprint
                        ));
                    }
                    session.pending_host_key_request_id = request.request_id;
                    session.pending_host_key = Some(prompt);
                    if inactive_tab {
                        session.has_activity = true;
                    }
                }
                SessionEvent::KeyboardInteractivePrompt(request) => {
                    let challenge = request.challenge;
                    outcome.tab_status = Some(if challenge.name.is_empty() {
                        i18n::string("prompts.authentication_challenge")
                    } else {
                        challenge.name.clone()
                    });
                    session.pending_keyboard_interactive_request_id = request.request_id;
                    session.pending_keyboard_interactive = Some(challenge);
                    if inactive_tab {
                        session.has_activity = true;
                    }
                }
                SessionEvent::Phase(change) => {
                    log::debug!(
                        "session phase changed: {:?} ({:?})",
                        change.phase,
                        change.hop.as_ref().map(|hop| hop.label.as_str())
                    );
                    // Ready is committed by Connected, after the shell has been confirmed.
                    outcome.should_notify = false;
                    if is_connection_test
                        && !matches!(change.phase, SessionPhase::Ready | SessionPhase::Failed)
                    {
                        outcome.tab_status =
                            Some(super::SessionProgress::stage_label(&change, false));
                        outcome.should_notify = true;
                    } else if matches!(session.connection_state, SessionConnectionState::Connecting)
                        && session.purpose == SessionPurpose::Terminal
                        && matches!(
                            change.phase,
                            SessionPhase::Connecting
                                | SessionPhase::WaitingForTrust
                                | SessionPhase::WaitingForAuthentication
                                | SessionPhase::OpeningShell
                        )
                    {
                        session.progress.stage = change;
                        outcome.tab_status = Some(session.opening_label());
                        outcome.should_notify = true;
                    }
                }
                SessionEvent::RequestExpired { request_id } => {
                    log::debug!("ignoring expired session answer for request {request_id}");
                    outcome.should_notify = false;
                }
                SessionEvent::Exited { exit_code, signal } => {
                    terminal_port.close_session(tab_id);
                    let abnormal_exit = exit_code != 0 || signal.is_some();
                    let status = if let Some(signal) = signal.as_deref() {
                        i18n::string_args(
                            "session.status.local_exited_signal",
                            &[("signal", signal)],
                        )
                    } else {
                        i18n::string_args(
                            "session.status.local_exited",
                            &[("code", &exit_code.to_string())],
                        )
                    };
                    let marker = if let Some(signal) = signal.as_deref() {
                        i18n::string_args(
                            "session.terminal.exited_signal_marker",
                            &[("signal", signal)],
                        )
                    } else {
                        i18n::string_args(
                            "session.terminal.exited_marker",
                            &[("code", &exit_code.to_string())],
                        )
                    };
                    outcome.tab_status = Some(status.clone());
                    session
                        .set_connection_state(SessionConnectionState::Exited { exit_code, signal });
                    session.terminal.push_text(&format!("{marker}\r\n"));
                    if abnormal_exit {
                        let notification_message = if tab_title.trim().is_empty() {
                            status
                        } else {
                            format!("{tab_title}: {status}")
                        };
                        outcome.notification = Some(SessionNotificationRequest {
                            tone: SessionNotificationTone::Error,
                            title: i18n::string("session.notifications.local_exited_title"),
                            message: notification_message,
                            id: format!("session-local-exit-{tab_id}"),
                        });
                    }
                    if inactive_tab {
                        session.has_activity = true;
                    }
                }
                SessionEvent::Closed => {
                    terminal_port.close_session(tab_id);
                    if matches!(
                        session.connection_state,
                        SessionConnectionState::Exited { .. }
                    ) {
                        if inactive_tab {
                            session.has_activity = true;
                        }
                    } else {
                        let already_disconnected = matches!(
                            session.connection_state,
                            SessionConnectionState::Disconnected
                        );
                        if !already_disconnected {
                            let was_ready =
                                matches!(session.connection_state, SessionConnectionState::Ready);
                            if !is_connection_test && was_ready {
                                session.set_connection_state(SessionConnectionState::Disconnected);
                            } else if !is_connection_test
                                && matches!(
                                    session.connection_state,
                                    SessionConnectionState::Connecting
                                )
                            {
                                session.reconnect_attempt = 0;
                                let failure_message =
                                    i18n::string("session.status.connection_closed_before_ready");
                                session.set_connection_state(SessionConnectionState::Failed {
                                    error: failure_message.clone(),
                                    status: Some(SessionFailureStatus::Closed),
                                });
                                let notification_message = if tab_title.trim().is_empty() {
                                    failure_message
                                } else {
                                    format!("{tab_title}: {failure_message}")
                                };
                                outcome.notification = Some(SessionNotificationRequest {
                                    tone: SessionNotificationTone::Error,
                                    title: i18n::string(
                                        "session.notifications.connection_closed_title",
                                    ),
                                    message: notification_message,
                                    id: format!("session-failure-{tab_id}"),
                                });
                            }
                            // Workers can send Closed immediately after Error.
                            // Keep the footer in sync with the failure badge.
                            outcome.tab_status =
                                Some(if session.terminal_reconnect_in_progress() {
                                    i18n::string("session.workspace.reconnecting")
                                } else if session.terminal_attempt_failed() {
                                    session.opening_label()
                                } else {
                                    i18n::string("session.status.closed")
                                });
                            // A failed terminal opening did not close a running shell.
                            if was_ready || session.purpose != SessionPurpose::Terminal {
                                session.terminal.push_text(&format!(
                                    "{}\r\n",
                                    i18n::string("session.terminal.closed_marker")
                                ));
                            }
                            if inactive_tab {
                                session.has_activity = true;
                            }
                        }
                        if is_connection_test {
                            if matches!(
                                session.connection_state,
                                SessionConnectionState::Connecting
                            ) {
                                outcome.notification = Some(SessionNotificationRequest {
                                    tone: SessionNotificationTone::Error,
                                    title: i18n::string(
                                        "session.notifications.test_connection_failed_title",
                                    ),
                                    message: i18n::string_args(
                                        "session.messages.connection_test_closed_before_complete",
                                        &[("title", tab_title)],
                                    ),
                                    id: format!("connection-test-failure-{tab_id}"),
                                });
                            }
                            outcome.removal = Some(SessionEventTabRemoval::ConnectionTest {
                                status_message: i18n::string_args(
                                    "session.messages.finished_test_connection_for",
                                    &[("title", tab_title)],
                                ),
                            });
                        } else {
                            outcome.refresh_monitoring_profile = Some(session.profile_id.clone());
                        }
                    }
                }
            }

            while let Some(emu_event) = session.terminal.try_recv_event() {
                match emu_event {
                    miaominal_terminal::TerminalEvent::ClipboardStore(content) => {
                        outcome.clipboard_writes.push(content);
                    }
                    miaominal_terminal::TerminalEvent::PtyWrite(text) => {
                        if let Some(commands) = session.commands.as_ref()
                            && let Err(error) = commands.send_bytes(text.into_bytes())
                        {
                            log::debug!("failed to answer terminal write-back request: {error:?}");
                        }
                    }
                    miaominal_terminal::TerminalEvent::Bell => {
                        if inactive_tab {
                            session.has_activity = true;
                        }
                    }
                    miaominal_terminal::TerminalEvent::Title(title) => {
                        let trimmed = title.trim();
                        if trimmed.is_empty() {
                            self.tab_dynamic_titles.borrow_mut().remove(&tab_id);
                        } else {
                            self.tab_dynamic_titles
                                .borrow_mut()
                                .insert(tab_id, trimmed.to_string());
                        }
                    }
                    miaominal_terminal::TerminalEvent::ResetTitle => {
                        self.tab_dynamic_titles.borrow_mut().remove(&tab_id);
                    }
                    miaominal_terminal::TerminalEvent::CurrentDirectoryChanged(dir) => {
                        let trimmed = dir.trim();
                        if !trimmed.is_empty() {
                            self.tab_current_directories
                                .borrow_mut()
                                .insert(tab_id, trimmed.to_string());
                        }
                    }
                    miaominal_terminal::TerminalEvent::CursorBlinkingChange => {}
                }
            }
        }

        if let Some((profile_id, enabled, snapshot)) = monitor_snapshot {
            self.apply_profile_monitor_snapshot(&profile_id, tab_id, enabled, snapshot);
        }
        if let Some((profile_id, enabled, error)) = monitor_error {
            self.apply_profile_monitor_error(&profile_id, tab_id, enabled, error);
        }
        if let Some(profile_id) = record_connected_profile_id {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            outcome.connected_profile = Some((profile_id, now));
        }
        if let Some(commands) = close_connection_test_commands {
            let _ = commands.close();
        }

        Some(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{SessionMonitoringState, SessionTabState};
    use super::*;
    use crate::ui::features::session::SessionSftpProgressLayoutState;
    use miaominal_ssh::{SessionCommand, session_channels};
    use miaominal_terminal::TerminalState;
    use tokio::sync::mpsc;

    fn connection_test_controller() -> (SessionController, TabId) {
        let controller = SessionController::new_for_test();
        let tab_id = TabId::new(7);
        controller.insert_tab(
            tab_id,
            SessionTabState {
                profile_id: "profile-a".to_string(),
                port_forward_rule_id: None,
                rdp: None,
                terminal: TerminalState::default(),
                connection_state: SessionConnectionState::Connecting,
                progress: Default::default(),
                preserved_history_popup_hidden: false,
                pending_profile: None,
                commands: None,
                bytes_in: 0,
                bytes_out: 0,
                pending_host_key: None,
                pending_host_key_request_id: 0,
                pending_keyboard_interactive: None,
                pending_keyboard_interactive_request_id: 0,
                reconnect_task: None,
                reconnect_attempt: 0,
                has_activity: false,
                monitoring: SessionMonitoringState::new(false),
                purpose: SessionPurpose::ConnectionTest,
                port_forward_revision: 0,
                port_forward_log_len: 0,
                sftp_progress_layout: SessionSftpProgressLayoutState::default(),
                local_terminal: false,
                owner_route: None,
            },
        );
        (controller, tab_id)
    }

    fn assert_connection_test_removal(outcome: &SessionEventOutcome) {
        assert!(matches!(
            outcome.removal,
            Some(SessionEventTabRemoval::ConnectionTest { .. })
        ));
    }

    fn local_terminal_controller() -> (SessionController, TabId) {
        let controller = SessionController::new_for_test();
        let tab_id = TabId::new(8);
        controller.insert_tab(
            tab_id,
            SessionTabState {
                profile_id: "local-a".to_string(),
                port_forward_rule_id: None,
                rdp: None,
                terminal: TerminalState::default(),
                connection_state: SessionConnectionState::Ready,
                progress: Default::default(),
                preserved_history_popup_hidden: false,
                pending_profile: None,
                commands: None,
                bytes_in: 0,
                bytes_out: 0,
                pending_host_key: None,
                pending_host_key_request_id: 0,
                pending_keyboard_interactive: None,
                pending_keyboard_interactive_request_id: 0,
                reconnect_task: None,
                reconnect_attempt: 0,
                has_activity: false,
                monitoring: SessionMonitoringState::new(false),
                purpose: SessionPurpose::Terminal,
                port_forward_revision: 0,
                port_forward_log_len: 0,
                sftp_progress_layout: SessionSftpProgressLayoutState::default(),
                local_terminal: true,
                owner_route: None,
            },
        );
        (controller, tab_id)
    }

    fn terminal_text(terminal: &TerminalState) -> String {
        terminal
            .snapshot(false)
            .cells
            .iter()
            .map(|row| row.iter().map(|cell| cell.character).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn pending_ssh() -> (SessionController, TabId) {
        use miaominal_core::profile::SessionProfile;

        let controller = SessionController::new_for_test();
        let id = TabId::new(1);
        let (_, tab) = SessionController::build_pending_tab(
            id,
            SessionProfile::blank("ssh", 0),
            TerminalState::default(),
            false,
        );
        controller.insert_tab(id, tab);
        (controller, id)
    }

    #[test]
    fn ssh_error_then_close_keeps_the_original_failure_until_retry() {
        let (controller, id) = pending_ssh();
        let failed = controller
            .apply_session_event(
                id,
                SessionEvent::Error("shell rejected".into()),
                false,
                "ssh",
            )
            .unwrap();
        let expected = Some(i18n::string("session.workspace.connection_failed"));
        assert_eq!(failed.tab_status, expected);
        assert!(controller.shows_terminal_failure(id));
        assert!(failed.notification.is_some());
        let end = controller.tab(id).unwrap().progress.finished.unwrap();
        let closed = controller
            .apply_session_event(id, SessionEvent::Closed, false, "ssh")
            .unwrap();
        assert_eq!(closed.tab_status, expected);
        let mut tab = controller.tab_mut(id).unwrap();
        let progress = &tab.progress;
        assert_eq!(tab.progress.finished, Some(end));
        assert_eq!(progress.stage.phase, SessionPhase::Failed);
        assert!(
            matches!(&tab.connection_state, SessionConnectionState::Failed { error, .. } if error == "shell rejected")
        );
        assert!(tab.is_terminal_read_only());
        assert!(tab.uses_blocking_placeholder());
        assert!(!tab.preserves_terminal_history());
        assert!(terminal_text(&tab.terminal).trim().is_empty());
        tab.hide_preserved_history_popup();
        assert!(tab.shows_terminal_failure());
        tab.set_connection_state(SessionConnectionState::Connecting);
        let retry = &tab.progress;
        assert!(!retry.reconnecting);
        assert!(retry.retry);
        assert!(tab.progress.finished.is_none());
        assert_eq!(retry.stage.phase, SessionPhase::Connecting);
    }

    #[gpui_kit::test]
    fn failed_terminal_opening_shows_inline_actions_without_a_history_dialog(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::ui::contracts::SessionTabDescriptor;
        use gpui_kit::{
            Entity, IntoElement, Render, Styled, Window, div, prelude::*, test::TestWindowExt as _,
        };
        use miaominal_core::profile::{ProfileKind, SessionProfile};

        const ERROR: &str = "failed to connect to [::1]:22: Connection refused (os error 61)";
        struct Pane(Entity<SessionController>, SessionTabDescriptor);
        impl Render for Pane {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.0.update(cx, |controller, cx| {
                    assert!(
                        controller
                            .render_session_history_banner(&self.1, cx)
                            .is_none()
                    );
                    div()
                        .size_full()
                        .children(controller.render_session_placeholder(&self.1, false, window, cx))
                })
            }
        }

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
        });
        for kind in [ProfileKind::Ssh, ProfileKind::Telnet, ProfileKind::Local] {
            let id = TabId::new(1);
            let (view, cx) = cx.add_window_view(|_, cx| {
                let mut profile = if kind == ProfileKind::Local {
                    SessionProfile::blank_local("studio", 0)
                } else {
                    SessionProfile::blank("studio", 0)
                };
                profile.kind = kind;
                let owner = cx
                    .new(|_| SessionController::new_for_test_with_profiles(vec![profile.clone()]));
                let (tab, payload) = SessionController::build_pending_tab(
                    id,
                    profile,
                    TerminalState::default(),
                    false,
                );
                let controller = owner.read(cx);
                controller.insert_tab(id, payload);
                Pane(owner, tab)
            });
            cx.update(|window, cx| {
                window.render_frame(cx);
                window.find(("connection-opening", id.raw()));
                let controller = view.read(cx).0.read(cx);
                controller
                    .apply_session_event(id, SessionEvent::Error(ERROR.into()), false, "studio")
                    .unwrap();
                controller
                    .apply_session_event(id, SessionEvent::Closed, false, "studio")
                    .unwrap();
                assert!(controller.shows_terminal_error_inline(id));
                window.render_frame(cx);
                window.find(("connection-opening-failure", id.raw()));
                window.click("session-copy-error-1", cx);
                assert_eq!(
                    cx.read_from_clipboard()
                        .and_then(|item| item.text())
                        .as_deref(),
                    Some(ERROR)
                );
                window.click("session-reconnect-1", cx);
                let controller = view.read(cx).0.read(cx);
                assert!(controller.is_opening_terminal(id));
                assert!(!controller.shows_terminal_failure(id));
                {
                    let session = controller.tab(id).unwrap();
                    assert!(session.progress.retry);
                    assert_eq!(session.pending_profile.as_ref().unwrap().kind, kind);
                }
                window.render_frame(cx);
                window.find(("connection-opening", id.raw()));
                view.read(cx)
                    .0
                    .read(cx)
                    .apply_session_event(
                        id,
                        SessionEvent::Connected("studio".into()),
                        false,
                        "studio",
                    )
                    .unwrap();
                window.render_frame(cx);
                assert!(window.try_find(("connection-opening", id.raw())).is_none());
                assert!(
                    window
                        .try_find(("connection-opening-failure", id.raw()))
                        .is_none()
                );
            });
        }
    }

    #[gpui_kit::test]
    fn failed_reconnect_keeps_history_interactive_and_retries_in_place(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::ui::{components::button::Button, contracts::SessionTabDescriptor};
        use gpui_kit::{
            Entity, IntoElement, Render, Styled, Window, div, prelude::*, test::TestWindowExt as _,
        };
        use miaominal_core::profile::{ProfileKind, SessionProfile};
        use std::{cell::Cell, rc::Rc};

        const ERROR: &str = "failed to connect to [::1]:22: Connection refused (os error 61)";
        struct Pane(
            Entity<SessionController>,
            SessionTabDescriptor,
            Rc<Cell<bool>>,
        );
        impl Render for Pane {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let clicked = self.2.clone();
                self.0.update(cx, |controller, cx| {
                    div()
                        .w(gpui_kit::px(390.))
                        .h_full()
                        .relative()
                        .child(
                            Button::new("history")
                                .label("history")
                                .on_click(move |_, _, _| clicked.set(true)),
                        )
                        .children(controller.render_session_placeholder(&self.1, false, window, cx))
                        .children(controller.render_session_history_banner(&self.1, cx))
                })
            }
        }

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
        });
        for kind in [ProfileKind::Ssh, ProfileKind::Telnet] {
            let id = TabId::new(2);
            let (view, cx) = cx.add_window_view(|_, cx| {
                let mut profile = SessionProfile::blank("studio", 0);
                profile.kind = kind;
                let owner = cx
                    .new(|_| SessionController::new_for_test_with_profiles(vec![profile.clone()]));
                let (tab, payload) = SessionController::build_pending_tab(
                    id,
                    profile,
                    TerminalState::default(),
                    false,
                );
                owner.update(cx, |controller, cx| {
                    controller.insert_tab(id, payload);
                    {
                        let mut session = controller.tab_mut(id).unwrap();
                        session.pending_profile = None;
                        session.terminal.push_text("before interruption");
                        session.set_connection_state(SessionConnectionState::Ready);
                        session.set_connection_state(SessionConnectionState::Connecting);
                        session.reconnect_attempt = super::super::MAX_RECONNECT_ATTEMPTS;
                    }
                    controller.schedule_reconnect(id, ERROR.into(), cx);
                });
                Pane(owner, tab, Rc::new(Cell::new(false)))
            });
            cx.update(|window, cx| {
                window.render_frame(cx);
                let owner = view.read(cx).0.clone();
                assert!(owner.read(cx).tab(id).unwrap().is_terminal_read_only());
                assert!(window.try_find("session-copy-error-2").is_none());
                assert!(window.try_find("reconnect-copy-2").is_none());
                window.click("history", cx);
                assert!(view.read(cx).2.get());
                let retry = window.find("session-reconnect-2").bounds();
                window.click("reconnect-details-2", cx);
                window.render_frame(cx);
                assert_eq!(window.find("session-reconnect-2").bounds(), retry);
                window.click("reconnect-copy-2", cx);
                assert_eq!(
                    cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
                    Some(ERROR)
                );
                window.click("reconnect-details-2", cx);
                window.render_frame(cx);
                assert!(window.try_find("reconnect-copy-2").is_none());
                window.click("session-reconnect-2", cx);
                window.render_frame(cx);
                assert!(
                    owner
                        .read(cx)
                        .tab(id)
                        .unwrap()
                        .terminal_reconnect_in_progress()
                );
                assert!(!owner.read(cx).is_opening_terminal(id));
                owner.update(cx, |controller, cx| {
                    controller
                        .apply_session_event(id, SessionEvent::Error(ERROR.into()), false, "studio")
                        .unwrap();
                    cx.notify();
                });
                window.render_frame(cx);
                window.click("session-hide-2", cx);
                window.render_frame(cx);
                assert!(window.try_find("reconnect-details-2").is_none());
                window.click("session-reconnect-fab-2", cx);
                let session = owner.read(cx).tab(id).unwrap();
                assert!(session.terminal_reconnect_in_progress());
                assert!(session.pending_profile.is_some());
                assert!(terminal_text(&session.terminal).contains("before interruption"));
            });
        }
    }

    #[test]
    fn ssh_close_before_ready_is_distinct_from_disconnect_after_ready() {
        for ready in [false, true] {
            let (controller, id) = pending_ssh();
            if ready {
                controller
                    .apply_session_event(id, SessionEvent::Connected("ssh".into()), false, "ssh")
                    .unwrap();
            }
            controller
                .apply_session_event(id, SessionEvent::Closed, false, "ssh")
                .unwrap();
            let tab = controller.tab(id).unwrap();
            let progress = &tab.progress;
            assert!(tab.progress.finished.is_some());
            if ready {
                assert_eq!(progress.stage.phase, SessionPhase::Ready);
                assert_eq!(tab.connection_state, SessionConnectionState::Disconnected);
            } else {
                assert_eq!(progress.stage.phase, SessionPhase::Failed);
                assert!(matches!(
                    tab.connection_state,
                    SessionConnectionState::Failed {
                        status: Some(SessionFailureStatus::Closed),
                        ..
                    }
                ));
            }
        }
    }

    #[test]
    fn ssh_progress_tracks_hops_and_waits_for_connected_to_show_success() {
        use miaominal_ssh::{SessionHop, SessionPhaseChange};
        let (controller, id) = pending_ssh();
        assert!(controller.is_opening_terminal(id));
        let phase = |phase, index| {
            let change = SessionPhaseChange {
                phase,
                hop: Some(SessionHop::new("jump", index, 2)),
            };
            controller
                .apply_session_event(id, SessionEvent::Phase(change), false, "ssh")
                .unwrap()
        };
        for (stage, index) in [
            (SessionPhase::Connecting, 1),
            (SessionPhase::WaitingForTrust, 1),
            (SessionPhase::WaitingForAuthentication, 1),
            (SessionPhase::OpeningShell, 2),
        ] {
            let outcome = phase(stage, index);
            assert!(outcome.should_notify);
            let session = controller.tab(id).unwrap();
            let progress = &session.progress;
            assert_eq!(progress.stage.phase, stage);
            assert_eq!(progress.stage.hop.as_ref().unwrap().index, index);
            assert_eq!(outcome.tab_status, Some(progress.label()));
            assert!(progress.label().contains(&format!("{index}/2")));
        }
        assert!(!phase(SessionPhase::Ready, 2).should_notify);
        assert!(controller.tab(id).unwrap().progress.finished.is_none());
        controller
            .apply_session_event(id, SessionEvent::Connected("ssh".into()), false, "ssh")
            .unwrap();
        assert!(!controller.is_opening_terminal(id));
        assert!(!phase(SessionPhase::Connecting, 1).should_notify);
        let mut tab = controller.tab_mut(id).unwrap();
        let progress = &tab.progress;
        assert!(tab.progress.finished.is_some());
        assert_eq!(progress.stage.phase, SessionPhase::Ready);
        assert_eq!(
            progress.label(),
            i18n::string("session.workspace.connected")
        );
        tab.set_connection_state(SessionConnectionState::Connecting);
        let retry = &tab.progress;
        assert_eq!(retry.stage.phase, SessionPhase::Connecting);
        assert!(retry.stage.hop.is_none() && tab.progress.finished.is_none());
    }

    #[gpui_kit::test]
    fn local_terminal_reveals_the_shell_after_the_shared_opening_animation(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::ui::contracts::SessionTabDescriptor;
        use gpui_kit::{
            AppContext as _, Entity, IntoElement, Render, Window, div, test::TestWindowExt as _,
        };
        use miaominal_core::profile::SessionProfile;

        struct Pane(Entity<SessionController>, SessionTabDescriptor);
        impl Render for Pane {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.0.update(cx, |owner, cx| {
                    let overlay = owner.render_session_placeholder(&self.1, true, window, cx);
                    let starting = owner.is_opening_terminal(self.1.id());
                    assert_eq!(overlay.is_some(), starting || !cx.reduce_motion());
                });
                div()
            }
        }
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(false);
        });
        let id = TabId::new(1);
        let (view, cx) = cx.add_window_view(|_, cx| {
            let profile = SessionProfile::blank_local("local", 0);
            let owner = cx.new(|_| SessionController::new_for_test());
            let (tab, payload) =
                SessionController::build_pending_tab(id, profile, TerminalState::default(), false);
            let controller = owner.read(cx);
            controller.insert_tab(id, payload);
            assert!(controller.is_opening_terminal(id));
            let session = controller.tab(id).unwrap();
            assert_eq!(
                session.opening_label(),
                i18n::string("tabs.initial.local_terminal_starting")
            );
            drop(session);
            Pane(owner, tab)
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            let controller = view.read(cx).0.read(cx);
            controller
                .apply_session_event(id, SessionEvent::Connected("zsh".into()), false, "local")
                .unwrap();
            assert!(!controller.is_opening_terminal(id));
            assert_eq!(
                controller.tab(id).unwrap().opening_label(),
                i18n::string("session.status.local_running")
            );
            window.render_frame(cx);
            cx.set_reduce_motion(true);
            window.render_frame(cx);
        });
    }

    #[test]
    fn telnet_tracks_connection_and_reveals_only_after_connected() {
        use miaominal_core::profile::{ProfileKind, SessionProfile};
        let controller = SessionController::new_for_test();
        let id = TabId::new(1);
        let mut profile = SessionProfile::blank("telnet", 0);
        profile.kind = ProfileKind::Telnet;
        let (descriptor, tab) =
            SessionController::build_pending_tab(id, profile, TerminalState::default(), true);
        controller.insert_tab(id, tab);
        assert!(controller.is_opening_terminal(id));
        let connecting = i18n::string("session.workspace.connecting_to_host");
        assert_eq!(descriptor.status(), connecting);
        let phase = controller
            .apply_session_event(
                id,
                SessionEvent::Phase(miaominal_ssh::SessionPhaseChange {
                    phase: SessionPhase::Connecting,
                    hop: Some(miaominal_ssh::SessionHop::new("telnet", 1, 1)),
                }),
                false,
                "telnet",
            )
            .unwrap();
        assert_eq!(phase.tab_status, Some(connecting));
        {
            let session = controller.tab(id).unwrap();
            assert!(session.uses_blocking_placeholder());
            assert!(session.progress.finished.is_none());
            assert!(!session.monitoring.auto_collect_enabled);
        }
        controller
            .apply_session_event(
                id,
                SessionEvent::Connected("telnet".into()),
                false,
                "telnet",
            )
            .unwrap();
        let session = controller.tab(id).unwrap();
        assert!(!session.uses_blocking_placeholder());
        assert!(session.progress.finished.is_some());
        assert_eq!(
            session.opening_label(),
            i18n::string("session.workspace.connected")
        );
    }

    #[test]
    fn local_process_exit_records_status_marker_and_notification() {
        let (controller, tab_id) = local_terminal_controller();

        let outcome = controller
            .apply_session_event(
                tab_id,
                SessionEvent::Exited {
                    exit_code: 7,
                    signal: None,
                },
                false,
                "Local",
            )
            .expect("local exit should be applied");

        let session = controller.tab(tab_id).expect("local tab should exist");
        assert_eq!(
            session.connection_state,
            SessionConnectionState::Exited {
                exit_code: 7,
                signal: None,
            }
        );
        assert_eq!(
            outcome.tab_status,
            Some(i18n::string_args(
                "session.status.local_exited",
                &[("code", "7")]
            ))
        );
        let notification = outcome
            .notification
            .as_ref()
            .expect("abnormal exit should notify");
        assert!(matches!(notification.tone, SessionNotificationTone::Error));
        let text = terminal_text(&session.terminal);
        assert!(text.contains(&i18n::string_args(
            "session.terminal.exited_marker",
            &[("code", "7")]
        )));
    }

    #[test]
    fn clean_local_process_exit_does_not_notify() {
        let (controller, tab_id) = local_terminal_controller();

        let outcome = controller
            .apply_session_event(
                tab_id,
                SessionEvent::Exited {
                    exit_code: 0,
                    signal: None,
                },
                false,
                "Local",
            )
            .expect("local exit should be applied");

        assert!(outcome.notification.is_none());
    }

    #[test]
    fn closed_after_local_exit_keeps_the_exit_status() {
        let (controller, tab_id) = local_terminal_controller();
        controller
            .apply_session_event(
                tab_id,
                SessionEvent::Exited {
                    exit_code: 3,
                    signal: None,
                },
                false,
                "Local",
            )
            .expect("local exit should be applied");

        let outcome = controller
            .apply_session_event(tab_id, SessionEvent::Closed, false, "Local")
            .expect("closed should be applied");

        let session = controller.tab(tab_id).expect("local tab should exist");
        assert_eq!(
            session.connection_state,
            SessionConnectionState::Exited {
                exit_code: 3,
                signal: None,
            }
        );
        assert!(outcome.tab_status.is_none());
        let text = terminal_text(&session.terminal);
        assert!(!text.contains(&i18n::string("session.terminal.closed_marker")));
    }

    #[test]
    fn local_session_errors_do_not_request_reconnect() {
        let (controller, tab_id) = local_terminal_controller();

        let outcome = controller
            .apply_session_event(
                tab_id,
                SessionEvent::Error("pty failed".into()),
                false,
                "Local",
            )
            .expect("local error should be applied");

        assert!(outcome.schedule_reconnect_error.is_none());
        let session = controller.tab(tab_id).expect("local tab should exist");
        assert!(matches!(
            session.connection_state,
            SessionConnectionState::Failed { .. }
        ));
    }

    #[test]
    fn coalesce_session_output_merges_consecutive_output() {
        let (sender, receiver) = mpsc::channel(4);
        let mut receiver = SessionEventReceiver::from(receiver);
        sender
            .try_send(SessionEvent::Output(b"b".to_vec()))
            .expect("output event should send");
        sender
            .try_send(SessionEvent::Output(b"c".to_vec()))
            .expect("output event should send");

        let (chunk, pending) = coalesce_session_output(b"a".to_vec(), &mut receiver);

        assert_eq!(chunk, b"abc");
        assert!(pending.is_none());
    }

    #[test]
    fn coalesce_session_output_preserves_next_non_output_event() {
        let (sender, receiver) = mpsc::channel(4);
        let mut receiver = SessionEventReceiver::from(receiver);
        sender
            .try_send(SessionEvent::Output(b"b".to_vec()))
            .expect("output event should send");
        sender
            .try_send(SessionEvent::Status("ready".into()))
            .expect("status event should send");

        let (chunk, pending) = coalesce_session_output(b"a".to_vec(), &mut receiver);

        assert_eq!(chunk, b"ab");
        assert!(matches!(pending, Some(SessionEvent::Status(status)) if status == "ready"));
    }

    #[test]
    fn connected_terminal_resends_latest_viewport_without_window_resize() {
        for local_terminal in [false, true] {
            let (controller, tab_id) = local_terminal_controller();
            let mut channels = session_channels();
            {
                let mut session = controller
                    .tab_mut(tab_id)
                    .expect("terminal tab should exist");
                session.local_terminal = local_terminal;
                session.connection_state = SessionConnectionState::Connecting;
                session.commands = Some(channels.connection.commands.clone());
            }

            assert!(
                controller
                    .resize_terminal_for_viewport(tab_id, 146, 46, true, true)
                    .0
            );
            // Simulate a pre-shell command consumer discarding the first resize.
            assert!(matches!(
                channels.commands.try_recv(),
                Ok(SessionCommand::Resize {
                    columns: 146,
                    lines: 46
                })
            ));
            assert!(channels.commands.try_recv().is_err());
            // Another frame with unchanged geometry does not issue a live resize.
            assert!(
                !controller
                    .resize_terminal_for_viewport(tab_id, 146, 46, true, true)
                    .0
            );
            assert!(channels.commands.try_recv().is_err());

            controller
                .apply_session_event(
                    tab_id,
                    SessionEvent::Connected("terminal".into()),
                    false,
                    "Terminal",
                )
                .expect("connected event should be applied");

            assert!(matches!(
                channels.commands.try_recv(),
                Ok(SessionCommand::Resize {
                    columns: 146,
                    lines: 46
                })
            ));
            assert!(channels.commands.try_recv().is_err());
            let session = controller.tab(tab_id).expect("terminal tab should exist");
            assert_eq!(session.connection_state, SessionConnectionState::Ready);
            assert_eq!(session.terminal.columns(), 146);
            assert_eq!(session.terminal.screen_lines(), 46);
        }
    }

    #[test]
    fn connected_connection_test_does_not_resize_an_unused_terminal() {
        let (controller, tab_id) = connection_test_controller();
        let mut channels = session_channels();
        controller
            .tab_mut(tab_id)
            .expect("connection test tab should exist")
            .commands = Some(channels.connection.commands.clone());

        controller
            .apply_session_event(
                tab_id,
                SessionEvent::Connected("profile-a".into()),
                false,
                "Test profile-a",
            )
            .expect("connected event should be applied");

        assert!(matches!(
            channels.commands.try_recv(),
            Ok(SessionCommand::Close)
        ));
        assert!(channels.commands.try_recv().is_err());
    }

    #[test]
    fn connection_test_reports_live_hop_and_waits_for_the_final_result() {
        use miaominal_ssh::{SessionHop, SessionPhaseChange};
        let (controller, id) = connection_test_controller();
        let phase = |phase| {
            controller
                .apply_session_event(
                    id,
                    SessionEvent::Phase(SessionPhaseChange {
                        phase,
                        hop: Some(SessionHop::new("jump", 1, 2)),
                    }),
                    false,
                    "ssh",
                )
                .unwrap()
        };
        let progress = phase(SessionPhase::WaitingForAuthentication);
        let text = progress.tab_status.unwrap();
        assert!(text.contains(&i18n::string("session.workspace.authenticating")));
        assert!(text.contains('1') && text.contains('2'));
        assert!(
            progress.should_notify && progress.removal.is_none() && progress.notification.is_none()
        );
        for status in [SessionPhase::Ready, SessionPhase::Failed] {
            let outcome = phase(status);
            assert!(
                outcome.tab_status.is_none()
                    && outcome.removal.is_none()
                    && outcome.notification.is_none()
            );
        }
    }

    #[test]
    fn connected_connection_test_requests_success_notification_and_removal() {
        let (controller, tab_id) = connection_test_controller();

        let outcome = controller
            .apply_session_event(
                tab_id,
                SessionEvent::Connected("profile-a".to_string()),
                false,
                "Test profile-a",
            )
            .expect("connection test tab should exist");

        let notification = outcome
            .notification
            .as_ref()
            .expect("successful connection test should notify");
        assert!(matches!(
            notification.tone,
            SessionNotificationTone::Success
        ));
        assert_eq!(notification.id, format!("connection-test-success-{tab_id}"));
        assert_connection_test_removal(&outcome);
    }

    #[test]
    fn failed_connection_test_requests_error_notification_and_removal() {
        let (controller, tab_id) = connection_test_controller();

        let outcome = controller
            .apply_session_event(
                tab_id,
                SessionEvent::Error("authentication failed".to_string()),
                false,
                "Test profile-a",
            )
            .expect("connection test tab should exist");

        let notification = outcome
            .notification
            .as_ref()
            .expect("failed connection test should notify");
        assert!(matches!(notification.tone, SessionNotificationTone::Error));
        assert_eq!(notification.id, format!("session-failure-{tab_id}"));
        assert_connection_test_removal(&outcome);
    }

    #[test]
    fn prematurely_closed_connection_test_requests_error_notification_and_removal() {
        let (controller, tab_id) = connection_test_controller();

        let outcome = controller
            .apply_session_event(tab_id, SessionEvent::Closed, false, "Test profile-a")
            .expect("connection test tab should exist");

        let notification = outcome
            .notification
            .as_ref()
            .expect("prematurely closed connection test should notify");
        assert!(matches!(notification.tone, SessionNotificationTone::Error));
        assert_eq!(notification.id, format!("connection-test-failure-{tab_id}"));
        assert_connection_test_removal(&outcome);
    }
}

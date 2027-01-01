use super::*;
use super::{
    AgentController, ChatPanelView, PendingChatSessionDeleteState, PendingChatSessionRenameState,
    SessionAgentState,
};
use crate::ui::i18n;
use gpui_kit::{Context, Window};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
struct BranchDraft {
    text: String,
    attachments: Vec<miaominal_core::chat_attachment::ChatAttachment>,
    references: Vec<String>,
    submit: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui::features::agent) enum BranchAction {
    Retry,
    Continue,
    Fork,
}

fn is_branch(config: &serde_json::Value) -> bool {
    config["branch"]["parent"]
        .as_str()
        .is_some_and(|s| !s.is_empty())
}

impl AgentController {
    pub(in crate::ui::features::agent) fn branch_title(title: &str, branch: bool) -> &str {
        // Earlier builds appended an arrow every time a session was forked.
        if branch {
            title.trim_end_matches(" ↗")
        } else {
            title
        }
    }

    /// Preserve write order even when a user sends, switches conversations
    /// and then returns before the background DB connection has opened.
    pub(super) fn save_text_field(
        &mut self,
        id: String,
        field: &'static str,
        values: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = &self.chat_service else {
            return;
        };
        let connect = service.background_connection();
        let previous = self.metadata_write.take();
        self.metadata_write = Some(cx.spawn(async move |this, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut masked = values
                        .iter()
                        .map(|v| miaominal_agent::toolkit::shape::redact_external(v));
                    let value = if field == "draft" {
                        masked.next().unwrap_or_default().into()
                    } else {
                        serde_json::to_value(masked.collect::<Vec<_>>())?
                    };
                    connect()?.set_session_field(&id, field, value)
                })
                .await;
            if let Err(error) = result {
                let _ = this.update(cx, |_, cx| cx.emit(AppCommand::Feedback(error.to_string())));
            }
        }));
    }

    pub(super) fn schedule_draft_save(&mut self, cx: &mut Context<Self>) {
        if self.session_agent().editing_question() {
            return;
        }
        let generation = self.history_load;
        let owner = self.session_agent().session_id.clone();
        self.draft_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(500))
                .await;
            let _ = this.update(cx, |c, cx| {
                if generation != c.history_load || c.session_agent().session_id != owner {
                    return;
                }
                let value = c.forms.prompt_input.read(cx).value().to_string();
                if owner.is_none() && value.is_empty() {
                    return;
                }
                let id = c.ensure_foreground_session(cx);
                c.save_text_field(id, "draft", vec![value], cx);
            });
        }));
    }

    pub(in crate::ui::features::agent) fn choose_model(
        &mut self,
        mut selection: miaominal_settings::ModelSelection,
        settings: &crate::ui::contracts::preferences::AgentPreferencesPort,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let snapshot = settings.snapshot(cx);
        let Some((_, resolved)) = snapshot.selected(Some(&selection)) else {
            cx.emit(AppCommand::Feedback(i18n::string(
                "workspace.panel.agent.provider_missing",
            )));
            return;
        };
        selection.reasoning_effort = selection
            .reasoning_effort
            .filter(|l| resolved.reasoning.accepts(*l));
        let state = &mut self.runtime.get_mut().foreground;
        if let (Some(id), Some(service)) = (&state.session_id, &self.chat_service)
            && let Err(error) = service.save_model_selection(id, &selection)
        {
            cx.emit(AppCommand::Feedback(error.to_string()));
            return;
        }
        state.selection = Some(selection.clone());
        if let Some((used, _)) = state.context_usage {
            state.context_usage = Some((used, resolved.context_window));
        }
        self.model_picker = false;
        self.recent_models
            .retain(|s| s.provider_id != selection.provider_id || s.model_id != selection.model_id);
        self.recent_models.insert(0, selection.clone());
        self.recent_models.truncate(4);
        settings.remember(selection, cx);
        window.focus(&self.forms.prompt_input.focus_handle(cx), cx);
        cx.notify();
    }

    pub(in crate::ui) fn toggle_pin(&mut self, id: String, cx: &mut Context<Self>) {
        let pinned = !self.pins.contains(&id);
        if let Some(service) = &self.chat_service {
            if let Err(err) = service.set_session_field(&id, "pinned", pinned.into()) {
                cx.emit(AppCommand::Feedback(err.to_string()));
                return;
            }
        }
        if pinned {
            self.pins.insert(id);
        } else {
            self.pins.remove(&id);
        }
        cx.notify();
    }

    pub(in crate::ui::features::agent) fn toggle_archive(
        &mut self,
        id: String,
        cx: &mut Context<Self>,
    ) {
        let archive = !self.workspace.archived.contains(&id);
        if archive
            && self.runtime.borrow().session(&id).is_some_and(|s| {
                s.is_busy()
                    || s.has_tool_call_waiting_for_confirmation()
                    || s.active_ask_user_tool_call().is_some()
            })
        {
            cx.emit(AppCommand::Feedback(i18n::string(
                "agent.flow.archive_busy",
            )));
            return;
        }
        if let Some(service) = &self.chat_service
            && let Err(err) = service.set_session_field(&id, "archived", archive.into())
        {
            cx.emit(AppCommand::Feedback(err.to_string()));
            return;
        }
        if archive {
            self.workspace.archived.insert(id);
        } else {
            self.workspace.archived.remove(&id);
        }
        cx.notify();
    }

    pub(in crate::ui) fn session_badge(&self, id: &str) -> Option<&'static str> {
        let store = self.runtime.borrow();
        let s = store.session(id)?;
        if s.active_ask_user_tool_call().is_some() {
            Some("agent.flow.answer")
        } else if s.last_error.is_some() {
            Some("agent.flow.failed")
        } else if s.unread && !s.is_busy() {
            Some("agent.flow.unread")
        } else {
            None
        }
    }

    pub(super) fn load_history_flags(&self, cx: &mut Context<Self>) {
        if let Some(connect) = self
            .chat_service
            .as_ref()
            .map(|s| s.background_connection())
        {
            let ids = self
                .chat_sessions
                .iter()
                .map(|s| s.id.clone())
                .collect::<Vec<_>>();
            let original = self.pins.clone();
            let old_archive = self.workspace.archived.clone();
            let generation = self.workspace.storage_generation;
            cx.spawn(async move |this, cx| {
                let flags = cx
                    .background_executor()
                    .spawn(async move {
                        let service = connect().ok()?;
                        let mut archived = std::collections::HashSet::new();
                        let mut pins = std::collections::HashSet::new();
                        let mut branches = std::collections::HashSet::new();
                        for id in ids {
                            let Some(config) = service
                                .load_session_config(&id)
                                .ok()
                                .flatten()
                                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                            else {
                                continue;
                            };
                            if config["archived"] == true {
                                archived.insert(id.clone());
                            }
                            if config["pinned"] == true {
                                pins.insert(id.clone());
                            }
                            if is_branch(&config) {
                                branches.insert(id);
                            }
                        }
                        Some((pins, branches, archived))
                    })
                    .await;
                if let Some((pins, branches, archived)) = flags {
                    let _ = this.update(cx, |c, cx| {
                        if c.workspace.storage_generation != generation {
                            return;
                        }
                        if c.workspace.archived == old_archive {
                            c.workspace.archived = archived;
                        }
                        if c.pins == original {
                            c.pins = pins;
                        }
                        c.branches = branches;
                        cx.notify();
                    });
                }
            })
            .detach();
        }
    }

    pub(in crate::ui) fn show_chat_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release_conversation_view(cx);
        self.clear_conversation_search_state(cx);
        self.stash_foreground_session(cx);
        self.refresh_chat_sessions(cx);
        self.history_load += 1;
        self.model_picker = false;
        self.load_history_flags(cx);
        self.runtime.get_mut().foreground = SessionAgentState {
            panel_view: ChatPanelView::SessionList,
            agent_mode: self.preferred_agent_mode,
            ..Default::default()
        };
        self.clear_prompt_input(window, cx);
        self.reset_session_filter(cx);
        self.forms.editing_title = false;
        cx.notify();
    }

    pub(in crate::ui) fn start_new_conversation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.release_conversation_view(cx);
        self.reset_conversation_search(cx);
        self.stash_foreground_session(cx);
        self.history_load += 1;
        self.reset_foreground_chat(window, cx);
        cx.emit(AppCommand::Feedback(i18n::string(
            "workspace.panel.agent.new_chat_started",
        )));
        cx.notify();
    }

    pub(in crate::ui) fn toggle_summary(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.runtime.get_mut().foreground;
        s.show_summary = !s.show_summary;
        cx.notify();
    }

    pub(in crate::ui::features::agent) fn branch_at(
        &mut self,
        index: usize,
        action: BranchAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (parent, id, question, attachments, references, targets, has_tools) = {
            let state = self.session_agent();
            if state.is_busy() || state.unsaved > 0 || state.editing_question() {
                return;
            }
            let Some(parent) = state.session_id.clone() else {
                return;
            };
            let Some(row) = state.messages.get(index) else {
                return;
            };
            let Some(user) = state.messages[..=index]
                .iter()
                .rev()
                .find(|m| m.role == SessionAgentMessageRole::User)
            else {
                return;
            };
            let mutates = state
                .messages
                .iter()
                .any(|m| m.trace.turn == row.trace.turn && m.tool_call.is_some());
            let targets = row.trace.meta.targets.clone();
            (
                parent,
                row.trace.id.clone(),
                user.content.clone(),
                user.attachments.to_vec(),
                user.trace.references.to_vec(),
                targets,
                mutates,
            )
        };
        let Some(connect) = self
            .chat_service
            .as_ref()
            .map(|s| s.background_connection())
        else {
            cx.emit(AppCommand::Feedback(i18n::string("agent.flow.unsaved")));
            return;
        };
        let child = uuid::Uuid::new_v4().to_string();
        let keep = action != BranchAction::Retry;
        let source = parent.clone();
        let target = child.clone();
        let job = cx.background_executor().spawn(async move {
            connect()?.fork_session(&source, &target, &id, keep, unix_timestamp())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |c, window, cx| {
                if let Err(err) = result {
                    cx.emit(AppCommand::Feedback(err.to_string()));
                    return;
                }
                c.refresh_chat_sessions(cx);
                c.branches.insert(child.clone());
                if c.session_agent().session_id.as_ref() != Some(&parent)
                    || c.session_agent().is_busy()
                    || c.session_agent().editing_question()
                {
                    return;
                }
                let safe_auto = action == BranchAction::Retry
                    && !has_tools
                    && targets.is_empty()
                    && references.is_empty()
                    && c.capture_execution_context().is_none();
                let value = match action {
                    BranchAction::Retry => question,
                    BranchAction::Continue => i18n::string("agent.flow.continue_prompt"),
                    BranchAction::Fork => String::new(),
                };
                c.open_saved_session(
                    child,
                    window,
                    cx,
                    Some(BranchDraft {
                        text: value,
                        attachments: if keep { vec![] } else { attachments },
                        references: if action == BranchAction::Fork {
                            vec![]
                        } else {
                            references
                        },
                        submit: safe_auto,
                    }),
                );
            });
        })
        .detach();
    }

    pub(in crate::ui) fn open_chat_session(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace.drawer = false;
        self.open_saved_session(id, window, cx, None)
    }

    fn open_saved_session(
        &mut self,
        session_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        branch: Option<BranchDraft>,
    ) {
        self.history_load += 1;
        let generation = self.history_load;
        self.release_conversation_view(cx);
        self.reset_conversation_search(cx);
        self.ensure_conversation_view(cx);

        if self.runtime.get_mut().foreground.session_id.as_deref() == Some(session_id.as_str()) {
            self.runtime.get_mut().foreground.panel_view = ChatPanelView::Conversation;
            cx.notify();
            return;
        }

        self.stash_foreground_session(cx);
        if self.workspace.active {
            self.runtime.get_mut().foreground.panel_view = ChatPanelView::Conversation;
        }
        if let Some(mut state) = self.runtime.get_mut().take_background_session(&session_id) {
            state.panel_view = ChatPanelView::Conversation;
            if self.workspace.active {
                state.context_preview = None;
            }
            state.unread = false;
            crate::ui::components::forms::set_textarea_value(
                &self.forms.prompt_input,
                state.draft.clone(),
                window,
                cx,
            );
            self.approval_input = None;
            self.runtime.get_mut().foreground = state;
            self.clear_conversation_search_state(cx);
            self.ensure_conversation_view(cx);
            cx.emit(AppCommand::Feedback(i18n::string(
                "workspace.panel.agent.messages.restored",
            )));
            cx.notify();
            return;
        }

        self.clear_prompt_input(window, cx);
        self.approval_input = None;
        if !self.chat_history_available() {
            cx.emit(AppCommand::Feedback(i18n::string(
                "workspace.panel.agent.messages.history_unavailable",
            )));
            return;
        }

        let Some(connect) = self
            .chat_service
            .as_ref()
            .map(|s| s.background_connection())
        else {
            cx.emit(AppCommand::Feedback(i18n::string("agent.flow.unsaved")));
            return;
        };
        let id = session_id.clone();
        let job = cx.background_executor().spawn(async move {
            let service = connect()?;
            let items = service.load_transcript(&id)?;
            let title = service.session_title(&id)?.filter(|t| !t.trim().is_empty());
            let selection = service.load_model_selection(&id)?;
            let config = service
                .load_session_config(&id)?
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .unwrap_or_default();
            let forked = is_branch(&config);
            let title = title
                .map(|s| Self::branch_title(&s, forked).to_owned())
                .filter(|s| !s.trim().is_empty());
            let draft = config["draft"].as_str().unwrap_or_default().to_string();
            let recovered: Vec<String> =
                serde_json::from_value(config["pending_text"].clone()).unwrap_or_default();
            Ok::<_, anyhow::Error>((items, title, selection, forked, draft, recovered))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |c, window, cx| {
                if c.history_load != generation
                    || c.session_agent().session_id.is_some()
                    || !c.forms.prompt_input.read(cx).value().is_empty()
                    || !c.session_agent().pending_attachments.is_empty()
                    || !c.session_agent().selected_at_targets.is_empty()
                {
                    return;
                }
                let (items, title, selection, forked, draft, recovered) = match result {
                    Ok(value) => value,
                    Err(error) => {
                        cx.emit(AppCommand::Feedback(i18n::string_args(
                            "workspace.panel.agent.messages.load_failed",
                            &[("error", &error.to_string())],
                        )));
                        return;
                    }
                };
                let just_forked = branch.is_some();
                if forked {
                    c.branches.insert(session_id.clone());
                }
                let BranchDraft {
                    text: draft,
                    attachments: pending_attachments,
                    references,
                    submit,
                } = branch.unwrap_or_else(|| BranchDraft {
                    text: draft,
                    ..Default::default()
                });
                let mut state = SessionAgentState {
                    selection: selection.or_else(|| c.settings().last_model_selection),
                    session_id: Some(session_id),
                    selected_at_targets: references,
                    title,
                    draft: draft.clone(),
                    recovered,
                    pending_attachments,
                    panel_view: ChatPanelView::Conversation,
                    agent_mode: c.preferred_agent_mode,
                    ..Default::default()
                };
                for item in &items {
                    state.apply_committed_item(item.clone(), false);
                }
                state.transcript_seed = Some(items);
                c.runtime.get_mut().foreground = state;
                c.ensure_conversation_view(cx);
                c.set_draft(draft, window, cx);
                if submit {
                    c.submit_session_agent_prompt(window, cx);
                } else {
                    cx.emit(AppCommand::Feedback(i18n::string(if just_forked {
                        "agent.flow.branch_review"
                    } else {
                        "workspace.panel.agent.messages.history_loaded"
                    })));
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::ui) fn request_chat_session_delete(
        &mut self,
        session_id: String,
        title: String,
        cx: &mut Context<Self>,
    ) {
        if self.session_is_busy(&session_id) {
            cx.emit(AppCommand::Feedback(i18n::string(
                "workspace.panel.agent.messages.stop_before_delete",
            )));
            return;
        }
        self.overlay_revisions.begin("chat-session-delete");
        self.pending_chat_session_delete =
            Some(PendingChatSessionDeleteState { session_id, title });
        cx.notify();
    }

    pub(in crate::ui) fn cancel_chat_session_delete(&mut self, cx: &mut Context<Self>) {
        if let Some(pending) = self.pending_chat_session_delete.take() {
            cx.emit(AppCommand::OverlayDismissed(self.overlay_snapshot(
                AgentOverlay::ChatSessionDelete(pending),
                cx.entity(),
                cx,
            )));
            cx.notify();
        }
    }

    pub(in crate::ui) fn confirm_chat_session_delete(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_chat_session_delete.take() else {
            return;
        };
        cx.emit(AppCommand::OverlayDismissed(self.overlay_snapshot(
            AgentOverlay::ChatSessionDelete(pending.clone()),
            cx.entity(),
            cx,
        )));
        self.delete_chat_session_and_runtime(&pending.session_id, window, cx);
    }

    pub(in crate::ui) fn request_chat_session_rename(
        &mut self,
        session_id: String,
        current_title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session_is_busy(&session_id) {
            return;
        }
        self.forms.rename_title_input = new_input_state(
            i18n::string("dialogs.chat_rename.title_label"),
            "",
            false,
            window,
            cx,
        );
        self.forms.rename_title_input.update(cx, |input, cx| {
            input.set_value(current_title.clone(), window, cx);
        });
        self.overlay_revisions.begin("chat-session-rename");
        self.pending_chat_session_rename = Some(PendingChatSessionRenameState {
            session_id,
            current_title,
        });
        cx.notify();
    }

    pub(in crate::ui) fn cancel_chat_session_rename(&mut self, cx: &mut Context<Self>) {
        if let Some(pending) = self.pending_chat_session_rename.take() {
            cx.emit(AppCommand::OverlayDismissed(self.overlay_snapshot(
                AgentOverlay::ChatSessionRename(pending),
                cx.entity(),
                cx,
            )));
            cx.notify();
        }
    }

    pub(in crate::ui) fn confirm_chat_session_rename(
        &mut self,
        new_title: String,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_chat_session_rename.take() else {
            return;
        };
        cx.emit(AppCommand::OverlayDismissed(self.overlay_snapshot(
            AgentOverlay::ChatSessionRename(pending.clone()),
            cx.entity(),
            cx,
        )));
        self.rename_chat_session_and_runtime(&pending.session_id, &new_title, cx);
    }

    pub(in crate::ui) fn session_is_busy(&self, session_id: &str) -> bool {
        let runtime = self.runtime.borrow();
        if runtime.foreground.session_id.as_deref() == Some(session_id) {
            runtime.foreground.is_busy()
        } else {
            runtime.background_session_is_busy(session_id)
        }
    }

    pub(in crate::ui) fn ensure_foreground_session(&mut self, _cx: &mut Context<Self>) -> String {
        if let Some(session_id) = self.runtime.get_mut().foreground.session_id.clone() {
            return session_id;
        }

        let session_id = uuid::Uuid::new_v4().to_string();
        if self.chat_history_available()
            && let Err(error) = self.create_chat_session(&session_id, unix_timestamp())
        {
            log::warn!("failed to create chat session: {error:?}");
        }
        if let (Some(service), Some(selection)) = (
            &self.chat_service,
            &self.runtime.get_mut().foreground.selection,
        ) && let Err(error) = service.save_model_selection(&session_id, selection)
        {
            _cx.emit(AppCommand::Feedback(error.to_string()));
        }
        self.runtime.get_mut().foreground.session_id = Some(session_id.clone());
        if self.workspace.active && self.chat_history_available() {
            self.refresh_chat_sessions(_cx);
        }
        session_id
    }

    pub(in crate::ui) fn update_session_title_for_session(
        &mut self,
        session_id: &str,
        title: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.runtime.get_mut().session_mut(session_id) else {
            return;
        };
        state.title = title.clone();
        if self.chat_history_available()
            && let Err(error) =
                self.rename_chat_session_record(session_id, title.as_deref().unwrap_or(""), cx)
        {
            log::warn!("failed to update chat title: {error:?}");
        }
        cx.notify();
    }

    pub(in crate::ui) fn refresh_chat_sessions(&mut self, cx: &mut Context<Self>) {
        let Some(chat_service) = self.chat_service.as_ref() else {
            self.chat_sessions.clear();
            cx.notify();
            return;
        };
        match chat_service.list_sessions() {
            Ok(sessions) => {
                self.chat_sessions = sessions;
                cx.notify();
            }
            Err(error) => log::warn!("failed to refresh chat sessions: {error:?}"),
        }
    }

    pub(in crate::ui) fn create_chat_session(
        &self,
        session_id: &str,
        now: i64,
    ) -> anyhow::Result<()> {
        self.chat_service
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("chat history unavailable"))?
            .create_session_v2(session_id, now)
    }

    fn delete_chat_session_and_runtime(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session_is_busy(session_id) {
            cx.emit(AppCommand::Feedback(i18n::string(
                "workspace.panel.agent.messages.stop_before_delete",
            )));
            return;
        }
        if !self.chat_history_available() {
            cx.emit(AppCommand::Feedback(i18n::string(
                "workspace.panel.agent.messages.history_unavailable",
            )));
            return;
        }
        if let Err(error) = self.delete_chat_session_record(session_id, cx) {
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "workspace.panel.agent.messages.delete_failed",
                &[("error", &error.to_string())],
            )));
            return;
        }

        if self.runtime.get_mut().foreground.session_id.as_deref() == Some(session_id) {
            self.history_load += 1;
            self.draft_timer = None;
            self.approval_input = None;
            self.reset_conversation_search(cx);
            self.reset_foreground_chat(window, cx);
        }
        self.workspace.archived.remove(session_id);
        self.branches.remove(session_id);
        self.runtime.get_mut().remove_background_session(session_id);
        cx.emit(AppCommand::Feedback(i18n::string(
            "workspace.panel.agent.messages.deleted",
        )));
        cx.notify();
    }

    fn rename_chat_session_and_runtime(
        &mut self,
        session_id: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        if self.session_is_busy(session_id) {
            return;
        }
        let new_title = title.trim().to_string();
        if new_title.is_empty() {
            return;
        }
        if !self.chat_history_available() {
            cx.emit(AppCommand::Feedback(i18n::string(
                "workspace.panel.agent.messages.history_unavailable",
            )));
            return;
        }
        if let Err(error) = self.rename_chat_session_record(session_id, &new_title, cx) {
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "workspace.panel.agent.messages.rename_failed",
                &[("error", &error.to_string())],
            )));
            return;
        }
        if let Some(state) = self.runtime.get_mut().session_mut(session_id) {
            state.title = Some(new_title);
        }
        cx.emit(AppCommand::Feedback(i18n::string(
            "workspace.panel.agent.messages.renamed",
        )));
        cx.notify();
    }

    fn delete_chat_session_record(
        &mut self,
        session_id: &str,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        self.chat_service
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("chat history unavailable"))?
            .delete_session(session_id)?;
        self.refresh_chat_sessions(cx);
        Ok(())
    }

    pub(in crate::ui) fn rename_chat_session_record(
        &mut self,
        session_id: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        self.chat_service
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("chat history unavailable"))?
            .update_session_title(session_id, title)?;
        self.refresh_chat_sessions(cx);
        Ok(())
    }

    fn reset_foreground_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_conversation_view(cx);
        reset_session_agent_state(
            &mut self.runtime.get_mut().foreground,
            self.preferred_agent_mode,
        );
        self.clear_prompt_input(window, cx);
        self.ensure_conversation_view(cx);
    }

    fn stash_foreground_session(&mut self, cx: &mut Context<Self>) {
        self.model_picker = false;
        let draft = self.forms.prompt_input.read(cx).value().to_string();
        let has_draft = !draft.is_empty()
            || !self.session_agent().pending_attachments.is_empty()
            || !self.session_agent().selected_at_targets.is_empty();
        if has_draft && self.session_agent().session_id.is_none() {
            self.ensure_foreground_session(cx);
        }
        self.draft_timer = None;
        if !self.session_agent().editing_question()
            && let Some(id) = self.runtime.get_mut().foreground.session_id.clone()
        {
            self.save_text_field(id, "draft", vec![draft.clone()], cx);
        }
        self.runtime.get_mut().foreground.draft = draft;
        let should_stash = {
            let runtime = self.runtime.borrow();
            let state = &runtime.foreground;
            state.session_id.is_some()
                && (has_draft || !state.messages.is_empty() || state.is_busy())
        };
        if !should_stash {
            self.runtime.get_mut().foreground.session_id = None;
            return;
        }
        self.release_conversation_view(cx);
        let runtime = self.runtime.get_mut();
        let session_id = runtime
            .foreground
            .session_id
            .clone()
            .expect("stashed agent session should have an id");
        let state = std::mem::take(&mut runtime.foreground);
        runtime.store_background_session(session_id, state);
    }
}

fn reset_session_agent_state(state: &mut SessionAgentState, agent_mode: ApprovalMode) {
    super::retire_session_agent_pty_leases(&std::mem::take(&mut state.turn_leases));
    *state = SessionAgentState::default();
    state.selection = miaominal_settings::current_settings().last_model_selection;
    state.panel_view = ChatPanelView::Conversation;
    state.agent_mode = agent_mode;
}

fn unix_timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_child_gets_a_branch_suffix() {
        assert!(!is_branch(&serde_json::json!({"latest_branch":"child"})));
        assert!(is_branch(&serde_json::json!({"branch":{"parent":"root"}})));
        assert_eq!(AgentController::branch_title("Check ↗ ↗", true), "Check");
        assert_eq!(AgentController::branch_title("Check ↗", false), "Check ↗");
    }

    #[test]
    fn new_conversation_keeps_the_last_agent_mode() {
        let mut state = SessionAgentState {
            session_id: Some("previous-session".into()),
            messages: vec![SessionAgentMessage::user("previous question")],
            agent_mode: ApprovalMode::Standard,
            engine_busy: true,
            ..Default::default()
        };

        reset_session_agent_state(&mut state, ApprovalMode::FullAuto);

        assert_eq!(state.agent_mode, ApprovalMode::FullAuto);
        assert!(state.session_id.is_none());
        assert!(state.messages.is_empty());
        assert!(!state.engine_busy);
        assert_eq!(state.panel_view, ChatPanelView::Conversation);
    }
}

use super::{
    AgentController, SessionAgentExecutionContext, SessionAgentMessageRole, SessionAgentState,
    trailing_at_mention_query,
};
use crate::ui::components::forms::set_textarea_value;
use gpui_kit::{App, Context, Focusable, Window};

const SESSION_AGENT_PROMPT_HISTORY_LIMIT: usize = 100;

/// Preserve the normal composer independently of the question being edited.
pub(super) struct QuestionEdit {
    pub item_id: String,
    pub draft: String,
    attachments: Vec<miaominal_core::chat_attachment::ChatAttachment>,
    references: Vec<String>,
    include_latest: bool,
    include_output: Option<bool>,
}

impl SessionAgentState {
    pub(super) fn record_prompt_history(&mut self, prompt: &str) {
        if prompt.trim().is_empty() {
            return;
        }

        if self
            .prompt_history
            .last()
            .is_some_and(|previous| previous == prompt)
        {
            self.prompt_history_cursor = None;
            self.prompt_history_draft = None;
            return;
        }

        self.prompt_history.push(prompt.to_string());
        if self.prompt_history.len() > SESSION_AGENT_PROMPT_HISTORY_LIMIT {
            let overflow = self.prompt_history.len() - SESSION_AGENT_PROMPT_HISTORY_LIMIT;
            self.prompt_history.drain(0..overflow);
        }
        self.prompt_history_cursor = None;
        self.prompt_history_draft = None;
    }

    fn begin_question_edit(&mut self, item_id: &str, draft: String) -> Option<String> {
        if self.is_busy() || self.editing.is_some() || self.unsaved > 0 || self.session_id.is_none()
        {
            return None;
        }
        let row = self.messages.get(self.engine_message_index(item_id)?)?;
        if row.role != SessionAgentMessageRole::User
            || !row.trace.committed
            || row.trace.id != item_id
        {
            return None;
        }
        self.editing = Some(QuestionEdit {
            item_id: item_id.into(),
            draft,
            attachments: std::mem::replace(&mut self.pending_attachments, row.attachments.to_vec()),
            references: std::mem::replace(
                &mut self.selected_at_targets,
                row.trace.references.to_vec(),
            ),
            include_latest: std::mem::take(&mut self.include_latest),
            include_output: self.include_output.take(),
        });
        self.context_preview = None;
        self.manual = None;
        self.draft_generation = self.draft_generation.wrapping_add(1);
        Some(row.content.clone())
    }

    pub(super) fn restore_question_draft(&mut self) {
        let Some(edit) = self.editing.take() else {
            return;
        };
        self.draft = edit.draft;
        self.pending_attachments = edit.attachments;
        self.selected_at_targets = edit.references;
        self.include_latest = edit.include_latest;
        self.include_output = edit.include_output;
        self.context_preview = None;
        self.draft_generation = self.draft_generation.wrapping_add(1);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum PromptHistoryDirection {
    Previous,
    Next,
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct AgentPromptDraft {
    pub(in crate::ui) prompt: String,
    pub(in crate::ui) has_pending_attachments: bool,
    pub(in crate::ui) target_names: Vec<String>,
}

#[derive(Debug, Clone)]
pub(in crate::ui) enum AgentPromptDraftOutcome {
    Busy,
    Empty,
    Ready(AgentPromptDraft),
}

impl AgentController {
    pub(in crate::ui::features::agent) fn edit_question(
        &mut self,
        item_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = self.forms.prompt_input.read(cx).value().to_string();
        let state = &mut self.runtime.get_mut().foreground;
        let Some(text) = state.begin_question_edit(item_id, draft) else {
            return;
        };
        self.draft_timer = None;
        if let (Some(id), Some(edit)) = (state.session_id.clone(), &state.editing) {
            let previous = edit.draft.clone();
            self.save_text_field(id, "draft", vec![previous], cx);
        }
        self.model_picker = false;
        self.replace_mention_text(text, window, cx);
        cx.notify();
    }

    pub(in crate::ui::features::agent) fn cancel_question_edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.runtime.get_mut().foreground;
        if state.is_busy() || !state.editing_question() {
            return;
        }
        state.restore_question_draft();
        let draft = state.draft.clone();
        self.replace_mention_text(draft, window, cx);
        cx.notify();
    }

    pub(in crate::ui) fn prompt_submission_draft(&self, cx: &App) -> AgentPromptDraftOutcome {
        let state = self.session_agent();
        if state.is_busy() {
            return AgentPromptDraftOutcome::Busy;
        }

        let prompt = self.forms.prompt_input.read(cx).value().trim().to_string();
        let has_pending_attachments = !state.pending_attachments.is_empty();
        if prompt.is_empty() && !has_pending_attachments {
            return AgentPromptDraftOutcome::Empty;
        }

        AgentPromptDraftOutcome::Ready(AgentPromptDraft {
            prompt,
            has_pending_attachments,
            target_names: state.selected_at_targets.clone(),
        })
    }

    pub(in crate::ui) fn capture_prompt_execution_context(&mut self) {
        let context = self.capture_execution_context();
        self.runtime.get_mut().foreground.active_exec_context = context;
    }

    pub(in crate::ui) fn record_prompt_submission_error(
        &mut self,
        message: String,
        clear_execution_context: bool,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.runtime.get_mut().foreground;
        if clear_execution_context {
            state.active_exec_context = None;
        }
        state.last_error = Some(message.clone());
        cx.emit(crate::ui::contracts::commands::AppCommand::Feedback(
            message,
        ));
        cx.notify();
    }

    pub(in crate::ui) fn prompt_execution_context(&self) -> Option<SessionAgentExecutionContext> {
        self.session_agent().active_exec_context.clone()
    }

    pub(in crate::ui) fn clear_prompt_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        set_textarea_value(&self.forms.prompt_input, String::new(), window, cx);
        let state = &mut self.runtime.get_mut().foreground;
        state.at_mention_query = None;
        state.at_mention_anchor = 0;
        state.at_mention_selected_index = 0;
        state.prompt_history_cursor = None;
        state.prompt_history_draft = None;
        cx.notify();
    }

    pub(in crate::ui) fn record_prompt_history(&mut self, prompt: &str) {
        self.runtime
            .get_mut()
            .foreground
            .record_prompt_history(prompt);
    }

    pub(in crate::ui) fn browse_prompt_history(
        &mut self,
        direction: PromptHistoryDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (current_value, cursor_line, total_lines, has_selection) = {
            let input = self.forms.prompt_input.read(cx);
            let value = input.value().to_string();
            let total_lines = value.split('\n').count().max(1);
            let cursor_line = input.cursor_position().line;
            let has_selection = !input.selected_range().is_empty();
            (value, cursor_line, total_lines, has_selection)
        };
        let active_cursor = self.session_agent().prompt_history_cursor;
        if !should_browse_prompt_history(
            direction,
            cursor_line,
            total_lines,
            has_selection,
            active_cursor,
        ) {
            return false;
        }
        if self.runtime.get_mut().foreground.prompt_history.is_empty() {
            return false;
        }

        let next_value = {
            let state = &mut self.runtime.get_mut().foreground;
            let next_cursor = match (direction, state.prompt_history_cursor) {
                (PromptHistoryDirection::Previous, None) => {
                    state.prompt_history_draft = Some(current_value);
                    Some(state.prompt_history.len() - 1)
                }
                (PromptHistoryDirection::Previous, Some(cursor)) => Some(cursor.saturating_sub(1)),
                (PromptHistoryDirection::Next, Some(cursor))
                    if cursor + 1 < state.prompt_history.len() =>
                {
                    Some(cursor + 1)
                }
                (PromptHistoryDirection::Next, Some(_)) => None,
                (PromptHistoryDirection::Next, None) => return false,
            };
            let next_value = next_cursor
                .and_then(|cursor| state.prompt_history.get(cursor).cloned())
                .unwrap_or_else(|| state.prompt_history_draft.take().unwrap_or_default());
            state.prompt_history_cursor = next_cursor;
            next_value
        };
        let is_single_line = !next_value.contains('\n');
        let end_utf16_col = next_value.encode_utf16().count() as u32;
        set_textarea_value(&self.forms.prompt_input, next_value, window, cx);
        if is_single_line && end_utf16_col > 0 {
            self.forms.prompt_input.update(cx, |input, cx| {
                input.set_cursor_position(
                    gpui_kit::component::input::Position::new(0, end_utf16_col),
                    window,
                    cx,
                );
            });
        }
        let value = self.forms.prompt_input.read(cx).value().to_string();
        self.update_at_mention_state_from_value(&value);
        cx.notify();
        true
    }

    // set_value resets the selection. Keep typing after the trailing mention,
    // including when the prompt is multiline or contains non-BMP characters.
    fn replace_mention_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.prompt_input();
        let row = text.bytes().filter(|b| *b == b'\n').count() as u32;
        let column = text
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .encode_utf16()
            .count() as u32;
        self.update_at_mention_state_from_value(&text);
        set_textarea_value(&input, text, window, cx);
        input.update(cx, |input, cx| {
            input.set_cursor_position(
                gpui_kit::component::input::Position::new(row, column),
                window,
                cx,
            );
        });
        window.focus(&input.focus_handle(cx), cx);
    }

    pub(in crate::ui) fn insert_at_mention(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = self.forms.prompt_input.read(cx).value().to_string();
        let anchor = self
            .runtime
            .get_mut()
            .foreground
            .at_mention_anchor
            .min(value.len());
        self.replace_mention_text(value[..anchor].to_owned(), window, cx);

        let state = &mut self.runtime.get_mut().foreground;
        if !state
            .selected_at_targets
            .iter()
            .any(|target| target == &name)
        {
            state.selected_at_targets.push(name);
        }
        state.at_mention_query = None;
        state.at_mention_anchor = 0;
        state.at_mention_selected_index = 0;
        cx.notify();
    }

    // Default routing is the first explicit reference in the standalone page.
    // Reordering the draft must not change a running turn or an SSH binding.
    pub(in crate::ui::features::agent) fn prefer_target(
        &mut self,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.active || self.session_agent().is_busy() {
            return;
        }
        let state = &mut self.runtime.get_mut().foreground;
        if let Some(index) = state.selected_at_targets.iter().position(|s| s == name) {
            state.selected_at_targets[..=index].rotate_right(1);
        } else {
            state.selected_at_targets.insert(0, name.to_owned());
        }
        state.context_preview = None;
        cx.notify();
    }

    pub(in crate::ui) fn remove_at_target(&mut self, name: &str, cx: &mut Context<Self>) {
        let state = &mut self.runtime.get_mut().foreground;
        if self.workspace.active && state.selected_at_targets.first().is_some_and(|s| s == name) {
            state.context_preview = None;
        }
        state.selected_at_targets.retain(|target| target != name);
        state.active_at_targets.retain(|target| target != name);
        cx.notify();
    }

    pub(in crate::ui) fn clear_prompt_after_submission(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        set_textarea_value(&self.forms.prompt_input, String::new(), window, cx);
        let state = &mut self.runtime.get_mut().foreground;
        state.at_mention_query = None;
        state.at_mention_anchor = 0;
        state.at_mention_selected_index = 0;
        state.selected_at_targets.clear();
        cx.notify();
    }

    pub(super) fn prompt_input_changed(&mut self, value: &str) {
        let state = &mut self.runtime.get_mut().foreground;
        state.prompt_history_cursor = None;
        state.prompt_history_draft = None;
        update_at_mention_state(state, value);
    }

    fn update_at_mention_state_from_value(&mut self, value: &str) {
        update_at_mention_state(&mut self.runtime.get_mut().foreground, value);
    }
}

fn should_browse_prompt_history(
    direction: PromptHistoryDirection,
    cursor_line: u32,
    total_lines: usize,
    has_selection: bool,
    active_history_cursor: Option<usize>,
) -> bool {
    if has_selection {
        return false;
    }
    match direction {
        PromptHistoryDirection::Previous => cursor_line == 0,
        PromptHistoryDirection::Next => {
            active_history_cursor.is_some() && cursor_line as usize + 1 >= total_lines.max(1)
        }
    }
}

fn update_at_mention_state(state: &mut super::SessionAgentState, value: &str) {
    let previous_query = state.at_mention_query.clone();
    if let Some((anchor, query)) = trailing_at_mention_query(value) {
        if previous_query.as_deref() != Some(query.as_str()) {
            state.at_mention_selected_index = 0;
        }
        state.at_mention_anchor = anchor;
        state.at_mention_query = Some(query);
    } else {
        state.at_mention_query = None;
        state.at_mention_anchor = 0;
        state.at_mention_selected_index = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use miaominal_agent::engine::AgentEvent;
    use miaominal_agent::transcript::{Item, ItemKind};
    use miaominal_core::chat_attachment::{ChatAttachment, ChatAttachmentContent, ChatTextFile};

    fn attachment(name: &str) -> ChatAttachment {
        ChatAttachment {
            id: name.into(),
            filename: name.into(),
            mime_type: "text/plain".into(),
            size_bytes: 0,
            content: ChatAttachmentContent::TextFile(ChatTextFile {
                text: String::new(),
                language: None,
            }),
        }
    }

    #[test]
    fn question_edit_keeps_the_original_draft_and_only_rewinds_on_commit() {
        let mut state = SessionAgentState {
            session_id: Some("original".into()),
            title: Some("Diagnostics".into()),
            selected_at_targets: vec!["draft host".into()],
            pending_attachments: vec![attachment("draft.txt")],
            ..Default::default()
        };
        let question = |text: &str, target: &str| {
            Item::new(
                text,
                ItemKind::UserMessage {
                    text: text.into(),
                    targets: vec![target.into()],
                    attachments: vec![attachment("log.txt")],
                    context: None,
                },
            )
        };
        let first = question("keep", "web");
        let second = question("edit me", "db");
        let answer = Item::new(
            "answer",
            ItemKind::AssistantText {
                text: "old".into(),
                completion_id: "c".into(),
            },
        );
        for item in [&first, &second, &answer] {
            state.apply_committed_item(item.clone(), false);
        }
        let marker = state.turn_marker();
        assert!(
            state
                .begin_question_edit(&answer.id, "draft".into())
                .is_none()
        );
        assert_eq!(
            state
                .begin_question_edit(&second.id, "draft".into())
                .as_deref(),
            Some("edit me")
        );
        assert_ne!(marker, state.turn_marker());
        assert_eq!(state.selected_at_targets, ["db"]);
        assert_eq!(state.pending_attachments, [attachment("log.txt")]);
        assert!(
            state
                .begin_question_edit(&first.id, "overwrite".into())
                .is_none()
        );
        state.restore_question_draft();
        assert_eq!(state.draft, "draft");
        assert_eq!(state.selected_at_targets, ["draft host"]);
        assert_eq!(state.pending_attachments, [attachment("draft.txt")]);
        assert_eq!(state.messages.len(), 3);
        state
            .begin_question_edit(&second.id, "draft".into())
            .unwrap();
        state.apply_engine_event(AgentEvent::EditRejected);
        assert!(state.editing_question());
        assert_eq!(state.messages.len(), 3);
        state.summary = Some("outdated".into());
        state.review = Some(2);
        state.apply_engine_event(AgentEvent::QuestionReplaced {
            retained: vec![first],
            question: question("revised", "cache"),
        });
        assert!(!state.editing_question());
        assert_eq!(state.draft, "draft");
        assert_eq!(state.selected_at_targets, ["draft host"]);
        assert_eq!(state.session_id.as_deref(), Some("original"));
        assert_eq!(state.title.as_deref(), Some("Diagnostics"));
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.messages[1].content, "revised");
        assert_eq!(state.linked_hosts, ["web", "cache"]);
        assert!(state.engine_message_index(&answer.id).is_none());
        assert!(state.summary.is_none() && state.review.is_none());
    }

    #[test]
    fn prompt_history_navigation_respects_multiline_cursor_and_active_cursor() {
        // Single-line empty/active prompt allows Up, but Down only does something while browsing history.
        assert!(should_browse_prompt_history(
            PromptHistoryDirection::Previous,
            0,
            1,
            false,
            None
        ));
        assert!(!should_browse_prompt_history(
            PromptHistoryDirection::Next,
            0,
            1,
            false,
            None
        ));
        assert!(should_browse_prompt_history(
            PromptHistoryDirection::Next,
            0,
            1,
            false,
            Some(0)
        ));

        // Multi-line draft with cursor on an interior line must move the cursor instead of hijacking history.
        assert!(!should_browse_prompt_history(
            PromptHistoryDirection::Previous,
            1,
            3,
            false,
            None
        ));
        assert!(!should_browse_prompt_history(
            PromptHistoryDirection::Next,
            1,
            3,
            false,
            Some(0)
        ));

        // Active text selection lets arrow keys collapse the selection rather than wiping the prompt.
        assert!(!should_browse_prompt_history(
            PromptHistoryDirection::Previous,
            0,
            1,
            true,
            None
        ));
    }
}

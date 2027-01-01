use super::{AgentController, SessionAgentExecutionContext, trailing_at_mention_query};
use crate::ui::components::forms::set_textarea_value;
use gpui_kit::{App, Context, Focusable, Window};

const SESSION_AGENT_PROMPT_HISTORY_LIMIT: usize = 100;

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
        if prompt.trim().is_empty() {
            return;
        }

        let state = &mut self.runtime.get_mut().foreground;
        if state
            .prompt_history
            .last()
            .is_some_and(|previous| previous == prompt)
        {
            state.prompt_history_cursor = None;
            state.prompt_history_draft = None;
            return;
        }

        state.prompt_history.push(prompt.to_string());
        if state.prompt_history.len() > SESSION_AGENT_PROMPT_HISTORY_LIMIT {
            let overflow = state.prompt_history.len() - SESSION_AGENT_PROMPT_HISTORY_LIMIT;
            state.prompt_history.drain(0..overflow);
        }
        state.prompt_history_cursor = None;
        state.prompt_history_draft = None;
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

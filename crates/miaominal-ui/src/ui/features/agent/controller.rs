use super::*;
use crate::ui::components::animation::{OVERLAY_ENTER_DURATION, VisibilityMotion};
use crate::ui::contracts::catalog::CatalogQueryPort;
#[path = "dialogs.rs"]
mod dialogs;
#[path = "overlays.rs"]
mod overlays;
use crate::ui::contracts::overlay::OverlayRevisionState;
use overlays::AgentOverlay;

use super::AppCommand;
use crate::ui::features::agent::conversation_view::SessionAgentConversationView;
use crate::ui::i18n;
use anyhow::Result;
use gpui_kit::component::{
    VirtualListScrollHandle,
    input::{InputEvent, InputState, TextareaState},
};
use gpui_kit::{
    ClipboardItem, Context, Entity, EventEmitter, FocusHandle, IntoElement, Pixels, Point, Render,
    Subscription, WeakEntity, Window, div,
};
use miaominal_agent::policy::ApprovalMode;
use miaominal_secrets::SecretStore;
use miaominal_services::{AgentService, ChatService};
use miaominal_storage::chat_store::ChatSessionRecord;
use miaominal_storage::known_hosts_store::KnownHostsStore;
use std::cell::{Ref, RefCell};
use std::rc::Rc;
use tokio::runtime::Handle as TokioHandle;

mod actions;
mod attachments;
mod engine;
#[cfg(debug_assertions)]
mod fixture;
mod history;
mod prompt;
mod runtime;
mod search;
mod session_ports;
mod workspace;

pub(in crate::ui) use actions::{ApprovalInputMode, retire_session_agent_pty_leases};
pub(super) use history::BranchAction;
pub(in crate::ui) use prompt::PromptHistoryDirection;
pub(in crate::ui) use prompt::{AgentPromptDraft, AgentPromptDraftOutcome};
use runtime::AgentRuntimeStore;
pub(in crate::ui) use runtime::{
    AgentExecMode, ChatPanelView, SessionAgentExecutionContext, SessionAgentMessage,
    SessionAgentMessageMotion, SessionAgentMessageRole, SessionAgentState, SessionAgentThinking,
    SessionAgentToolCall, SessionAgentToolStatus, TerminalAction, TerminalPreview, Trace,
    filter_at_mention_candidates, split_message_into_blocks, step_at_mention_index,
    trailing_at_mention_query,
};
pub(in crate::ui) use session_ports::insertable_command;

pub(in crate::ui) struct WorkspaceAgentForms {
    pub(in crate::ui) prompt_input: Entity<TextareaState>,
    pub(in crate::ui) ask_user_input: Entity<InputState>,
    pub(in crate::ui) title_input: Entity<InputState>,
    pub(in crate::ui) rename_title_input: Entity<InputState>,
    pub(in crate::ui) editing_title: bool,
    pub(in crate::ui) chat_search: ChatSearchForms,
}

pub(in crate::ui) struct ChatSearchForms {
    pub(in crate::ui) session_filter_input: Entity<InputState>,
    pub(in crate::ui) session_filter_open: bool,
    pub(in crate::ui) session_filter_visible: bool,
    pub(in crate::ui) session_filter_visibility: f32,
    pub(in crate::ui) session_filter_animation: Option<TerminalSearchAnimation>,
    pub(in crate::ui) conversation_search_input: Entity<InputState>,
    pub(in crate::ui) conversation_search_open: bool,
    pub(in crate::ui) conversation_search_visible: bool,
    pub(in crate::ui) conversation_search_visibility: f32,
    pub(in crate::ui) conversation_search_animation: Option<TerminalSearchAnimation>,
    pub(in crate::ui) match_count: usize,
    pub(in crate::ui) current_match: Option<usize>,
    pub(in crate::ui) status: Option<String>,
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct PendingChatSessionDeleteState {
    pub(in crate::ui) session_id: String,
    pub(in crate::ui) title: String,
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct PendingChatSessionRenameState {
    pub(in crate::ui) session_id: String,
    pub(in crate::ui) current_title: String,
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct SessionAgentPanelDragState {
    pub(in crate::ui) initial_pointer: f32,
    pub(in crate::ui) initial_width: f32,
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct SessionAgentAutoScrollState {
    pub(in crate::ui) anchor_y: f32,
    pub(in crate::ui) pointer_y: f32,
    pub(in crate::ui) generation: u64,
}

#[derive(Clone, Debug)]
pub(in crate::ui) struct SessionAgentTargetCandidate {
    pub(in crate::ui) name: String,
    pub(in crate::ui) detail: String,
    pub(in crate::ui) resolved: bool,
}

struct AgentPanelLayoutState {
    open: bool,
    motion: VisibilityMotion,
    width: f32,
    drag: Option<SessionAgentPanelDragState>,
    auto_scroll: Option<SessionAgentAutoScrollState>,
    auto_scroll_generation: u64,
    text_drag_origin: Option<Point<Pixels>>,
    text_drag_conversation: Option<Entity<SessionAgentConversationView>>,
    text_drag_paused_tail: bool,
}

struct AgentConversationViewObserver;

impl AgentConversationViewObserver {
    fn observe(
        &mut self,
        view: &Entity<SessionAgentConversationView>,
        controller: WeakEntity<AgentController>,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.observe(view, move |_observer, observed_view, cx| {
            let controller = controller.clone();
            let observed_view = observed_view.clone();
            cx.defer(move |cx| {
                controller
                    .update(cx, |controller, cx| {
                        if controller
                            .runtime
                            .borrow()
                            .foreground
                            .conversation_view
                            .as_ref()
                            .is_some_and(|active_view| {
                                active_view.entity_id() == observed_view.entity_id()
                            })
                        {
                            cx.notify();
                        }
                    })
                    .ok();
            });
        })
    }
}

pub(in crate::ui) struct AgentControllerArgs {
    pub(in crate::ui) task_runtime: TokioHandle,
    pub(in crate::ui) agent_service: AgentService,
    pub(in crate::ui) secrets: SecretStore,
    pub(in crate::ui) known_hosts: KnownHostsStore,
    pub(in crate::ui) chat_service: Option<Rc<ChatService>>,
    pub(in crate::ui) chat_sessions: Vec<ChatSessionRecord>,
    pub(in crate::ui) local_vault_status: LocalVaultStatus,
}

fn agent_mode_from_preference(mode: miaominal_settings::AiAgentMode) -> ApprovalMode {
    ApprovalMode::from(mode)
}

fn agent_mode_preference(mode: ApprovalMode) -> miaominal_settings::AiAgentMode {
    miaominal_settings::AiAgentMode::from(mode)
}

pub(in crate::ui) struct AgentController {
    pub(super) workspace: workspace::AgentWorkspace,
    history_load: u64,
    draft_timer: Option<gpui_kit::Task<()>>,
    metadata_write: Option<gpui_kit::Task<()>>,
    pub(super) model_picker: bool,
    pub(super) model_search: Entity<InputState>,
    pub(super) recent_models: Vec<miaominal_settings::ModelSelection>,
    pub(super) pins: std::collections::HashSet<String>,
    pub(super) branches: std::collections::HashSet<String>,
    #[cfg(debug_assertions)]
    pub(in crate::ui) preview: bool,
    task_runtime: TokioHandle,
    agent_service: AgentService,
    secrets: SecretStore,
    known_hosts: KnownHostsStore,
    local_vault_status: LocalVaultStatus,
    catalog_query: CatalogQueryPort,
    session_query: SessionQueryPort,
    session_terminal: SessionTerminalPort,
    forms: WorkspaceAgentForms,
    focus: FocusHandle,
    chat_service: Option<Rc<ChatService>>,
    chat_sessions: Vec<ChatSessionRecord>,
    runtime: RefCell<AgentRuntimeStore>,
    conversation_view_observer: Entity<AgentConversationViewObserver>,
    history_scroll_handle: VirtualListScrollHandle,
    panel_layout: RefCell<AgentPanelLayoutState>,
    pending_chat_session_delete: Option<PendingChatSessionDeleteState>,
    pending_chat_session_rename: Option<PendingChatSessionRenameState>,
    preferred_agent_mode: ApprovalMode,
    /// Inline input shown under an approval card (edit or deny reason).
    approval_input: Option<(String, ApprovalInputMode)>,
    attachment_picker_revision: u64,
    attachment_picker_task: Option<gpui_kit::Task<()>>,
    surface_active: bool,
    surface_release_pending: bool,
    _subscriptions: Vec<Subscription>,
    overlay_revisions: OverlayRevisionState,
}

impl AgentController {
    fn build_forms(window: &mut Window, cx: &mut Context<Self>) -> WorkspaceAgentForms {
        let prompt_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .submit_on_enter(true)
                .context_menu(false)
                .placeholder("")
        });
        set_textarea_placeholder(&prompt_input, i18n::string("agent.flow.prompt"), window, cx);
        let ask_user_input = cx.new(|cx| {
            InputState::new(window, cx)
                .submit_on_enter(true)
                .placeholder("")
        });
        set_input_placeholder(
            &ask_user_input,
            i18n::string("workspace.panel.agent.tool_placeholders.custom_answer"),
            window,
            cx,
        );
        WorkspaceAgentForms {
            prompt_input,
            ask_user_input,
            title_input: new_input_state(
                i18n::string("workspace.panel.agent.sidebar_title"),
                "",
                false,
                window,
                cx,
            ),
            rename_title_input: new_input_state(
                i18n::string("dialogs.chat_rename.title_label"),
                "",
                false,
                window,
                cx,
            ),
            editing_title: false,
            chat_search: ChatSearchForms {
                session_filter_input: new_input_state(
                    i18n::string("placeholders.workspace.search_sessions"),
                    "",
                    false,
                    window,
                    cx,
                ),
                session_filter_open: false,
                session_filter_visible: false,
                session_filter_visibility: 0.0,
                session_filter_animation: None,
                conversation_search_input: new_input_state(
                    i18n::string("placeholders.workspace.search_messages"),
                    "",
                    false,
                    window,
                    cx,
                ),
                conversation_search_open: false,
                conversation_search_visible: false,
                conversation_search_visibility: 0.0,
                conversation_search_animation: None,
                match_count: 0,
                current_match: None,
                status: None,
            },
        }
    }

    pub(in crate::ui) fn refresh_localized_placeholders(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        set_textarea_placeholder(
            &self.forms.prompt_input,
            i18n::string("agent.flow.prompt"),
            window,
            cx,
        );
        for (input, key) in [
            (
                &self.forms.ask_user_input,
                "workspace.panel.agent.tool_placeholders.custom_answer",
            ),
            (
                &self.forms.chat_search.session_filter_input,
                "placeholders.workspace.search_sessions",
            ),
            (
                &self.forms.chat_search.conversation_search_input,
                "placeholders.workspace.search_messages",
            ),
        ] {
            set_input_placeholder(input, i18n::string(key), window, cx);
        }
    }

    pub(in crate::ui) fn new(
        args: AgentControllerArgs,
        catalog_query: CatalogQueryPort,
        session_query: SessionQueryPort,
        session_terminal: SessionTerminalPort,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let forms = Self::build_forms(window, cx);
        let conversation_view_observer = cx.new(|_| AgentConversationViewObserver);
        let prompt_input = forms.prompt_input.clone();
        let ask_user_input = forms.ask_user_input.clone();
        let title_input = forms.title_input.clone();
        let session_filter_input = forms.chat_search.session_filter_input.clone();
        let conversation_search_input = forms.chat_search.conversation_search_input.clone();
        let preferred_agent_mode =
            agent_mode_from_preference(miaominal_settings::current_settings().agent_mode);
        let mut runtime = AgentRuntimeStore::default();
        runtime.foreground.agent_mode = preferred_agent_mode;
        runtime.foreground.selection = miaominal_settings::current_settings().last_model_selection;
        let model_search =
            new_input_state(i18n::string("agent.flow.search"), "", false, window, cx);
        let subscriptions = vec![
            cx.subscribe_in(
                &cx.entity(),
                window,
                |controller, _, event: &EditCommitted, window, cx| {
                    if controller.session_is_foreground(&event.0) {
                        let draft = controller.session_agent().draft.clone();
                        crate::ui::components::forms::set_textarea_value(
                            &controller.forms.prompt_input,
                            draft,
                            window,
                            cx,
                        );
                    }
                },
            ),
            cx.subscribe(&model_search, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(
                &prompt_input,
                |controller, input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        let value = input.read(cx).value().to_string();
                        controller.prompt_input_changed(&value);
                        controller.schedule_draft_save(cx);
                        cx.notify();
                    }
                },
            ),
            cx.subscribe(
                &ask_user_input,
                |_controller, _input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                },
            ),
            cx.subscribe(
                &title_input,
                |controller, input, event: &InputEvent, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        let value = input.read(cx).value().trim().to_string();
                        controller.update_session_agent_title(
                            if value.is_empty() { None } else { Some(value) },
                            cx,
                        );
                        controller.forms.editing_title = false;
                        cx.notify();
                    }
                    InputEvent::Blur => {
                        controller.forms.editing_title = false;
                        cx.notify();
                    }
                    _ => {}
                },
            ),
            cx.subscribe(&session_filter_input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(
                &conversation_search_input,
                |controller, input, event: &InputEvent, cx| match event {
                    InputEvent::Change => {
                        let value = input.read(cx).value().to_string();
                        controller.update_conversation_search(value, cx);
                    }
                    InputEvent::PressEnter {
                        secondary,
                        shift: _,
                    } => {
                        if *secondary {
                            controller.navigate_conversation_search_prev(cx);
                        } else {
                            controller.navigate_conversation_search_next(cx);
                        }
                    }
                    _ => {}
                },
            ),
        ];
        let mut controller = Self {
            workspace: Default::default(),
            history_load: 0,
            draft_timer: None,
            metadata_write: None,
            model_picker: false,
            model_search,
            recent_models: runtime.foreground.selection.clone().into_iter().collect(),
            pins: Default::default(),
            branches: Default::default(),
            #[cfg(debug_assertions)]
            preview: false,
            task_runtime: args.task_runtime,
            agent_service: args.agent_service,
            secrets: args.secrets,
            known_hosts: args.known_hosts,
            local_vault_status: args.local_vault_status,
            catalog_query,
            session_query,
            session_terminal,
            forms,
            focus: cx.focus_handle(),
            chat_service: args.chat_service,
            chat_sessions: args.chat_sessions,
            runtime: RefCell::new(runtime),
            conversation_view_observer,
            history_scroll_handle: VirtualListScrollHandle::new(),
            panel_layout: RefCell::new(AgentPanelLayoutState {
                open: false,
                motion: VisibilityMotion::default(),
                width: AGENT_PANEL_DEFAULT_WIDTH,
                drag: None,
                auto_scroll: None,
                auto_scroll_generation: 0,
                text_drag_origin: None,
                text_drag_conversation: None,
                text_drag_paused_tail: false,
            }),
            pending_chat_session_delete: None,
            pending_chat_session_rename: None,
            preferred_agent_mode,
            approval_input: None,
            attachment_picker_revision: 0,
            attachment_picker_task: None,
            surface_active: true,
            surface_release_pending: false,
            overlay_revisions: OverlayRevisionState::default(),
            _subscriptions: subscriptions,
        };
        controller.ensure_conversation_view(cx);
        controller
    }

    pub(in crate::ui) fn copy_text(&mut self, label: String, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        cx.emit(AppCommand::Feedback(i18n::string_args(
            "workspace.panel.agent.messages.copy_success",
            &[("label", &label)],
        )));
        cx.notify();
    }

    pub(in crate::ui) fn history_scroll_handle(&self) -> VirtualListScrollHandle {
        self.history_scroll_handle.clone()
    }

    pub(in crate::ui) fn panel_width(&self) -> f32 {
        self.panel_layout.borrow().width
    }

    pub(in crate::ui) fn panel_open(&self) -> bool {
        self.panel_layout.borrow().open
    }

    pub(in crate::ui) fn set_panel_open(&self, open: bool) {
        self.panel_layout.borrow_mut().open = open;
    }

    pub(in crate::ui) fn toggle_panel(&self) {
        let mut layout = self.panel_layout.borrow_mut();
        layout.open = !layout.open;
    }

    pub(in crate::ui) fn set_surface_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.surface_active == active {
            return;
        }
        self.surface_active = active;
        self.surface_release_pending = !active;
        if active {
            self.ensure_conversation_view(cx);
        } else {
            self.finish_text_drag(cx);
        }
    }

    pub(in crate::ui) fn advance_panel(
        &mut self,
        now: std::time::Instant,
        reduce_motion: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let motion = &mut self.panel_layout.get_mut().motion;
        motion.sample(
            self.surface_active && !self.workspace.active,
            OVERLAY_ENTER_DURATION,
            now,
            reduce_motion,
        );
        let animating = motion.is_animating();
        // A timer can fire while the outgoing panel is still painting, causing
        // the virtual list to be recreated for a single frame.
        if !animating && self.surface_release_pending {
            self.surface_release_pending = false;
            self.release_conversation_view(cx);
        }
        animating
    }

    pub(in crate::ui) fn panel_visibility(&self) -> Option<f32> {
        self.panel_layout
            .borrow()
            .motion
            .visibility(OVERLAY_ENTER_DURATION)
    }

    pub(in crate::ui) fn set_panel_width(&self, width: f32) {
        self.panel_layout.borrow_mut().width = width;
    }

    pub(in crate::ui) fn panel_drag(&self) -> Option<SessionAgentPanelDragState> {
        self.panel_layout.borrow().drag.clone()
    }

    pub(in crate::ui) fn set_panel_drag(&self, drag: Option<SessionAgentPanelDragState>) {
        self.panel_layout.borrow_mut().drag = drag;
    }

    pub(in crate::ui) fn take_panel_drag(&self) -> Option<SessionAgentPanelDragState> {
        self.panel_layout.borrow_mut().drag.take()
    }

    pub(in crate::ui) fn start_auto_scroll(&self, pointer_y: f32) -> u64 {
        let mut layout = self.panel_layout.borrow_mut();
        layout.auto_scroll_generation = layout.auto_scroll_generation.wrapping_add(1);
        let generation = layout.auto_scroll_generation;
        layout.auto_scroll = Some(SessionAgentAutoScrollState {
            anchor_y: pointer_y,
            pointer_y,
            generation,
        });
        generation
    }

    pub(in crate::ui) fn update_auto_scroll_pointer(&self, pointer_y: f32) -> bool {
        let mut layout = self.panel_layout.borrow_mut();
        let Some(auto_scroll) = layout.auto_scroll.as_mut() else {
            return false;
        };
        auto_scroll.pointer_y = pointer_y;
        true
    }

    pub(in crate::ui) fn stop_auto_scroll(&self) -> bool {
        let mut layout = self.panel_layout.borrow_mut();
        if layout.auto_scroll.take().is_none() {
            return false;
        }
        layout.auto_scroll_generation = layout.auto_scroll_generation.wrapping_add(1);
        true
    }

    pub(in crate::ui) fn auto_scroll(&self) -> Option<SessionAgentAutoScrollState> {
        self.panel_layout.borrow().auto_scroll.clone()
    }

    pub(in crate::ui) fn begin_text_drag(
        &self,
        origin: Point<Pixels>,
        conversation: Option<Entity<SessionAgentConversationView>>,
    ) {
        let mut layout = self.panel_layout.borrow_mut();
        layout.text_drag_origin = Some(origin);
        layout.text_drag_conversation = conversation;
        layout.text_drag_paused_tail = false;
    }

    pub(in crate::ui) fn text_drag_active(&self) -> bool {
        let layout = self.panel_layout.borrow();
        layout.text_drag_origin.is_some() || layout.text_drag_conversation.is_some()
    }

    pub(in crate::ui) fn text_drag_origin(&self) -> Option<Point<Pixels>> {
        self.panel_layout.borrow().text_drag_origin
    }

    pub(in crate::ui) fn text_drag_conversation(
        &self,
    ) -> Option<Entity<SessionAgentConversationView>> {
        self.panel_layout.borrow().text_drag_conversation.clone()
    }

    pub(in crate::ui) fn text_drag_paused_tail(&self) -> bool {
        self.panel_layout.borrow().text_drag_paused_tail
    }

    pub(in crate::ui) fn set_text_drag_paused_tail(&self, paused: bool) {
        self.panel_layout.borrow_mut().text_drag_paused_tail = paused;
    }

    pub(in crate::ui) fn take_text_drag(
        &self,
    ) -> (Option<Entity<SessionAgentConversationView>>, bool) {
        let mut layout = self.panel_layout.borrow_mut();
        layout.text_drag_origin = None;
        let conversation = layout.text_drag_conversation.take();
        let paused_tail = std::mem::take(&mut layout.text_drag_paused_tail);
        (conversation, paused_tail)
    }

    pub(in crate::ui) fn finish_text_drag(&mut self, cx: &mut Context<Self>) {
        let (conversation, paused_tail) = self.take_text_drag();
        let Some(conversation) = conversation else {
            return;
        };
        conversation.update(cx, |view, cx| view.finish_selection_drag(cx));
        if paused_tail {
            conversation.read(cx).restore_tail_follow_mode();
        }
        cx.notify();
    }

    pub(in crate::ui) fn agent_service(&self) -> AgentService {
        self.agent_service.clone()
    }

    pub(in crate::ui) fn secrets(&self) -> SecretStore {
        self.secrets.clone()
    }

    pub(in crate::ui) fn known_hosts(&self) -> KnownHostsStore {
        self.known_hosts.clone()
    }

    pub(in crate::ui) fn local_vault_status(&self) -> LocalVaultStatus {
        self.local_vault_status
    }

    pub(in crate::ui) fn credentials_changed(
        &mut self,
        secrets: SecretStore,
        agent_service: AgentService,
        local_vault_status: LocalVaultStatus,
        cx: &mut Context<Self>,
    ) {
        self.secrets = secrets;
        self.local_vault_status = local_vault_status;
        self.agent_service = agent_service;
        if miaominal_paths::credential_policy().ok()
            == Some(miaominal_paths::CredentialPolicy::LocalVaultRequired)
            && local_vault_status != LocalVaultStatus::Unlocked
        {
            self.chat_service = None;
            self.chat_sessions.clear();
            self.workspace.clear_history_state();
        }
        cx.notify();
    }

    pub(in crate::ui) fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub(in crate::ui) fn prompt_input(&self) -> Entity<TextareaState> {
        self.forms.prompt_input.clone()
    }

    pub(in crate::ui) fn ask_user_input(&self) -> Entity<InputState> {
        self.forms.ask_user_input.clone()
    }

    pub(in crate::ui) fn title_input(&self) -> Entity<InputState> {
        self.forms.title_input.clone()
    }

    pub(in crate::ui) fn select_agent_mode(
        &mut self,
        mode: ApprovalMode,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.runtime.borrow().foreground.agent_mode == mode {
            return false;
        }
        self.runtime.get_mut().foreground.agent_mode = mode;
        self.preferred_agent_mode = mode;
        // A running turn picks the new mode up before its next step.
        let approval = miaominal_agent::policy::ApprovalSettings {
            mode,
            auto_approve_dangerous: miaominal_settings::current_settings()
                .agent_auto_approve_dangerous,
        };
        if let Some(engine) = self.runtime.borrow().foreground.engine.as_ref() {
            engine.send(miaominal_agent::engine::AgentCommand::UpdateConfig(
                miaominal_agent::engine::AgentConfigPatch {
                    approval: Some(approval),
                    ..Default::default()
                },
            ));
        }
        cx.emit(AppCommand::AgentModePreferenceChanged(
            agent_mode_preference(mode),
        ));
        cx.notify();
        true
    }

    pub(in crate::ui) fn agent_mode(&self) -> ApprovalMode {
        self.runtime.borrow().foreground.agent_mode
    }

    /// (tokens used, context window) reported by the latest completion.
    pub(in crate::ui) fn context_usage(&self) -> Option<(u64, u64)> {
        self.runtime.borrow().foreground.context_usage
    }

    /// Token breakdown (input, output, cached input) reported by the latest completion.
    pub(in crate::ui) fn last_token_usage(&self) -> Option<miaominal_agent::model::TokenUsage> {
        self.runtime.borrow().foreground.last_usage
    }

    pub(in crate::ui) fn editing_title(&self) -> bool {
        self.forms.editing_title
    }

    pub(in crate::ui) fn set_editing_title(&mut self, editing: bool, cx: &mut Context<Self>) {
        self.forms.editing_title = editing;
        cx.notify();
    }

    pub(in crate::ui) fn chat_sessions(&self) -> &[ChatSessionRecord] {
        &self.chat_sessions
    }

    pub(in crate::ui) fn replace_chat_state(
        &mut self,
        chat_service: Option<Rc<ChatService>>,
        chat_sessions: Vec<ChatSessionRecord>,
        cx: &mut Context<Self>,
    ) {
        self.chat_service = chat_service;
        self.chat_sessions = chat_sessions;
        self.workspace.clear_history_state();
        if self.workspace.active {
            self.load_history_flags(cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn chat_history_available(&self) -> bool {
        self.chat_service.is_some()
    }

    pub(in crate::ui) fn close_chat_history(&mut self, cx: &mut Context<Self>) {
        self.chat_service.take();
        self.workspace.clear_history_state();
        cx.notify();
    }

    pub(in crate::ui) fn reopen_chat_history(&mut self, cx: &mut Context<Self>) -> Result<()> {
        self.chat_service = Some(Rc::new(
            if miaominal_paths::credential_policy()?
                == miaominal_paths::CredentialPolicy::LocalVaultRequired
            {
                ChatService::open(&self.secrets.credentials())?
            } else {
                ChatService::open_default()?
            },
        ));
        if self.workspace.active {
            self.refresh_chat_sessions(cx);
            self.load_history_flags(cx);
        }
        cx.notify();
        Ok(())
    }

    pub(in crate::ui) fn update_session_agent_title(
        &mut self,
        title: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let session_id = {
            let state = &mut self.runtime.get_mut().foreground;
            state.title = title.clone();
            state.session_id.clone()
        };
        let Some(session_id) = session_id else {
            cx.notify();
            return;
        };
        if !self.chat_history_available() {
            cx.notify();
            return;
        }
        if let Err(error) =
            self.rename_chat_session_record(&session_id, title.as_deref().unwrap_or(""), cx)
        {
            log::warn!("failed to update chat title: {error:?}");
        }
    }

    pub(super) fn session_agent(&self) -> Ref<'_, SessionAgentState> {
        Ref::map(self.runtime.borrow(), |runtime| &runtime.foreground)
    }

    pub(in crate::ui) fn session_is_foreground(&self, session_id: &str) -> bool {
        self.runtime.borrow().session_is_foreground(session_id)
    }

    pub(in crate::ui) fn session_panel_view(&self, session_id: &str) -> Option<ChatPanelView> {
        self.runtime
            .borrow()
            .session(session_id)
            .map(|state| state.panel_view)
    }

    pub(in crate::ui) fn session_chat_label(&self, session_id: &str) -> Option<String> {
        let state = self.runtime.borrow();
        let state = state.session(session_id)?;
        if let Some(title) = state
            .title
            .as_ref()
            .map(|title| title.trim())
            .filter(|title| !title.is_empty())
        {
            return Some(crate::ui::utils::truncate_with_ellipsis(title, 48));
        }

        let fallback_title = i18n::string("workspace.panel.agent.sidebar_title");
        Some(
            state
                .messages
                .iter()
                .find(|message| message.role == SessionAgentMessageRole::User)
                .map(|message| {
                    crate::ui::utils::truncate_with_ellipsis(
                        message
                            .content
                            .lines()
                            .next()
                            .unwrap_or(fallback_title.as_str())
                            .trim(),
                        48,
                    )
                })
                .filter(|title| !title.is_empty())
                .unwrap_or(fallback_title),
        )
    }

    pub(in crate::ui) fn dismiss_at_mention(&mut self, cx: &mut Context<Self>) -> bool {
        let state = &mut self.runtime.get_mut().foreground;
        if state.at_mention_query.take().is_none() {
            return false;
        }
        state.at_mention_anchor = 0;
        state.at_mention_selected_index = 0;
        cx.notify();
        true
    }

    pub(in crate::ui) fn move_at_mention_selection(
        &mut self,
        delta: isize,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(query) = self.session_agent().at_mention_query.clone() else {
            return false;
        };
        let count = filter_at_mention_candidates(self.target_candidates(), &query).len();
        let state = &mut self.runtime.get_mut().foreground;
        state.at_mention_selected_index =
            step_at_mention_index(state.at_mention_selected_index, count, delta);
        cx.notify();
        true
    }

    pub(in crate::ui) fn accept_at_mention_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        dismiss_if_empty: bool,
    ) -> bool {
        let Some(query) = self.session_agent().at_mention_query.clone() else {
            return false;
        };
        let filtered = filter_at_mention_candidates(self.target_candidates(), &query);
        if filtered.is_empty() {
            if dismiss_if_empty {
                self.dismiss_at_mention(cx);
                return true;
            }
            self.dismiss_at_mention(cx);
            return false;
        }
        let selected_index = self
            .session_agent()
            .at_mention_selected_index
            .min(filtered.len() - 1);
        let name = filtered[selected_index].name.clone();
        self.insert_at_mention(name, window, cx);
        true
    }

    pub(in crate::ui) fn toggle_execution_mode(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.runtime.get_mut().foreground;
        state.exec_mode = state.exec_mode.toggle();
        cx.notify();
    }

    pub(super) fn toggle_trace(
        &mut self,
        key: String,
        details: bool,
        expanded: bool,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.runtime.get_mut().foreground;
        if details {
            if !state.details.remove(&key) {
                state.details.insert(key);
            }
        } else {
            state.folds.insert(key, expanded);
        }
        if let Some(view) = &state.conversation_view {
            view.read(cx).remeasure_all();
        }
        cx.notify();
    }
    pub(in crate::ui) fn toggle_thinking_expanded(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<SessionAgentMessage> {
        let state = &mut self.runtime.get_mut().foreground;
        state.toggle_thinking_expanded(index);
        let snapshot = state.messages.get(index).cloned();
        cx.notify();
        snapshot
    }

    pub(in crate::ui) fn toggle_tool_call_expanded(
        &mut self,
        tool_id: &str,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<SessionAgentMessage> {
        let state = &mut self.runtime.get_mut().foreground;
        state.toggle_tool_call_expanded(tool_id);
        let snapshot = state.messages.get(index).cloned();
        cx.notify();
        snapshot
    }

    pub(in crate::ui) fn ensure_conversation_view(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Entity<SessionAgentConversationView> {
        let observer = self.conversation_view_observer.clone();
        let controller = cx.weak_entity();
        let state = &mut self.runtime.get_mut().foreground;
        let view = state.ensure_conversation_view_projection(cx);

        if state.conversation_view_observation.is_none() {
            state.conversation_view_observation =
                Some(observer.update(cx, |observer, cx| observer.observe(&view, controller, cx)));
        }
        if let Some((message_index, _)) = state.search_scroll_target {
            view.read(cx).scroll_to(message_index, gpui_kit::px(0.0));
        }
        let generating_label = i18n::string("workspace.panel.agent.thinking");
        view.update(cx, |view, cx| {
            view.set_generating_label(generating_label, cx);
        });
        view
    }

    pub(in crate::ui) fn reconcile_foreground_conversation_view(&mut self, cx: &mut Context<Self>) {
        let rebuilt = self
            .runtime
            .get_mut()
            .foreground
            .reconcile_conversation_view_projection(cx);
        if rebuilt {
            self.ensure_conversation_view(cx);
        }
    }

    pub(super) fn panel_conversation_view(&self) -> Option<Entity<SessionAgentConversationView>> {
        self.runtime.borrow().foreground.conversation_view.clone()
    }

    pub(in crate::ui) fn push_conversation_message_view(
        &mut self,
        message: SessionAgentMessage,
        cx: &mut Context<Self>,
    ) {
        self.runtime
            .get_mut()
            .foreground
            .push_conversation_message_view(message, cx);
    }

    pub(in crate::ui) fn sync_conversation_message_view(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        self.runtime
            .get_mut()
            .foreground
            .sync_conversation_message_view(index, cx);
    }

    pub(in crate::ui) fn append_conversation_message_view_delta(
        &mut self,
        index: usize,
        delta: &str,
        cx: &mut Context<Self>,
    ) {
        self.runtime
            .get_mut()
            .foreground
            .append_conversation_message_view_delta(index, delta, cx);
    }

    pub(in crate::ui) fn clear_conversation_view(&mut self, cx: &mut Context<Self>) {
        self.runtime
            .get_mut()
            .foreground
            .clear_conversation_view(cx);
    }

    pub(in crate::ui) fn release_conversation_view(&mut self, cx: &mut Context<Self>) {
        self.attachment_picker_revision = self.attachment_picker_revision.wrapping_add(1);
        self.attachment_picker_task = None;
        self.runtime
            .get_mut()
            .foreground
            .release_conversation_view(cx);
    }

    fn sync_conversation_generating_view(&mut self, cx: &mut Context<Self>) {
        self.runtime
            .get_mut()
            .foreground
            .sync_conversation_generating_view(cx);
    }

    pub(in crate::ui) fn background_session_is_busy(&self, session_id: &str) -> bool {
        self.runtime.borrow().background_session_is_busy(session_id)
    }

    pub(in crate::ui) fn background_session_needs_approval(&self, session_id: &str) -> bool {
        self.runtime
            .borrow()
            .background_session_needs_approval(session_id)
    }
}

impl EventEmitter<AppCommand> for AgentController {}

struct EditCommitted(String);
impl EventEmitter<EditCommitted> for AgentController {}

impl Render for AgentController {
    fn render(
        &mut self,
        _window: &mut gpui_kit::Window,
        _cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
    }
}

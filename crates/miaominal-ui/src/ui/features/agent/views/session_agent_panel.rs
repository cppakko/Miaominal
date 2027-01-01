use super::super::*;
use super::session_agent_composer;
use super::session_agent_conversation;
use super::session_agent_history;
use crate::ui::components::button::HoverSurface;
use crate::ui::components::icon_button_with_tooltip;
use crate::ui::i18n;
use gpui_kit::{AnimationExt as _, TestSupportExt as _};
use std::time::Duration;

/// Left inset of the conversation column; the right side has no padding so
/// the overlay scrollbar sits at the panel edge.
const SESSION_AGENT_CONTENT_INSET_REMS: f32 = 0.5;
const SESSION_AGENT_PANEL_MIN_WIDTH: f32 = 300.0;
const SESSION_AGENT_PANEL_MAX_WIDTH: f32 = 720.0;
const SESSION_AGENT_PANEL_RESIZE_HANDLE_WIDTH: f32 = 8.0;
// The trailing inset doubles as the overlay scrollbar gutter. Do not add
// a second gutter: message edges should be balanced, and the scrollbar
// itself stays at the panel's edge.
pub(in crate::ui::features::agent) const SESSION_AGENT_USER_BUBBLE_MAX_WIDTH: f32 = 420.0;
const SESSION_AGENT_AUTO_SCROLL_INTERVAL: Duration = Duration::from_millis(16);
const SESSION_AGENT_AUTO_SCROLL_DEAD_ZONE: f32 = 12.0;
const SESSION_AGENT_AUTO_SCROLL_SPEED: f32 = 0.55;
const SESSION_AGENT_AUTO_SCROLL_MAX_STEP: f32 = 72.0;
const SESSION_AGENT_TEXT_DRAG_THRESHOLD: f32 = 3.0;

#[derive(Clone, Copy)]
struct SessionAgentPanelResizeMarker;

pub(super) fn branch_suffix(muted: u32) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .text_color(rgb(muted))
        .text_size(miaominal_settings::scaled_font_size(12.))
        .font_weight(FontWeight::MEDIUM)
        .child(i18n::string("agent.flow.branch_suffix"))
}

impl Render for SessionAgentPanelResizeMarker {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().w(px(1.0)).h(px(1.0))
    }
}

pub(in crate::ui) fn clamp_session_agent_panel_width(width: f32) -> f32 {
    width.clamp(SESSION_AGENT_PANEL_MIN_WIDTH, SESSION_AGENT_PANEL_MAX_WIDTH)
}

fn session_agent_message_column_width(panel_width: f32, rem_size: f32) -> f32 {
    let reserved_width = 2.0 * SESSION_AGENT_CONTENT_INSET_REMS * rem_size;
    (panel_width - reserved_width).max(1.0)
}

fn render_session_agent_resize_handle(
    controller: Entity<AgentController>,
    is_dragging: bool,
) -> gpui_kit::AnyElement {
    HoverSurface::resize_handle(div().id("session-agent-sidebar-resize-handle"), is_dragging)
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .bottom(px(0.0))
        .w(px(SESSION_AGENT_PANEL_RESIZE_HANDLE_WIDTH))
        .cursor_col_resize()
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            move |event: &MouseDownEvent, _window, cx| {
                gpui_kit::component::GlobalState::suppress_text_selection(cx);
                controller.update(cx, |controller, cx| {
                    let initial_width = controller.panel_width();
                    controller.set_panel_drag(Some(SessionAgentPanelDragState {
                        initial_pointer: f32::from(event.position.x),
                        initial_width,
                    }));
                    cx.notify();
                });
                cx.stop_propagation();
            },
        )
        .on_drag(
            SessionAgentPanelResizeMarker,
            |marker, _offset, _window, cx| cx.new(|_| *marker),
        )
        .into_any_element()
}

fn render_session_agent_auto_scroll_cursor_layer() -> gpui_kit::AnyElement {
    canvas(
        |bounds, window, _cx| window.insert_hitbox(bounds, gpui_kit::HitboxBehavior::Normal),
        |_bounds, _hitbox, window, _cx| {
            window.set_window_cursor_style(CursorStyle::ResizeUpDown);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .right_0()
    .bottom_0()
    .into_any_element()
}

/// The two containers supply only their navigation and available space.
/// The conversation, title, search, history and composer have a single owner.
pub(super) enum PanelLayout {
    Sidebar {
        width: f32,
        terminal_drag: bool,
    },
    Workspace {
        width: f32,
        navigation: Option<AnyElement>,
        history_visible: bool,
        linked_hosts: Option<AnyElement>,
        review: Option<AnyElement>,
    },
}

impl AgentController {
    fn handle_session_agent_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bindings = &miaominal_settings::current_settings().key_bindings;
        let is_search = bindings.search.matches_keystroke(&event.keystroke);
        let is_escape = event.keystroke.key == "escape";

        if is_search {
            cx.stop_propagation();
            let panel_view = self.session_agent().panel_view;
            if panel_view == ChatPanelView::SessionList {
                self.open_session_filter(window, cx);
            } else {
                self.open_conversation_search(window, cx);
            }
            return;
        }

        if is_escape {
            cx.stop_propagation();
            if self.model_picker {
                self.model_picker = false;
                window.focus(&self.prompt_input().focus_handle(cx), cx);
                cx.notify();
            } else if self.session_agent().context_preview.is_some() {
                self.preview_context(TerminalAction::TogglePanel, cx);
                window.focus(&self.prompt_input().focus_handle(cx), cx);
            } else if self.session_filter_open() {
                self.close_session_filter(cx);
            } else if self.conversation_search_open() {
                self.close_conversation_search(cx);
            } else if self.session_agent().editing_question() {
                self.cancel_question_edit(window, cx);
            }
        }
    }

    fn start_session_agent_auto_scroll(&mut self, pointer_y: f32, cx: &mut Context<Self>) {
        let generation = self.start_auto_scroll(pointer_y);

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(SESSION_AGENT_AUTO_SCROLL_INTERVAL)
                    .await;

                let keep_scrolling = this
                    .update(cx, |this, cx| {
                        this.tick_session_agent_auto_scroll(generation, cx)
                    })
                    .unwrap_or(false);

                if !keep_scrolling {
                    break;
                }
            }
        })
        .detach();
    }

    fn update_session_agent_auto_scroll_pointer(&mut self, pointer_y: f32, cx: &mut Context<Self>) {
        if self.update_auto_scroll_pointer(pointer_y) {
            cx.notify();
        }
    }

    fn stop_session_agent_auto_scroll(&mut self, cx: &mut Context<Self>) {
        if self.stop_auto_scroll() {
            cx.notify();
        }
    }

    fn begin_session_agent_text_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.finish_text_drag(cx);
        let conversation = self.session_agent().conversation_view.as_ref().cloned();
        if let Some(conversation) = conversation.as_ref() {
            conversation.update(cx, |view, _cx| view.begin_selection_drag());
        }
        self.begin_text_drag(position, conversation);
    }

    fn update_session_agent_text_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            if self.text_drag_active() {
                self.finish_text_drag(cx);
            }
            return;
        }
        if self.text_drag_paused_tail() {
            return;
        }
        let Some(origin) = self.text_drag_origin() else {
            return;
        };
        let delta_x = f32::from(event.position.x - origin.x);
        let delta_y = f32::from(event.position.y - origin.y);
        if delta_x * delta_x + delta_y * delta_y
            < SESSION_AGENT_TEXT_DRAG_THRESHOLD * SESSION_AGENT_TEXT_DRAG_THRESHOLD
        {
            return;
        }

        let Some(conversation) = self.text_drag_conversation() else {
            return;
        };
        if conversation.read(cx).pause_tail_following() {
            self.set_text_drag_paused_tail(true);
            cx.notify();
        }
    }

    fn tick_session_agent_auto_scroll(&mut self, generation: u64, cx: &mut Context<Self>) -> bool {
        if !(self.workspace.active || self.panel_open())
            || self.session_agent().panel_view != ChatPanelView::Conversation
        {
            self.stop_session_agent_auto_scroll(cx);
            return false;
        }

        let Some(auto_scroll) = self.auto_scroll() else {
            return false;
        };
        if auto_scroll.generation != generation {
            return false;
        }

        let distance = auto_scroll.pointer_y - auto_scroll.anchor_y;
        let active_distance = distance.abs() - SESSION_AGENT_AUTO_SCROLL_DEAD_ZONE;
        if active_distance <= 0.0 {
            return true;
        }

        let step = (active_distance * SESSION_AGENT_AUTO_SCROLL_SPEED)
            .min(SESSION_AGENT_AUTO_SCROLL_MAX_STEP)
            * distance.signum();
        let conversation = self.session_agent().conversation_view.as_ref().cloned();
        if step.abs() >= 0.1
            && let Some(conversation) = conversation
        {
            conversation.read(cx).scroll_by(px(step));
            cx.notify();
        }

        true
    }

    pub(super) fn render_agent_search_button(
        &self,
        view: ChatPanelView,
        entity: Entity<Self>,
    ) -> AnyElement {
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let text_muted = crate::ui::theme::palette_tone_rgb(
            material.palettes.neutral_variant,
            if material.dark { 65 } else { 50 },
        );
        let icon_bg = roles.surface_container;
        let is_conversation = view == ChatPanelView::Conversation;
        let is_search_open = if is_conversation {
            self.conversation_search_open()
        } else {
            self.session_filter_open()
        };
        let search_tooltip = i18n::string(if is_conversation {
            if is_search_open {
                "workspace.panel.agent.tooltips.close_conversation_search"
            } else {
                "workspace.panel.agent.tooltips.search_conversation"
            }
        } else if is_search_open {
            "workspace.panel.agent.tooltips.close_history_search"
        } else {
            "workspace.panel.agent.tooltips.search_history"
        });

        div()
            .id(if is_conversation {
                "session-agent-search"
            } else {
                "session-agent-filter"
            })
            .test_support()
            .child(icon_button_with_tooltip(
                AppIcon::Search,
                search_tooltip,
                26.0,
                8.0,
                Some(icon_bg),
                Some(if is_search_open {
                    roles.primary
                } else {
                    text_muted
                }),
                None,
                move |window, cx| {
                    let controller = entity.clone();
                    controller.update(cx, |controller, cx| {
                        if view == ChatPanelView::SessionList {
                            if controller.session_filter_open() {
                                controller.close_session_filter(cx);
                            } else {
                                controller.open_session_filter(window, cx);
                            }
                        } else if controller.conversation_search_open() {
                            controller.close_conversation_search(cx);
                        } else {
                            controller.open_conversation_search(window, cx);
                        }
                    });
                },
            ))
            .into_any_element()
    }

    pub(super) fn new_chat_button(entity: Entity<Self>) -> AnyElement {
        div()
            .id("session-agent-new-chat")
            .test_support()
            .child(
                Button::new("new-chat-button")
                    .ghost()
                    .small()
                    .compact()
                    .icon(AppIcon::Plus)
                    .tooltip(i18n::string("workspace.panel.agent.tooltips.new_chat"))
                    .accessibility_label(i18n::string("workspace.panel.agent.tooltips.new_chat"))
                    .on_click(move |_, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.finish_text_drag(cx);
                            this.workspace.drawer = false;
                            this.start_new_conversation(window, cx);
                            window.focus(&this.prompt_input().focus_handle(cx), cx);
                        })
                    }),
            )
            .into_any_element()
    }

    fn render_session_agent_toolbar(
        &self,
        entity: Entity<Self>,
        view: ChatPanelView,
        layout: PanelLayout,
    ) -> AnyElement {
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let text_muted = crate::ui::theme::palette_tone_rgb(
            material.palettes.neutral_variant,
            if material.dark { 65 } else { 50 },
        );
        let icon_bg = roles.surface_container;
        let is_conversation = view == ChatPanelView::Conversation;
        let show_new = !matches!(
            &layout,
            PanelLayout::Workspace {
                history_visible: true,
                ..
            }
        );
        let (sidebar, navigation, linked_hosts, review) = match layout {
            PanelLayout::Sidebar { .. } => (true, None, None, None),
            PanelLayout::Workspace {
                navigation,
                linked_hosts,
                review,
                ..
            } => (false, navigation, linked_hosts, review),
        };
        let back_entity = entity.clone();
        let close_entity = entity.clone();
        let edit_entity = entity.clone();
        let editing = is_conversation && self.editing_title();
        let title_input = self.title_input();
        let title_input_for_edit = title_input.clone();
        let is_branch = is_conversation
            && self
                .session_agent()
                .session_id
                .as_ref()
                .is_some_and(|id| self.branches.contains(id));
        let display_text = if is_conversation {
            self.session_agent()
                .title
                .clone()
                .unwrap_or_else(|| i18n::string("workspace.panel.agent.sidebar_title"))
        } else {
            i18n::string("workspace.panel.agent.chat")
        };

        h_flex()
            .w_full()
            .h(px(30.0))
            .items_center()
            .gap_1()
            .children(navigation)
            .when(sidebar && is_conversation, |this| {
                this.child(div().id("session-agent-back-to-history").child(
                    icon_button_with_tooltip(
                        AppIcon::CornerLeftUp,
                        i18n::string("workspace.panel.agent.tooltips.back_to_history"),
                        26.0,
                        8.0,
                        Some(icon_bg),
                        Some(text_muted),
                        None,
                        move |window, cx| {
                            let entity = back_entity.clone();
                            entity.update(cx, |this, cx| {
                                this.finish_text_drag(cx);
                                this.show_chat_history(window, cx);
                            });
                        },
                    ),
                ))
            })
            .when(show_new, |bar| {
                bar.child(Self::new_chat_button(entity.clone()))
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .pl_1()
                    .text_size(miaominal_settings::FontSize::Input.scaled())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(roles.on_surface))
                    .when(editing, move |this| {
                        this.child(
                            div()
                                .flex_1()
                                .child(HintedInput::new(&title_input).appearance(false).w_full()),
                        )
                    })
                    .when(!editing, move |this| {
                        let click_entity = edit_entity.clone();
                        let edit_title_input = title_input_for_edit.clone();
                        let text = display_text.clone();
                        this.child(
                            h_flex()
                                .min_w_0()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .id("session-agent-title")
                                        .test_support()
                                        .min_w_0()
                                        .overflow_x_hidden()
                                        .text_ellipsis()
                                        .when(is_conversation, move |this| {
                                            this.cursor_text().on_click(
                                                move |_click, window, cx| {
                                                    click_entity.update(cx, |this, cx| {
                                                        let current_title = this
                                                            .session_agent()
                                                            .title
                                                            .clone()
                                                            .unwrap_or_default();
                                                        set_input_value(
                                                            &edit_title_input,
                                                            current_title,
                                                            window,
                                                            cx,
                                                        );
                                                        this.set_editing_title(true, cx);
                                                    });
                                                },
                                            )
                                        })
                                        .child(text),
                                )
                                .when(is_branch, |row| row.child(branch_suffix(text_muted))),
                        )
                    }),
            )
            .children(linked_hosts)
            .child(self.render_agent_search_button(view, entity))
            .children(review)
            .when(sidebar, |row| {
                row.child(
                    div()
                        .id("session-agent-close")
                        .child(icon_button_with_tooltip(
                            AppIcon::PanelRight,
                            i18n::string("workspace.panel.agent.tooltips.close_panel"),
                            26.0,
                            8.0,
                            Some(icon_bg),
                            Some(text_muted),
                            None,
                            move |_window, cx| {
                                let entity = close_entity.clone();
                                entity.update(cx, |this, cx| {
                                    this.finish_text_drag(cx);
                                    this.set_panel_open(false);
                                    cx.notify();
                                });
                            },
                        )),
                )
            })
            .into_any_element()
    }

    pub(in crate::ui) fn render_session_agent_sidebar(
        &mut self,
        entity: Entity<Self>,
        settings: AgentPreferencesPort,
        terminal_originated_selection_drag_active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let roles = miaominal_settings::current_theme().material.roles;
        let panel_width = clamp_session_agent_panel_width(self.panel_width());
        let is_dragging = self.panel_drag().is_some();

        card_surface(roles.surface_container, 16.0)
            .id("session-agent-sidebar")
            .relative()
            .w(px(panel_width))
            .h_full()
            .flex_shrink_0()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .child(render_session_agent_resize_handle(
                entity.clone(),
                is_dragging,
            ))
            .child(self.render_session_agent_panel(
                entity,
                settings,
                PanelLayout::Sidebar {
                    width: panel_width,
                    terminal_drag: terminal_originated_selection_drag_active,
                },
                window,
                cx,
            ))
            .into_any_element()
    }

    pub(super) fn render_session_agent_panel(
        &mut self,
        entity: Entity<Self>,
        settings: AgentPreferencesPort,
        layout: PanelLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (view, width, terminal_drag) = match &layout {
            PanelLayout::Sidebar {
                width,
                terminal_drag,
            } => (self.session_agent().panel_view, *width, *terminal_drag),
            PanelLayout::Workspace { width, .. } => (ChatPanelView::Conversation, *width, false),
        };
        let drop_controller = entity.clone();
        let roles = miaominal_settings::current_theme().material.roles;
        let busy = self.session_agent().is_busy();
        let toolbar = self.render_session_agent_toolbar(entity.clone(), view, layout);
        let composer = session_agent_composer::render_session_agent_composer(
            self,
            entity.clone(),
            settings,
            window,
            cx,
        );
        let content = match view {
            ChatPanelView::SessionList => {
                let history = self.render_session_agent_history_panel(entity.clone(), window, cx);
                v_flex()
                    .size_full()
                    .overflow_hidden()
                    .child(div().flex_1().min_h_0().child(history))
                    .child(composer)
                    .into_any_element()
            }
            ChatPanelView::Conversation => {
                self.render_conversation(entity, composer, width, terminal_drag, window, cx)
            }
        };
        v_flex()
            .relative()
            .size_full()
            .overflow_hidden()
            .items_center()
            .on_drop::<ExternalPaths>(move |paths, window, cx| {
                if crate::ui::contracts::workspace::is_internal_tab_drag_paths(paths, cx)
                    || paths.paths().is_empty()
                {
                    return;
                }
                cx.stop_propagation();
                drop_controller.update(cx, |controller, cx| {
                    if controller.session_agent().is_busy() {
                        cx.emit(AppCommand::Feedback(i18n::string("agent.flow.attach_busy")));
                        return;
                    }
                    controller.ingest_attachment_paths_and_report(paths.paths().to_vec(), cx);
                    window.focus(&controller.prompt_input().focus_handle(cx), cx);
                });
            })
            .child(
                h_flex()
                    .w_full()
                    .h(px(42.))
                    .flex_shrink_0()
                    .items_center()
                    .px_2()
                    .child(toolbar),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w(px(width))
                    .max_w_full()
                    .child(content),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .invisible()
                    .drag_over::<ExternalPaths>(|style, paths, _, cx| {
                        if crate::ui::contracts::workspace::is_internal_tab_drag_paths(paths, cx) {
                            style
                        } else {
                            style.visible()
                        }
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(16.))
                    .border_1()
                    .border_color(rgb(roles.primary))
                    .bg(rgb(roles.surface_container).opacity(0.87))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .text_color(rgb(roles.primary))
                            .child(Icon::new(AppIcon::Paperclip).size(px(18.)))
                            .child(i18n::string(if busy {
                                "agent.flow.attach_busy"
                            } else {
                                "agent.flow.drop_files"
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_conversation(
        &mut self,
        entity: Entity<Self>,
        composer: AnyElement,
        width: f32,
        terminal_originated_selection_drag_active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let text_muted = crate::ui::theme::palette_tone_rgb(
            material.palettes.neutral_variant,
            if material.dark { 65 } else { 50 },
        );
        let message_column_width =
            session_agent_message_column_width(width, f32::from(window.rem_size()));
        let show_scrollable_messages =
            !self.session_agent().messages.is_empty() || self.session_agent().is_busy();
        let conversation = match self.panel_conversation_view() {
            Some(conversation) => conversation,
            // A conversation surface must always have a projection; recreate
            // it from state instead of rendering an empty panel.
            None => self.ensure_conversation_view(cx),
        };
        let conversation_list_state = conversation.read(cx).list_state();

        // Chat search state
        let search_input_entity = self.conversation_search_input();
        let search_match_count = self.conversation_search_match_count();
        let search_current_match = self.conversation_search_current_match();
        let search_status = self.conversation_search_status();
        let search_visibility = self.advance_conversation_search_bar(window, cx.reduce_motion());

        let close_search_entity = entity.clone();
        let next_entity = entity.clone();
        let prev_entity = entity.clone();

        let unsaved = self.session_agent().unsaved;
        let retry = entity.clone();
        div()
            .id("session-agent-panel-content")
            .size_full()
            .relative()
            .track_focus(&self.focus())
            .on_key_down(cx.listener(Self::handle_session_agent_key_down))
            .child(
                v_flex()
                    .size_full()
                    .overflow_hidden()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .pl(gpui_kit::rems(SESSION_AGENT_CONTENT_INSET_REMS))
                            .pt_2()
                            .gap_3()
                            .when(unsaved>0,|el|el.child(h_flex().gap_1().text_color(rgb(miaominal_settings::current_theme().material.roles.error)).child(i18n::string("agent.flow.unsaved")).child(Button::new("retry-save").ghost().small().label(i18n::string("agent.flow.retry_save")).on_click(move|_,_,cx|retry.read(cx).retry_save()))))
                            // Search overlay bar
                            .when_some(search_visibility, {
                                let search_input = search_input_entity.clone();
                                let close_ent = close_search_entity.clone();
                                let next_ent = next_entity.clone();
                                let prev_ent = prev_entity.clone();
                                let match_count = search_match_count;
                                let current_match = search_current_match;
                                let status_text = search_status.clone();
                                move |this, visibility| {
                                    this.child(
                                        v_flex()
                                            .w_full()
                                            .gap_1()
                                            .py_1()
                                            .pr(gpui_kit::rems(SESSION_AGENT_CONTENT_INSET_REMS))
                                            .opacity(visibility)
                                            .top(px((1.0 - visibility) * 8.0))
                                            .child(search_filter_input(
                                                &search_input.clone(),
                                                SearchInputStyle::Compact,
                                                {
                                                    // Suffix: match counter + prev/next + close
                                                    let close_ent = close_ent.clone();
                                                    let next_ent = next_ent.clone();
                                                    let prev_ent = prev_ent.clone();
                                                    let match_info = if let Some(ref st) = status_text {
                                                        st.clone()
                                                    } else if match_count > 0 {
                                                        format!("{}/{}", current_match.map_or(1, |c| c + 1), match_count)
                                                    } else {
                                                        String::new()
                                                    };
                                                    Some(
                                                        h_flex()
                                                            .gap_1()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .text_size(miaominal_settings::FontSize::Body.scaled())
                                                                    .text_color(rgb(text_muted))
                                                                    .child(match_info),
                                                            )
                                                            .child(icon_button_with_tooltip(
                                                                AppIcon::ChevronUp,
                                                                i18n::string("workspace.panel.agent.tooltips.previous_search_match"),
                                                                16.0,
                                                                4.0,
                                                                Some(roles.surface_container_high),
                                                                Some(text_muted),
                                                                None,
                                                                move |_window, cx| {
                                                                    prev_ent.update(cx, |controller, cx| {
                                                                        controller.navigate_conversation_search_prev(cx);
                                                                    });
                                                                },
                                                            ))
                                                            .child(icon_button_with_tooltip(
                                                                AppIcon::ChevronDown,
                                                                i18n::string("workspace.panel.agent.tooltips.next_search_match"),
                                                                16.0,
                                                                4.0,
                                                                Some(roles.surface_container_high),
                                                                Some(text_muted),
                                                                None,
                                                                move |_window, cx| {
                                                                    next_ent.update(cx, |controller, cx| {
                                                                        controller.navigate_conversation_search_next(cx);
                                                                    });
                                                                },
                                                            ))
                                                            .child(icon_button_with_tooltip(
                                                                AppIcon::PanelRight,
                                                                i18n::string("workspace.panel.agent.tooltips.close_search"),
                                                                16.0,
                                                                4.0,
                                                                Some(roles.surface_container_high),
                                                                Some(text_muted),
                                                                None,
                                                                move |_window, cx| {
                                                                    close_ent.update(cx, |controller, cx| {
                                                                        controller.close_conversation_search(cx);
                                                                    });
                                                                },
                                                            ))
                                                            .into_any_element(),
                                                    )
                                                },
                                            )),
                                    )
                                }
                            })
                            .child(div().flex_1().min_h_0().child(if show_scrollable_messages {
                                div()
                                    .relative()
                                    .size_full()
                                    .min_h_0()
                                    .child(
                                        div()
                                            .id("session-agent-scroll")
                                            .size_full()
                                            .overflow_x_hidden()
                                            .capture_any_mouse_down(cx.listener(
                                                 move |this, event: &MouseDownEvent, _window, cx| {
                                                    if event.button == MouseButton::Left {
                                                        this.begin_session_agent_text_drag(
                                                            event.position,
                                                            cx,
                                                        );
                                                    }
                                                    if this.auto_scroll().is_some() {
                                                        this.stop_session_agent_auto_scroll(cx);
                                                        cx.stop_propagation();
                                                    } else if event.button != MouseButton::Middle {
                                                        this.stop_session_agent_auto_scroll(cx);
                                                    }
                                                },
                                            ))
                                            .on_mouse_down(
                                                MouseButton::Middle,
                                                cx.listener(
                                                    move |this,
                                                          event: &MouseDownEvent,
                                                          _window,
                                                          cx| {
                                                        if this.auto_scroll().is_none() {
                                                            this.start_session_agent_auto_scroll(
                                                                f32::from(event.position.y),
                                                                cx,
                                                            );
                                                            cx.stop_propagation();
                                                        }
                                                    },
                                                ),
                                            )
                                            .on_mouse_move(cx.listener(
                                                move |this,
                                                      event: &MouseMoveEvent,
                                                      _window,
                                                      cx| {
                                                        this.update_session_agent_text_drag(
                                                            event, cx,
                                                        );
                                                      this.update_session_agent_auto_scroll_pointer(
                                                          f32::from(event.position.y),
                                                          cx,
                                                      );
                                                  },
                                              ))
                                            .child(self.render_session_agent_messages(
                                                entity.clone(),
                                                message_column_width,
                                                terminal_originated_selection_drag_active,
                                                window,
                                                cx,
                                            ))
                                            .when(self.auto_scroll().is_some(), |this| {
                                                this.child(render_session_agent_auto_scroll_cursor_layer())
                                            }),
                                    )
                                    .vertical_scrollbar(&conversation_list_state)
                                    .into_any_element()
                            } else {
                                div()
                                    .id("session-agent-empty")
                                    .size_full()
                                    .overflow_hidden()
                                    .child(self.render_session_agent_messages(
                                        entity.clone(),
                                        message_column_width,
                                        terminal_originated_selection_drag_active,
                                        window,
                                        cx,
                                    ))
                                    .into_any_element()
                            })),
                    )
                    .child(composer),
            )
            .with_animation(
                "session-agent-conversation-view",
                container_transition_animation(),
                |element, delta| element.opacity(delta).top(px((1.0 - delta) * 8.0)),
            )
            .into_any_element()
    }

    pub(super) fn render_session_agent_history_panel(
        &mut self,
        entity: Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let search_visibility = self.advance_session_filter_bar(window, cx.reduce_motion());
        session_agent_history::render_session_agent_history_panel(
            self,
            entity,
            cx,
            search_visibility,
        )
    }

    fn render_session_agent_messages(
        &mut self,
        entity: Entity<Self>,
        message_column_width: f32,
        terminal_originated_selection_drag_active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        session_agent_conversation::render_session_agent_messages(
            self,
            message_column_width,
            terminal_originated_selection_drag_active,
            entity,
            window,
            cx,
        )
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn conversation_uses_balanced_insets_without_a_second_scrollbar_gutter() {
        for width in [240.0, 300.0, 356.0, 488.0, 720.0] {
            for rem_size in [14.0, 16.0, 20.0, 24.0] {
                let leading = SESSION_AGENT_CONTENT_INSET_REMS * rem_size;
                let column = session_agent_message_column_width(width, rem_size);
                let trailing = width - leading - column;
                assert!((leading - trailing).abs() < 0.01);
                assert!(column > 0.0 && column < width);
            }
        }
        // At the screenshot's width, use 8px per side (16px base), not
        // 12px of panel padding plus a second 16px scrollbar reservation.
        assert_eq!(session_agent_message_column_width(488.0, 16.0), 472.0);
    }
}

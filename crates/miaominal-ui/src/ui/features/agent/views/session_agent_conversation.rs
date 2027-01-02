use super::super::*;
use super::session_agent_panel::SESSION_AGENT_USER_BUBBLE_MAX_WIDTH;
use super::session_agent_tool_parse::*;
use super::session_agent_tool_ui::*;
use super::session_agent_tools::*;
use super::session_agent_utils::*;
use crate::ui::components::icon_button_with_tooltip;
use crate::ui::features::agent::conversation_view::{DisclosureFrame, SessionAgentMessageView};
use crate::ui::i18n;
use gpui_kit::component::ElementExt as _;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::{AnimationExt as _, Role, TestSupportExt as _};

#[derive(Clone, Copy)]
enum MessageAction {
    Copy,
    Edit,
    Branch(BranchAction),
}

#[derive(Default)]
struct TurnProjection {
    first: bool,
    hidden: bool,
    commands: usize,
    actions: usize,
    running: bool,
    failed: usize,
    open: bool,
    thinking_end: Option<usize>,
    details: Option<String>,
}
fn grouped_tool(tool: &SessionAgentToolCall) -> bool {
    tool.status != SessionAgentToolStatus::WaitingForConfirmation
        && !(tool.name == "update_plan" && tool.status == SessionAgentToolStatus::Completed)
}

impl TurnProjection {
    fn new(state: &SessionAgentState, i: usize) -> Self {
        let mut p = Self::default();
        let Some(m) = state.messages.get(i) else {
            return p;
        };
        if m.role == SessionAgentMessageRole::User || m.trace.notice {
            return p;
        }
        let model = m.trace.meta.model.as_ref();
        let same = |row: &SessionAgentMessage| {
            row.trace.turn == m.trace.turn
                && !row.trace.notice
                && row.role != SessionAgentMessageRole::User
                && row.trace.meta.model.as_ref() == model
        };
        let key = &m.trace.turn;
        p.first = i == 0 || !same(&state.messages[i - 1]);
        p.open = state.folds.get(key).copied().unwrap_or(false);
        let folded =
            |row: &SessionAgentMessage| !p.open && row.tool_call.as_ref().is_some_and(grouped_tool);
        let rows = || state.messages[i..].iter().take_while(|r| same(r));
        if let Some(tool) = &m.tool_call {
            p.hidden = folded(m)
                || (tool.name == "update_plan"
                    && tool.status == SessionAgentToolStatus::Completed
                    && rows().skip(1).any(|row| {
                        row.tool_call.as_ref().is_some_and(|next| {
                            next.name == "update_plan"
                                && next.status == SessionAgentToolStatus::Completed
                        })
                    }));
        } else if m.thinking.is_some() {
            // Keep the transcript and streaming item indices intact. A collapsed
            // command between two fragments doesn't break the visible paragraph.
            let transparent = |row: &SessionAgentMessage| {
                folded(row)
                    || (row.role == SessionAgentMessageRole::Assistant && row.content.is_empty())
            };
            p.hidden = state.messages[..i]
                .iter()
                .rev()
                .take_while(|r| same(r))
                .find(|r| !transparent(r))
                .is_some_and(|r| r.thinking.is_some());
            if !p.hidden {
                p.thinking_end = rows()
                    .enumerate()
                    .take_while(|(_, row)| row.thinking.is_some() || transparent(row))
                    .filter(|(_, row)| row.thinking.is_some())
                    .map(|(offset, _)| i + offset)
                    .last()
                    .filter(|end| *end > i);
            }
        }
        // Place the disclosure immediately before the first grouped tool.
        let summary = m.tool_call.as_ref().is_some_and(grouped_tool)
            && !state.messages[..i]
                .iter()
                .rev()
                .take_while(|r| same(r))
                .any(|r| r.tool_call.as_ref().is_some_and(grouped_tool));
        let show_details = p.first && state.details.contains(key);
        if !show_details && !summary {
            return p;
        }
        let mut seen = std::collections::HashSet::new();
        let mut tokens = [0u64; 3];
        let mut elapsed = 0;
        for row in rows() {
            let t = &row.trace;
            if show_details && seen.insert(&t.meta.completion) {
                elapsed += t.meta.response_ms;
                if let Some(usage) = state.usage.get(&t.meta.completion) {
                    tokens[0] += usage.input_tokens;
                    tokens[1] += usage.output_tokens;
                    tokens[2] += usage.cached_input_tokens;
                }
            }
            if summary
                && let Some(tool) = &row.tool_call
                && grouped_tool(tool)
            {
                use SessionAgentToolStatus::*;
                if tool.name == "run_shell" && !matches!(tool.status, Rejected | Cancelled) {
                    p.commands += 1;
                } else {
                    p.actions += 1;
                }
                p.running |=
                    tool.name == "run_shell" && matches!(tool.status, Pending | InProgress);
                p.failed += usize::from(matches!(tool.status, Failed | TimedOut));
            }
        }
        if show_details {
            let detail = model
                .map(|s| {
                    format!(
                        "{} · {}{}\n{}",
                        s.provider,
                        s.requested,
                        s.effort
                            .as_ref()
                            .map(|e| format!(" · {e}"))
                            .unwrap_or_default(),
                        s.response.as_deref().unwrap_or("")
                    )
                })
                .unwrap_or_default();
            p.details = Some(format!(
                "{}  ·  {}\n{}  ·  {}",
                i18n::string("agent.flow.model"),
                detail.trim(),
                i18n::string_args(
                    "agent.flow.tokens",
                    &[
                        ("input", &tokens[0].to_string()),
                        ("output", &tokens[1].to_string()),
                        ("cached", &tokens[2].to_string())
                    ]
                ),
                format_duration_ms(elapsed as u128)
            ));
        }
        p
    }
    fn header(
        &self,
        m: &SessionAgentMessage,
        agent: Entity<AgentController>,
        index: usize,
    ) -> Option<AnyElement> {
        if !self.first && self.commands + self.actions == 0 {
            return None;
        }
        let r = miaominal_settings::current_theme().material.roles;
        let name = m
            .trace
            .meta
            .model
            .as_ref()
            .map(|s| s.label())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| i18n::string("workspace.panel.agent.assistant"));
        let time = format_local_timestamp(Some(
            SystemTime::UNIX_EPOCH + Duration::from_secs(m.trace.at.max(0) as u64),
        ));
        let key = m.trace.turn.clone();
        let key2 = key.clone();
        let ctrl = agent.clone();
        let open = self.open;
        let mut stats = Vec::new();
        if self.commands > 0 {
            let key = match (self.running, self.commands) {
                (true, 1) => "agent.flow.running_command",
                (true, _) => "agent.flow.running_commands",
                (false, 1) => "agent.flow.ran_command",
                (false, _) => "agent.flow.ran_commands",
            };
            stats.push(i18n::string_args(
                key,
                &[("count", &self.commands.to_string())],
            ));
        }
        if self.actions > 0 {
            stats.push(i18n::string_args(
                "agent.flow.steps",
                &[("count", &self.actions.to_string())],
            ));
        }
        if self.failed > 0 {
            stats.push(i18n::string_args(
                "agent.flow.failed_count",
                &[("count", &self.failed.to_string())],
            ));
        }
        Some(
            v_flex()
                .w_full()
                .px_1()
                .pb_1()
                .gap_1()
                .when(self.first && !m.trace.turn.is_empty(), |el| {
                    el.pt_2().child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_2()
                            .text_color(rgb(r.on_surface_variant))
                            .text_size(miaominal_settings::scaled_font_size(11.))
                            .child(
                                Icon::new(AppIcon::Sparkles)
                                    .size(px(15.))
                                    .text_color(rgb(r.primary)),
                            )
                            .child(
                                div()
                                    .id(("agent-model", index))
                                    .min_w_0()
                                    .text_ellipsis()
                                    .text_size(miaominal_settings::scaled_font_size(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(r.on_surface))
                                    .cursor_pointer()
                                    .on_click(move |_, _, cx| {
                                        ctrl.update(cx, |c, cx| {
                                            c.toggle_trace(key.clone(), true, false, cx)
                                        })
                                    })
                                    .child(name),
                            )
                            .child(time.get(11..16).unwrap_or("").to_string()),
                    )
                })
                .when(!stats.is_empty(), |el| {
                    el.child(
                        h_flex()
                            .id(("agent-fold", index))
                            .aria_expanded(open)
                            .test_support()
                            .items_center()
                            .gap_1()
                            .py_1()
                            .cursor_pointer()
                            .text_size(miaominal_settings::scaled_font_size(12.))
                            .text_color(rgb(r.on_surface_variant))
                            .hover(|s| s.text_color(rgb(r.on_surface)))
                            .on_click(move |_, _, cx| {
                                agent.update(cx, |c, cx| {
                                    c.toggle_trace(key2.clone(), false, !open, cx)
                                })
                            })
                            .child(crate::ui::assets::terminal_icon().size(px(14.)))
                            .child(div().min_w_0().text_ellipsis().child(stats.join(" · ")))
                            .child(
                                Icon::from(if open {
                                    AppIcon::ChevronDown
                                } else {
                                    AppIcon::Next
                                })
                                .size(px(13.)),
                            ),
                    )
                })
                .when_some(self.details.clone(), |el, details| {
                    el.child(
                        div()
                            .bg(rgb(r.surface_container_high))
                            .p_2()
                            .rounded(px(12.))
                            .text_size(miaominal_settings::scaled_font_size(12.))
                            .child(details),
                    )
                })
                .into_any_element(),
        )
    }
}
fn closed_shell_block(source: &str, code: &str) -> bool {
    if code.trim().is_empty() || code.contains('\0') {
        return false;
    }
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        let Some(tag) = line.trim().strip_prefix("```") else {
            continue;
        };
        let shell = matches!(
            tag.trim().to_ascii_lowercase().as_str(),
            "sh" | "shell" | "bash" | "zsh" | "fish" | "powershell" | "pwsh" | "cmd"
        );
        let mut body = String::new();
        for line in lines.by_ref() {
            if line.trim() == "```" {
                if shell && body.trim_end() == code.trim_end() {
                    return true;
                }
                break;
            }
            body.push_str(line);
            body.push('\n');
        }
    }
    false
}

const SESSION_AGENT_MESSAGE_ENTER_OFFSET: f32 = 8.0;

fn reveal_message_body(frame: DisclosureFrame, expanded: bool, body: AnyElement) -> AnyElement {
    // The inner row keeps its natural height as text streams or wraps. Only
    // the wrapper clips the content, so measurement works even at zero height.
    let visibility = frame.visibility;
    let height = frame.height;
    v_flex()
        .w_full()
        .flex_none()
        .min_h_0()
        .overflow_hidden()
        .when(visibility < 1.0, |wrapper| {
            wrapper.h(height.get() * visibility).opacity(visibility)
        })
        .when(!expanded, |wrapper| {
            wrapper
                .capture_any_mouse_down(|_, _, cx| cx.stop_propagation())
                .capture_any_mouse_up(|_, _, cx| cx.stop_propagation())
        })
        .child(
            div()
                .relative()
                .w_full()
                .flex_none()
                .on_prepaint(move |bounds, _, _| height.set(bounds.size.height))
                .child(body),
        )
        .into_any_element()
}

fn session_agent_text_selectable(terminal_originated_selection_drag_active: bool) -> bool {
    !terminal_originated_selection_drag_active
}

fn render_session_agent_message_with_enter_motion<E>(
    element: E,
    enter_key: Option<u64>,
) -> gpui_kit::AnyElement
where
    E: IntoElement + Styled + 'static,
{
    if let Some(enter_key) = enter_key {
        element
            .with_animation(
                SharedString::from(format!("session-agent-message-enter-{enter_key}")),
                list_enter_animation(),
                |element, delta| {
                    element
                        .opacity(delta)
                        .top(px((1.0 - delta) * SESSION_AGENT_MESSAGE_ENTER_OFFSET))
                },
            )
            .into_any_element()
    } else {
        element.into_any_element()
    }
}

pub(in crate::ui::features::agent) fn render_session_agent_messages(
    agent: &mut AgentController,
    message_column_width: f32,
    terminal_originated_selection_drag_active: bool,
    entity: Entity<AgentController>,
    _window: &mut Window,
    cx: &mut Context<AgentController>,
) -> gpui_kit::AnyElement {
    if agent.session_agent().messages.is_empty() && !agent.session_agent().is_busy() {
        let r = miaominal_settings::current_theme().material.roles;
        let mut shortcuts = v_flex()
            .id("agent-suggestions")
            .test_support()
            .w_full()
            .max_w(px(334.))
            .mx_auto()
            .gap_1()
            .p_3()
            .child(h_flex().w_full().justify_center().pb_2().child(
                crate::ui::components::empty_state::empty_state_emblem(AppIcon::Sparkles, 312.),
            ));
        for (i, key) in [
            "agent.flow.diagnose",
            "agent.flow.services",
            "agent.flow.logs",
        ]
        .into_iter()
        .enumerate()
        {
            let prompt = i18n::string(key);
            let ctrl = entity.clone();
            shortcuts = shortcuts.child(
                h_flex()
                    .id(("agent-quick", i))
                    .test_support()
                    .w_full()
                    .items_center()
                    .gap_3()
                    .rounded(px(11.))
                    .hover(|s| s.bg(rgb(r.surface_container_high)))
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .text_color(rgb(r.on_surface_variant))
                    .child(
                        match i {
                            0 => Icon::new(AppIcon::Search),
                            1 => Icon::new(gpui_kit::assets::IconName::Activity),
                            _ => Icon::new(AppIcon::Notebook),
                        }
                        .size(px(16.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .text_color(rgb(r.on_surface))
                            .child(prompt.clone()),
                    )
                    .child(Icon::new(AppIcon::CornerLeftUp).size(px(14.)))
                    .on_click(move |_, window, cx| {
                        ctrl.update(cx, |c, cx| {
                            let input = c.prompt_input();
                            crate::ui::components::forms::set_textarea_value(
                                &input,
                                prompt.clone(),
                                window,
                                cx,
                            );
                            window.focus(&input.focus_handle(cx), cx);
                        })
                    }),
            );
        }
        return div()
            .size_full()
            .overflow_y_scrollbar()
            .child(v_flex().min_h_full().justify_center().child(shortcuts))
            .into_any_element();
    }

    let conversation = match agent.panel_conversation_view() {
        Some(conversation) => conversation,
        None => agent.ensure_conversation_view(cx),
    };
    let (generating_view, list_state) = {
        let conversation = conversation.read(cx);
        (conversation.generating_view(), conversation.list_state())
    };

    // Search is intentionally projected only into visible rows. Normal streaming rows never
    // split their full Markdown source into blocks.
    let search_match_set: std::collections::HashSet<(usize, usize)> = agent
        .session_agent()
        .search_match_indices
        .iter()
        .copied()
        .collect();
    let current_match_block = agent
        .session_agent()
        .search_current_match
        .and_then(|c| agent.session_agent().search_match_indices.get(c).copied());

    gpui_kit::list(
        list_state,
        cx.processor(move |agent, index: usize, window, cx| {
            let (message_view, generating, message_count) = {
                let conversation = conversation.read(cx);
                (
                    conversation.message(index),
                    conversation.is_generating(),
                    conversation.message_count(),
                )
            };
            let Some(message_view) = message_view else {
                if generating
                    && index == message_count
                    && !agent
                        .session_agent()
                        .messages
                        .iter()
                        .rev()
                        .take_while(|m| m.role != SessionAgentMessageRole::User)
                        .any(|m| {
                            m.tool_call.as_ref().is_some_and(|t| {
                                matches!(
                                    t.status,
                                    SessionAgentToolStatus::WaitingForConfirmation
                                        | SessionAgentToolStatus::InProgress
                                )
                            })
                        })
                {
                    return div()
                        .w(px(message_column_width))
                        .max_w(px(message_column_width))
                        .flex_shrink_0()
                        .child(generating_view.clone())
                        .into_any_element();
                }
                return div().into_any_element();
            };
            let row_focus_handle = message_view.focus_handle(cx);

            let selectable =
                session_agent_text_selectable(terminal_originated_selection_drag_active);
            let (role, expanded, content_empty) = {
                let view = message_view.read(cx);
                (
                    view.role(),
                    view.message()
                        .thinking
                        .as_ref()
                        .is_some_and(|thinking| thinking.expanded),
                    view.content().trim().is_empty(),
                )
            };
            let search_active = agent
                .session_agent()
                .search_query
                .as_ref()
                .is_some_and(|query| !query.trim().is_empty());
            let needs_markdown = !content_empty
                && !search_active
                && match role {
                    SessionAgentMessageRole::ToolCall => false,
                    SessionAgentMessageRole::Thinking => expanded,
                    _ => true,
                };
            let mut markdown_state = if needs_markdown {
                message_view.update(cx, |view, cx| view.set_selectable(selectable, cx));
                message_view.read(cx).markdown_state()
            } else {
                None
            };

            let (mut message, mut estimated_tokens, mut elapsed_thinking_ms) =
                message_view.update(cx, |view, _cx| {
                    let mut message = view.render_snapshot(search_active);
                    message.motion.enter_key = view.active_enter_motion_key();
                    (message, view.estimated_tokens(), view.elapsed_thinking_ms())
                });
            let projection = TurnProjection::new(&agent.session_agent(), index);
            let header = projection.header(&message, entity.clone(), index);
            if projection.hidden {
                return header.unwrap_or_else(|| div().into_any_element());
            }
            let mut content_empty = content_empty;
            if let Some(end) = projection.thinking_end {
                let state = agent.session_agent();
                let rows = &state.messages[index..=end];
                let mut elapsed = 0;
                let mut active = false;
                let mut parts = Vec::new();
                estimated_tokens = 0;
                for (offset, row) in rows.iter().enumerate() {
                    let Some(thinking) = &row.thinking else {
                        continue;
                    };
                    active |= thinking.elapsed_ms.is_none();
                    elapsed += thinking
                        .elapsed_ms
                        .unwrap_or_else(|| thinking.started_at.elapsed().as_millis());
                    if let Some(view) = conversation.read(cx).message(index + offset) {
                        estimated_tokens += view.read(cx).estimated_tokens();
                    }
                    if !row.content.trim().is_empty() {
                        content_empty = false;
                        if expanded {
                            parts.push(row.content.as_str());
                        }
                    }
                }
                if let Some(thinking) = &mut message.thinking {
                    thinking.elapsed_ms = (!active).then_some(elapsed);
                }
                elapsed_thinking_ms = Some(elapsed);
                markdown_state = None;
                message.content = parts.join("\n\n");
            }
            let rendered = render_session_agent_message(
                agent,
                message_column_width,
                terminal_originated_selection_drag_active,
                index,
                &message,
                content_empty,
                message_view.clone(),
                markdown_state,
                estimated_tokens,
                elapsed_thinking_ms,
                entity.clone(),
                window,
                cx,
                &search_match_set,
                current_match_block,
            );
            let can_change = {
                let state = agent.session_agent();
                !state.is_busy() && !state.editing_question() && state.unsaved == 0
            };
            let show_actions =
                message.trace.committed
                    && !message.trace.notice
                    && (message.role == SessionAgentMessageRole::User
                        || (message.role == SessionAgentMessageRole::Assistant
                            && !agent.session_agent().messages.get(index + 1).is_some_and(
                                |next| next.trace.turn == message.trace.turn && !next.trace.notice,
                            )));
            let results = agent
                .session_agent()
                .results
                .get(&message.trace.id)
                .cloned()
                .unwrap_or_default();
            let result_ctrl = entity.clone();
            v_flex()
                .id(("session-agent-message-row", message_view.entity_id()))
                .group("agent-message")
                .role(Role::Group)
                .w_full()
                .pb_1()
                .track_focus(&row_focus_handle)
                .when_some(header, |el, h| el.child(h))
                .child(rendered)
                .when(message.role == SessionAgentMessageRole::Error, |el| {
                    let ctrl = entity.clone();
                    let choose = entity.clone();
                    el.child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .child(
                                Button::new(("agent-verify", index))
                                    .ghost()
                                    .small()
                                    .label(i18n::string("agent.flow.verify"))
                                    .on_click(move |_, w, cx| {
                                        ctrl.update(cx, |c, cx| {
                                            c.set_draft(
                                                i18n::string("agent.flow.check_prompt"),
                                                w,
                                                cx,
                                            )
                                        })
                                    }),
                            )
                            .child(
                                Button::new(("agent-reselect", index))
                                    .ghost()
                                    .small()
                                    .label(i18n::string("agent.flow.search"))
                                    .on_click(move |_, _, cx| {
                                        choose.update(cx, |c, cx| {
                                            c.model_picker = true;
                                            cx.notify();
                                        })
                                    }),
                            ),
                    )
                })
                .when(show_actions, |el| {
                    let r = miaominal_settings::current_theme().material.roles;
                    let user = message.role == SessionAgentMessageRole::User;
                    let mut actions = h_flex()
                        .id(("agent-answer-actions", index))
                        .w_full()
                        .invisible()
                        .group_hover("agent-message", |s| s.visible())
                        .when(user, |el| el.justify_end())
                        .gap_1()
                        .px_1();
                    use MessageAction::{Branch, Copy, Edit};
                    let available: &[_] = if !can_change {
                        &[(Copy, "workspace.menu.copy", AppIcon::Copy)]
                    } else if user {
                        &[
                            (Copy, "workspace.menu.copy", AppIcon::Copy),
                            (Edit, "agent.flow.edit", AppIcon::Edit),
                        ]
                    } else {
                        &[
                            (Copy, "workspace.menu.copy", AppIcon::Copy),
                            (
                                Branch(BranchAction::Retry),
                                "agent.flow.retry",
                                AppIcon::Rotate,
                            ),
                            (
                                Branch(BranchAction::Continue),
                                "agent.flow.continue",
                                AppIcon::Forward,
                            ),
                            (
                                Branch(BranchAction::Fork),
                                "agent.flow.branch",
                                AppIcon::CornerLeftUp,
                            ),
                        ]
                    };
                    for &(action, key, icon) in available {
                        let owner = entity.clone();
                        let view = message_view.clone();
                        let item_id = message.trace.id.clone();
                        actions = actions.child(
                            icon_button_with_tooltip(
                                icon,
                                i18n::string(key),
                                24.,
                                Some(r.surface_container_high),
                                Some(r.on_surface_variant),
                                None,
                                move |window, cx| {
                                    owner.update(cx, |c, cx| match action {
                                        Copy => c.copy_text(
                                            i18n::string("workspace.panel.agent.labels.message"),
                                            view.read(cx).content().to_string(),
                                            cx,
                                        ),
                                        Edit => c.edit_question(&item_id, window, cx),
                                        Branch(action) => c.branch_at(index, action, window, cx),
                                    })
                                },
                            )
                            .id((key, index))
                            .test_support(),
                        );
                    }
                    el.child(actions)
                })
                .children(results.into_iter().enumerate().map(move |(i, data)| {
                    let ctrl = result_ctrl.clone();
                    let r = miaominal_settings::current_theme().material.roles;
                    v_flex()
                        .p_2()
                        .gap_1()
                        .rounded(px(12.))
                        .bg(rgb(r.surface_container_high))
                        .text_size(miaominal_settings::scaled_font_size(12.))
                        .child(
                            div()
                                .id(("manual-result", i))
                                .max_h(px(146.))
                                .overflow_y_scroll()
                                .child(data.as_ref().clone()),
                        )
                        .child(
                            Button::new(("analyze", i))
                                .ghost()
                                .small()
                                .label(i18n::string("agent.flow.analyze"))
                                .on_click(move |_, window, cx| {
                                    ctrl.update(cx, |c, cx| {
                                        c.set_draft(
                                            format!(
                                                "{}\n{}",
                                                i18n::string("agent.flow.analyze_prompt"),
                                                data
                                            ),
                                            window,
                                            cx,
                                        )
                                    })
                                }),
                        )
                }))
                .into_any_element()
        }),
    )
    .with_sizing_behavior(gpui_kit::ListSizingBehavior::Auto)
    .size_full()
    .w(px(message_column_width))
    .max_w(px(message_column_width))
    .min_w_0()
    .overflow_x_hidden()
    .pb_2()
    .into_any_element()
}

// The built-in clipboard control does not expose its button shape.
#[derive(gpui_kit::IntoElement)]
struct CodeCopyButton(SharedString);

impl gpui_kit::RenderOnce for CodeCopyButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let copied = window.use_keyed_state("copy", cx, |_, _| false);
        let done = *copied.read(cx);
        Button::new("copy")
            .ghost()
            .xsmall()
            .rounded_full()
            .icon(if done { AppIcon::Check } else { AppIcon::Copy })
            .accessibility_label(i18n::string("workspace.menu.copy"))
            .when(!done, |button| {
                button.on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(self.0.to_string()));
                    copied.update(cx, |value, cx| {
                        *value = true;
                        cx.notify();
                    });
                    let copied = copied.downgrade();
                    cx.spawn(async move |cx| {
                        cx.background_executor().timer(Duration::from_secs(2)).await;
                        let _ = copied.update(cx, |value, cx| {
                            *value = false;
                            cx.notify();
                        });
                    })
                    .detach();
                })
            })
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "the renderer receives independent message, selection, sizing, and GPUI context inputs"
)]
pub(in crate::ui::features::agent) fn render_session_agent_markdown(
    terminal_originated_selection_drag_active: bool,
    id: impl Into<ElementId>,
    message: &SessionAgentMessage,
    markdown_state: Option<Entity<TextViewState>>,
    _color: u32,
    entity: Entity<AgentController>,
    _window: &mut Window,
    _cx: &mut Context<AgentController>,
) -> gpui_kit::AnyElement {
    if markdown_state.is_none() && message.content.trim().is_empty() {
        return div().into_any_element();
    }

    let id = id.into();
    let text_view_id = (id.clone(), "markdown");
    let material = miaominal_settings::current_theme().material;
    let roles = material.roles;
    let on_surface_variant = roles.on_surface_variant;
    let selectable = session_agent_text_selectable(terminal_originated_selection_drag_active);

    let can_run = message.role == SessionAgentMessageRole::Assistant
        && message.trace.committed
        && !message.trace.notice
        && !message.trace.meta.truncated
        && message.trace.meta.targets.len() == 1;
    let parent = message.trace.id.clone();
    let scope = message.trace.meta.scope.clone();
    let text_view = if let Some(state) = markdown_state {
        TextView::new(&state)
    } else {
        TextView::markdown(text_view_id, message.content.clone())
    };

    div()
        .id(id)
        .w_full()
        .min_w_0()
        .min_h(px(20.0))
        .overflow_x_hidden()
        .child(
            text_view
                .style(
                    gpui_kit::component::text::TextViewStyle::default().code_block(
                        gpui_kit::StyleRefinement::default()
                            .border_0()
                            .pt(px(38.))
                            .rounded(px(12.))
                            .bg(rgb(roles.surface_container_lowest)),
                    ),
                )
                .code_block_actions(move |code_block, _window, cx| {
                    let code = code_block.code();
                    let language = code_block.lang().unwrap_or_else(|| "text".into());
                    let runnable = can_run
                        && matches!(
                            language.to_ascii_lowercase().as_str(),
                            "sh" | "shell"
                                | "bash"
                                | "zsh"
                                | "fish"
                                | "powershell"
                                | "pwsh"
                                | "cmd"
                        )
                        && {
                            let state = entity.read(cx).session_agent();
                            !state.is_busy()
                                && state
                                    .item_messages
                                    .get(&parent)
                                    .and_then(|i| state.messages.get(*i))
                                    .is_some_and(|row| closed_shell_block(&row.content, &code))
                        };
                    let action = entity.clone();
                    let parent = parent.clone();
                    let command = code.to_string();
                    // One-line commands can be typed into the terminal for the
                    // user to review and run (Enter is never pressed).
                    let bound = entity.read(cx).capture_execution_context();
                    let scope = scope.clone();
                    let insert = crate::ui::features::agent::controller::insertable_command(&code)
                        .filter(|_| runnable)
                        .map(|command| {
                            let entity = entity.clone();
                            crate::ui::components::icon_button_with_tooltip(
                                crate::ui::assets::AppIcon::Computer,
                                i18n::string("workspace.panel.agent.tooltips.insert_into_terminal"),
                                24.0,
                                None,
                                Some(on_surface_variant),
                                None,
                                move |_, cx| {
                                    entity.update(cx, |controller, cx| {
                                        if !controller.insert_command_into_terminal(
                                            &command,
                                            bound.clone(),
                                            &scope,
                                            cx,
                                        ) {
                                            cx.emit(AppCommand::Feedback(i18n::string(
                                                "agent.flow.target_changed",
                                            )));
                                        }
                                    });
                                },
                            )
                        });

                    gpui_kit::component::h_flex()
                        .gap_1()
                        .items_center()
                        .child(
                            // Language badge
                            div()
                                .px_1()
                                .rounded(px(4.0))
                                .text_size(miaominal_settings::FontSize::Body.scaled())
                                .text_color(rgb(on_surface_variant))
                                .child(language.to_string()),
                        )
                        .when_some(insert, |row, insert| row.child(insert))
                        .when(runnable, |row| {
                            row.child(
                                Button::new("agent-code-run")
                                    .ghost()
                                    .small()
                                    .compact()
                                    .label(i18n::string("agent.flow.run"))
                                    .on_click(move |_, _, cx| {
                                        action.update(cx, |c, cx| {
                                            c.review_manual(
                                                parent.clone(),
                                                command.clone(),
                                                false,
                                                cx,
                                            )
                                        })
                                    }),
                            )
                        })
                        .child(CodeCopyButton(code))
                })
                .selectable(selectable),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_session_agent_markdown_block(
    terminal_originated_selection_drag_active: bool,
    id: SharedString,
    message: &SessionAgentMessage,
    block: String,
    fg: u32,
    entity: Entity<AgentController>,
    window: &mut Window,
    cx: &mut Context<AgentController>,
) -> gpui_kit::AnyElement {
    render_session_agent_markdown(
        terminal_originated_selection_drag_active,
        id,
        &SessionAgentMessage {
            trace: message.trace.clone(),
            role: message.role,
            content: block,
            tool_call: None,
            thinking: None,
            motion: SessionAgentMessageMotion::default(),
            attachments: Default::default(),
        },
        None,
        fg,
        entity,
        window,
        cx,
    )
}

fn reveal_search_match(
    element: gpui_kit::Stateful<gpui_kit::Div>,
    agent: &AgentController,
    scroll_controller: Entity<AgentController>,
    index: usize,
    block_idx: usize,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let should_scroll = agent.session_agent().search_scroll_target == Some((index, block_idx))
        && (agent.workspace.active || agent.panel_open())
        && agent.session_agent().panel_view == ChatPanelView::Conversation
        && agent.text_drag_conversation().is_none();

    element.when(should_scroll, move |this| {
        this.on_prepaint(move |bounds, _window, cx| {
            let block_top = bounds.top();
            let scroll_controller = scroll_controller.clone();
            cx.defer(move |cx| {
                scroll_controller.update(cx, |controller, cx| {
                    let target = (index, block_idx);
                    let conversation = {
                        let state = controller.session_agent();
                        if state.search_scroll_target != Some(target) {
                            return;
                        }
                        state.conversation_view.as_ref().cloned()
                    };
                    let Some(conversation) = conversation else {
                        return;
                    };
                    let list_state = conversation.read(cx).list_state();
                    let Some(item_bounds) = list_state.bounds_for_item(index) else {
                        return;
                    };
                    let offset = block_top - item_bounds.top();
                    conversation.read(cx).scroll_to(index, offset.max(px(0.0)));
                    controller.clear_conversation_search_scroll_target(target, cx);
                });
            });
        })
    })
}

#[allow(clippy::too_many_arguments)]
fn render_session_agent_search_block(
    agent: &AgentController,
    message_column_width: f32,
    terminal_originated_selection_drag_active: bool,
    index: usize,
    block_idx: usize,
    message: &SessionAgentMessage,
    block: String,
    fg: u32,
    entity: Entity<AgentController>,
    window: &mut Window,
    cx: &mut Context<AgentController>,
    search_match_set: &std::collections::HashSet<(usize, usize)>,
    current_match_block: Option<(usize, usize)>,
) -> gpui_kit::AnyElement {
    let roles = miaominal_settings::current_theme().material.roles;
    let is_match = search_match_set.contains(&(index, block_idx));
    let is_current = current_match_block == Some((index, block_idx));
    let block = div()
        .id(SharedString::from(format!(
            "session-agent-search-block-{index}-{block_idx}"
        )))
        .w(px(message_column_width))
        .max_w(px(message_column_width))
        .min_w_0()
        .flex_shrink_0()
        .when(is_match, |this| {
            this.rounded(px(6.))
                .bg(rgb(if is_current {
                    roles.primary_container
                } else {
                    roles.surface_container_high
                }))
                .pl_1()
        })
        .child(
            div()
                .w_full()
                .min_w_0()
                .child(render_session_agent_markdown_block(
                    terminal_originated_selection_drag_active,
                    SharedString::from(format!("session-agent-message-{index}-block-{block_idx}")),
                    message,
                    block,
                    fg,
                    entity.clone(),
                    window,
                    cx,
                )),
        )
        .when(is_current, |this| {
            this.bg(color_with_alpha(roles.primary, 0x12))
                .rounded(px(6.0))
        });
    let block = reveal_search_match(block, agent, entity, index, block_idx);

    if is_current {
        block
            .with_animation(
                SharedString::from(format!("session-agent-search-current-{index}-{block_idx}")),
                short_feedback_animation(),
                move |element, delta| {
                    element.bg(color_with_alpha(
                        roles.primary,
                        (42.0 * (1.0 - delta)).round() as u8,
                    ))
                },
            )
            .into_any_element()
    } else {
        block.into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::ui::features::agent) fn render_session_agent_message(
    agent: &AgentController,
    message_column_width: f32,
    terminal_originated_selection_drag_active: bool,
    index: usize,
    message: &SessionAgentMessage,
    content_empty: bool,
    message_view: Entity<SessionAgentMessageView>,
    markdown_state: Option<Entity<TextViewState>>,
    estimated_tokens: usize,
    elapsed_thinking_ms: Option<u128>,
    entity: Entity<AgentController>,
    window: &mut Window,
    cx: &mut Context<AgentController>,
    search_match_set: &std::collections::HashSet<(usize, usize)>,
    current_match_block: Option<(usize, usize)>,
) -> gpui_kit::AnyElement {
    let material = miaominal_settings::current_theme().material;
    let roles = material.roles;
    let is_user = message.role == SessionAgentMessageRole::User;
    let is_error = message.role == SessionAgentMessageRole::Error;
    let search_active = agent
        .session_agent()
        .search_query
        .as_ref()
        .is_some_and(|query| !query.trim().is_empty());
    let context_menu_entity = entity.clone();
    let context_menu_message_view = message_view.clone();
    if message.role == SessionAgentMessageRole::Thinking {
        if content_empty {
            return div().into_any_element();
        }
        return render_session_agent_thinking(
            terminal_originated_selection_drag_active,
            message_column_width,
            index,
            message,
            message_view,
            markdown_state,
            estimated_tokens,
            elapsed_thinking_ms,
            entity,
            window,
            cx,
        )
        .into_any_element();
    }
    if content_empty && message.role == SessionAgentMessageRole::Assistant {
        return div().into_any_element();
    }
    if message.role == SessionAgentMessageRole::ToolCall {
        if agent.workspace.active && agent.session_agent().review == Some(index) {
            return Button::new(("agent-inline-review", index))
                .ghost()
                .small()
                .icon(AppIcon::File)
                .label(i18n::string("agent.workspace.reviewing"))
                .on_click(move |_, _, cx| entity.update(cx, |c, cx| c.set_review(None, cx)))
                .into_any_element();
        }
        if agent.workspace.active
            && super::workspace::reviewable(message)
            && let Some(tool) = message
                .tool_call
                .as_ref()
                .filter(|tool| tool.status == SessionAgentToolStatus::WaitingForConfirmation)
        {
            let diff = message_view.read(cx).patch_diff();
            let files = diff
                .as_ref()
                .map(|(state, _)| state.read(cx).files())
                .unwrap_or_default();
            let title = match files {
                [] => tool.summary.clone(),
                [file] => file
                    .path()
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_owned(),
                _ => i18n::string_args(
                    "agent.workspace.file_count",
                    &[("count", &files.len().to_string())],
                ),
            };
            let wide = message_column_width >= 385.;
            return h_flex()
                .id(("agent-review-summary", index))
                .test_support()
                .w_full()
                .min_w_0()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(px(12.))
                .bg(rgb(roles.surface_container_high))
                .text_size(miaominal_settings::scaled_font_size(12.))
                .child(
                    Icon::new(AppIcon::File)
                        .size(px(15.))
                        .text_color(rgb(roles.on_surface_variant)),
                )
                .child(div().min_w_0().text_ellipsis().child(title))
                .when(!files.is_empty() && message_column_width > 300., |el| {
                    let added: usize = files.iter().map(|f| f.additions()).sum();
                    let removed: usize = files.iter().map(|f| f.deletions()).sum();
                    el.child(
                        div()
                            .text_color(rgb(material.extended.success.color))
                            .child(format!("+{added}")),
                    )
                    .child(
                        div()
                            .text_color(rgb(roles.error))
                            .child(format!("−{removed}")),
                    )
                })
                .child(div().flex_1())
                .when(wide, |el| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .text_color(rgb(material.extended.warning.color))
                            .child(i18n::string("workspace.panel.agent.history.needs_approval")),
                    )
                })
                .child(
                    Button::new(("agent-show-change", index))
                        .small()
                        .ghost()
                        .label(i18n::string("agent.workspace.review"))
                        .icon(AppIcon::PanelRight)
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |c, cx| c.set_review(Some(index), cx))
                        }),
                )
                .into_any_element();
        }
        return render_session_agent_tool_call(
            agent,
            message_column_width,
            terminal_originated_selection_drag_active,
            index,
            message,
            message_view,
            entity,
            window,
            cx,
        )
        .into_any_element();
    }
    if message.role == SessionAgentMessageRole::Assistant {
        let blocks = search_active.then(|| split_message_into_blocks(&message.content));
        let assistant_entity = entity.clone();
        let assistant_message_view = message_view.clone();
        let fg = roles.on_surface;

        return render_session_agent_message_with_enter_motion(
            div()
                .id(SharedString::from(format!(
                    "session-agent-message-menu-{index}-assistant"
                )))
                .w(px(message_column_width))
                .max_w(px(message_column_width))
                .min_w_0()
                .flex_shrink_0()
                .overflow_x_hidden()
                .px_1()
                .py_1()
                .when(!search_active, |this| {
                    this.child(render_session_agent_markdown(
                        terminal_originated_selection_drag_active,
                        SharedString::from(format!("session-agent-message-{index}-assistant")),
                        message,
                        markdown_state.clone(),
                        fg,
                        entity.clone(),
                        window,
                        cx,
                    ))
                })
                .when(search_active, |this| {
                    this.child(
                        v_flex().gap_2().children(
                            blocks
                                .as_deref()
                                .unwrap_or_default()
                                .iter()
                                .enumerate()
                                .map(|(block_idx, block)| {
                                    render_session_agent_search_block(
                                        agent,
                                        message_column_width,
                                        terminal_originated_selection_drag_active,
                                        index,
                                        block_idx,
                                        message,
                                        block.clone(),
                                        fg,
                                        entity.clone(),
                                        window,
                                        cx,
                                        search_match_set,
                                        current_match_block,
                                    )
                                }),
                        ),
                    )
                })
                .context_menu(move |menu, window, cx| {
                    let entity = assistant_entity.clone();
                    let message_view = assistant_message_view.clone();
                    let selected_text = gpui_kit::base::TextSelection::selected_text(window, cx);
                    let selected_text = (!selected_text.trim().is_empty()).then_some(selected_text);
                    menu.item(
                        PopupMenuItem::new(i18n::string("workspace.menu.copy")).on_click(
                            move |_, _window, cx| {
                                let text = message_view.read(cx).content().to_string();
                                let text = selected_text.clone().unwrap_or(text);
                                entity.update(cx, |controller, cx| {
                                    controller.copy_text(
                                        i18n::string("workspace.panel.agent.labels.message"),
                                        text,
                                        cx,
                                    );
                                });
                            },
                        ),
                    )
                }),
            message.motion.enter_key,
        );
    }

    let bg = if is_user {
        roles.primary_container
    } else if is_error {
        roles.error_container
    } else {
        roles.surface_container_high
    };
    let fg = if is_user {
        roles.on_primary_container
    } else if is_error {
        roles.on_error_container
    } else {
        roles.on_surface
    };
    let label = match message.role {
        SessionAgentMessageRole::User => i18n::string("workspace.panel.agent.you"),
        SessionAgentMessageRole::Assistant => i18n::string("workspace.panel.agent.assistant"),
        SessionAgentMessageRole::Thinking => i18n::string("workspace.panel.agent.thinking"),
        SessionAgentMessageRole::ToolCall => i18n::string("workspace.panel.agent.tool"),
        SessionAgentMessageRole::Error => i18n::string("workspace.panel.agent.error"),
    };

    render_session_agent_message_with_enter_motion(
        h_flex()
            .id(SharedString::from(format!(
                "session-agent-message-menu-{index}-plain"
            )))
            .test_support()
            .w(px(message_column_width))
            .max_w(px(message_column_width))
            .min_w_0()
            .flex_shrink_0()
            .overflow_x_hidden()
            .when(is_user, |this| this.justify_end())
            .child(
                v_flex()
                    .mt_2()
                    .mb_2()
                    .w(px(
                        if is_user && message.attachments.is_empty() && !search_active {
                            let units = message_view
                                .read(cx)
                                .content()
                                .lines()
                                .map(|line| {
                                    line.chars()
                                        .map(|ch| if ch.is_ascii() { 0.63 } else { 1.0 })
                                        .sum::<f32>()
                                })
                                .fold(0f32, f32::max);
                            let references_width = message
                                .trace
                                .references
                                .iter()
                                .map(|name| {
                                    let units = name
                                        .chars()
                                        .map(|ch| if ch.is_ascii() { 0.65 } else { 1.0 })
                                        .sum::<f32>();
                                    (units + 1.)
                                        * f32::from(miaominal_settings::scaled_font_size(12.))
                                        + 49.
                                })
                                .fold(0f32, f32::max);
                            (units * f32::from(miaominal_settings::FontSize::Input.scaled()) + 56.)
                                .max(references_width)
                                .clamp(
                                    58.,
                                    (message_column_width * 0.94)
                                        .clamp(58., SESSION_AGENT_USER_BUBBLE_MAX_WIDTH),
                                )
                        } else {
                            message_column_width.min(SESSION_AGENT_USER_BUBBLE_MAX_WIDTH)
                        },
                    ))
                    .min_w(px(0.0))
                    .gap_1()
                    .rounded(px(16.0))
                    .rounded_br(px(4.))
                    .bg(rgb(bg))
                    .px_3()
                    .py_2()
                    .when(is_user && !message.trace.references.is_empty(), |bubble| {
                        bubble.child(
                            h_flex().w_full().min_w_0().flex_wrap().gap_1().children(
                                message
                                    .trace
                                    .references
                                    .iter()
                                    .enumerate()
                                    .map(|(i, name)| {
                                        let label = format!("@{name}");
                                        let opacity = if current_match_block == Some((index, i)) {
                                            0.32
                                        } else if search_match_set.contains(&(index, i)) {
                                            0.21
                                        } else {
                                            0.10
                                        };
                                        div()
                                            .id(SharedString::from(format!(
                                                "agent-reference-{index}-{i}"
                                            )))
                                            .max_w_full()
                                            .min_w_0()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_full()
                                            .bg(rgb(state_layer(fg, bg, opacity)))
                                            .text_color(rgb(fg))
                                            .text_size(miaominal_settings::scaled_font_size(12.))
                                            .font_family(miaominal_settings::terminal_font_family())
                                            .text_ellipsis()
                                            .child(label.clone())
                                            .tooltip(move |window, cx| {
                                                gpui_kit::component::tooltip::Tooltip::new(
                                                    label.clone(),
                                                )
                                                .build(window, cx)
                                            })
                                            .when(search_active, |el| {
                                                reveal_search_match(
                                                    el,
                                                    agent,
                                                    entity.clone(),
                                                    index,
                                                    i,
                                                )
                                            })
                                    }),
                            ),
                        )
                    })
                    .when(is_error, |this| {
                        this.child(
                            div()
                                .text_size(miaominal_settings::FontSize::Body.scaled())
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(fg))
                                .child(label),
                        )
                    })
                    .when(!search_active, |this| {
                        this.child(render_session_agent_markdown(
                            terminal_originated_selection_drag_active,
                            SharedString::from(format!("session-agent-message-{index}-plain")),
                            message,
                            markdown_state,
                            fg,
                            entity.clone(),
                            window,
                            cx,
                        ))
                    })
                    .when(search_active, |this| {
                        this.children(
                            split_message_into_blocks(&message.content)
                                .iter()
                                .enumerate()
                                .map(|(block_idx, block)| {
                                    render_session_agent_search_block(
                                        agent,
                                        message_column_width
                                            .min(SESSION_AGENT_USER_BUBBLE_MAX_WIDTH),
                                        terminal_originated_selection_drag_active,
                                        index,
                                        message.trace.references.len() + block_idx,
                                        message,
                                        block.clone(),
                                        fg,
                                        entity.clone(),
                                        window,
                                        cx,
                                        search_match_set,
                                        current_match_block,
                                    )
                                }),
                        )
                    })
                    .when(is_user && !message.attachments.is_empty(), |this| {
                        this.child(render_session_agent_message_attachments(
                            &message.attachments,
                            roles,
                        ))
                    }),
            )
            .context_menu(move |menu, window, cx| {
                let entity = context_menu_entity.clone();
                let message_view = context_menu_message_view.clone();
                let selected_text = gpui_kit::base::TextSelection::selected_text(window, cx);
                let selected_text = (!selected_text.trim().is_empty()).then_some(selected_text);
                menu.item(
                    PopupMenuItem::new(i18n::string("workspace.menu.copy")).on_click(
                        move |_, _window, cx| {
                            let text = message_view.read(cx).content().to_string();
                            let text = selected_text.clone().unwrap_or(text);
                            entity.update(cx, |controller, cx| {
                                controller.copy_text(
                                    i18n::string("workspace.panel.agent.labels.message"),
                                    text,
                                    cx,
                                );
                            });
                        },
                    ),
                )
            }),
        message.motion.enter_key,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "the renderer receives independent animation, message, layout, and GPUI context inputs"
)]
pub(in crate::ui::features::agent) fn render_session_agent_thinking(
    terminal_originated_selection_drag_active: bool,
    message_column_width: f32,
    index: usize,
    message: &SessionAgentMessage,
    message_view: Entity<SessionAgentMessageView>,
    markdown_state: Option<Entity<TextViewState>>,
    token_count: usize,
    elapsed_thinking_ms: Option<u128>,
    entity: Entity<AgentController>,
    window: &mut Window,
    cx: &mut Context<AgentController>,
) -> gpui_kit::AnyElement {
    let material = miaominal_settings::current_theme().material;
    let text_muted = crate::ui::theme::palette_tone_rgb(
        material.palettes.neutral_variant,
        if material.dark { 65 } else { 50 },
    );
    let expanded = message
        .thinking
        .as_ref()
        .is_some_and(|thinking| thinking.expanded);
    let elapsed_ms = elapsed_thinking_ms.unwrap_or_default();
    let is_active_thinking = message
        .thinking
        .as_ref()
        .is_some_and(|t| t.elapsed_ms.is_none());
    let toggle_controller = entity.clone();
    let frame = message_view.update(cx, |view, cx| {
        view.disclosure_frame(expanded, window, cx.reduce_motion())
    });
    let show_body = expanded || frame.visibility > 0.0;
    let markdown_state = if !expanded && show_body {
        message_view.read(cx).markdown_state()
    } else {
        markdown_state
    };
    let toggle_message_view = message_view;

    render_session_agent_message_with_enter_motion(
        div()
            .w(px(message_column_width))
            .max_w(px(message_column_width))
            .min_w_0()
            .flex_shrink_0()
            .overflow_x_hidden()
            .child(
                v_flex()
                    .gap(gpui_kit::rems(0.25 * frame.visibility))
                    .pl_1()
                    .child(
                        h_flex()
                            .id(("session-agent-thinking-header", index))
                            .test_support()
                            .gap_2()
                            .items_center()
                            .cursor_pointer()
                            .text_size(miaominal_settings::FontSize::Body.scaled())
                            .text_color(rgb(text_muted))
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                cx.stop_propagation();
                                toggle_controller.update(cx, |controller, cx| {
                                    let snapshot = controller.toggle_thinking_expanded(index, cx);
                                    if let Some(snapshot) = snapshot {
                                        toggle_message_view.update(cx, |view, cx| {
                                            view.set_message_snapshot(snapshot, cx);
                                        });
                                    }
                                });
                            })
                            .child(
                                div()
                                    .size(px(14.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new(if expanded {
                                            AppIcon::ChevronDown
                                        } else {
                                            AppIcon::Next
                                        })
                                        .size(px(14.0)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(miaominal_settings::scaled_font_size(12.))
                                    .child(if is_active_thinking {
                                        i18n::string("workspace.panel.agent.thinking_title")
                                    } else if elapsed_ms >= 1000 {
                                        i18n::string_args(
                                            "agent.workspace.thought_time",
                                            &[("seconds", &(elapsed_ms / 1000).to_string())],
                                        )
                                    } else {
                                        i18n::string("agent.flow.thought")
                                    }),
                            )
                            .when(is_active_thinking, |this| {
                                this.child(format_duration_ms(elapsed_ms))
                            })
                            .when(is_active_thinking, |this| {
                                this.child(format!("~{token_count} tok"))
                            }),
                    )
                    .when(show_body, |this| {
                        let body = render_session_agent_markdown(
                            terminal_originated_selection_drag_active,
                            SharedString::from(format!("session-agent-message-{index}-thinking")),
                            message,
                            markdown_state,
                            text_muted,
                            entity.clone(),
                            window,
                            cx,
                        );
                        this.child(
                            div()
                                .id(("thinking-content", index))
                                .test_support()
                                .child(reveal_message_body(frame, expanded, body)),
                        )
                    }),
            ),
        message.motion.enter_key,
    )
}

fn render_session_agent_tool_status_indicator(
    tool_id: &str,
    status: SessionAgentToolStatus,
    color: u32,
) -> gpui_kit::AnyElement {
    let dot = div()
        .size(px(6.0))
        .rounded(px(999.0))
        .bg(rgb(color))
        .flex_shrink_0();
    let id = SharedString::from(format!("session-agent-tool-status-{tool_id}-{status:?}"));

    dot.with_animation(id, short_feedback_animation(), move |element, delta| {
        let base = if matches!(
            status,
            SessionAgentToolStatus::Pending
                | SessionAgentToolStatus::WaitingForConfirmation
                | SessionAgentToolStatus::InProgress
        ) {
            0.38
        } else {
            0.48
        };
        element.opacity(base + delta * (1.0 - base))
    })
    .into_any_element()
}

fn tool_heading(
    message: &SessionAgentMessage,
    tool: &SessionAgentToolCall,
    expanded: bool,
    muted: u32,
    color: u32,
    colors: ToolTerminalColors,
) -> AnyElement {
    use miaominal_agent::transcript::ToolDisplay;
    let exec = message.trace.meta.tool.as_ref();
    let display = message.trace.display.as_deref();
    let (target, duration) = match display {
        Some(ToolDisplay::Shell {
            target,
            duration_ms,
            ..
        }) => (target.as_deref(), *duration_ms),
        _ => (
            exec.map(|e| e.target.as_str()),
            exec.map_or(0, |e| e.duration_ms),
        ),
    };
    let args = serde_json::from_str::<serde_json::Value>(&tool.arguments).ok();
    let target = target
        .filter(|v| !v.is_empty())
        .or_else(|| args.as_ref()?.get("target")?.as_str())
        .or_else(|| {
            message
                .trace
                .meta
                .targets
                .first()
                .filter(|_| message.trace.meta.targets.len() == 1)
                .map(String::as_str)
        })
        .unwrap_or_default();
    let time = if let Some(t) = message.trace.started {
        format_duration_ms(t.elapsed().as_millis())
    } else if duration > 0 {
        format_duration_ms(duration as u128)
    } else {
        String::new()
    };
    if !expanded
        && tool.name == "run_shell"
        && let Some((command, _)) = tool_call_summary_line(tool)
    {
        let failed = matches!(
            tool.status,
            SessionAgentToolStatus::Failed | SessionAgentToolStatus::TimedOut
        );
        let ink = if failed { color } else { muted };
        let label = match tool.status {
            SessionAgentToolStatus::Completed => i18n::string("agent.flow.ran"),
            SessionAgentToolStatus::Failed => i18n::string("agent.flow.command_failed"),
            _ => pending_result_text(tool),
        };
        return h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .pl_2()
            .items_center()
            .text_size(miaominal_settings::scaled_font_size(12.))
            .text_color(rgb(ink))
            .child(crate::ui::assets::terminal_icon().size(px(14.)))
            .child(div().min_w_0().flex_1().text_ellipsis().child(format!(
                "{label}  {}",
                command.strip_prefix("$ ").unwrap_or(&command)
            )))
            .when(!target.is_empty(), |e| {
                e.child(
                    div()
                        .max_w(px(130.))
                        .text_ellipsis()
                        .child(format!("@{}", target.trim_start_matches('@'))),
                )
            })
            .child(Icon::from(AppIcon::Next).size(px(12.)))
            .into_any_element();
    }
    let mut title = session_agent_tool_title(&tool.name);
    if let Some(ToolDisplay::Plan { items }) = display {
        title = format!(
            "{} · {}/{}",
            title,
            items
                .iter()
                .filter(|p| p.status == miaominal_agent::transcript::PlanStatus::Completed)
                .count(),
            items.len()
        );
    }
    if tool.status != SessionAgentToolStatus::Completed {
        title = match display {
            Some(ToolDisplay::Shell {
                exit_code: Some(code),
                ..
            }) if tool.status == SessionAgentToolStatus::Failed => {
                format!("{} · {code}", i18n::string("agent.flow.failed"))
            }
            _ => format!("{title} · {}", pending_result_text(tool)),
        };
    }
    let icon = match tool.status {
        SessionAgentToolStatus::Completed => div()
            .size(px(18.))
            .rounded_full()
            .flex()
            .justify_center()
            .items_center()
            .bg(color_with_alpha(color, 30))
            .child(
                Icon::from(AppIcon::Check)
                    .size(px(13.))
                    .text_color(rgb(color)),
            )
            .into_any_element(),
        SessionAgentToolStatus::Failed
        | SessionAgentToolStatus::Rejected
        | SessionAgentToolStatus::TimedOut
        | SessionAgentToolStatus::Cancelled => Icon::from(AppIcon::Close)
            .size(px(16.))
            .text_color(rgb(color))
            .into_any_element(),
        _ => render_session_agent_tool_status_indicator(&tool.id, tool.status, color),
    };
    h_flex()
        .flex_1()
        .min_w_0()
        .gap_2()
        .items_center()
        .child(div().w(px(18.)).flex().justify_center().child(icon))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            div()
                                .min_w_0()
                                .text_ellipsis()
                                .text_size(miaominal_settings::scaled_font_size(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(title),
                        )
                        .when(!target.is_empty(), |e| {
                            e.child(
                                div()
                                    .id(SharedString::from(format!(
                                        "agent-tool-target-{}",
                                        tool.id
                                    )))
                                    .max_w(px(220.))
                                    .tooltip({
                                        let label = format!("@{}", target.trim_start_matches('@'));
                                        move |window, cx| {
                                            gpui_kit::component::tooltip::Tooltip::new(
                                                label.clone(),
                                            )
                                            .build(window, cx)
                                        }
                                    })
                                    .text_ellipsis()
                                    .text_size(miaominal_settings::scaled_font_size(11.))
                                    .text_color(rgb(muted))
                                    .child(format!("@{}", target.trim_start_matches('@'))),
                            )
                        }),
                )
                .when_some(
                    (!expanded).then(|| tool_call_summary_line(tool)).flatten(),
                    |e, summary| {
                        e.child(
                            div()
                                .w_full()
                                .overflow_hidden()
                                .h(miaominal_settings::scaled_line_height(17.))
                                .child(render_tool_summary_line(summary, colors)),
                        )
                    },
                ),
        )
        .child(
            div()
                .text_size(miaominal_settings::scaled_font_size(11.))
                .text_color(rgb(muted))
                .child(time),
        )
        .child(
            Icon::from(if expanded {
                AppIcon::ChevronDown
            } else {
                AppIcon::Next
            })
            .size(px(13.))
            .text_color(rgb(muted)),
        )
        .into_any_element()
}

fn session_agent_tool_title(tool_name: &str) -> String {
    match tool_name {
        "workspace_info" => i18n::string("workspace.panel.agent.tool_titles.workspace_info"),
        "read" => i18n::string("workspace.panel.agent.tool_titles.read"),
        "list" => i18n::string("workspace.panel.agent.tool_titles.list"),
        "glob" => i18n::string("workspace.panel.agent.tool_titles.glob"),
        "grep" => i18n::string("workspace.panel.agent.tool_titles.grep"),
        "apply_patch" => i18n::string("workspace.panel.agent.tool_titles.apply_patch"),
        "run_shell" => i18n::string("workspace.panel.agent.tool_titles.run_shell"),
        "start_job" => i18n::string("workspace.panel.agent.tool_titles.start_job"),
        "list_jobs" => i18n::string("workspace.panel.agent.tool_titles.list_jobs"),
        "poll_job" => i18n::string("workspace.panel.agent.tool_titles.poll_job"),
        "stop_job" => i18n::string("workspace.panel.agent.tool_titles.stop_job"),
        "edit_file" => i18n::string("workspace.panel.agent.tool_titles.edit_file"),
        "write_file" => i18n::string("workspace.panel.agent.tool_titles.write_file"),
        "job_start" => i18n::string("workspace.panel.agent.tool_titles.job_start"),
        "job_poll" => i18n::string("workspace.panel.agent.tool_titles.job_poll"),
        "job_stop" => i18n::string("workspace.panel.agent.tool_titles.job_stop"),
        "terminal_read" => i18n::string("workspace.panel.agent.tool_titles.terminal_read"),
        "update_plan" => i18n::string("workspace.panel.agent.tool_titles.update_plan"),
        "web_search" => i18n::string("workspace.panel.agent.tool_titles.web_search"),
        "web_fetch" => i18n::string("workspace.panel.agent.tool_titles.web_fetch"),
        "ask_user" | "approval" => i18n::string("workspace.panel.agent.tool_titles.ask_user"),
        _ => tool_name.to_string(),
    }
}

/// MD3 state layer: `overlay` at `opacity` over `base` (both 0xRRGGBB).
fn state_layer(overlay: u32, base: u32, opacity: f32) -> u32 {
    let mix = |shift: u32| {
        let o = ((overlay >> shift) & 0xff) as f32;
        let b = ((base >> shift) & 0xff) as f32;
        ((b + (o - b) * opacity).round().clamp(0.0, 255.0) as u32) << shift
    };
    mix(16) | mix(8) | mix(0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AgentActionButtonKind {
    Primary,
    Tonal,
    Choice,
}

fn render_session_agent_text_action_button(
    id: SharedString,
    label: String,
    description: Option<String>,
    kind: AgentActionButtonKind,
    roles: miaominal_settings::theme::Md3Roles,
    cx: &App,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui_kit::AnyElement {
    use crate::ui::components::button::ButtonCustomVariant;

    let primary = kind == AgentActionButtonKind::Primary;
    let full_width = kind == AgentActionButtonKind::Choice;
    let (background, foreground) = if primary {
        (roles.primary, roles.on_primary)
    } else {
        (roles.secondary_container, roles.on_secondary_container)
    };
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(rgb(background).into())
                .foreground(rgb(foreground).into())
                .hover(rgb(state_layer(foreground, background, 0.08)).into())
                .active(rgb(state_layer(foreground, background, 0.12)).into()),
        )
        .small()
        .rounded_full()
        .bg(rgb(background))
        .text_color(rgb(foreground))
        .flex_shrink_0()
        .accessibility_label(label.clone())
        .when(full_width, |this| this.w_full())
        .map(|button| match description {
            None => button.font_weight(FontWeight::SEMIBOLD).label(label),
            Some(description) => button.h_auto().min_h_8().py_2().rounded_lg().child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .gap_1()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
                    .child(
                        div()
                            .text_color(rgb(if primary {
                                roles.on_primary
                            } else {
                                roles.on_secondary_container
                            }))
                            .child(description),
                    ),
            ),
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
        .into_any_element()
}

pub(super) fn render_session_agent_approval_actions(
    agent: &AgentController,
    tool_id: &str,
    entity: Entity<AgentController>,
    roles: miaominal_settings::theme::Md3Roles,
    cx: &App,
) -> gpui_kit::AnyElement {
    let (grant_prefix, editable, _target) =
        agent
            .pending_approval_details(tool_id)
            .unwrap_or((None, None, String::new()));
    let input_mode = agent.approval_input_mode(tool_id);
    let input = agent.ask_user_input();
    let allow_tool_id = tool_id.to_string();
    let allow_entity = entity.clone();
    let deny_tool_id = tool_id.to_string();
    let deny_entity = entity.clone();
    let menu_tool_id = tool_id.to_string();
    let menu_entity = entity.clone();
    let submit_entity = entity;

    v_flex()
        .w_full()
        .gap_2()
        .px_3()
        .pb_3()
        .when_some(agent.session_agent().pending_approval(tool_id), |el, a| {
            el.child(
                div()
                    .text_size(miaominal_settings::scaled_font_size(12.))
                    .text_color(rgb(miaominal_settings::current_theme()
                        .material
                        .extended
                        .warning
                        .color))
                    .child(format!("L{} · {}", a.risk as u8, a.reason)),
            )
        })
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(render_session_agent_text_action_button(
                    SharedString::from(format!("agent-approve-{tool_id}")),
                    i18n::string("workspace.panel.agent.tool_actions.approve"),
                    None,
                    AgentActionButtonKind::Primary,
                    roles,
                    cx,
                    move |_window, cx| {
                        let tool_id = allow_tool_id.clone();
                        allow_entity.update(cx, |controller, cx| {
                            controller.approve_session_agent_tool_call(tool_id, cx);
                        });
                    },
                ))
                .child(render_session_agent_text_action_button(
                    SharedString::from(format!("agent-deny-{tool_id}")),
                    i18n::string("workspace.panel.agent.tool_actions.deny"),
                    None,
                    AgentActionButtonKind::Tonal,
                    roles,
                    cx,
                    move |_window, cx| {
                        let tool_id = deny_tool_id.clone();
                        deny_entity.update(cx, |controller, cx| {
                            controller.deny_tool_call_with_reason(tool_id, String::new(), cx);
                        });
                    },
                ))
                .child(
                    Button::new(SharedString::from(format!(
                        "session-agent-approval-more-{tool_id}"
                    )))
                    .ghost()
                    .small()
                    .dropdown_caret(true)
                    .label(i18n::string("workspace.panel.agent.tool_actions.more"))
                    .dropdown_menu(move |menu, _, _| {
                        let mut menu = menu.min_w(220.0);
                        if let Some(prefix) = grant_prefix.clone() {
                            let tool_id = menu_tool_id.clone();
                            let entity = menu_entity.clone();
                            menu = menu.item(
                                PopupMenuItem::new(i18n::string_args(
                                    "workspace.panel.agent.tool_actions.approve_session",
                                    &[("prefix", &prefix)],
                                ))
                                .on_click(move |_, _, cx| {
                                    let tool_id = tool_id.clone();
                                    entity.update(cx, |controller, cx| {
                                        controller
                                            .approve_session_agent_tool_call_for_session_scope(
                                                tool_id, cx,
                                            );
                                    });
                                }),
                            );
                        }
                        if editable.is_some() {
                            let tool_id = menu_tool_id.clone();
                            let entity = menu_entity.clone();
                            menu = menu.item(
                                PopupMenuItem::new(i18n::string(
                                    "workspace.panel.agent.tool_actions.edit",
                                ))
                                .on_click(move |_, window, cx| {
                                    let tool_id = tool_id.clone();
                                    entity.update(cx, |controller, cx| {
                                        controller.begin_approval_input(
                                            tool_id,
                                            ApprovalInputMode::Edit,
                                            window,
                                            cx,
                                        );
                                    });
                                }),
                            );
                        }
                        let tool_id = menu_tool_id.clone();
                        let entity = menu_entity.clone();
                        menu.item(
                            PopupMenuItem::new(i18n::string(
                                "workspace.panel.agent.tool_actions.deny_with_reason",
                            ))
                            .on_click(move |_, window, cx| {
                                let tool_id = tool_id.clone();
                                entity.update(cx, |controller, cx| {
                                    controller.begin_approval_input(
                                        tool_id,
                                        ApprovalInputMode::DenyReason,
                                        window,
                                        cx,
                                    );
                                });
                            }),
                        )
                    }),
                ),
        )
        .when_some(input_mode, |this, mode| {
            this.child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div().flex_1().min_w(px(0.0)).child(
                            HintedInput::new(&input)
                                .w_full()
                                .border_0()
                                .rounded(px(6.0))
                                .bg(rgb(roles.surface_container_highest))
                                .text_color(rgb(roles.on_surface)),
                        ),
                    )
                    .child(icon_button_with_tooltip(
                        AppIcon::Send,
                        i18n::string(match mode {
                            ApprovalInputMode::Edit => {
                                "workspace.panel.agent.tool_actions.approve_edited"
                            }
                            ApprovalInputMode::DenyReason => {
                                "workspace.panel.agent.tool_actions.deny"
                            }
                        }),
                        26.0,
                        Some(roles.primary),
                        Some(roles.on_primary),
                        None,
                        move |window, cx| {
                            submit_entity.update(cx, |controller, cx| {
                                controller.submit_approval_input(window, cx);
                            });
                        },
                    )),
            )
        })
        .into_any_element()
}

fn render_session_agent_ask_user_actions(
    agent: &AgentController,
    tool_call: &SessionAgentToolCall,
    entity: Entity<AgentController>,
    roles: miaominal_settings::theme::Md3Roles,
    cx: &App,
) -> gpui_kit::AnyElement {
    let prompt = parse_ask_user_prompt(tool_call);
    let input = agent.ask_user_input();
    let submit_entity = entity.clone();

    v_flex()
        .w_full()
        .gap_2()
        .px_3()
        .pb_3()
        .when(!prompt.choices.is_empty(), |this| {
            this.child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .children(prompt.choices.iter().enumerate().map(|(index, choice)| {
                        let choice_entity = entity.clone();
                        let tool_id = tool_call.id.clone();
                        let choice_id = SharedString::from(format!(
                            "session-agent-ask-user-choice-{}-{index}",
                            tool_call.id.as_str()
                        ));
                        let answer = choice.label.clone();
                        div()
                            .id(choice_id)
                            .w_full()
                            .child(render_session_agent_text_action_button(
                                SharedString::from(format!(
                                    "agent-answer-{}-{index}",
                                    tool_call.id
                                )),
                                choice.label.clone(),
                                choice.description.clone(),
                                AgentActionButtonKind::Choice,
                                roles,
                                cx,
                                move |window, cx| {
                                    let tool_id = tool_id.clone();
                                    let answer = answer.clone();
                                    choice_entity.update(cx, |controller, cx| {
                                        controller.submit_session_agent_user_answer(
                                            tool_id,
                                            answer,
                                            Some(index),
                                            false,
                                            window,
                                            cx,
                                        );
                                    });
                                },
                            ))
                            .into_any_element()
                    })),
            )
        })
        .when(prompt.allow_custom, |this| {
            this.child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div().flex_1().min_w(px(0.0)).child(
                            HintedInput::new(&input)
                                .w_full()
                                .border_0()
                                .rounded(px(6.0))
                                .bg(rgb(roles.surface_container_highest))
                                .text_color(rgb(roles.on_surface)),
                        ),
                    )
                    .child(icon_button_with_tooltip(
                        AppIcon::Send,
                        i18n::string("workspace.panel.agent.tooltips.submit_answer"),
                        26.0,
                        Some(roles.primary),
                        Some(roles.on_primary),
                        None,
                        move |window, cx| {
                            let entity = submit_entity.clone();
                            entity.update(cx, |controller, cx| {
                                controller.submit_active_session_agent_user_answer(window, cx);
                            });
                        },
                    )),
            )
        })
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "the renderer receives independent tool state, selection, sizing, and GPUI context inputs"
)]
pub(in crate::ui::features::agent) fn render_session_agent_tool_call(
    agent: &AgentController,
    message_column_width: f32,
    _terminal_originated_selection_drag_active: bool,
    index: usize,
    message: &SessionAgentMessage,
    message_view: Entity<SessionAgentMessageView>,
    entity: Entity<AgentController>,
    window: &mut Window,
    cx: &mut Context<AgentController>,
) -> gpui_kit::AnyElement {
    let material = miaominal_settings::current_theme().material;
    let roles = material.roles;
    let text_muted = crate::ui::theme::palette_tone_rgb(
        material.palettes.neutral_variant,
        if material.dark { 65 } else { 50 },
    );
    let Some(tool_call) = message.tool_call.as_ref() else {
        return div().into_any_element();
    };

    let needs_confirmation = matches!(
        tool_call.status,
        SessionAgentToolStatus::WaitingForConfirmation
    );
    let reviewing = agent.workspace.active && agent.session_agent().review == Some(index);
    let expanded = reviewing || tool_call.expanded;
    let frame = message_view.update(cx, |view, cx| {
        view.disclosure_frame(expanded, window, cx.reduce_motion())
    });
    let is_run_shell = tool_call.name == "run_shell";
    let is_ask_user = tool_call.name == "ask_user";
    let tool_id = tool_call.id.clone();
    let tool_call_id =
        SharedString::from(format!("session-agent-tool-call-{}", tool_call.id.as_str()));
    let tool_call_header_id = SharedString::from(format!(
        "session-agent-tool-call-header-{}",
        tool_call.id.as_str()
    ));
    let toggle_controller = entity.clone();
    let patch_diff = message_view.read(cx).patch_diff().map(|(s, h)| {
        let h = if message_column_width < 350. {
            (h * 1.45).min(23.)
        } else {
            h
        };
        (s, h)
    });
    let toggle_message_view = message_view;
    let copy_all_entity = entity.clone();
    let copy_all_text = format_tool_call_copy_text(tool_call);
    let tool_colors = ToolTerminalColors {
        surface: roles.surface,
        surface_container_lowest: roles.surface_container_lowest,
        on_surface: roles.on_surface,
        error: roles.error,
        text_muted,
    };
    let status_color = match tool_call.status {
        SessionAgentToolStatus::Pending | SessionAgentToolStatus::InProgress => roles.primary,
        SessionAgentToolStatus::WaitingForConfirmation => material.extended.warning.color,
        SessionAgentToolStatus::Completed => material.extended.success.color,
        SessionAgentToolStatus::Failed | SessionAgentToolStatus::TimedOut => roles.error,
        SessionAgentToolStatus::Rejected | SessionAgentToolStatus::Cancelled => text_muted,
    };

    render_session_agent_message_with_enter_motion(
        v_flex()
            .id(tool_call_id)
            .test_support()
            .w(px(message_column_width))
            .max_w(px(message_column_width))
            .min_w_0()
            .flex_shrink_0()
            .overflow_hidden()
            .when(!reviewing && !needs_confirmation, |el| {
                el.border_l_1()
                    .border_color(rgb(roles.outline_variant))
                    .pl_2()
            })
            .when(expanded, |el| {
                el.rounded(px(12.)).bg(rgb(roles.surface_container_high))
            })
            .child(
                h_flex()
                    .id(tool_call_header_id)
                    .test_support()
                    .w_full()
                    .items_center()
                    .gap_1()
                    .px_1()
                    .py_1()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        toggle_controller.update(cx, |controller, cx| {
                            if reviewing {
                                controller.set_review(None, cx);
                                return;
                            }
                            let snapshot =
                                controller.toggle_tool_call_expanded(&tool_id, index, cx);
                            if let Some(snapshot) = snapshot {
                                toggle_message_view.update(cx, |view, cx| {
                                    view.set_message_snapshot(snapshot, cx);
                                });
                            }
                        });
                    })
                    .child(tool_heading(
                        message,
                        tool_call,
                        expanded,
                        text_muted,
                        status_color,
                        tool_colors,
                    ))
                    .when(expanded, |el| {
                        el.child(
                            div()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(icon_button_with_tooltip(
                                    AppIcon::Copy,
                                    i18n::string("workspace.panel.agent.tooltips.copy_tool_call"),
                                    24.,
                                    None,
                                    Some(text_muted),
                                    None,
                                    move |_, cx| {
                                        copy_all_entity.update(cx, |controller, cx| {
                                            controller.copy_text(
                                                i18n::string(
                                                    "workspace.panel.agent.labels.tool_call",
                                                ),
                                                copy_all_text.clone(),
                                                cx,
                                            )
                                        });
                                    },
                                )),
                        )
                    }),
            )
            .when(expanded || frame.visibility > 0.0, |this| {
                let body = if let Some(result) = render_execution_result(
                    tool_call,
                    message.trace.display.as_deref(),
                    tool_colors,
                ) {
                    result
                } else if is_run_shell {
                    render_run_shell_tool_body(tool_call, tool_colors)
                } else {
                    render_structured_tool_body(tool_call, tool_colors, patch_diff)
                };

                this.child(reveal_message_body(frame, expanded, body))
            })
            .when(expanded, |this| {
                let mut actions = h_flex().gap_1().flex_wrap().px_2();
                if message
                    .trace
                    .meta
                    .tool
                    .as_ref()
                    .is_some_and(|t| t.verified_file)
                {
                    actions = actions.child(
                        div()
                            .text_size(miaominal_settings::scaled_font_size(11.))
                            .child(i18n::string("agent.flow.verified_file")),
                    );
                }
                if let Some(path) = message
                    .trace
                    .restore_path
                    .clone()
                    .filter(|_| message.trace.meta.targets.len() == 1)
                {
                    let action = entity.clone();
                    let id = message.trace.id.clone();
                    actions = actions.child(
                        Button::new("restore-file")
                            .ghost()
                            .small()
                            .label(i18n::string("agent.flow.restore"))
                            .on_click(move |_, _, cx| {
                                action.update(cx, |c, cx| {
                                    c.review_manual(
                                        id.clone(),
                                        format!(
                                            "{} · {}",
                                            i18n::string("agent.flow.restore"),
                                            path
                                        ),
                                        true,
                                        cx,
                                    )
                                })
                            }),
                    );
                }
                if let Some(miaominal_agent::transcript::ToolDisplay::File {
                    path,
                    start_line,
                    content,
                    truncated: true,
                }) = message.trace.display.as_deref()
                {
                    let action = entity.clone();
                    let prompt = format!(
                        "{} · @{}  {}  L{}+",
                        i18n::string("agent.flow.read_next"),
                        message
                            .trace
                            .meta
                            .tool
                            .as_ref()
                            .map(|t| t.target.as_str())
                            .unwrap_or(""),
                        path,
                        *start_line + content.lines().count()
                    );
                    actions = actions.child(
                        Button::new("file-next")
                            .ghost()
                            .small()
                            .label(i18n::string("agent.flow.more_lines"))
                            .on_click(move |_, w, cx| {
                                action.update(cx, |c, cx| c.set_draft(prompt.clone(), w, cx))
                            }),
                    );
                }
                this.child(actions)
            })
            .when(needs_confirmation && expanded && !reviewing, |this| {
                if is_ask_user {
                    this.child(render_session_agent_ask_user_actions(
                        agent,
                        tool_call,
                        entity.clone(),
                        roles,
                        cx,
                    ))
                } else {
                    this.child(render_session_agent_approval_actions(
                        agent,
                        &tool_call.id,
                        entity.clone(),
                        roles,
                        cx,
                    ))
                }
            }),
        message.motion.enter_key,
    )
}

/// Renders attachment filename chips inside a user message bubble.
fn render_session_agent_message_attachments(
    attachments: &[miaominal_core::chat_attachment::ChatAttachment],
    roles: miaominal_settings::theme::Md3Roles,
) -> gpui_kit::AnyElement {
    v_flex()
        .w_full()
        .items_start()
        .gap_1()
        .children(attachments.iter().map(|attachment| {
            let item_id = SharedString::from(format!(
                "session-agent-message-attachment-{}",
                attachment.id.as_str()
            ));
            let icon = match &attachment.content {
                miaominal_core::chat_attachment::ChatAttachmentContent::Image(_) => AppIcon::Upload,
                miaominal_core::chat_attachment::ChatAttachmentContent::TextFile(_) => {
                    AppIcon::File
                }
            };
            h_flex()
                .id(item_id)
                .flex_shrink_0()
                .gap_1()
                .px_2()
                .py_1()
                .rounded(px(6.0))
                .bg(rgb(roles.surface_container))
                .items_center()
                .child(Icon::new(icon).small().text_color(rgb(roles.primary)))
                .child(
                    div()
                        .text_size(miaominal_settings::FontSize::Body.scaled())
                        .text_color(rgb(roles.on_surface))
                        .child(truncate_with_ellipsis(&attachment.filename, 24)),
                )
                .into_any_element()
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::Root;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Role, TestAppContext};
    use std::{cell::Cell, rc::Rc};

    #[gpui_kit::test]
    fn code_copy_preserves_the_block_text(cx: &mut TestAppContext) {
        struct Block;
        impl Render for Block {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                CodeCopyButton("echo hello\n".into())
            }
        }
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| Block);
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.click("copy", cx);
            assert_eq!(
                cx.read_from_clipboard()
                    .and_then(|item| item.text())
                    .as_deref(),
                Some("echo hello\n")
            );
        });
    }

    #[test]
    fn projection_keeps_history_models_and_active_rows_distinct() {
        use miaominal_agent::transcript::*;
        let mut state = SessionAgentState::default();
        for n in 0..1000 {
            for id in ["a", "a", "b"] {
                let mut row = SessionAgentMessage::assistant_raw("body");
                row.trace.turn = n.to_string();
                row.trace.meta.model = Some(ModelSnapshot {
                    requested: id.into(),
                    ..Default::default()
                });
                state.messages.push(row);
            }
        }
        for i in 0..state.messages.len() {
            assert_eq!(TurnProjection::new(&state, i).first, i % 3 != 1);
        }
        assert!(!TurnProjection::new(&state, 3000).first);
    }

    #[test]
    fn grouped_commands_keep_approval_and_questions_visible() {
        use SessionAgentToolStatus::*;
        let mut state = SessionAgentState::default();
        for (i, status) in [
            Completed,
            InProgress,
            Failed,
            WaitingForConfirmation,
            WaitingForConfirmation,
        ]
        .into_iter()
        .enumerate()
        {
            let mut row = SessionAgentMessage::tool_call(SessionAgentToolCall {
                id: i.to_string(),
                name: if i == 4 { "ask_user" } else { "run_shell" }.into(),
                arguments: String::new(),
                summary: String::new(),
                status,
                requires_confirmation: i == 3,
                confirmation_note: None,
                expanded: i >= 3,
            });
            row.trace.turn = "turn".into();
            state.messages.push(row);
        }
        let summary = TurnProjection::new(&state, 0);
        assert_eq!((summary.commands, summary.failed), (3, 1));
        assert!(summary.running);
        for i in 0..5 {
            let row = TurnProjection::new(&state, i);
            assert_eq!(row.hidden, i < 3);
            assert_eq!(row.commands > 0, i == 0);
        }
        state.folds.insert("turn".into(), true);
        assert!((0..5).all(|i| !TurnProjection::new(&state, i).hidden));
    }

    #[test]
    fn reasoning_fragments_merge_until_an_answer_or_new_turn() {
        let mut state = SessionAgentState::default();
        for text in ["a", "b", "c"] {
            let mut row = SessionAgentMessage::thinking_from_history(text);
            row.trace.turn = "one".into();
            state.messages.push(row);
        }
        let mut answer = SessionAgentMessage::assistant_raw("answer");
        answer.trace.turn = "one".into();
        state.messages.push(answer);
        for turn in ["one", "two"] {
            let mut row = SessionAgentMessage::thinking_raw("next");
            row.trace.turn = turn.into();
            state.messages.push(row);
        }
        assert_eq!(TurnProjection::new(&state, 0).thinking_end, Some(2));
        for i in 1..=2 {
            assert!(TurnProjection::new(&state, i).hidden);
        }
        for i in 3..=5 {
            assert!(!TurnProjection::new(&state, i).hidden);
        }
        assert_eq!(TurnProjection::new(&state, 4).thinking_end, None);
    }

    #[test]
    fn only_complete_shell_fences_can_be_run() {
        assert!(closed_shell_block("```bash\npwd\n```", "pwd"));
        assert!(!closed_shell_block("```sh\npwd", "pwd"));
        assert!(!closed_shell_block("```txt\npwd\n```", "pwd"));
    }

    struct DisclosureFixture {
        progress: f32,
        content_height: f32,
        height: Rc<Cell<Pixels>>,
    }

    impl Render for DisclosureFixture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let frame = DisclosureFrame {
                visibility: self.progress,
                height: self.height.clone(),
            };
            div()
                .size_full()
                .child(v_flex().id("disclosure").test_support().w(px(282.0)).child(
                    reveal_message_body(
                        frame,
                        true,
                        div().h(px(self.content_height)).into_any_element(),
                    ),
                ))
        }
    }

    #[gpui_kit::test]
    fn disclosure_clips_to_measured_height_and_tracks_growing_output(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let mut fixture = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| DisclosureFixture {
                progress: 0.0,
                content_height: 80.0,
                height: Rc::default(),
            });
            fixture = Some(view.clone());
            Root::new(view, window, cx)
        });
        let fixture = fixture.unwrap();
        cx.update(|window, cx| {
            for (progress, content, expected) in [
                (0.0, 80.0, 0.0),
                (0.5, 80.0, 40.0),
                (1.0, 800.0, 800.0),
                (0.5, 800.0, 400.0),
                (0.25, 800.0, 200.0),
                (1.0, 800.0, 800.0),
            ] {
                fixture.update(cx, |view, cx| {
                    view.progress = progress;
                    view.content_height = content;
                    cx.notify();
                });
                window.render_frame(cx);
                assert_eq!(window.find("disclosure").bounds().size.height, px(expected));
                assert_eq!(fixture.read(cx).height.get(), px(content));
            }
        });
    }

    struct DisclosureList {
        row: Entity<SessionAgentMessageView>,
        list: gpui_kit::ListState,
        expanded: bool,
    }

    impl Render for DisclosureList {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let row = self.row.clone();
            let expanded = self.expanded;
            gpui_kit::list(self.list.clone(), move |_, window, cx| {
                let frame = row.update(cx, |message, cx| {
                    message.disclosure_frame(expanded, window, cx.reduce_motion())
                });
                v_flex()
                    .w_full()
                    .child(div().h(px(24.0)))
                    .when(expanded || frame.visibility > 0.0, |this| {
                        this.child(reveal_message_body(
                            frame,
                            expanded,
                            div()
                                .id("list-detail")
                                .test_support()
                                .h(px(80.0))
                                .into_any_element(),
                        ))
                    })
                    .into_any_element()
            })
            .size_full()
        }
    }

    #[gpui_kit::test]
    fn virtual_row_keeps_detail_during_exit_and_removes_it_with_reduced_motion(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let mut fixture = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| DisclosureList {
                row: cx.new(|cx| {
                    SessionAgentMessageView::new(
                        SessionAgentMessage::thinking_from_history("fixture"),
                        cx,
                    )
                }),
                list: gpui_kit::ListState::new(1, gpui_kit::ListAlignment::Top, px(0.0)),
                expanded: true,
            });
            fixture = Some(view.clone());
            Root::new(view, window, cx)
        });
        let fixture = fixture.unwrap();
        cx.update(|window, cx| {
            cx.set_reduce_motion(false);
            window.render_frame(cx);
            assert!(window.try_find("list-detail").is_some());
            fixture.update(cx, |view, cx| {
                view.expanded = false;
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.try_find("list-detail").is_some());
            cx.set_reduce_motion(true);
            window.render_frame(cx);
            assert!(window.try_find("list-detail").is_none());
        });
    }

    struct ApprovalButtonsFixture {
        approved: Rc<Cell<usize>>,
        denied: Rc<Cell<usize>>,
    }

    impl Render for ApprovalButtonsFixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let roles = miaominal_settings::current_theme().material.roles;
            let approved = self.approved.clone();
            let denied = self.denied.clone();
            h_flex()
                .tab_group()
                .w(px(282.0))
                .gap_2()
                .child(render_session_agent_text_action_button(
                    "approve-fixture".into(),
                    "Approve".into(),
                    None,
                    AgentActionButtonKind::Primary,
                    roles,
                    cx,
                    move |_, _| approved.set(approved.get() + 1),
                ))
                .child(render_session_agent_text_action_button(
                    "deny-fixture".into(),
                    "Deny".into(),
                    None,
                    AgentActionButtonKind::Tonal,
                    roles,
                    cx,
                    move |_, _| denied.set(denied.get() + 1),
                ))
                .child(
                    Button::new("more-fixture")
                        .ghost()
                        .small()
                        .label("More")
                        .dropdown_caret(true),
                )
        }
    }

    #[gpui_kit::test]
    fn approval_actions_fit_the_small_panel_and_support_keyboard(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let approved = Rc::new(Cell::new(0));
        let denied = Rc::new(Cell::new(0));
        let (a, d) = (approved.clone(), denied.clone());
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| ApprovalButtonsFixture {
                approved: a,
                denied: d,
            });
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            let approve = window.find("approve-fixture");
            assert_eq!(approve.role(), Some(Role::Button));
            let deny = window.find("deny-fixture");
            let more = window.find("more-fixture");
            assert_eq!(approve.bounds().top(), deny.bounds().top());
            assert_eq!(approve.bounds().top(), more.bounds().top());
            assert!(
                more.bounds().right() <= px(282.0),
                "actions must fit on one line"
            );
            window.click("approve-fixture", cx);
            assert_eq!(approved.get(), 1, "pointer activation must fire once");
            // Native buttons intentionally keep pointer clicks from stealing
            // focus; keyboard traversal starts at the first action.
            // App-level Tab routing calls focus_next; the isolated fixture
            // exercises that same focus traversal without the app shell.
            window.focus_next(cx);
            window.render_frame(cx);
            assert_eq!(window.find("approve-fixture").focused(), Some(true));
            window.focus_next(cx);
            window.render_frame(cx);
            assert_eq!(window.find("deny-fixture").focused(), Some(true));
            window.press("enter", cx);
            assert_eq!(denied.get(), 1, "keyboard activation must fire once");
        });
    }

    #[test]
    fn session_agent_text_is_selectable_without_terminal_originated_drag() {
        assert!(session_agent_text_selectable(false));
    }

    #[test]
    fn session_agent_text_is_not_selectable_during_terminal_originated_drag() {
        assert!(!session_agent_text_selectable(true));
    }
}

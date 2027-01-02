use super::super::*;
use super::session_agent_conversation::{
    render_session_agent_approval_actions, render_session_agent_tool_call,
};
use super::session_agent_panel::PanelLayout;
use crate::ui::components::shell_tokens::ShellMetrics;
use crate::ui::contracts::commands::TabOpenRequest;
use crate::ui::i18n;
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::menu::DropdownMenu as _;

pub(super) fn reviewable(message: &SessionAgentMessage) -> bool {
    message.tool_call.as_ref().is_some_and(|tool| {
        matches!(
            tool.name.as_str(),
            "apply_patch" | "edit_file" | "write_file"
        )
    })
}

impl AgentController {
    fn workspace_history(
        &mut self,
        entity: Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = miaominal_settings::current_theme().material.roles;
        let toolbar = h_flex()
            .w_full()
            .h(px(42.))
            .px_3()
            .gap_1()
            .items_center()
            .child(
                div()
                    .pl_1()
                    .flex_1()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(miaominal_settings::scaled_font_size(13.))
                    .child(i18n::string("agent.workspace.sessions")),
            )
            .child(self.render_agent_search_button(ChatPanelView::SessionList, entity.clone()))
            .child(Self::new_chat_button(entity.clone()));
        v_flex()
            .id("agent-history")
            .test_support()
            .rounded_l(miaominal_settings::scaled_font_size(
                ShellMetrics::WORKSPACE_RADIUS,
            ))
            .h_full()
            .w_full()
            .overflow_hidden()
            .bg(rgb(roles.surface_container_low))
            .child(toolbar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_session_agent_history_panel(entity, window, cx)),
            )
            .into_any_element()
    }

    pub(in crate::ui) fn render_workspace(
        &mut self,
        entity: Entity<Self>,
        settings: AgentPreferencesPort,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = miaominal_settings::current_theme().material.roles;
        let scale = f32::from(window.rem_size()) / 14.;
        // Match the outer window margin and the inset around terminal panels.
        let margin = 2. * ShellMetrics::WORKSPACE_MARGIN * scale;
        let width = (f32::from(window.viewport_size().width) - 2. * margin).max(1.);
        let (hosts, changes, selected) = {
            let state = self.session_agent();
            let changes = state
                .messages
                .iter()
                .enumerate()
                .filter_map(|(i, m)| reviewable(m).then_some(i))
                .collect::<Vec<_>>();
            let selected = state.review.filter(|i| changes.contains(i));
            (state.linked_hosts.clone(), changes, selected)
        };
        let review_only = selected.is_some() && width < 760. * scale;
        let review_width = if review_only {
            width
        } else if selected.is_some() {
            width * 0.44
        } else {
            0.
        };
        let show_history = selected.is_none() && !self.workspace.collapsed && width >= 725. * scale;
        let history_width = if show_history { 246. * scale } else { 0. };
        let column_width =
            (width - history_width - review_width - 36. * scale).clamp(1., 704. * scale);
        let mut body = h_flex()
            .id("agent-workspace")
            .test_support()
            .rounded(px(ShellMetrics::WORKSPACE_RADIUS * scale))
            .size_full()
            .overflow_hidden()
            .bg(rgb(roles.surface_container))
            .text_color(rgb(roles.on_surface));
        if show_history {
            body = body.child(
                div()
                    .h_full()
                    .w(px(history_width))
                    .flex_shrink_0()
                    .child(self.workspace_history(entity.clone(), window, cx)),
            );
        }
        if !review_only {
            let narrow = width < 725. * scale;
            let navigation = selected.is_none().then(|| {
                let toggle = entity.clone();
                Button::new("agent-history-toggle")
                    .ghost()
                    .small()
                    .rounded_full()
                    .icon(AppIcon::PanelLeft)
                    .tooltip(i18n::string("agent.workspace.toggle"))
                    .on_click(move |_, _, cx| {
                        toggle.update(cx, |c, cx| {
                            if narrow {
                                c.workspace.drawer = !c.workspace.drawer;
                            } else {
                                c.workspace.collapsed = !c.workspace.collapsed;
                            }
                            cx.notify();
                        })
                    })
                    .into_any_element()
            });
            let linked_hosts = (!hosts.is_empty() && selected.is_none() && !narrow).then(|| {
                let owner = entity.clone();
                let label = hosts.join(" · ");
                Button::new("agent-linked-hosts")
                    .ghost()
                    .small()
                    .compact()
                    .min_w_0()
                    .max_w(px(144.))
                    .icon(AppIcon::Computer)
                    .dropdown_caret(true)
                    .tooltip(label.clone())
                    .child(
                        div()
                            .min_w_0()
                            .text_ellipsis()
                            .text_size(miaominal_settings::scaled_font_size(12.))
                            .text_color(rgb(roles.on_surface_variant))
                            .child(i18n::string_args(
                                "agent.workspace.host_count",
                                &[("count", &hosts.len().to_string())],
                            )),
                    )
                    .dropdown_menu(move |mut menu, _, cx| {
                        let mut available = false;
                        let profiles = owner.read(cx).session_profiles();
                        for name in &hosts {
                            let mut matches =
                                profiles.iter().filter(|p| p.name == *name && p.is_ssh());
                            let Some(profile) = matches.next() else {
                                continue;
                            };
                            if matches.next().is_some() {
                                continue;
                            }
                            available = true;
                            let preferred = owner.clone();
                            let target = name.clone();
                            if !owner.read(cx).session_agent().is_busy() {
                                menu = menu.item(
                                    PopupMenuItem::new(i18n::string_args(
                                        "agent.workspace.prefer",
                                        &[("name", name)],
                                    ))
                                    .on_click(
                                        move |_, _, cx| {
                                            preferred
                                                .update(cx, |c, cx| c.prefer_target(&target, cx))
                                        },
                                    ),
                                );
                            }
                            let profile_id = profile.id.clone();
                            let label =
                                i18n::string_args("agent.workspace.terminal", &[("name", name)]);
                            let host = owner.clone();
                            menu =
                                menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                    host.update(cx, |_, cx| {
                                        cx.emit(AppCommand::OpenTab(TabOpenRequest::Session {
                                            profile_id: profile_id.clone(),
                                        }))
                                    })
                                }));
                        }
                        if !available {
                            menu = menu.item(
                                PopupMenuItem::new(i18n::string("agent.workspace.missing"))
                                    .disabled(true),
                            );
                        }
                        menu
                    })
                    .into_any_element()
            });
            let review = changes
                .last()
                .copied()
                .filter(|_| selected.is_none())
                .map(|latest| {
                    let owner = entity.clone();
                    div()
                        .id("agent-review-open")
                        .test_support()
                        .child(
                            Button::new("agent-review-button")
                                .ghost()
                                .small()
                                .rounded_full()
                                .icon(AppIcon::PanelRight)
                                .tooltip(i18n::string("agent.workspace.review"))
                                .accessibility_label(i18n::string("agent.workspace.review"))
                                .on_click(move |_, _, cx| {
                                    owner.update(cx, |c, cx| c.set_review(Some(latest), cx))
                                }),
                        )
                        .into_any_element()
                });
            let panel = self.render_session_agent_panel(
                entity.clone(),
                settings,
                PanelLayout::Workspace {
                    width: column_width,
                    history_visible: show_history
                        || (narrow && self.workspace.drawer && selected.is_none()),
                    navigation,
                    linked_hosts,
                    review,
                },
                window,
                cx,
            );
            body = body.child(div().flex_1().min_w_0().h_full().pb_2().child(panel));
        }
        if let Some(index) = selected {
            let projection = self
                .panel_conversation_view()
                .unwrap_or_else(|| self.ensure_conversation_view(cx));
            if let Some(view) = projection.read(cx).message(index) {
                view.update(cx, |v, cx| v.ensure_review_diff(cx));
                let message = view.read(cx).snapshot();
                let review = render_session_agent_tool_call(
                    self,
                    review_width - 32.,
                    false,
                    index,
                    &message,
                    view,
                    entity.clone(),
                    window,
                    cx,
                );
                let pending = message
                    .tool_call
                    .as_ref()
                    .filter(|t| t.status == SessionAgentToolStatus::WaitingForConfirmation);
                let target = pending
                    .and_then(|t| {
                        self.pending_approval_details(&t.id)
                            .map(|(_, _, host)| host)
                    })
                    .or_else(|| message.trace.meta.tool.as_ref().map(|t| t.target.clone()))
                    .filter(|host| !host.is_empty());
                let position = changes.iter().position(|i| *i == index).unwrap_or_default();
                let mut bar = h_flex().w_full().h(px(42.)).gap_1().flex_shrink_0().child(
                    div()
                        .flex_1()
                        .text_ellipsis()
                        .font_weight(FontWeight::MEDIUM)
                        .child(i18n::string("agent.workspace.review")),
                );
                if changes.len() > 1 {
                    bar = bar.child(format!("{} / {}", position + 1, changes.len()));
                    for (id, icon, next) in [
                        ("review-prev", AppIcon::ChevronUp, position.checked_sub(1)),
                        ("review-next", AppIcon::ChevronDown, Some(position + 1)),
                    ] {
                        let owner = entity.clone();
                        if let Some(&next) = next.and_then(|i| changes.get(i)) {
                            bar = bar.child(
                                Button::new(id)
                                    .ghost()
                                    .small()
                                    .rounded_full()
                                    .icon(icon)
                                    .on_click(move |_, _, cx| {
                                        owner.update(cx, |c, cx| c.set_review(Some(next), cx))
                                    }),
                            );
                        }
                    }
                }
                let close = entity.clone();
                bar = bar.child(
                    div().id("agent-review-close").test_support().child(
                        Button::new("agent-close-review")
                            .ghost()
                            .small()
                            .rounded_full()
                            .icon(AppIcon::Close)
                            .tooltip(i18n::string("agent.workspace.back"))
                            .on_click(move |_, _, cx| {
                                close.update(cx, |c, cx| c.set_review(None, cx))
                            }),
                    ),
                );
                body = body.child(
                    v_flex()
                        .id("agent-review")
                        .test_support()
                        .rounded_r(px(ShellMetrics::WORKSPACE_RADIUS * scale))
                        .when(review_only, |el| {
                            el.rounded_l(px(ShellMetrics::WORKSPACE_RADIUS * scale))
                        })
                        .h_full()
                        .w(px(review_width))
                        .flex_shrink_0()
                        .bg(rgb(roles.surface_container_low))
                        .px_3()
                        .child(bar)
                        .when_some(target, |el, host| {
                            el.child(
                                h_flex()
                                    .gap_2()
                                    .w_full()
                                    .pb_3()
                                    .items_center()
                                    .text_size(miaominal_settings::scaled_font_size(12.))
                                    .child(
                                        div()
                                            .text_color(rgb(roles.on_surface_variant))
                                            .child(i18n::string("agent.workspace.target")),
                                    )
                                    .child(Icon::new(AppIcon::Computer).size(px(14.)))
                                    .child(div().flex_1().min_w_0().text_ellipsis().child(host)),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scrollbar()
                                .child(review),
                        )
                        .when_some(pending, |el, tool| {
                            el.child(
                                div()
                                    .w_full()
                                    .flex_shrink_0()
                                    .border_t_1()
                                    .border_color(rgb(roles.outline_variant))
                                    .pt_3()
                                    .child(render_session_agent_approval_actions(
                                        self,
                                        &tool.id,
                                        entity.clone(),
                                        roles,
                                        cx,
                                    )),
                            )
                        }),
                );
            }
        }
        if width < 725. * scale && self.workspace.drawer && selected.is_none() {
            let close = entity.clone();
            body = body.relative().child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(rgb(roles.surface).opacity(0.7))
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        close.update(cx, |c, cx| {
                            c.workspace.drawer = false;
                            cx.notify()
                        })
                    })
                    .child(
                        div()
                            .h_full()
                            .w(px((246. * scale).min(width)))
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(self.workspace_history(entity, window, cx)),
                    ),
            );
        }
        body.into_any_element()
    }
}

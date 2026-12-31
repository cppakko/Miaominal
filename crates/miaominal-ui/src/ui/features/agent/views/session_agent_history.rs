use super::super::*;
use super::session_agent_composer;
use super::session_agent_utils::format_relative_chat_time;
use crate::ui::components::button::HoverSurface;
use crate::ui::components::icon_button_with_tooltip;
use crate::ui::i18n;
use gpui_kit::AnimationExt as _;
use gpui_kit::component::v_virtual_list;
use gpui_kit::{Size, size};
use std::rc::Rc;

pub(in crate::ui::features::agent) fn render_session_agent_history_panel(
    controller: &AgentController,
    agent: Entity<AgentController>,
    settings: AgentPreferencesPort,
    window: &mut Window,
    cx: &mut App,
    search_visibility: Option<f32>,
) -> gpui_kit::AnyElement {
    let all_sessions = Rc::new(controller.chat_sessions().to_vec());
    let current_session_id = controller.session_agent().session_id.clone();
    let runtime_statuses = Rc::new(
        all_sessions
            .iter()
            .map(|session| {
                if current_session_id.as_deref() == Some(session.id.as_str()) {
                    (
                        controller.session_agent().is_busy(),
                        controller
                            .session_agent()
                            .has_tool_call_waiting_for_confirmation(),
                    )
                } else {
                    (
                        controller.background_session_is_busy(&session.id),
                        controller.background_session_needs_approval(&session.id),
                    )
                }
            })
            .collect::<Vec<_>>(),
    );
    let history_scroll_handle = controller.history_scroll_handle();
    let search_filter_input_entity = controller.session_filter_input();

    // Filter sessions by search query — store indices into all_sessions
    let search_query = controller.session_agent().search_query.clone();
    let mut filtered_indices: Vec<usize> = if let Some(ref query) = search_query {
        let query_lower = query.to_lowercase();
        all_sessions
            .iter()
            .enumerate()
            .filter(|(_, s)| s.title.to_lowercase().contains(&query_lower))
            .map(|(i, _)| i)
            .collect()
    } else {
        (0..all_sessions.len()).collect()
    };

    let offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let today = time::OffsetDateTime::now_utc().to_offset(offset).date();
    let group = |s: &miaominal_storage::chat_store::ChatSessionRecord| {
        if controller.pins.contains(&s.id) {
            return 0;
        }
        let Some(date) = time::OffsetDateTime::from_unix_timestamp(s.updated_at)
            .ok()
            .and_then(|t| t.checked_to_offset(offset))
        else {
            return 4;
        };
        match (today - date.date()).whole_days() {
            ..=0 => 1,
            1 => 2,
            2..=6 => 3,
            _ => 4,
        }
    };
    filtered_indices.sort_by_key(|&i| group(&all_sessions[i]));
    let groups = filtered_indices
        .iter()
        .map(|&i| group(&all_sessions[i]))
        .collect::<Vec<_>>();
    let headings = (0..groups.len())
        .map(|i| {
            (i == 0 || groups[i - 1] != groups[i]).then_some(
                [
                    "agent.flow.pin",
                    "agent.flow.today",
                    "agent.flow.yesterday",
                    "agent.flow.week",
                    "agent.flow.earlier",
                ][groups[i]],
            )
        })
        .collect::<Vec<_>>();
    let branches = controller.branches.clone();
    let badges = all_sessions
        .iter()
        .map(|s| controller.session_badge(&s.id))
        .collect::<Vec<_>>();
    let has_sessions = !all_sessions.is_empty();

    v_flex()
        .id("session-agent-history-panel")
        .size_full()
        .overflow_hidden()
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .px_3()
                .pt_2()
                .gap_3()
                // Search bar
                .when_some(search_visibility, move |this, visibility| {
                    this.child(
                        div()
                            .w_full()
                            .opacity(visibility)
                            .top(px((1.0 - visibility) * 8.0))
                            .child(search_filter_input(
                                &search_filter_input_entity.clone(),
                                SearchInputStyle::Compact,
                                None,
                            )),
                    )
                })
                .child(if !has_sessions {
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(
                            crate::ui::components::empty_state::EmptyState::new(
                                gpui_kit::assets::IconName::Clock,
                                i18n::string("workspace.panel.agent.history.empty_title"),
                            )
                            .description(i18n::string("workspace.panel.agent.history.empty"))
                            .size(crate::ui::components::empty_state::EmptyStateSize::Panel)
                            .min_height(160.0)
                            .build(),
                        )
                        .into_any_element()
                } else if filtered_indices.is_empty() {
                    // Empty state: no matching sessions
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(
                            crate::ui::components::empty_state::EmptyState::new(
                                AppIcon::Search,
                                i18n::string(
                                    "workspace.panel.agent.history.no_search_matches_title",
                                ),
                            )
                            .description(i18n::string("workspace.panel.agent.history.no_search_matches"))
                            .size(crate::ui::components::empty_state::EmptyStateSize::Panel)
                            .min_height(160.0)
                            .build(),
                        )
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .min_h_0()
                        .relative()
                        .child({
                            let filtered_count = filtered_indices.len();
                            let filtered_indices_rc: Rc<Vec<usize>> = Rc::new(filtered_indices);
                            let item_sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
                                (0..filtered_count)
                                    .map(|i| size(px(0.0), px(if headings[i].is_some(){92.}else{62.})))
                                    .collect(),
                            );
                            let view_entity = agent.clone();
                            let agent_entity = agent.clone();
                            let current_sid = current_session_id.clone();
                            let session_count = filtered_count;
                            let filtered_ix = filtered_indices_rc.clone();
                            let sessions = all_sessions.clone();
                            let statuses = runtime_statuses.clone();

                            v_virtual_list(
                                agent.clone(),
                                "session-agent-history-list",
                                item_sizes,
                                move |_this, visible_range, _window, _cx| {
                                    let material = miaominal_settings::current_theme().material;
                                    let roles = material.roles;
                                    let text_muted = crate::ui::theme::palette_tone_rgb(
                                        material.palettes.neutral_variant,
                                        if material.dark { 65 } else { 50 },
                                    );
                                    let warning_color = material.extended.warning.color;
                                    let warning_on_color = material.extended.warning.on_color;
                                    let view_entity = view_entity.clone();
                                    let agent_entity = agent_entity.clone();
                                    let current_sid = current_sid.clone();
                                    let filtered_ix = filtered_ix.clone();
                                    let sessions = sessions.clone();
                                    let statuses = statuses.clone();

                                    visible_range
                                        .filter(|ix| *ix < session_count)
                                        .map(|ix| {
                                            // Map virtual list index to actual session index
                                            let actual_ix = filtered_ix[ix];
                                            let session = &sessions[actual_ix];
                                            let (is_busy, needs_approval) = statuses[actual_ix];
                                            let open_entity = view_entity.clone();
                                            let delete_entity = agent_entity.clone();
                                            let rename_entity = agent_entity.clone();
                                            let session_id = session.id.clone();
                                            let delete_session_id = session.id.clone();
                                            let rename_session_id = session.id.clone();
                                            let is_current = current_sid.as_deref()
                                                == Some(session.id.as_str());
                                            let forked = branches.contains(&session.id);
                                            let raw_title=AgentController::branch_title(&session.title,forked);
                                            let title = if raw_title.trim().is_empty() {
                                                if is_current {
                                                    i18n::string("workspace.panel.agent.history.current_chat")
                                                } else {
                                                    i18n::string("workspace.panel.agent.history.untitled_chat")
                                                }
                                            } else {
                                                raw_title.to_owned()
                                            };
                                            let delete_title = title.clone();
                                            let rename_title = title.clone();
                                            let updated_at =
                                                format_relative_chat_time(session.updated_at);
                                            let status_label = if let Some(k)=badges[actual_ix]{Some(i18n::string(k))}else if needs_approval {
                                                Some(i18n::string("workspace.panel.agent.history.needs_approval"))
                                            } else if is_busy {
                                                Some(i18n::string("workspace.panel.agent.history.working"))
                                            } else if is_current {
                                                Some(i18n::string("workspace.panel.agent.history.current"))
                                            } else {
                                                None
                                            };

                                            let (idle, hover) = if is_current {
                                                (roles.secondary_container, roles.secondary_container)
                                            } else {
                                                (roles.surface_container_high, roles.surface_container_highest)
                                            };
                                            let pin_owner=agent_entity.clone();
                                            let sid=session.id.clone();
                                            v_flex().w_full().gap_1().when_some(headings[ix],|el,key|el.child(div().h(px(26.)).px_1().text_size(miaominal_settings::scaled_font_size(12.)).text_color(rgb(text_muted)).child(i18n::string(key))))
                                            .child(HoverSurface::new(
                                                h_flex().id(SharedString::from(format!(
                                                    "chat-session-row-{}",
                                                    session.id
                                                ))),
                                                rgb(idle).into(),
                                                rgb(hover).into(),
                                            )
                                                .w_full()
                                                .min_h(px(58.0))
                                                .items_center()
                                                .gap_1()
                                                .rounded(px(8.0))
                                                .pl_2()
                                                .pr_1()
                                                .py_2()
                                                .cursor_pointer()
                                                .on_click(move |_click, window, cx| {
                                                    let entity = open_entity.clone();
                                                    let session_id = session_id.clone();
                                                    entity.update(cx, |this, cx| {
                                                        this.finish_text_drag(cx);
                                                        this.open_chat_session(session_id,window, cx);
                                                    });
                                                })
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap_1()
                                                        .child(
                                                            h_flex().w_full().gap_1().items_center()
                                                                .child(div()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .text_ellipsis()
                                                                .text_size(
                                                                    miaominal_settings::FontSize::Input
                                                                        .scaled(),
                                                                )
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(rgb(if is_current {
                                                                    roles.on_secondary_container
                                                                } else {
                                                                    roles.on_surface
                                                                }))
                                                                .child(title.clone()))
                                                                .when(forked, |row| row.child(super::session_agent_panel::branch_suffix(text_muted))),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(
                                                                    miaominal_settings::FontSize::Body
                                                                        .scaled(),
                                                                )
                                                                .text_color(rgb(text_muted))
                                                                .child(updated_at),
                                                        ),
                                                )
                                                .when_some(status_label, |this, label| {
                                                    this.child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .rounded(px(999.0))
                                                            .px_2()
                                                            .py_1()
                                                            .bg(rgb(if needs_approval {
                                                                warning_color
                                                            } else if is_busy {
                                                                roles.primary
                                                            } else {
                                                                roles.surface_container_highest
                                                            }))
                                                            .text_size(
                                                                miaominal_settings::FontSize::Body
                                                                    .scaled(),
                                                            )
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(if needs_approval {
                                                                warning_on_color
                                                            } else if is_busy {
                                                                roles.on_primary
                                                            } else {
                                                                roles.on_surface_variant
                                                            }))
                                                            .child(label),
                                                    )
                                                })
                                                .child(div().id(("pin",ix)).text_color(rgb(if groups[ix]==0{roles.primary}else{text_muted})).child(if groups[ix]==0{"★"}else{"☆"}).on_click(move |_,_,cx|{
                                                    cx.stop_propagation();
                                                    pin_owner.update(cx,|c,cx|c.toggle_pin(sid.clone(),cx));
                                                }))
                                                .child(icon_button_with_tooltip(
                                                    AppIcon::Edit,
                                                    i18n::string("workspace.panel.agent.tooltips.rename_chat"),
                                                    24.0,
                                                    8.0,
                                                    Some(roles.surface_container_high),
                                                    Some(text_muted),
                                                    None,
                                                    move |window, cx| {
                                                        cx.stop_propagation();
                                                        let entity = rename_entity.clone();
                                                        let session_id = rename_session_id.clone();
                                                        let title = rename_title.clone();
                                                        entity.update(cx, |controller, cx| {
                                                            controller.request_chat_session_rename(
                                                                session_id, title, window, cx,
                                                            );
                                                        });
                                                    },
                                                ))
                                                .child(icon_button_with_tooltip(
                                                    AppIcon::Trash,
                                                    i18n::string("workspace.panel.agent.tooltips.delete_chat"),
                                                    24.0,
                                                    8.0,
                                                    Some(roles.surface_container_high),
                                                    Some(text_muted),
                                                    None,
                                                    move |_window, cx| {
                                                        cx.stop_propagation();
                                                        let entity = delete_entity.clone();
                                                        let session_id = delete_session_id.clone();
                                                        let title = delete_title.clone();
                                                        entity.update(cx, |controller, cx| {
                                                            controller.request_chat_session_delete(
                                                                session_id, title, cx,
                                                            );
                                                        });
                                                    },
                                                ))
                                                ).into_any_element()
                                        })
                                        .collect::<Vec<_>>()
                                },
                            )
                            .track_scroll(&history_scroll_handle)
                            .gap_2()
                            .overflow_x_hidden()
                        })
                        .vertical_scrollbar(&history_scroll_handle)
                        .into_any_element()
                }),
        )
        .child(session_agent_composer::render_session_agent_composer(
            controller,
            agent,
            settings,
            window,
            cx,
        ))
        .with_animation(
            "session-agent-history-view",
            container_transition_animation(),
            |element, delta| element.opacity(delta).top(px((1.0 - delta) * 8.0)),
        )
        .into_any_element()
}

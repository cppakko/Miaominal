use super::super::*;
use super::session_agent_utils::format_relative_chat_time;
use crate::ui::components::button::HoverSurface;
use crate::ui::i18n;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_virtual_list;
use gpui_kit::{AnimationExt as _, TestSupportExt as _};
use gpui_kit::{Size, size};
use std::rc::Rc;

pub(in crate::ui::features::agent) fn render_session_agent_history_panel(
    controller: &AgentController,
    agent: Entity<AgentController>,
    cx: &mut App,
    search_visibility: Option<f32>,
) -> gpui_kit::AnyElement {
    let all_sessions = controller.chat_sessions();
    let history_scroll_handle = controller.history_scroll_handle();
    let search_filter_input_entity = controller.session_filter_input();

    // Filter sessions by search query — store indices into all_sessions
    let search_query = controller
        .session_filter_open()
        .then(|| search_filter_input_entity.read(cx).value().to_string());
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
    // Collapsed groups keep their heading, even when all rows are hidden.
    let (archived, active): (Vec<_>, Vec<_>) = filtered_indices
        .into_iter()
        .partition(|&i| controller.workspace.archived.contains(&all_sessions[i].id));
    let mut groups = std::collections::BTreeMap::<(usize, String), Vec<usize>>::new();
    let headings = [
        "agent.flow.pinned",
        "agent.flow.today",
        "agent.flow.yesterday",
        "agent.flow.week",
        "agent.flow.earlier",
    ];
    for i in active {
        let n = group(&all_sessions[i]);
        groups
            .entry((n, i18n::string(headings[n])))
            .or_default()
            .push(i);
    }
    if !archived.is_empty() {
        groups.insert((5, i18n::string("agent.flow.archived")), archived);
    }
    let mut rows = Vec::new();
    let searching = search_query.is_some_and(|q| !q.trim().is_empty());
    for ((kind, label), indices) in groups {
        let archive = kind == 5;
        let closed = !searching
            && if archive {
                !controller.workspace.show_archived
            } else {
                controller.workspace.collapsed_groups.contains(&label)
            };
        let heading = Some((label, closed, archive));
        if closed {
            rows.push((None, heading));
        } else {
            let mut heading = heading;
            for i in indices {
                rows.push((Some(i), heading.take()));
            }
        }
    }
    let has_sessions = !all_sessions.is_empty();

    v_flex()
        .id("session-agent-history-panel")
        .test_support()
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
                        .w_full()
                        .pt_4()
                        .px_2()
                        .text_center()
                        .text_color(rgb(miaominal_settings::current_theme()
                            .material
                            .roles
                            .on_surface_variant))
                        .text_size(miaominal_settings::scaled_font_size(12.))
                        .child(i18n::string("workspace.panel.agent.history.empty_title"))
                        .child(
                            div()
                                .mt_1()
                                .child(i18n::string("workspace.panel.agent.history.empty")),
                        )
                        .into_any_element()
                } else if rows.is_empty() {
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
                            .description(i18n::string(
                                "workspace.panel.agent.history.no_search_matches",
                            ))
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
                            let item_sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
                                rows.iter()
                                    .map(|(index, heading)| {
                                        let height = if index.is_some() { 36. } else { 0. };
                                        size(
                                            px(0.),
                                            miaominal_settings::scaled_font_size(
                                                height + if heading.is_some() { 33. } else { 0. },
                                            ),
                                        )
                                    })
                                    .collect(),
                            );
                            v_virtual_list(
                                agent,
                                "session-agent-history-list",
                                item_sizes,
                                move |controller, visible_range, _, cx| {
                                    visible_range
                                        .map(|ix| {
                                            let (index, heading) = &rows[ix];
                                            let owner = cx.entity();
                                            let mut row = v_flex().w_full();
                                            if let Some((label, closed, archive)) = heading.clone()
                                            {
                                                row = row.child(history_heading(
                                                    owner.clone(),
                                                    ix,
                                                    label,
                                                    closed,
                                                    archive,
                                                    searching,
                                                ));
                                            }
                                            if let Some(session) = index
                                                .and_then(|i| controller.chat_sessions().get(i))
                                            {
                                                row = row.child(render_history_row(
                                                    controller, owner, ix, session,
                                                ));
                                            }
                                            row.into_any_element()
                                        })
                                        .collect::<Vec<_>>()
                                },
                            )
                            .track_scroll(&history_scroll_handle)
                            .gap(px(1.))
                            .overflow_x_hidden()
                        })
                        .vertical_scrollbar(&history_scroll_handle)
                        .into_any_element()
                }),
        )
        .with_animation(
            "session-agent-history-view",
            container_transition_animation(),
            |element, delta| element.opacity(delta).top(px((1.0 - delta) * 8.0)),
        )
        .into_any_element()
}

fn history_heading(
    owner: Entity<AgentController>,
    ix: usize,
    label: String,
    closed: bool,
    archive: bool,
    searching: bool,
) -> AnyElement {
    let roles = miaominal_settings::current_theme().material.roles;
    let caption = label.clone();
    h_flex()
        .id(("agent-heading", ix))
        .aria_expanded(!closed)
        .test_support()
        .w_full()
        .h(miaominal_settings::scaled_font_size(33.))
        .px_2()
        .pt_2()
        .gap_1()
        .text_color(rgb(roles.on_surface_variant))
        .text_size(miaominal_settings::scaled_font_size(11.5))
        .when(!searching, |h| {
            h.cursor_pointer()
                .hover(|s| s.text_color(rgb(roles.on_surface)))
                .on_click(move |_, _, cx| {
                    owner.update(cx, |c, cx| {
                        if archive {
                            c.workspace.show_archived = closed;
                        } else if !c.workspace.collapsed_groups.remove(&label) {
                            c.workspace.collapsed_groups.insert(label.clone());
                        }
                        cx.notify();
                    })
                })
        })
        .child(div().min_w_0().text_ellipsis().child(caption))
        .when(!searching, |el| {
            el.child(
                Icon::new(if closed {
                    AppIcon::Next
                } else {
                    AppIcon::ChevronDown
                })
                .size(px(11.)),
            )
        })
        .into_any_element()
}

fn render_history_row(
    controller: &AgentController,
    agent_entity: Entity<AgentController>,
    ix: usize,
    session: &miaominal_storage::chat_store::ChatSessionRecord,
) -> gpui_kit::AnyElement {
    let state = controller.session_agent();
    let is_current = state.session_id.as_deref() == Some(&session.id);
    let (is_busy, needs_approval) = if is_current {
        (
            state.is_busy(),
            state.has_tool_call_waiting_for_confirmation(),
        )
    } else {
        (
            controller.background_session_is_busy(&session.id),
            controller.background_session_needs_approval(&session.id),
        )
    };
    let material = miaominal_settings::current_theme().material;
    let roles = material.roles;
    let text_muted = crate::ui::theme::palette_tone_rgb(
        material.palettes.neutral_variant,
        if material.dark { 65 } else { 50 },
    );
    let session_id = session.id.clone();
    let forked = controller.branches.contains(&session.id);
    let raw_title = AgentController::branch_title(&session.title, forked);
    let title = if raw_title.trim().is_empty() {
        if is_current {
            i18n::string("workspace.panel.agent.history.current_chat")
        } else {
            i18n::string("workspace.panel.agent.history.untitled_chat")
        }
    } else {
        raw_title.to_owned()
    };
    let pinned = controller.pins.contains(&session.id);
    let archived = controller.workspace.archived.contains(&session.id);
    let status = if needs_approval {
        Some((
            "workspace.panel.agent.history.needs_approval",
            material.extended.warning.color,
        ))
    } else if let Some(key) = controller.session_badge(&session.id) {
        Some((
            key,
            if key == "agent.flow.failed" {
                roles.error
            } else {
                roles.primary
            },
        ))
    } else if is_busy {
        Some(("workspace.panel.agent.history.working", roles.primary))
    } else {
        None
    };
    let label = title.clone();
    let menu_owner = agent_entity.clone();
    let id = session_id.clone();
    let more = Button::new(("agent-options", ix))
        .small()
        .ghost()
        .rounded_full()
        .icon(AppIcon::MoreHorizontal)
        .tooltip(i18n::string("agent.flow.manage"))
        .accessibility_label(i18n::string("agent.flow.manage"))
        .dropdown_menu(move |mut menu, _, _| {
            for (action, key) in [
                (
                    0,
                    if pinned {
                        "agent.flow.unpin"
                    } else {
                        "agent.flow.pin"
                    },
                ),
                (1, "workspace.panel.agent.tooltips.rename_chat"),
                (
                    2,
                    if archived {
                        "agent.flow.unarchive"
                    } else {
                        "agent.flow.archive"
                    },
                ),
                (3, "workspace.panel.agent.tooltips.delete_chat"),
            ] {
                let owner = menu_owner.clone();
                let sid = id.clone();
                let text = title.clone();
                menu = menu.item(PopupMenuItem::new(i18n::string(key)).on_click(
                    move |_, window, cx| {
                        cx.stop_propagation();
                        owner.update(cx, |c, cx| match action {
                            0 => c.toggle_pin(sid.clone(), cx),
                            1 => {
                                c.request_chat_session_rename(sid.clone(), text.clone(), window, cx)
                            }
                            2 => c.toggle_archive(sid.clone(), cx),
                            _ => c.request_chat_session_delete(sid.clone(), text.clone(), cx),
                        });
                    },
                ));
            }
            menu
        });
    let selected = rgb(roles.secondary_container);
    let timestamp = format_local_timestamp(Some(
        SystemTime::UNIX_EPOCH + Duration::from_secs(session.updated_at.max(0) as u64),
    ));
    let now = format_local_timestamp(Some(SystemTime::now()));
    let time = if timestamp.get(..10) == now.get(..10) {
        timestamp.get(11..16)
    } else {
        timestamp.get(5..10)
    }
    .unwrap_or("–")
    .to_owned();
    let relative = format_relative_chat_time(session.updated_at);
    let hint = if is_current {
        format!(
            "{} · {relative}",
            i18n::string("workspace.panel.agent.history.current")
        )
    } else {
        relative
    };
    HoverSurface::new(
        h_flex()
            .id(("agent-chat", ix))
            .aria_selected(is_current)
            .group("agent-history-row"),
        if is_current {
            selected.into()
        } else {
            rgb(roles.on_surface).opacity(0.).into()
        },
        if is_current {
            selected.into()
        } else {
            rgb(roles.on_surface).opacity(0.065).into()
        },
    )
    .w_full()
    .h(miaominal_settings::scaled_font_size(36.))
    .rounded(px(9.))
    .pl_2()
    .pr_1()
    .gap_1()
    .items_center()
    .cursor_pointer()
    .text_color(rgb(if is_current {
        roles.on_secondary_container
    } else {
        roles.on_surface
    }))
    .text_size(miaominal_settings::scaled_font_size(13.))
    .when(is_current, |row| row.font_weight(FontWeight::MEDIUM))
    .on_click(move |_, window, cx| {
        agent_entity.update(cx, |c, cx| {
            c.finish_text_drag(cx);
            c.open_chat_session(session_id.clone(), window, cx);
        })
    })
    .when_some(status, |row, (key, color)| {
        row.child(
            div()
                .id(("agent-status", ix))
                .size(px(7.))
                .rounded_full()
                .flex_shrink_0()
                .bg(rgb(color))
                .tooltip(move |w, cx| Tooltip::new(i18n::string(key)).build(w, cx)),
        )
    })
    .when(pinned, |row| {
        row.child(
            Icon::new(gpui_kit::assets::IconName::Bookmark)
                .size(px(13.))
                .text_color(rgb(roles.primary)),
        )
    })
    .child(
        div()
            .id(("agent-chat-title", ix))
            .min_w_0()
            .flex_1()
            .text_ellipsis()
            .tooltip({
                let text = label.clone();
                move |w, cx| Tooltip::new(text.clone()).build(w, cx)
            })
            .child(label),
    )
    .when(forked, |row| {
        row.child(super::session_agent_panel::branch_suffix(text_muted))
    })
    .child(
        h_flex()
            .relative()
            .flex_shrink_0()
            .justify_end()
            .w(miaominal_settings::scaled_font_size(48.))
            .h_full()
            .child(
                div()
                    .id(("agent-chat-time", ix))
                    .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                    .pr_1()
                    .text_size(miaominal_settings::scaled_font_size(11.))
                    .text_color(rgb(text_muted))
                    .group_hover("agent-history-row", |s| s.invisible())
                    .child(time),
            )
            .child(
                h_flex()
                    .id(("history-actions", ix))
                    .absolute()
                    .right_0()
                    .invisible()
                    .group_hover("agent-history-row", |s| s.visible())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(more),
            ),
    )
    .into_any_element()
}

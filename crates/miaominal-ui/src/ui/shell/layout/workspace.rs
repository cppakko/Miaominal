use super::super::workspace::PaneLayout;
use super::super::*;
use super::workspace_side_panel::{
    WorkspaceSidePanelDock, render_workspace_side_panel, workspace_side_panel_render_state,
};
use gpui_kit::component::ElementExt as _;
use std::{cell::RefCell, rc::Rc};

const SESSION_SFTP_BOTTOM_PROGRESS_GAP: f32 = 8.0;
const SESSION_SFTP_MIN_SPLIT_FLEX: f32 = 0.05;

#[derive(Clone, Copy)]
struct SessionSftpProgressResizeMarker;

impl Render for SessionSftpProgressResizeMarker {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size(px(1.0))
    }
}

fn render_session_sftp_progress_resize_handle(
    is_dragging: bool,
    container_height: Rc<RefCell<Pixels>>,
    cx: &mut Context<AppView>,
) -> gpui_kit::AnyElement {
    let roles = miaominal_settings::current_theme().material.roles;

    div()
        .id("session-sftp-progress-resize-handle")
        .size_full()
        .cursor_row_resize()
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                let container_height = *container_height.borrow();
                let Some(session_tab_id) = this
                    .active_terminal_session_index(cx)
                    .and_then(|index| this.workspace.tabs.id_at(index))
                else {
                    return;
                };
                if !this
                    .controllers
                    .session
                    .read(cx)
                    .begin_sftp_progress_resize(
                        session_tab_id,
                        f32::from(event.position.y),
                        container_height,
                    )
                {
                    return;
                }
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .hover(move |this| {
            if is_dragging {
                this.bg(color_with_alpha(roles.primary, 0x22))
            } else {
                this.cursor_row_resize()
            }
        })
        .on_drag(
            SessionSftpProgressResizeMarker,
            |marker, _offset, _window, cx| cx.new(|_| *marker),
        )
        .into_any_element()
}

fn finish_session_agent_panel_resize(app: &mut AppView, cx: &mut Context<AppView>) {
    if app.controllers.agent.read(cx).take_panel_drag().is_some() {
        cx.notify();
    }
}

fn finish_session_sftp_progress_resize(app: &mut AppView, cx: &mut Context<AppView>) -> bool {
    let Some(session_tab_id) = app
        .active_terminal_session_index(cx)
        .and_then(|index| app.workspace.tabs.id_at(index))
    else {
        return false;
    };
    let finished = app
        .controllers
        .session
        .read(cx)
        .finish_sftp_progress_resize(session_tab_id);
    if !finished {
        return false;
    }

    cx.notify();
    true
}

pub(in crate::ui::shell) fn render_workspace_surface(
    app: &mut AppView,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> gpui_kit::AnyElement {
    let workspace_height = Rc::new(RefCell::new(px(0.0)));

    app.refresh_pane_workspace_controls(cx);

    // Snapshot the layout so the renderer can borrow the app mutably while walking it.
    let layout = std::mem::replace(
        &mut app.workspace.workspace.pane_layout,
        PaneLayout::Leaf(app.workspace.workspace.active_pane_id),
    );
    let valid_source_ids = app.pane_drop_source_ids();
    let is_split = !matches!(layout, PaneLayout::Leaf(_));
    let zoom_render_state = if let Some(animation) = app.workspace.workspace.pane_zoom_animation {
        let now = std::time::Instant::now();
        if cx.reduce_motion()
            || !is_split
            || !layout.contains(animation.pane_id)
            || animation.is_finished(now)
        {
            app.workspace.workspace.pane_zoom_animation = None;
            None
        } else {
            window.request_animation_frame();
            Some(super::workspace_panes::PaneZoomRenderState {
                pane_id: animation.pane_id,
                progress: animation.sample(now),
            })
        }
    } else {
        None
    };
    let workspace_body = if let Some(zoom_state) = zoom_render_state {
        app.render_pane_layout(
            &layout,
            &[],
            &valid_source_ids,
            Some(zoom_state),
            window,
            cx,
        )
    } else if let Some(zoomed_pane) = app.workspace.workspace.zoomed_pane
        && layout.contains(zoomed_pane)
    {
        let zoomed_layout = PaneLayout::Leaf(zoomed_pane);
        app.render_pane_layout(&zoomed_layout, &[0], &valid_source_ids, None, window, cx)
    } else {
        app.render_pane_layout(&layout, &[], &valid_source_ids, None, window, cx)
    };
    app.workspace.workspace.pane_layout = layout;

    let session_index = app.active_terminal_session_index(cx);
    let session_tab_id = session_index.and_then(|index| app.workspace.tabs.id_at(index));
    // Telnet tabs keep the agent: it types commands into the terminal itself.
    let is_local_terminal_tab = session_tab_id
        .and_then(|tab_id| app.workspace.tabs.get(tab_id))
        .is_some_and(|tab| tab.is_local_terminal());

    let session_panel = app.controllers.session.read(cx);
    let desired_side_panel_visible = session_panel.side_panel_open() && session_index.is_some();
    let (mut side_panel_visible, mut side_panel_transition) =
        session_panel.side_panel_transition_state();
    let show_side_panel = workspace_side_panel_render_state(
        desired_side_panel_visible,
        &mut side_panel_visible,
        &mut side_panel_transition,
        window,
        cx.reduce_motion(),
    );
    session_panel.set_side_panel_transition_state(side_panel_visible, side_panel_transition);

    let (desired_agent_panel_visible, mut agent_panel_visible, mut agent_panel_transition) = {
        let agent_controller = app.controllers.agent.read(cx);
        let (visible, transition) = agent_controller.panel_transition_state();
        (
            agent_controller.panel_open() && session_index.is_some() && !is_local_terminal_tab,
            visible,
            transition,
        )
    };
    let show_agent_panel = workspace_side_panel_render_state(
        desired_agent_panel_visible,
        &mut agent_panel_visible,
        &mut agent_panel_transition,
        window,
        cx.reduce_motion(),
    );
    app.controllers
        .agent
        .read(cx)
        .set_panel_transition_state(agent_panel_visible, agent_panel_transition);
    let agent_panel_width = crate::ui::features::agent::clamp_session_agent_panel_width(
        app.controllers.agent.read(cx).panel_width(),
    );
    app.controllers
        .agent
        .read(cx)
        .set_panel_width(agent_panel_width);
    let side_panel = show_side_panel.and_then(|visibility| {
        let session_tab_id = session_tab_id?;
        app.session_tab(session_tab_id, cx)?;
        Some(render_workspace_side_panel(
            super::workspace_side_panel::render_session_workspace_side_panel(
                app,
                app.controllers.session.clone(),
                session_tab_id,
                cx,
            ),
            SESSION_MONITOR_PANEL_WIDTH,
            visibility,
            WorkspaceSidePanelDock::Left,
        ))
    });
    let has_agent_session = session_tab_id
        .and_then(|tab_id| app.session_tab(tab_id, cx))
        .is_some();
    let agent_panel = show_agent_panel
        .filter(|_| has_agent_session)
        .map(|visibility| {
            let controller = app.controllers.agent.clone();
            let render_controller = controller.clone();
            let settings = SettingsController::agent_preferences_port(&app.controllers.settings);
            let terminal_selection_drag_active = app.terminal_originated_selection_drag_active();
            let panel = controller.update(cx, |controller, cx| {
                controller.render_session_agent_sidebar(
                    render_controller,
                    settings,
                    terminal_selection_drag_active,
                    window,
                    cx,
                )
            });
            render_workspace_side_panel(
                panel,
                agent_panel_width,
                visibility,
                WorkspaceSidePanelDock::Right,
            )
        });
    let sftp_progress_panel = render_session_workspace_sftp_progress_panel(app, window, cx);
    let sftp_progress_visibility = sftp_progress_panel
        .as_ref()
        .map(|(_, visibility)| *visibility)
        .unwrap_or(0.0);
    let (stored_sftp_progress_flex, is_sftp_progress_dragging) = session_tab_id
        .and_then(|tab_id| {
            app.controllers
                .session
                .read(cx)
                .sftp_progress_layout_snapshot(tab_id)
        })
        .unwrap_or((SESSION_SFTP_PROGRESS_DEFAULT_FLEX, false));
    let sftp_progress_flex = if stored_sftp_progress_flex.is_finite() {
        stored_sftp_progress_flex.clamp(SESSION_SFTP_MIN_SPLIT_FLEX, 0.95)
    } else {
        SESSION_SFTP_PROGRESS_DEFAULT_FLEX
    };
    let workspace_row_flex = 1.0 - sftp_progress_flex * sftp_progress_visibility;
    let workspace_row = h_flex()
        .w_full()
        .flex_grow(1.0)
        .flex_shrink(1.0)
        .flex_basis(gpui_kit::relative(workspace_row_flex))
        .min_w(px(0.0))
        .min_h(px(0.0))
        .on_mouse_move(
            cx.listener(move |this, event: &MouseMoveEvent, _window, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let Some(drag) = this.controllers.agent.read(cx).panel_drag() else {
                    return;
                };

                let pointer = f32::from(event.position.x);
                let delta = pointer - drag.initial_pointer;
                let next_width = crate::ui::features::agent::clamp_session_agent_panel_width(
                    drag.initial_width - delta,
                );
                if (this.controllers.agent.read(cx).panel_width() - next_width).abs() > f32::EPSILON
                {
                    this.controllers.agent.read(cx).set_panel_width(next_width);
                    cx.notify();
                }
                cx.stop_propagation();
            }),
        )
        .capture_any_mouse_up(cx.listener(move |this, event: &MouseUpEvent, _window, cx| {
            if event.button != MouseButton::Left {
                return;
            }
            finish_session_agent_panel_resize(this, cx);
        }))
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, _event: &MouseUpEvent, _window, cx| {
                finish_session_agent_panel_resize(this, cx);
            }),
        )
        .when_some(side_panel, |this, panel| this.child(panel))
        .child(
            div()
                .id("terminal-workspace-center")
                .flex_1()
                .size_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(workspace_body),
        )
        .when_some(agent_panel, |this, panel| this.child(panel))
        .into_any_element();

    v_flex()
        .size_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .overflow_hidden()
        .on_prepaint({
            let workspace_height = workspace_height.clone();
            move |bounds, _window, _cx| {
                *workspace_height.borrow_mut() = bounds.size.height;
            }
        })
        .on_mouse_move(
            cx.listener(move |this, event: &MouseMoveEvent, _window, cx| {
                let left_pressed = event.pressed_button == Some(MouseButton::Left);
                let mut handled = if left_pressed {
                    this.update_session_sftp_drag_selection(event.position, cx)
                } else {
                    this.finish_session_sftp_drag_selection(event.position, cx)
                };

                let resize_result = if left_pressed {
                    let active_session_tab_id = this
                        .active_terminal_session_index(cx)
                        .and_then(|index| this.workspace.tabs.id_at(index));
                    let session_controller = this.controllers.session.read(cx);
                    active_session_tab_id.and_then(|tab_id| {
                        session_controller
                            .update_sftp_progress_resize(tab_id, f32::from(event.position.y))
                    })
                } else {
                    None
                };
                if let Some(changed) = resize_result {
                    if changed {
                        cx.notify();
                    }
                    handled = true;
                }

                if handled {
                    cx.stop_propagation();
                }
            }),
        )
        .capture_any_mouse_up(cx.listener(move |this, event: &MouseUpEvent, _window, cx| {
            if event.button != MouseButton::Left {
                return;
            }

            let selection_finished = this.finish_session_sftp_drag_selection(event.position, cx);
            let progress_resize_finished = finish_session_sftp_progress_resize(this, cx);
            if selection_finished || progress_resize_finished {
                cx.stop_propagation();
            }
        }))
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseUpEvent, _window, cx| {
                let selection_finished =
                    this.finish_session_sftp_drag_selection(event.position, cx);
                let progress_resize_finished = finish_session_sftp_progress_resize(this, cx);
                if selection_finished || progress_resize_finished {
                    cx.stop_propagation();
                }
            }),
        )
        .child(workspace_row)
        .when_some(sftp_progress_panel, |this, (panel, visibility)| {
            this.child(
                div()
                    .w_full()
                    .h(px(SESSION_SFTP_BOTTOM_PROGRESS_GAP * visibility))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .opacity(visibility)
                    .child(render_session_sftp_progress_resize_handle(
                        is_sftp_progress_dragging,
                        workspace_height.clone(),
                        cx,
                    )),
            )
            .child(
                div()
                    .flex_grow(visibility)
                    .flex_shrink(1.0)
                    .flex_basis(gpui_kit::relative(sftp_progress_flex * visibility))
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .overflow_hidden()
                    .pb_3()
                    .opacity(visibility)
                    .child(panel),
            )
        })
        .into_any_element()
}

fn render_session_workspace_sftp_progress_panel(
    app: &mut AppView,
    window: &mut Window,
    cx: &App,
) -> Option<(gpui_kit::AnyElement, f32)> {
    let session_tab_id = app
        .active_terminal_session_index(cx)
        .and_then(|index| app.workspace.tabs.id_at(index))?;
    let visibility = app
        .controllers
        .session
        .read(cx)
        .sample_sftp_progress_visibility(session_tab_id, window, cx.reduce_motion())
        .unwrap_or(0.0);
    if visibility <= 0.0 {
        return None;
    }

    let controller = app.controllers.sftp.clone();
    let ordered_tab_ids = app.workspace.tabs.ids().collect::<Vec<_>>();
    let preferred_tab_id = app.session_side_panel_sftp_tab_id(cx);
    let panel = controller.read(cx).render_sftp_progress_center(
        controller.clone(),
        "session-sftp-progress-center",
        &ordered_tab_ids,
        preferred_tab_id,
    );

    Some((panel, visibility))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::{text::TextView, text::TextViewState};
    use gpui_kit::{Modifiers, TestAppContext, VisualTestContext, point};
    use std::cell::Cell;

    struct AgentResizeReleaseTestView {
        resizing: Rc<Cell<bool>>,
        text: Entity<TextViewState>,
    }

    struct SessionSftpDragReleaseTestView {
        dragging: Rc<Cell<bool>>,
        outside_updates: Rc<Cell<usize>>,
    }

    impl Render for AgentResizeReleaseTestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let resizing_on_down = self.resizing.clone();
            let resizing_on_up = self.resizing.clone();
            let resizing_on_up_out = self.resizing.clone();

            div()
                .size_full()
                .relative()
                .capture_any_mouse_up(move |event: &MouseUpEvent, _window, _cx| {
                    if event.button == MouseButton::Left {
                        resizing_on_up.set(false);
                    }
                })
                .on_mouse_up_out(
                    MouseButton::Left,
                    move |_event: &MouseUpEvent, _window, _cx| {
                        resizing_on_up_out.set(false);
                    },
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(px(20.0))
                        .h(px(100.0))
                        .occlude()
                        .on_mouse_down(MouseButton::Left, move |_, _window, cx| {
                            gpui_kit::component::GlobalState::suppress_text_selection(cx);
                            resizing_on_down.set(true);
                            cx.stop_propagation();
                        }),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(30.0))
                        .w(px(320.0))
                        .h(px(60.0))
                        .child(TextView::new(&self.text).selectable(true)),
                )
        }
    }

    impl Render for SessionSftpDragReleaseTestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let dragging_on_move = self.dragging.clone();
            let dragging_on_up = self.dragging.clone();
            let dragging_on_up_out = self.dragging.clone();
            let dragging_on_down = self.dragging.clone();
            let outside_updates = self.outside_updates.clone();

            div()
                .size_full()
                .relative()
                .on_mouse_move(move |event: &MouseMoveEvent, _window, _cx| {
                    if !dragging_on_move.get() {
                        return;
                    }
                    if event.pressed_button == Some(MouseButton::Left) {
                        outside_updates.set(outside_updates.get() + 1);
                    } else {
                        dragging_on_move.set(false);
                    }
                })
                .capture_any_mouse_up(move |event: &MouseUpEvent, _window, _cx| {
                    if event.button == MouseButton::Left {
                        dragging_on_up.set(false);
                    }
                })
                .on_mouse_up_out(
                    MouseButton::Left,
                    move |_event: &MouseUpEvent, _window, _cx| {
                        dragging_on_up_out.set(false);
                    },
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(px(80.0))
                        .h(px(100.0))
                        .on_mouse_down(MouseButton::Left, move |_, _window, _cx| {
                            dragging_on_down.set(true);
                        }),
                )
        }
    }

    fn setup_agent_resize_release_test(
        cx: &mut TestAppContext,
    ) -> (Rc<Cell<bool>>, &mut VisualTestContext) {
        cx.update(gpui_kit::init);
        let resizing = Rc::new(Cell::new(false));
        let resizing_for_view = resizing.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let view = cx.new(|cx| AgentResizeReleaseTestView {
                resizing: resizing_for_view,
                text: cx.new(|cx| {
                    TextViewState::markdown(
                        "Agent response text that should not remain selected",
                        cx,
                    )
                }),
            });
            Root::new(view, window, cx)
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        (resizing, cx)
    }

    fn setup_session_sftp_drag_release_test(
        cx: &mut TestAppContext,
    ) -> (Rc<Cell<bool>>, Rc<Cell<usize>>, &mut VisualTestContext) {
        cx.update(gpui_kit::init);
        let dragging = Rc::new(Cell::new(false));
        let outside_updates = Rc::new(Cell::new(0));
        let dragging_for_view = dragging.clone();
        let outside_updates_for_view = outside_updates.clone();
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let view = cx.new(|_| SessionSftpDragReleaseTestView {
                dragging: dragging_for_view,
                outside_updates: outside_updates_for_view,
            });
            Root::new(view, window, cx)
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        (dragging, outside_updates, cx)
    }

    #[gpui_kit::test]
    fn occluded_agent_resize_release_does_not_leak_into_text_selection(cx: &mut TestAppContext) {
        let (resizing, cx) = setup_agent_resize_release_test(cx);
        let modifiers = Modifiers::default();
        let resize_handle = point(px(4.0), px(20.0));

        cx.simulate_mouse_down(resize_handle, MouseButton::Left, modifiers);
        assert!(resizing.get());
        cx.simulate_mouse_up(resize_handle, MouseButton::Left, modifiers);
        assert!(!resizing.get());

        // A stale resize state must also not consume the next text-selection mouse-up.
        resizing.set(true);
        let text_start = point(px(35.0), px(12.0));
        cx.simulate_mouse_down(text_start, MouseButton::Left, modifiers);
        cx.simulate_mouse_up(text_start, MouseButton::Left, modifiers);
        assert!(!resizing.get());

        cx.simulate_mouse_move(point(px(260.0), px(12.0)), None, modifiers);
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        let selected_text = cx.update(gpui_kit::base::TextSelection::selected_text);
        assert_eq!(selected_text, "");
    }

    #[gpui_kit::test]
    fn session_sftp_drag_finishes_after_leaving_the_panel(cx: &mut TestAppContext) {
        let (dragging, outside_updates, cx) = setup_session_sftp_drag_release_test(cx);
        let modifiers = Modifiers::default();
        let panel_position = point(px(20.0), px(20.0));
        let workspace_position = point(px(260.0), px(20.0));

        cx.simulate_mouse_down(panel_position, MouseButton::Left, modifiers);
        assert!(dragging.get());

        cx.simulate_mouse_move(workspace_position, Some(MouseButton::Left), modifiers);
        assert!(dragging.get());
        assert!(outside_updates.get() > 0);

        cx.simulate_mouse_up(workspace_position, MouseButton::Left, modifiers);
        assert!(!dragging.get());
    }

    #[gpui_kit::test]
    fn session_sftp_drag_recovers_when_mouse_up_is_lost(cx: &mut TestAppContext) {
        let (dragging, _outside_updates, cx) = setup_session_sftp_drag_release_test(cx);
        let modifiers = Modifiers::default();
        let panel_position = point(px(20.0), px(20.0));
        let workspace_position = point(px(260.0), px(20.0));

        cx.simulate_mouse_down(panel_position, MouseButton::Left, modifiers);
        assert!(dragging.get());

        cx.simulate_mouse_move(workspace_position, None, modifiers);
        assert!(!dragging.get());
    }

    #[gpui_kit::test]
    fn session_sftp_drag_finishes_on_mouse_up_out(cx: &mut TestAppContext) {
        let (dragging, _outside_updates, cx) = setup_session_sftp_drag_release_test(cx);
        let modifiers = Modifiers::default();
        let panel_position = point(px(20.0), px(20.0));
        let outside_window = point(px(-20.0), px(-20.0));

        cx.simulate_mouse_down(panel_position, MouseButton::Left, modifiers);
        assert!(dragging.get());

        cx.simulate_mouse_up(outside_window, MouseButton::Left, modifiers);
        assert!(!dragging.get());
    }
}

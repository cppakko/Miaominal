use super::*;
use crate::ui::components::animation::{VisibilityMotion, reversed_start, transition_progress};
use crate::ui::components::connection::{WORKSPACE_SPREAD, entry_mask, entry_progress};
use crate::ui::components::shell_tokens::{ShellColors, ShellMetrics, space};
use crate::ui::components::{
    CatalogLayout,
    dock::{DockAction, DockedPanel},
};
use gpui_kit::{DragMoveEvent, TestSupportExt as _};

#[derive(Clone, Copy)]
struct PageEditorSidebarRenderState {
    kind: PageEditorSidebarKind,
    visibility: f32,
}

#[derive(Clone, Copy)]
struct PrimaryViewTransitionRenderState {
    from: PrimaryViewKind,
    to: PrimaryViewKind,
    visibility: f32,
    animating: bool,
}

impl PrimaryViewTransitionRenderState {
    // A desktop must never stay mounted as the outgoing view. It would
    // continue painting and participate in input handling after a tab switch.
    fn incoming_only(self) -> bool {
        #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
        if matches!(self.from, PrimaryViewKind::Desktop(_))
            || matches!(self.to, PrimaryViewKind::Desktop(_))
        {
            return self.animating;
        }
        false
    }

    // Both layers occupy the entire space between the tab bar and footer.
    // Only the live destination underneath the mask has a page-specific layout.
    fn connection_layers(
        self,
        incoming: AnyElement,
        outgoing: AnyElement,
        search_bar: Option<gpui_kit::Div>,
    ) -> AnyElement {
        let colors = ShellColors::current();
        let workspace = || {
            div()
                .absolute()
                .inset_0()
                .mx(space(ShellMetrics::WORKSPACE_MARGIN))
                .rounded_t(space(ShellMetrics::WORKSPACE_RADIUS))
                .bg(colors.canvas)
        };
        let from_terminal = matches!(self.from, PrimaryViewKind::Terminal(_));
        let previous = div()
            .absolute()
            .inset_0()
            .top(space(if from_terminal {
                ShellMetrics::WORKSPACE_TOP_INSET
            } else {
                ShellMetrics::MANAGEMENT_TOP_INSET
            }))
            .when(!from_terminal, |layer| layer.right(space(12.0)))
            .flex()
            .child(outgoing)
            .children(search_bar);

        let destination = if matches!(self.to, PrimaryViewKind::Terminal(_)) {
            workspace().pt(space(ShellMetrics::WORKSPACE_TOP_INSET))
        } else {
            div().absolute().inset_0()
        };
        div()
            .flex_1()
            .w_full()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .bg(colors.chrome)
            .child(destination.flex().child(incoming))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(colors.chrome)
                    .opacity(((1.0 - self.visibility) / 0.1).min(1.0))
                    .child(workspace().child(previous)),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .mx(space(ShellMetrics::WORKSPACE_MARGIN))
                    .occlude()
                    .child(entry_mask(self.visibility)),
            )
            .into_any_element()
    }

    fn slide_in(self, incoming: AnyElement, direction: f32) -> AnyElement {
        let dx = direction * (1. - self.visibility) * 22.;
        div()
            .flex_1()
            .w_full()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .left(px(dx))
                    .right(px(-dx))
                    .flex()
                    .opacity(0.7 + 0.3 * self.visibility)
                    .child(incoming),
            )
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
struct PrimarySurfaceRenderState {
    has_active_session: bool,
    edge_to_edge: bool,
}

fn suspended_page_editor_sidebar_kind(
    visible: Option<PageEditorSidebarKind>,
    transition: Option<PageEditorSidebarTransition>,
) -> Option<PageEditorSidebarKind> {
    transition.map_or(visible, |transition| match transition.phase {
        PageEditorSidebarTransitionPhase::Entering => Some(transition.kind),
        PageEditorSidebarTransitionPhase::Exiting => None,
    })
}

fn page_editor_sidebar_matches_view(kind: PageEditorSidebarKind, view: PrimaryViewKind) -> bool {
    matches!(
        (kind, view),
        (
            PageEditorSidebarKind::Hosts,
            PrimaryViewKind::Sidebar(SidebarSection::Hosts)
        ) | (
            PageEditorSidebarKind::PortForwarding,
            PrimaryViewKind::Sidebar(SidebarSection::PortForwarding),
        ) | (
            PageEditorSidebarKind::Snippets,
            PrimaryViewKind::Sidebar(SidebarSection::Snippets),
        ) | (
            PageEditorSidebarKind::Keychain,
            PrimaryViewKind::Sidebar(SidebarSection::Keychain),
        ) | (
            PageEditorSidebarKind::KnownHosts,
            PrimaryViewKind::Sidebar(SidebarSection::KnownHosts),
        )
    )
}

#[derive(Clone, Copy)]
struct ShellBodyRenderState {
    view: PrimaryViewKind,
    page_editor_sidebar: Option<PageEditorSidebarRenderState>,
    primary_surface: PrimarySurfaceRenderState,
}

const PRIMARY_VIEW_GUTTER: f32 = 8.0;
const EDITOR_FRAME_LIMIT: Duration = Duration::from_millis(24);
const NAVIGATION_HIDDEN_OFFSET: f32 = 8.0;
const NAVIGATION_INTERACTION_THRESHOLD: f32 = 0.05;

#[cfg(debug_assertions)]
impl AppView {
    #[doc(hidden)]
    pub fn preview_agent(&self, scene: &str, width: f32, cx: &mut App) {
        self.controllers
            .agent
            .update(cx, |agent, cx| agent.load_fixture(scene, width, cx));
    }
}
impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(debug_assertions)]
        if self.controllers.agent.read(cx).preview {
            let agent = self.controllers.agent.clone();
            let prefs = SettingsController::agent_preferences_port(&self.controllers.settings);
            return agent.update(cx, |controller, cx| {
                controller.render_session_agent_sidebar(agent.clone(), prefs, false, window, cx)
            });
        }
        let window_title = self.window_title(cx);
        if window.window_title() != window_title {
            window.set_window_title(&window_title);
        }

        let entity = cx.entity();
        let _roles = miaominal_settings::current_theme().material.roles;
        let bottom_popup_viewport_height = f32::from(window.bounds().size.height);
        if self.controllers.settings.read(cx).show_onboarding() {
            let overlays = self.render_window_overlays(bottom_popup_viewport_height, window, cx);
            let onboarding_page =
                pages::render_onboarding_page(self.controllers.settings.clone(), None, window, cx);
            return div()
                .size_full()
                .relative()
                .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                    this.remember_overlay_trigger_focus(window, cx)
                }))
                .child(onboarding_page)
                .child(overlays)
                .into_any_element();
        }
        let entrance = self.controllers.settings.read(cx).workspace_entrance(cx);
        self.shell.shell_state.entrance = entrance;
        let desired_primary_view = self.desired_primary_view_kind(cx);
        if entrance.active() {
            // The wizard owns this transition, including when reopened from Settings.
            self.workspace.visible_primary_view = Some(desired_primary_view);
            self.workspace.primary_view_transition = None;
            window.request_animation_frame();
        }
        #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
        let immersive = matches!(desired_primary_view, PrimaryViewKind::Desktop(id)
            if self.shell.desktops[&id].desktop.is_immersive(cx));
        #[cfg(not(any(feature = "embedded-rdp", feature = "embedded-vnc")))]
        let immersive = false;
        let has_active_session = matches!(desired_primary_view, PrimaryViewKind::Terminal(_));
        let edge_to_edge = !matches!(
            desired_primary_view,
            PrimaryViewKind::Sidebar(_) | PrimaryViewKind::Terminal(_) | PrimaryViewKind::Agent(_)
        );
        let primary_view_transition =
            self.primary_view_transition_render_state(desired_primary_view, window, cx);
        let primary_view_animating = primary_view_transition.animating;
        let incoming_only = primary_view_transition.incoming_only();
        let connection_open = self
            .workspace
            .primary_view_transition
            .is_some_and(|t| t.connection_open);
        let leaving_hosts = connection_open
            && primary_view_transition.from == PrimaryViewKind::Sidebar(SidebarSection::Hosts);
        let show_hosts = leaving_hosts
            || desired_primary_view == PrimaryViewKind::Sidebar(SidebarSection::Hosts);
        // A page transition can render two workspaces. Sample both docks
        // once against the active tab, never against a temporary parked pane.
        let now = Instant::now();
        let (has_terminal, show_agent) = self.workspace_panel_targets(cx);
        let reduce_motion = cx.reduce_motion() || (!has_terminal && !primary_view_animating);
        let side_animating =
            self.controllers
                .session
                .read(cx)
                .advance_side_panel(has_terminal, now, reduce_motion);
        let agent_animating = self.controllers.agent.update(cx, |controller, cx| {
            let workspace = matches!(desired_primary_view, PrimaryViewKind::Agent(_));
            controller.set_workspace_active(workspace, cx);
            controller.set_surface_active(show_agent || workspace, cx);
            controller.advance_panel(now, reduce_motion, cx)
        });
        if side_animating || agent_animating {
            window.request_animation_frame();
        }
        let interface_scale = f32::from(window.rem_size()) / 14.0;
        let viewport = f32::from(window.viewport_size().width) / interface_scale;
        let management_inset = if show_hosts {
            ShellMetrics::management_inset(viewport)
        } else {
            ShellMetrics::CATALOG_INSET
        };

        let search_visible = matches!(desired_primary_view,PrimaryViewKind::Sidebar(section) if section != SidebarSection::Settings);
        self.sync_management_search(search_visible, window, cx);
        let search_open = search_visible && self.shell.search.read(cx).is_open();
        let search_visibility = if search_visible {
            self.shell.search.read(cx).results_visibility(window, cx)
        } else {
            0.0
        };
        let overlays = self.render_window_overlays(bottom_popup_viewport_height, window, cx);

        let current_page_editor_sidebar = if has_active_session || edge_to_edge {
            None
        } else {
            self.page_editor_sidebar_for_view(desired_primary_view, cx)
        };
        let show_host_editor_sidebar =
            current_page_editor_sidebar == Some(PageEditorSidebarKind::Hosts);
        let show_port_forward_editor_sidebar =
            current_page_editor_sidebar == Some(PageEditorSidebarKind::PortForwarding);
        let show_snippets_editor_sidebar =
            current_page_editor_sidebar == Some(PageEditorSidebarKind::Snippets);
        let show_keychain_editor_sidebar =
            current_page_editor_sidebar == Some(PageEditorSidebarKind::Keychain);
        let show_known_hosts_sidebar =
            current_page_editor_sidebar == Some(PageEditorSidebarKind::KnownHosts);
        let page_editor_sidebar =
            if (primary_view_animating && !incoming_only) || has_active_session || edge_to_edge {
                self.suspend_page_editor_sidebar_transition();
                None
            } else {
                self.page_editor_sidebar_render_state(
                    self.desired_page_editor_sidebar_kind(
                        show_host_editor_sidebar,
                        show_port_forward_editor_sidebar,
                        show_snippets_editor_sidebar,
                        show_keychain_editor_sidebar,
                        show_known_hosts_sidebar,
                    ),
                    window,
                    cx.reduce_motion(),
                )
            };
        let drawer_width =
            page_editor_sidebar.map_or(0.0, |sidebar| EDITOR_DRAWER_WIDTH * sidebar.visibility);
        let search_width = (viewport
            - ShellMetrics::MANAGEMENT_CHROME_WIDTH
            - 2.0 * management_inset
            - drawer_width / interface_scale)
            .clamp(1.0, ShellMetrics::CONTENT_MAX_WIDTH);
        let local_width = if show_hosts && self.controllers.hosts.read(cx).has_local_terminal() {
            ShellMetrics::local_terminal_width(search_width)
        } else {
            0.0
        };
        let reserved = if show_hosts {
            let gap = ShellMetrics::SEARCH_GAP;
            let local = if local_width > 0. {
                local_width + gap
            } else {
                0.
            };
            (local + ShellMetrics::agent_shortcut_width(search_width) + gap).min(search_width)
                * (1.0 - search_visibility)
        } else {
            0.0
        };
        let entrance_layer = entrance.active().then(|| {
            // Use the exact same inset, width cap and local shortcut as the real search row.
            let row_center = (viewport - 12.0 - drawer_width / interface_scale) / 2.0;
            let target = gpui_kit::Bounds::new(
                gpui_kit::point(
                    px((row_center - search_width / 2.0) * interface_scale),
                    px(
                        (ShellMetrics::TOPBAR_HEIGHT + ShellMetrics::MANAGEMENT_TOP_INSET)
                            * interface_scale,
                    ),
                ),
                gpui_kit::size(
                    px((search_width - reserved) * interface_scale),
                    px(ShellMetrics::SEARCH_HEIGHT * interface_scale),
                ),
            );
            pages::render_workspace_entrance(
                self.controllers.settings.clone(),
                entrance,
                target,
                window,
                cx,
            )
        });
        let mut search_bar = (search_visible || leaving_hosts).then(|| {
            div()
                .absolute()
                .opacity(entrance.reveal(0.54, 0.69))
                .top(space(if leaving_hosts {
                    0.0
                } else {
                    ShellMetrics::TOPBAR_HEIGHT + ShellMetrics::MANAGEMENT_TOP_INSET
                }))
                .left(space(if leaving_hosts {
                    management_inset
                } else {
                    8.0 + management_inset
                }))
                .right(px(((if leaving_hosts { 0.0 } else { 20.0 })
                    + management_inset)
                    * interface_scale
                    + drawer_width * (1.0 - search_visibility)))
                .child(
                    div()
                        .w_full()
                        .max_w(space(ShellMetrics::CONTENT_MAX_WIDTH))
                        .mx_auto()
                        .child(
                            div()
                                .w_full()
                                .pr(space(reserved))
                                .child(self.shell.search.clone()),
                        ),
                )
        });
        let shell_body = if connection_open {
            self.render_connection_open(primary_view_transition, search_bar.take(), window, cx)
        } else if primary_view_animating && !incoming_only {
            self.render_primary_view_transition(primary_view_transition, window, cx)
        } else {
            let incoming = self.render_primary_view_shell(
                desired_primary_view,
                page_editor_sidebar,
                PrimarySurfaceRenderState {
                    has_active_session,
                    edge_to_edge,
                },
                window,
                cx,
            );
            if incoming_only {
                let direction = self.primary_view_transition_axis_direction(
                    primary_view_transition.from,
                    desired_primary_view,
                );
                primary_view_transition.slide_in(incoming, direction)
            } else {
                incoming
            }
        };

        let finish_agent_drag = self.controllers.agent.clone();
        let finish_agent_drag_out = finish_agent_drag.clone();
        let recover_sftp_drag = self.controllers.sftp.clone();
        let finish_sftp_drag_out = recover_sftp_drag.clone();
        let file_drop_entity = entity.clone();

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .font(miaominal_settings::interface_font())
            .bg(ShellColors::current().chrome)
            .on_drag_move::<DraggedTab>(cx.listener(
                |this, event: &DragMoveEvent<DraggedTab>, window, cx| {
                    this.handle_tab_drag_move(event, window, cx);
                },
            ))
            .on_drag_move::<gpui_kit::ExternalPaths>(cx.listener(
                |this, event: &DragMoveEvent<gpui_kit::ExternalPaths>, window, cx| {
                    this.handle_wayland_incoming_tab_drag_move(event, window, cx);
                },
            ))
            .on_mouse_move(
                cx.listener(move |this, event: &MouseMoveEvent, _window, cx| {
                    if event.pressed_button != Some(MouseButton::Left) {
                        recover_sftp_drag.update(cx, |controller, cx| {
                            controller.finish_any_active_drag_selection(cx);
                        });
                        if !cx.has_active_drag() {
                            this.clear_tab_drag_detach(cx);
                        }
                    }
                }),
            )
            .capture_any_mouse_up(cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                if event.button == MouseButton::Left {
                    finish_agent_drag.update(cx, |controller, cx| {
                        controller.finish_text_drag(cx);
                    });
                    if this.finish_wayland_incoming_tab_drop_on_capture_mouse_up(
                        event.position,
                        window,
                        cx,
                    ) || this.finish_external_tab_drop_on_capture_mouse_up(
                        event.position,
                        window,
                        cx,
                    ) {
                        cx.stop_propagation();
                    }
                }
            }))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                    finish_agent_drag_out.update(cx, |controller, cx| {
                        controller.finish_text_drag(cx);
                    });
                    finish_sftp_drag_out.update(cx, |controller, cx| {
                        controller.finish_any_active_drag_selection(cx);
                    });
                    this.finish_tab_drag_detach(event.position, window, cx);
                }),
            )
            .capture_any_mouse_down(
                cx.listener(|this, _, window, cx| this.remember_overlay_trigger_focus(window, cx)),
            )
            .when(!immersive, |root| {
                root.child(self.render_top_bar(entity.clone(), window, cx))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .bg(ShellColors::current().canvas)
                    .when(!edge_to_edge && !connection_open, |this| {
                        this.mx(space(ShellMetrics::WORKSPACE_MARGIN))
                            .rounded_t(space(ShellMetrics::WORKSPACE_RADIUS))
                            .pt(space(if search_visible {
                                ShellMetrics::MANAGEMENT_TOP_INSET
                            } else {
                                ShellMetrics::WORKSPACE_TOP_INSET
                            }))
                            .when(
                                matches!(desired_primary_view, PrimaryViewKind::Sidebar(_)),
                                |this| this.pr(space(12.0)),
                            )
                    })
                    .child(shell_body),
            )
            .when(!immersive, |root| {
                root.child(self.render_status_footer(entity.clone(), window, cx))
            })
            .child(
                gpui_kit::canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let exit_entity = file_drop_entity.clone();
                        let end_entity = file_drop_entity;
                        window.on_mouse_event(
                            move |event: &gpui_kit::FileDropEvent, phase, window, cx| {
                                if phase != gpui_kit::DispatchPhase::Bubble {
                                    return;
                                }
                                match event {
                                    gpui_kit::FileDropEvent::Exited => {
                                        exit_entity.update(cx, |this, cx| {
                                            this.handle_wayland_tab_drag_file_drop_exit(window, cx);
                                        });
                                    }
                                    gpui_kit::FileDropEvent::Ended => {
                                        end_entity.update(cx, |this, cx| {
                                            this.handle_wayland_tab_drag_file_drop_end(window, cx);
                                        });
                                    }
                                    _ => {}
                                }
                            },
                        );
                    },
                )
                .absolute()
                .size_0(),
            )
            .when(search_open || search_visibility > 0.0, |root| {
                let search = self.shell.search.clone();
                let opacity = if miaominal_settings::current_theme().material.dark {
                    0.40
                } else {
                    0.24
                };
                root.child(
                    div()
                        .id("management-search-scrim")
                        .test_support()
                        .absolute()
                        .inset_0()
                        .bg(ShellColors::current()
                            .scrim
                            .opacity(opacity * search_visibility))
                        .when(search_open, |scrim| {
                            scrim
                                .occlude()
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    search
                                        .update(cx, |search, cx| search.release_focus(window, cx));
                                    cx.stop_propagation();
                                })
                                .on_scroll(|_, _, cx| cx.stop_propagation())
                        }),
                )
            })
            .children(search_bar)
            .children(entrance_layer)
            .child(overlays)
            .into_any_element()
    }
}

impl AppView {
    fn active_terminal_tab_id(&self, cx: &App) -> Option<TabId> {
        let tab_id = self.workspace.active_topbar_tab?;
        self.session_tab(tab_id, cx)
            .is_some_and(|session| session.purpose() == SessionPurpose::Terminal)
            .then_some(tab_id)
    }

    fn desired_primary_view_kind(&self, cx: &App) -> PrimaryViewKind {
        #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
        if let Some(tab_id) = self.active_desktop_tab_id() {
            return PrimaryViewKind::Desktop(tab_id);
        }
        if let Some(id) = self.active_agent_tab_id() {
            return PrimaryViewKind::Agent(id);
        }
        if self.has_active_session()
            && let Some(tab_id) = self.active_terminal_tab_id(cx)
        {
            return PrimaryViewKind::Terminal(tab_id);
        }

        if let Some(tab_id) = self.active_sftp_tab_id() {
            return PrimaryViewKind::Sftp(tab_id);
        }

        PrimaryViewKind::Sidebar(self.shell.shell_state.sidebar_section)
    }

    fn primary_view_exists(&self, view: PrimaryViewKind, cx: &App) -> bool {
        match view {
            PrimaryViewKind::Sidebar(_) => true,
            PrimaryViewKind::Agent(id) => self
                .workspace
                .tabs
                .get(id)
                .is_some_and(|t| t.kind == TabKindTag::Agent),
            #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
            PrimaryViewKind::Desktop(tab_id) => self.shell.desktops.contains_key(&tab_id),
            PrimaryViewKind::Terminal(tab_id) => self
                .session_tab(tab_id, cx)
                .is_some_and(|session| session.purpose() == SessionPurpose::Terminal),
            PrimaryViewKind::Sftp(tab_id) => self
                .workspace
                .tabs
                .get(tab_id)
                .is_some_and(|tab| tab.is_sftp()),
        }
    }

    fn primary_view_tab_index(&self, view: PrimaryViewKind) -> Option<usize> {
        match view {
            PrimaryViewKind::Agent(tab_id)
            | PrimaryViewKind::Terminal(tab_id)
            | PrimaryViewKind::Sftp(tab_id) => self.workspace.tabs.index_of(tab_id),
            #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
            PrimaryViewKind::Desktop(tab_id) => self.workspace.tabs.index_of(tab_id),
            PrimaryViewKind::Sidebar(_) => None,
        }
    }

    fn primary_view_transition_axis_direction(
        &self,
        from: PrimaryViewKind,
        to: PrimaryViewKind,
    ) -> f32 {
        match (
            self.primary_view_tab_index(from),
            self.primary_view_tab_index(to),
        ) {
            (Some(from_index), Some(to_index)) if to_index < from_index => -1.0,
            (Some(from_index), Some(to_index)) if to_index > from_index => 1.0,
            _ => match (from, to) {
                (PrimaryViewKind::Terminal(_), PrimaryViewKind::Sftp(_)) => 1.0,
                (PrimaryViewKind::Sftp(_), PrimaryViewKind::Terminal(_)) => -1.0,
                _ => 1.0,
            },
        }
    }

    fn should_animate_primary_view_transition(
        &self,
        from: PrimaryViewKind,
        to: PrimaryViewKind,
    ) -> bool {
        !matches!(
            (from, to),
            (PrimaryViewKind::Agent(_), _)
                | (_, PrimaryViewKind::Agent(_))
                | (PrimaryViewKind::Terminal(_), PrimaryViewKind::Terminal(_))
                | (PrimaryViewKind::Sftp(_), PrimaryViewKind::Sftp(_))
        )
    }

    fn finish_primary_view_transition(&mut self, desired: PrimaryViewKind, cx: &App) {
        self.workspace.primary_view_transition = None;
        self.shell.shell_state.visible_page_editor_sidebar =
            self.page_editor_sidebar_for_view(desired, cx);
        self.shell.shell_state.page_editor_sidebar_transition = None;
    }

    fn primary_view_transition_render_state(
        &mut self,
        desired: PrimaryViewKind,
        window: &mut Window,
        cx: &App,
    ) -> PrimaryViewTransitionRenderState {
        let now = Instant::now();
        let duration = super::support::CONTAINER_TRANSITION_DURATION;

        if self.workspace.visible_primary_view.is_none() {
            self.workspace.visible_primary_view = Some(desired);
        }

        if self.workspace.visible_primary_view != Some(desired) {
            let previous = self.workspace.primary_view_transition;
            let mut from = self.workspace.visible_primary_view.unwrap_or(desired);
            let mut started_at = now;
            if let Some(active) = previous
                && matches!(
                    (active.from, active.to, desired),
                    (
                        PrimaryViewKind::Sidebar(_),
                        PrimaryViewKind::Sidebar(_),
                        PrimaryViewKind::Sidebar(_)
                    )
                )
            {
                if active.from == desired {
                    started_at = reversed_start(active.started_at, active.duration, now);
                } else if now.saturating_duration_since(active.started_at) < active.duration / 2 {
                    from = active.from;
                }
            }
            self.workspace.visible_primary_view = Some(desired);
            let connection_open = match (from, desired) {
                (
                    PrimaryViewKind::Sidebar(SidebarSection::Hosts),
                    PrimaryViewKind::Terminal(id),
                ) => self.controllers.session.read(cx).is_opening_terminal(id),
                (
                    PrimaryViewKind::Sidebar(SidebarSection::Hosts) | PrimaryViewKind::Terminal(_),
                    PrimaryViewKind::Sftp(id),
                ) => self.controllers.sftp.read(cx).needs_workspace_entry(id),
                #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
                (
                    PrimaryViewKind::Sidebar(SidebarSection::Hosts) | PrimaryViewKind::Terminal(_),
                    PrimaryViewKind::Desktop(id),
                ) => self.shell.desktops[&id].desktop.is_opening(cx),
                _ => false,
            };
            if connection_open || self.should_animate_primary_view_transition(from, desired) {
                self.workspace.primary_view_transition = Some(PrimaryViewTransition {
                    from,
                    to: desired,
                    started_at,
                    connection_open,
                    duration: if connection_open {
                        WORKSPACE_SPREAD
                    } else {
                        duration
                    },
                });
            } else {
                self.workspace.primary_view_transition = None;
            }
        }

        let Some(transition) = self.workspace.primary_view_transition else {
            return PrimaryViewTransitionRenderState {
                from: desired,
                to: desired,
                visibility: 1.0,
                animating: false,
            };
        };

        let eased = if transition.connection_open && !cx.reduce_motion() {
            entry_progress(
                now.saturating_duration_since(transition.started_at)
                    .as_secs_f32(),
            )
        } else {
            transition_progress(
                transition.started_at,
                transition.duration,
                now,
                cx.reduce_motion(),
            )
        };
        // Prompts and errors must be usable immediately. A quick success still
        // finishes the spread before the shared logo and check take over.
        let interrupt_opening = transition.connection_open
            && match transition.to {
                PrimaryViewKind::Terminal(id) => self.session_tab(id, cx).is_some_and(|tab| {
                    tab.needs_attention()
                        || (tab.connection_error()
                            && !self.controllers.session.read(cx).shows_terminal_failure(id))
                }),
                PrimaryViewKind::Sftp(id) => self.controllers.sftp.read(cx).opening_interrupted(id),
                #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
                PrimaryViewKind::Desktop(id) => self
                    .shell
                    .desktops
                    .get(&id)
                    .is_none_or(|tab| tab.desktop.needs_attention(cx)),
                PrimaryViewKind::Sidebar(_) | PrimaryViewKind::Agent(_) => false,
            };
        if eased >= 1.0
            || interrupt_opening
            || !self.primary_view_exists(transition.from, cx)
            || !self.primary_view_exists(transition.to, cx)
        {
            self.finish_primary_view_transition(desired, cx);
            return PrimaryViewTransitionRenderState {
                from: desired,
                to: desired,
                visibility: 1.0,
                animating: false,
            };
        }

        window.request_animation_frame();
        PrimaryViewTransitionRenderState {
            from: transition.from,
            to: transition.to,
            visibility: eased,
            animating: true,
        }
    }

    fn render_sidebar_primary_panel(
        &mut self,
        section: SidebarSection,
        editor_sidebar_visibility: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DockedPanel {
        let reference_scale = f32::from(window.rem_size()) / 14.0;
        let editor_sidebar_visibility = editor_sidebar_visibility.unwrap_or_else(|| {
            self.page_editor_sidebar_for_view(PrimaryViewKind::Sidebar(section), cx)
                .map_or(0.0, |_| 1.0)
        });
        let viewport = f32::from(window.viewport_size().width) / reference_scale;
        let inset = if section == SidebarSection::Hosts {
            ShellMetrics::management_inset(viewport)
        } else {
            ShellMetrics::CATALOG_INSET
        };
        let layout = CatalogLayout::new(
            viewport - ShellMetrics::MANAGEMENT_CHROME_WIDTH - inset * 2.0,
            EDITOR_DRAWER_WIDTH / reference_scale,
            editor_sidebar_visibility,
        )
        .with_bottom_navigation()
        .with_viewport_height(
            f32::from(window.viewport_size().height) / reference_scale
                - if section == SidebarSection::Keychain {
                    42.0
                } else {
                    0.0
                },
        );
        let content = match section {
            SidebarSection::Hosts => {
                let controller = self.controllers.hosts.clone();
                let connect_controller = controller.clone();
                let edit_controller = controller.clone();
                let sftp_controller = controller.clone();
                let forwarding_controller = controller.clone();
                controller.read(cx).render_hosts_page(
                    controller.clone(),
                    move |index, _window, cx| {
                        connect_controller.update(cx, |controller, cx| {
                            if let Some(index) = controller.profile_index(&index) {
                                controller.request_session_at_profile_index(index, cx);
                            }
                        });
                    },
                    move |index, _window, cx| {
                        edit_controller.update(cx, |controller, cx| {
                            if let Some(index) = controller.profile_index(&index) {
                                controller.request_profile_editor_at_index(index, cx);
                            }
                        });
                    },
                    move |index, _window, cx| {
                        sftp_controller.update(cx, |controller, cx| {
                            if let Some(index) = controller.profile_index(&index) {
                                controller.request_sftp_at_profile_index(index, cx);
                            }
                        });
                    },
                    move |profile_id, _window, cx| {
                        forwarding_controller.update(cx, |controller, cx| {
                            if let Some(index) = controller.profile_index(&profile_id) {
                                controller.request_port_forwarding_at_profile_index(index, cx);
                            }
                        });
                    },
                    layout,
                    inset,
                    self.shell.shell_state.entrance,
                )
            }
            SidebarSection::Keychain => {
                let controller = self.controllers.keychain.clone();
                controller
                    .read(cx)
                    .render_keychain_page(controller.clone(), layout, cx)
            }
            SidebarSection::PortForwarding => {
                let controller = self.controllers.forwarding.clone();
                controller
                    .read(cx)
                    .render_forward_page(controller.clone(), layout, cx)
            }
            SidebarSection::KnownHosts => {
                let controller = self.controllers.trusted_hosts.clone();
                controller
                    .read(cx)
                    .render_trusted_page(controller.clone(), layout, cx)
            }
            SidebarSection::Settings => {
                let settings = self.controllers.settings.clone();
                let (settings_instance_generation, destination) =
                    settings.read(cx).settings_render_request();
                return pages::render_settings_page(
                    settings,
                    settings_instance_generation,
                    destination,
                    layout,
                    window,
                    cx,
                );
            }
            SidebarSection::Snippets => {
                let controller = self.controllers.snippets.clone();
                let edit_controller = controller.clone();
                controller.read(cx).render_snippets_page(
                    controller.clone(),
                    move |index, window, cx| {
                        crate::ui::features::snippets::SnippetsController::request_snippet_edit(
                            &edit_controller,
                            index,
                            window,
                            cx,
                        );
                    },
                    layout,
                    cx,
                )
            }
        };
        DockedPanel::new(content)
    }

    fn render_primary_view_panel(
        &mut self,
        view: PrimaryViewKind,
        current_surface: Option<PrimarySurfaceRenderState>,
        editor_sidebar_visibility: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (DockedPanel, PrimarySurfaceRenderState) {
        match view {
            PrimaryViewKind::Sidebar(section) => {
                let mut render_state = current_surface.unwrap_or(PrimarySurfaceRenderState {
                    has_active_session: false,
                    edge_to_edge: false,
                });
                render_state.has_active_session = false;
                render_state.edge_to_edge = false;
                (
                    {
                        let panel = self.render_sidebar_primary_panel(
                            section,
                            editor_sidebar_visibility,
                            window,
                            cx,
                        );
                        let content = div()
                            .flex()
                            .flex_col()
                            .size_full()
                            .min_h_0()
                            .when(section != SidebarSection::Settings, |panel| {
                                panel.pt(space(if section == SidebarSection::Hosts {
                                    0.0
                                } else {
                                    ShellMetrics::SEARCH_HEIGHT + ShellMetrics::SEARCH_GAP
                                }))
                            })
                            .child(panel.content)
                            .into_any_element();
                        DockedPanel {
                            content,
                            action: panel.action,
                        }
                    },
                    render_state,
                )
            }
            PrimaryViewKind::Agent(_) => {
                let agent = self.controllers.agent.clone();
                let settings =
                    SettingsController::agent_preferences_port(&self.controllers.settings);
                let page = agent.update(cx, |this, cx| {
                    this.render_workspace(agent.clone(), settings, window, cx)
                });
                (
                    DockedPanel::new(
                        div()
                            .size_full()
                            .bg(ShellColors::current().canvas)
                            .px(space(ShellMetrics::WORKSPACE_MARGIN))
                            .pb(space(ShellMetrics::WORKSPACE_MARGIN))
                            .child(page)
                            .into_any_element(),
                    ),
                    PrimarySurfaceRenderState {
                        has_active_session: false,
                        edge_to_edge: false,
                    },
                )
            }
            PrimaryViewKind::Terminal(tab_id) => (
                DockedPanel::new(
                    self.render_terminal_page_for_tab(tab_id, window, cx)
                        .unwrap_or_else(|| {
                            layout::workspace::render_workspace_surface(self, window, cx)
                        }),
                ),
                PrimarySurfaceRenderState {
                    has_active_session: true,
                    edge_to_edge: false,
                },
            ),
            #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
            PrimaryViewKind::Desktop(tab_id) => (
                DockedPanel::new(self.shell.desktops[&tab_id].desktop.element()),
                PrimarySurfaceRenderState {
                    has_active_session: false,
                    edge_to_edge: true,
                },
            ),
            PrimaryViewKind::Sftp(tab_id) => {
                let controller = self.controllers.sftp.clone();
                let render_controller = controller.clone();
                let ordered_tab_ids = self.workspace.tabs.ids().collect::<Vec<_>>();
                let fallback_section = self.shell.shell_state.sidebar_section;
                let page = controller.update(cx, |controller, cx| {
                    controller.render_sftp_page_for_tab(
                        render_controller,
                        tab_id,
                        &ordered_tab_ids,
                        Some(tab_id),
                        fallback_section,
                        window,
                        cx,
                    )
                });
                (
                    DockedPanel::new(page),
                    PrimarySurfaceRenderState {
                        has_active_session: false,
                        edge_to_edge: true,
                    },
                )
            }
        }
    }

    fn render_primary_view_shell(
        &mut self,
        view: PrimaryViewKind,
        page_editor_sidebar: Option<PageEditorSidebarRenderState>,
        current_surface: PrimarySurfaceRenderState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (primary_panel, primary_surface) = self.render_primary_view_panel(
            view,
            Some(current_surface),
            page_editor_sidebar.map(|sidebar| sidebar.visibility),
            window,
            cx,
        );
        self.render_shell_body(
            window,
            primary_panel,
            ShellBodyRenderState {
                view,
                page_editor_sidebar,
                primary_surface,
            },
            cx,
        )
    }

    fn suspend_page_editor_sidebar_transition(&mut self) {
        self.shell.shell_state.visible_page_editor_sidebar = suspended_page_editor_sidebar_kind(
            self.shell.shell_state.visible_page_editor_sidebar,
            self.shell.shell_state.page_editor_sidebar_transition,
        );
        self.shell.shell_state.page_editor_sidebar_transition = None;
    }

    fn render_terminal_page_for_tab(
        &mut self,
        tab_id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let index = self
            .workspace
            .tabs
            .iter()
            .position(|tab| tab.id == tab_id)?;

        if self.workspace.active_topbar_tab == self.workspace.tabs.id_at(index)
            && self.session_tab(tab_id, cx).is_some()
        {
            return Some(layout::workspace::render_workspace_surface(
                self, window, cx,
            ));
        }

        let parked_workspace = self.workspace.take_parked_workspace(tab_id)?;
        let live_workspace = std::mem::replace(&mut self.workspace.workspace, parked_workspace);
        let rendered = layout::workspace::render_workspace_surface(self, window, cx);
        let parked_workspace = std::mem::replace(&mut self.workspace.workspace, live_workspace);
        self.workspace.park_workspace(tab_id, parked_workspace);

        Some(rendered)
    }

    fn desired_page_editor_sidebar_kind(
        &self,
        show_host_editor_sidebar: bool,
        show_port_forward_editor_sidebar: bool,
        show_snippets_editor_sidebar: bool,
        show_keychain_editor_sidebar: bool,
        show_known_hosts_sidebar: bool,
    ) -> Option<PageEditorSidebarKind> {
        if show_host_editor_sidebar {
            Some(PageEditorSidebarKind::Hosts)
        } else if show_port_forward_editor_sidebar {
            Some(PageEditorSidebarKind::PortForwarding)
        } else if show_snippets_editor_sidebar {
            Some(PageEditorSidebarKind::Snippets)
        } else if show_keychain_editor_sidebar {
            Some(PageEditorSidebarKind::Keychain)
        } else if show_known_hosts_sidebar {
            Some(PageEditorSidebarKind::KnownHosts)
        } else {
            None
        }
    }

    fn page_editor_sidebar_render_state(
        &mut self,
        desired: Option<PageEditorSidebarKind>,
        window: &mut Window,
        reduce_motion: bool,
    ) -> Option<PageEditorSidebarRenderState> {
        let now = Instant::now();
        let state = &mut self.shell.shell_state;
        let phase = if desired.is_some() {
            PageEditorSidebarTransitionPhase::Entering
        } else {
            PageEditorSidebarTransitionPhase::Exiting
        };
        if let Some(kind) = desired.or(state.visible_page_editor_sidebar) {
            let current = state
                .page_editor_sidebar_transition
                .filter(|active| active.kind == kind);
            if !reduce_motion && (current.is_some() || desired != state.visible_page_editor_sidebar)
            {
                let duration = super::support::EDITOR_SIDEBAR_TRANSITION_DURATION;
                let mut motion = current.map_or_else(
                    || VisibilityMotion::settled(desired.is_none(), duration),
                    |active| active.motion,
                );
                let visibility =
                    motion.sample_bounded(desired.is_some(), duration, now, EDITOR_FRAME_LIMIT);
                if motion.is_animating() {
                    state.visible_page_editor_sidebar = Some(kind);
                    state.page_editor_sidebar_transition = Some(PageEditorSidebarTransition {
                        kind,
                        phase,
                        motion,
                    });
                    window.request_animation_frame();
                    return Some(PageEditorSidebarRenderState { kind, visibility });
                }
            }
        }
        state.page_editor_sidebar_transition = None;
        state.visible_page_editor_sidebar = desired;
        desired.map(|kind| PageEditorSidebarRenderState {
            kind,
            visibility: 1.0,
        })
    }

    fn render_shell_body(
        &mut self,
        window: &mut Window,
        primary_panel: DockedPanel,
        render_state: ShellBodyRenderState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ShellBodyRenderState {
            view,
            page_editor_sidebar,
            primary_surface,
        } = render_state;
        let navigation_visibility = self.shell.shell_state.entrance.reveal(0.60, 1.0);
        let editor =
            page_editor_sidebar.map(|sidebar| self.render_page_editor_sidebar(sidebar, window, cx));
        let (drawer, action) = match editor {
            Some(editor) => (Some(editor.content), editor.action),
            None => (None, primary_panel.action),
        };

        div()
            .flex_1()
            .w_full()
            .relative()
            .flex()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .when(!primary_surface.edge_to_edge, |this| this.rounded(px(16.0)))
            .overflow_hidden()
            .when(primary_surface.has_active_session, |this| {
                this.pr_2().pl_2()
            })
            .child(
                div()
                    .flex_1()
                    .flex()
                    .when(!primary_surface.edge_to_edge, |this| this.rounded(px(16.0)))
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .bg(ShellColors::current().canvas)
                    .child(
                        self.render_primary_surface_layer(primary_panel.content, primary_surface),
                    )
                    .children(drawer),
            )
            .when(
                matches!(view, PrimaryViewKind::Sidebar(_))
                    && navigation_visibility > NAVIGATION_INTERACTION_THRESHOLD,
                |this| {
                    let primary_action = (!primary_surface.has_active_session
                        && !primary_surface.edge_to_edge)
                        .then(|| action.or_else(|| self.bottom_navigation_action(view, cx)))
                        .flatten();
                    this.child(
                        self.render_bottom_navigation(
                            navigation_visibility,
                            primary_action,
                            window,
                            cx,
                        )
                        .overflow_hidden(),
                    )
                },
            )
            .into_any_element()
    }

    fn render_bottom_navigation(
        &self,
        visibility: f32,
        primary_action: Option<DockAction>,
        window: &Window,
        cx: &App,
    ) -> gpui_kit::Div {
        let visibility = visibility.clamp(0.0, 1.0);
        let hidden_offset = (1.0 - visibility)
            * if self.shell.shell_state.entrance.active() {
                24.0
            } else {
                NAVIGATION_HIDDEN_OFFSET
            };

        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(-hidden_offset))
            .h(space(ShellMetrics::NAV_BAR_HEIGHT))
            .opacity(visibility)
            .child(layout::sidebar::render_sidebar(
                self,
                self.controllers.settings.clone(),
                primary_action,
                window,
                cx,
            ))
    }

    pub(in crate::ui::shell) fn page_editor_sidebar_for_view(
        &self,
        view: PrimaryViewKind,
        cx: &App,
    ) -> Option<PageEditorSidebarKind> {
        let PrimaryViewKind::Sidebar(section) = view else {
            return None;
        };
        let active_hosts_tab = self
            .workspace
            .active_topbar_tab
            .and_then(|tab_id| self.workspace.tabs.get(tab_id))
            .is_some_and(|tab| tab.is_hosts());
        if active_hosts_tab {
            let kind = restored_page_editor_sidebar(
                &self.workspace.tabs,
                self.workspace.active_topbar_tab,
            )
            .filter(|kind| page_editor_sidebar_matches_view(*kind, view))?;
            let is_open = match kind {
                PageEditorSidebarKind::Hosts => {
                    self.controllers
                        .hosts
                        .read(cx)
                        .editor_state()
                        .host_editor_open
                }
                PageEditorSidebarKind::PortForwarding => {
                    self.controllers.forwarding.read(cx).editor_open()
                }
                PageEditorSidebarKind::Snippets => self.controllers.snippets.read(cx).editor_open(),
                PageEditorSidebarKind::Keychain => self.controllers.keychain.read(cx).editor_open(),
                PageEditorSidebarKind::KnownHosts => self
                    .controllers
                    .trusted_hosts
                    .read(cx)
                    .selected_known_host()
                    .is_some(),
            };
            return is_open.then_some(kind);
        }
        match section {
            SidebarSection::Hosts
                if self
                    .controllers
                    .hosts
                    .read(cx)
                    .editor_state()
                    .host_editor_open =>
            {
                Some(PageEditorSidebarKind::Hosts)
            }
            SidebarSection::PortForwarding
                if self.controllers.forwarding.read(cx).editor_open() =>
            {
                Some(PageEditorSidebarKind::PortForwarding)
            }
            SidebarSection::Snippets if self.controllers.snippets.read(cx).editor_open() => {
                Some(PageEditorSidebarKind::Snippets)
            }
            SidebarSection::Keychain if self.controllers.keychain.read(cx).editor_open() => {
                Some(PageEditorSidebarKind::Keychain)
            }
            SidebarSection::KnownHosts
                if self
                    .controllers
                    .trusted_hosts
                    .read(cx)
                    .selected_known_host()
                    .is_some() =>
            {
                Some(PageEditorSidebarKind::KnownHosts)
            }
            _ => None,
        }
    }

    fn render_primary_transition_surface(
        &mut self,
        view: PrimaryViewKind,
        sidebar: Option<PageEditorSidebarKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DockedPanel {
        let (panel, state) =
            self.render_primary_view_panel(view, None, sidebar.map(|_| 1.0), window, cx);

        // The retained editor travels with its page at full width. Its independent
        // open animation must not restart after the page transition finishes.
        let drawer = sidebar.map(|kind| {
            self.render_page_editor_sidebar(
                PageEditorSidebarRenderState {
                    kind,
                    visibility: 1.0,
                },
                window,
                cx,
            )
        });
        let (drawer, action) = match drawer {
            Some(editor) => (Some(editor.content), editor.action),
            None => (None, panel.action),
        };
        let content = div()
            .size_full()
            .flex()
            .items_stretch()
            .child(self.render_primary_surface_layer(panel.content, state))
            .children(drawer)
            .into_any_element();
        DockedPanel { content, action }
    }

    // Keep the previous workspace still while the new view starts underneath.
    fn render_connection_open(
        &mut self,
        transition: PrimaryViewTransitionRenderState,
        search_bar: Option<gpui_kit::Div>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let framed = !matches!(transition.to, PrimaryViewKind::Terminal(_));
        let surface = PrimarySurfaceRenderState {
            has_active_session: !framed,
            edge_to_edge: framed,
        };
        let incoming = self.render_primary_view_shell(transition.to, None, surface, window, cx);
        let editor = self
            .shell
            .shell_state
            .visible_page_editor_sidebar
            .filter(|kind| page_editor_sidebar_matches_view(*kind, transition.from))
            .map(|kind| PageEditorSidebarRenderState {
                kind,
                visibility: 1.0,
            });
        let outgoing = self.render_primary_view_shell(transition.from, editor, surface, window, cx);
        transition.connection_layers(incoming, outgoing, search_bar)
    }

    fn render_primary_view_transition(
        &mut self,
        transition: PrimaryViewTransitionRenderState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let progress = transition.visibility;
        let from_uses_sidebar = matches!(transition.from, PrimaryViewKind::Sidebar(_));
        let to_uses_sidebar = matches!(transition.to, PrimaryViewKind::Sidebar(_));
        let full_surface_to_full_surface = !from_uses_sidebar && !to_uses_sidebar;
        let sidebar_visibility = match (from_uses_sidebar, to_uses_sidebar) {
            (true, true) => 1.0,
            (true, false) => 1.0 - progress,
            (false, true) => progress,
            (false, false) => 0.0,
        };
        let from_gutter = if matches!(transition.from, PrimaryViewKind::Terminal(_)) {
            PRIMARY_VIEW_GUTTER
        } else {
            0.0
        };
        let to_gutter = if matches!(transition.to, PrimaryViewKind::Terminal(_)) {
            PRIMARY_VIEW_GUTTER
        } else {
            0.0
        };
        let full_surface_gutter = from_gutter + (to_gutter - from_gutter) * progress;
        let has_sftp_surface = matches!(transition.to, PrimaryViewKind::Sftp(_));
        let incoming_sidebar = self.page_editor_sidebar_for_view(transition.to, cx);
        let outgoing_sidebar = self
            .shell
            .shell_state
            .visible_page_editor_sidebar
            .filter(|kind| page_editor_sidebar_matches_view(*kind, transition.from))
            .or_else(|| self.page_editor_sidebar_for_view(transition.from, cx));
        let incoming_surface =
            self.render_primary_transition_surface(transition.to, incoming_sidebar, window, cx);
        let outgoing_surface =
            self.render_primary_transition_surface(transition.from, outgoing_sidebar, window, cx);
        let management = from_uses_sidebar && to_uses_sidebar;
        let incoming_opacity = if management {
            1.0
        } else if full_surface_to_full_surface {
            0.7 + progress * 0.3
        } else {
            0.82 + progress * 0.18
        };
        let outgoing_opacity = 1.0 - progress;
        let axis_direction = if full_surface_to_full_surface {
            self.primary_view_transition_axis_direction(transition.from, transition.to)
        } else {
            0.0
        };
        let incoming_x_shift = axis_direction * (1.0 - progress) * 22.0;
        let outgoing_x_shift = axis_direction * progress * -22.0;
        let direction = match (transition.from, transition.to) {
            (PrimaryViewKind::Sidebar(from), PrimaryViewKind::Sidebar(to)) => {
                let index = |section| {
                    SidebarSection::all()
                        .into_iter()
                        .position(|entry| entry == section)
                        .unwrap_or(usize::MAX)
                };
                if index(from) > index(to) { -1.0 } else { 1.0 }
            }
            _ => 1.0,
        };
        let incoming_y_shift = if full_surface_to_full_surface {
            0.0
        } else {
            (1.0 - progress) * 8.0 * direction
        };
        let outgoing_y_shift = if full_surface_to_full_surface {
            0.0
        } else {
            progress * -8.0 * direction
        };

        div()
            .flex_1()
            .w_full()
            .relative()
            .flex()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .when(!has_sftp_surface, |this| this.rounded(px(16.0)))
            .overflow_hidden()
            .pl(px(full_surface_gutter))
            .pr(px(full_surface_gutter))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .when(!has_sftp_surface, |this| this.rounded(px(16.0)))
                    .overflow_hidden()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .bg(ShellColors::current().canvas)
                    .child(
                        div()
                            .size_full()
                            .relative()
                            .child(
                                div()
                                    .absolute()
                                    .top(px(incoming_y_shift))
                                    .right(px(-incoming_x_shift))
                                    .bottom(px(-incoming_y_shift))
                                    .left(px(incoming_x_shift))
                                    .opacity(incoming_opacity)
                                    .child(incoming_surface.content),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top(px(outgoing_y_shift))
                                    .right(px(-outgoing_x_shift))
                                    .bottom(px(-outgoing_y_shift))
                                    .left(px(outgoing_x_shift))
                                    .opacity(outgoing_opacity)
                                    .bg(ShellColors::current().canvas)
                                    .child(outgoing_surface.content),
                            ),
                    ),
            )
            .when(
                sidebar_visibility > NAVIGATION_INTERACTION_THRESHOLD,
                |this| {
                    // Keep the docked command of the sidebar-side endpoint for
                    // the whole transition so the dock width does not jump.
                    let dock_view = if to_uses_sidebar {
                        transition.to
                    } else {
                        transition.from
                    };
                    let action = if to_uses_sidebar {
                        incoming_surface.action
                    } else {
                        outgoing_surface.action
                    };
                    let primary_action =
                        action.or_else(|| self.bottom_navigation_action(dock_view, cx));
                    this.child(self.render_bottom_navigation(
                        sidebar_visibility,
                        primary_action,
                        window,
                        cx,
                    ))
                },
            )
            .into_any_element()
    }

    fn render_page_editor_sidebar_content(
        &self,
        kind: PageEditorSidebarKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DockedPanel {
        match kind {
            PageEditorSidebarKind::Hosts => {
                let controller = self.controllers.hosts.clone();
                let session = self.controllers.session.clone();
                let connection_test = hosts::HostConnectionTest::new(
                    session.read(cx).connection_test_in_progress(),
                    move |cx| {
                        session.update(cx, |controller, cx| {
                            controller.cancel_profile_connection_test(cx);
                        });
                    },
                );
                let test_controller = controller.clone();
                let save_controller = controller.clone();
                let save_settings = self.controllers.settings.clone();
                let visibility_controller = controller.clone();
                controller.read(cx).render_hosts_editor_sidebar(
                    controller.clone(),
                    connection_test,
                    move |_, cx| {
                        test_controller.update(cx, |controller, cx| {
                            controller.request_profile_connection_test(cx);
                        });
                    },
                    move |window, cx| {
                        let requires_unlock =
                            save_settings.read(cx).sync_requires_local_vault_unlock();
                        save_controller.update(cx, |controller, cx| {
                            controller.request_profile_save(requires_unlock, window, cx);
                        });
                    },
                    move |window, cx| {
                        visibility_controller.update(cx, |controller, cx| {
                            controller.toggle_host_password_visibility(window, cx);
                        });
                    },
                    window,
                    cx,
                )
            }
            PageEditorSidebarKind::PortForwarding => {
                let controller = self.controllers.forwarding.clone();
                let settings_controller = self.controllers.settings.clone();
                let save_controller = controller.clone();
                controller.read(cx).render_port_forward_editor_sidebar(
                    controller.clone(),
                    move |window, cx| {
                        let unlock_required = settings_controller
                            .read(cx)
                            .sync_requires_local_vault_unlock();
                        save_controller.update(cx, |controller, cx| {
                            controller.save_port_forward_rule(unlock_required, window, cx);
                        });
                    },
                    window,
                    cx,
                )
            }
            PageEditorSidebarKind::Snippets => {
                let controller = self.controllers.snippets.clone();
                let save_controller = controller.clone();
                controller.read(cx).render_snippets_editor_sidebar(
                    controller.clone(),
                    move |window, cx| {
                        save_controller.update(cx, |controller, cx| {
                            controller.request_save_snippet(window, cx);
                        });
                    },
                    window,
                    cx,
                )
            }
            PageEditorSidebarKind::Keychain => self
                .controllers
                .keychain
                .read(cx)
                .render_keychain_editor_sidebar(self.controllers.keychain.clone(), window, cx),
            PageEditorSidebarKind::KnownHosts => {
                let controller = self.controllers.trusted_hosts.clone();
                controller.read(cx).render_trusted_known_host_sidebar(
                    controller.clone(),
                    window,
                    cx,
                )
            }
        }
    }

    fn render_page_editor_sidebar(
        &self,
        sidebar: PageEditorSidebarRenderState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DockedPanel {
        let exiting = self
            .shell
            .shell_state
            .page_editor_sidebar_transition
            .is_some_and(|transition| {
                transition.kind == sidebar.kind
                    && transition.phase == PageEditorSidebarTransitionPhase::Exiting
            });
        let visible_width = EDITOR_DRAWER_WIDTH * sidebar.visibility;
        let panel = self.render_page_editor_sidebar_content(sidebar.kind, window, cx);

        let content = div()
            .relative()
            .h_full()
            .w(px(visible_width))
            .min_w(px(0.0))
            .flex_shrink_0()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top(px(0.0))
                    // Pin the fixed-width editor to the moving edge. Its left
                    // side enters first, with no second easing or layout pass.
                    .left_0()
                    .w(px(EDITOR_DRAWER_WIDTH))
                    .bottom_0()
                    .opacity(sidebar.visibility)
                    .child(panel.content),
            )
            // The old controls can still be visible after their draft was
            // cleared. Suppress clicks and keystrokes until they unmount.
            .when(exiting, |drawer| {
                drawer
                    .capture_key_down(|_, _, cx| cx.stop_propagation())
                    .child(div().absolute().inset_0().occlude())
            })
            .into_any_element();
        DockedPanel {
            content,
            action: if exiting { None } else { panel.action },
        }
    }

    fn render_primary_surface_layer(
        &self,
        panel: AnyElement,
        render_state: PrimarySurfaceRenderState,
    ) -> AnyElement {
        let PrimarySurfaceRenderState {
            has_active_session,
            edge_to_edge,
        } = render_state;

        let roles = miaominal_settings::current_theme().material.roles;

        // Page commands are docked in the bottom navigation bar, which is
        // rendered once per frame, so transitions never duplicate their IDs.
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(!edge_to_edge, |this| this.rounded(px(16.0)))
            .relative()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .when(has_active_session, |this| {
                this.bg(ShellColors::current().canvas)
            })
            .when(!has_active_session, |this| this.bg(rgb(roles.background)))
            .child(panel)
            .into_any_element()
    }

    /// The page command docked at the trailing end of the bottom navigation bar.
    fn bottom_navigation_action(&self, view: PrimaryViewKind, cx: &App) -> Option<DockAction> {
        let PrimaryViewKind::Sidebar(section) = view else {
            return None;
        };
        let key = match section {
            SidebarSection::Hosts => "hosts",
            SidebarSection::PortForwarding => "forwarding",
            SidebarSection::Keychain => "keychain",
            SidebarSection::Snippets => "snippets",
            SidebarSection::KnownHosts => "known-hosts",
            SidebarSection::Settings => "settings",
        };
        let element = match section {
            SidebarSection::Hosts => Some(self.render_new_host_action(cx)),
            SidebarSection::PortForwarding => Some(
                self.controllers
                    .forwarding
                    .read(cx)
                    .render_forward_dock_action(self.controllers.forwarding.clone(), cx),
            ),
            SidebarSection::Keychain => Some(
                self.controllers
                    .keychain
                    .read(cx)
                    .render_keychain_dock_action(self.controllers.keychain.clone(), cx),
            ),
            SidebarSection::Snippets => {
                let controller = self.controllers.snippets.clone();
                let open_controller = controller.clone();
                Some(
                    controller
                        .read(cx)
                        .render_snippets_dock_action(cx, move |window, cx| {
                            open_controller.update(cx, |controller, cx| {
                                controller.open_snippets_editor(window, cx);
                            });
                        }),
                )
            }
            SidebarSection::KnownHosts => {
                let controller = self.controllers.trusted_hosts.clone();
                Some(
                    controller
                        .read(cx)
                        .render_known_hosts_dock_action(controller.clone(), cx),
                )
            }
            SidebarSection::Settings => None,
        }?;
        Some(DockAction { key, element })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Use the test platform's clipboard and a private application directory.
    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn copy_and_edit_user_question(cx: &mut gpui_kit::TestAppContext) {
        use crate::ui::windowing::open_test_window;
        use gpui_kit::test::TestWindowExt as _;
        const CHILD: &str = "MIAOMINAL_TEST_AGENT_QUESTION";
        if std::env::var_os(CHILD).is_none() {
            let home = tempfile::tempdir().unwrap();
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("shell::render::tests::copy_and_edit_user_question")
                .arg("--nocapture")
                .env(CHILD, "1")
                .env("HOME", home.path())
                .env("USERPROFILE", home.path())
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }
        cx.executor().allow_parking();
        let dir = tempfile::tempdir().unwrap();
        miaominal_paths::initialize_embedded_runtime(
            dir.path().join("data"),
            dir.path().join("cache"),
        )
        .unwrap();
        keyring_core::set_default_store(keyring_core::mock::Store::new().unwrap());
        std::fs::write(
            miaominal_paths::config_file("settings.toml").unwrap(),
            "completed_onboarding_version = 1\nlocal_vault_enabled = false\n",
        )
        .unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        cx.update(gpui_kit::init);
        let (handle, app) = open_test_window(Default::default(), cx, |window, cx| {
            cx.set_reduce_motion(true);
            cx.new(|cx| AppView::new(runtime.handle().clone(), window, cx))
        });
        cx.update_window(handle, |_, window, cx| {
            window.activate_window();
            app.update(cx, |app, cx| app.preview_agent("agent-chat", 400., cx));
            window.render_frame(cx);
            window.hover("session-agent-message-menu-0-plain", cx);
            window.render_frame(cx);
            window.click(("workspace.menu.copy", 0usize), cx);
            assert_eq!(
                cx.read_from_clipboard()
                    .and_then(|entry| entry.text())
                    .as_deref(),
                Some("部署后一直报 502，帮我看看原因。")
            );
            let agent = app.read(cx).controllers.agent.clone();
            let prompt = agent.read(cx).prompt_input();
            assert!(prompt.read(cx).value().is_empty());
            window.click(("agent.flow.edit", 0usize), cx);
            window.render_frame(cx);
            assert!(agent.read(cx).session_is_foreground("0"));
            assert_eq!(
                prompt.read(cx).value().as_ref(),
                "部署后一直报 502，帮我看看原因。"
            );
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("agent-cancel-edit").is_none());
            assert!(prompt.read(cx).value().is_empty());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn connection_mask_matches_terminal_bounds_for_every_destination(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::test::TestWindowExt as _;
        struct Probe {
            destination: PrimaryViewKind,
            rem: f32,
        }
        impl Render for Probe {
            fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(px(self.rem));
                let transition = PrimaryViewTransitionRenderState {
                    from: PrimaryViewKind::Sidebar(SidebarSection::Hosts),
                    to: self.destination,
                    visibility: 0.5,
                    animating: true,
                };
                let terminal = div()
                    .size_full()
                    .px_2()
                    .child(div().id("terminal-pane").test_support().size_full());
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(transition.connection_layers(
                        terminal.into_any_element(),
                        div().into_any_element(),
                        None,
                    ))
            }
        }

        cx.update(gpui_kit::init);
        let id = TabId::new(1);
        let terminal = PrimaryViewKind::Terminal(id);
        let (probe, cx) = cx.add_window_view(|_, _| Probe {
            destination: terminal,
            rem: 14.,
        });
        for rem in [14., 18.] {
            let mut reference = None;
            for destination in [
                terminal,
                PrimaryViewKind::Sftp(id),
                #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
                PrimaryViewKind::Desktop(id),
            ] {
                cx.update(|window, cx| {
                    probe.update(cx, |probe, cx| {
                        probe.destination = destination;
                        probe.rem = rem;
                        cx.notify();
                    });
                    window.render_frame(cx);
                    let bounds = window.find("connection-entry-mask").bounds();
                    assert!(bounds.size.width > px(0.) && bounds.size.height > px(0.));
                    let pane =
                        reference.get_or_insert_with(|| window.find("terminal-pane").bounds());
                    assert_eq!(bounds, *pane);
                });
            }
        }
    }

    #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
    #[test]
    fn desktop_tab_switch_only_mounts_the_selected_view() {
        use PrimaryViewKind::{Desktop, Sftp, Terminal};
        let desktop = Desktop(TabId::new(1));
        let second = TabId::new(2);
        let transition = |from, to| PrimaryViewTransitionRenderState {
            from,
            to,
            visibility: 0.5,
            animating: true,
        };
        for other in [Terminal(second), Sftp(second), Desktop(second)] {
            assert!(transition(desktop, other).incoming_only());
            assert!(transition(other, desktop).incoming_only());
        }
        assert!(!transition(Terminal(TabId::new(1)), Sftp(second)).incoming_only());
    }

    fn sidebar_transition(
        kind: PageEditorSidebarKind,
        phase: PageEditorSidebarTransitionPhase,
    ) -> PageEditorSidebarTransition {
        PageEditorSidebarTransition {
            kind,
            phase,
            motion: VisibilityMotion::default(),
        }
    }

    #[test]
    fn suspending_sidebar_transition_preserves_logical_editor_visibility() {
        assert_eq!(
            suspended_page_editor_sidebar_kind(Some(PageEditorSidebarKind::Hosts), None),
            Some(PageEditorSidebarKind::Hosts)
        );
        assert_eq!(
            suspended_page_editor_sidebar_kind(
                None,
                Some(sidebar_transition(
                    PageEditorSidebarKind::Hosts,
                    PageEditorSidebarTransitionPhase::Entering,
                )),
            ),
            Some(PageEditorSidebarKind::Hosts)
        );
        assert_eq!(
            suspended_page_editor_sidebar_kind(
                Some(PageEditorSidebarKind::Hosts),
                Some(sidebar_transition(
                    PageEditorSidebarKind::Hosts,
                    PageEditorSidebarTransitionPhase::Exiting,
                )),
            ),
            None
        );
    }
}

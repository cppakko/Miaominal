use super::super::*;
use crate::ui::components::animation::CONTAINER_TRANSITION_DURATION;
use crate::ui::components::button::ButtonCustomVariant;
use crate::ui::components::shell_tokens::{ShellColors, ShellMetrics, space};
use crate::ui::components::{dock::DockAction, editor_drawer};
use gpui_kit::base::motion::TransitionState;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{Pixels, RenderOnce, SpringConfig, SpringState, TestSupportExt as _, ease_in_out};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

/// A spatial spring with a damping ratio of about 0.9: it settles in roughly
/// 300 ms with a barely visible overshoot and keeps its velocity when a new
/// page interrupts it.
const DOCK_ACTION_SPRING: SpringConfig = SpringConfig::new(800.0, 51.0, 1.0);
/// Settling tolerance in logical pixels.
const DOCK_ACTION_SPRING_EPSILON: f32 = 0.5;
#[derive(Clone, Copy)]
struct NavigationLayout {
    item_width: f32,
    gap: f32,
}

impl NavigationLayout {
    fn for_window(window: &Window) -> Self {
        let width = f32::from(window.viewport_size().width) * 14.0 / f32::from(window.rem_size());
        if width < 620.0 {
            Self {
                item_width: ShellMetrics::NAV_INDICATOR_HEIGHT,
                gap: 2.0,
            }
        } else {
            Self {
                item_width: ShellMetrics::NAV_INDICATOR_WIDTH,
                gap: 6.0,
            }
        }
    }
}

const DOCK_ACTION_ENTER_OFFSET: f32 = 8.0;
/// Longest step, in seconds, the dock spring takes between two renders.
const DOCK_ACTION_MAX_FRAME_DELTA: f32 = 1.0 / 30.0;

/// Motion state of the dock's page-command slot.
///
/// It lives on the view rather than in GPUI element state because the dock is
/// rendered under different parents while a page transition runs and after it
/// settles; element state would restart the motion at each switch.
#[derive(Default)]
pub(in crate::ui::shell) struct DockActionMotion {
    /// Natural width of the current command, measured after layout.
    measured: Option<Pixels>,
    selection: TransitionState<f32>,
    width: Option<SpringState>,
    updated_at: Option<Instant>,
    /// Key of the shown command and when it appeared (enter fade/slide).
    key: Option<&'static str>,
    entered_at: Option<Instant>,
}

impl DockActionMotion {
    /// Advances the motion to `now` and returns the slot width (None while the
    /// first command is unmeasured) and the command's enter progress.
    fn advance(
        &mut self,
        key: Option<&'static str>,
        now: Instant,
        reduce_motion: bool,
    ) -> (Option<f32>, f32) {
        if key != self.key {
            self.key = key;
            // The first command of the session appears in place.
            self.entered_at = (self.width.is_some() && key.is_some()).then_some(now);
        }
        let target = if key.is_some() {
            self.measured.map(f32::from)
        } else {
            Some(0.0)
        };
        // Renders also stop while the dock rests, so the time since the last
        // render is not a frame delta. Cap it so a new target starts moving
        // from rest instead of jumping straight to its end.
        let elapsed = self.updated_at.map_or(0.0, |at| {
            now.saturating_duration_since(at)
                .as_secs_f32()
                .min(DOCK_ACTION_MAX_FRAME_DELTA)
        });
        self.updated_at = Some(now);
        self.width = match (self.width, target) {
            (_, None) => None,
            (None, Some(target)) => Some(SpringState {
                position: target,
                velocity: 0.0,
            }),
            (Some(state), Some(target)) => {
                // Centering the dock moves every hitbox by half the slot's
                // width change. Keep a fast click on the same destination
                // through pointer move, press and release even on slow frames.
                let mut next = DOCK_ACTION_SPRING.step(state, target, elapsed);
                let step = ShellMetrics::NAV_INDICATOR_HEIGHT * 0.4;
                next.position = next
                    .position
                    .clamp(state.position - step, state.position + step);
                if reduce_motion
                    || DOCK_ACTION_SPRING.is_settled(next, target, DOCK_ACTION_SPRING_EPSILON)
                {
                    Some(SpringState {
                        position: target,
                        velocity: 0.0,
                    })
                } else {
                    Some(next)
                }
            }
        };
        let enter = match self.entered_at {
            Some(at) if !reduce_motion => ease_in_out(
                (now.saturating_duration_since(at).as_secs_f32()
                    / CONTAINER_TRANSITION_DURATION.as_secs_f32())
                .clamp(0.0, 1.0),
            ),
            _ => 1.0,
        };
        if enter >= 1.0 {
            self.entered_at = None;
        }
        (self.width.map(|state| state.position.max(0.0)), enter)
    }

    fn is_animating(&self) -> bool {
        let width_moving = match (self.width, self.key.map(|_| self.measured)) {
            (Some(state), Some(Some(target))) => state.position != f32::from(target),
            (Some(state), None) => state.position != 0.0,
            _ => false,
        };
        width_moving || self.entered_at.is_some()
    }
}

fn sidebar_item(
    section: SidebarSection,
    is_selected: bool,
    layout: NavigationLayout,
    cx: &App,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let colors = ShellColors::current();
    let foreground = if is_selected {
        colors.on_selected
    } else {
        colors.on_navigation_bar
    };
    let item_id = match section {
        SidebarSection::Hosts => "sidebar-hosts",
        SidebarSection::Keychain => "sidebar-keychain",
        SidebarSection::PortForwarding => "sidebar-forwarding",
        SidebarSection::Snippets => "sidebar-snippets",
        SidebarSection::KnownHosts => "sidebar-known-hosts",
        SidebarSection::Settings => "sidebar-settings",
    };
    Button::new(item_id)
        .ghost()
        .aria_selected(is_selected)
        .accessibility_label(section.title())
        .tooltip(section.title())
        .w(space(layout.item_width))
        .h(space(ShellMetrics::NAV_INDICATOR_HEIGHT))
        .rounded_full()
        .custom(
            ButtonCustomVariant::new(cx)
                .color(foreground.opacity(0.0))
                .foreground(foreground)
                .hover(foreground.opacity(0.08))
                .active(foreground.opacity(0.12)),
        )
        .child(section.icon())
        .on_click(move |_, window, cx| on_click(window, cx))
}

#[derive(gpui_kit::IntoElement)]
struct NavigationIndicator {
    motion: TransitionState<f32>,
    selected: usize,
    layout: NavigationLayout,
}

impl RenderOnce for NavigationIndicator {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = crate::ui::components::animation::indicator_motion(cx);
        let position = self
            .motion
            .sample(self.selected as f32, policy, window, cx)
            .value;
        let layout = self.layout;
        let scale = window.scale_factor();
        let snap = |units| {
            (f32::from(space(units).to_pixels(window.rem_size())) * scale - 0.5).ceil() / scale
        };
        div()
            .absolute()
            .left(px(position * (snap(layout.item_width) + snap(layout.gap))))
            .w(space(layout.item_width))
            .h(space(ShellMetrics::NAV_INDICATOR_HEIGHT))
            .rounded_full()
            .bg(ShellColors::current().selected)
    }
}

// Changing destinations clears the active editor. Use the same draft guard as Cancel.
fn guarded_navigation<T: editor_drawer::Draft>(
    owner: &Entity<T>,
    source: Entity<SettingsController>,
    section: SidebarSection,
    window: &mut Window,
    cx: &mut App,
) {
    editor_drawer::guard(owner, window, cx, move |editor, _, cx| {
        editor.discard(cx);
        source.update(cx, |_, cx| {
            cx.emit(AppCommand::SidebarSectionRequested(section))
        });
    });
}

fn navigation_handler(
    app: &AppView,
    source: Entity<SettingsController>,
    cx: &App,
) -> impl Fn(SidebarSection, &mut Window, &mut App) + 'static {
    let selected = app.shell.shell_state.sidebar_section;
    let editor = app.page_editor_sidebar_for_view(PrimaryViewKind::Sidebar(selected), cx);
    let hosts = app.controllers.hosts.clone();
    let forwarding = app.controllers.forwarding.clone();
    let snippets = app.controllers.snippets.clone();
    let keychain = app.controllers.keychain.clone();
    move |section, window, cx| {
        if selected == section {
            return;
        }
        match editor {
            Some(PageEditorSidebarKind::Hosts) => {
                guarded_navigation(&hosts, source.clone(), section, window, cx)
            }
            Some(PageEditorSidebarKind::PortForwarding) => {
                guarded_navigation(&forwarding, source.clone(), section, window, cx)
            }
            Some(PageEditorSidebarKind::Snippets) => {
                guarded_navigation(&snippets, source.clone(), section, window, cx)
            }
            Some(PageEditorSidebarKind::Keychain) => {
                guarded_navigation(&keychain, source.clone(), section, window, cx)
            }
            _ if selected == SidebarSection::Settings => source.update(cx, |owner, cx| {
                owner.request_ai_leave(window, cx, move |_, _, cx| {
                    cx.emit(AppCommand::SidebarSectionRequested(section))
                });
            }),
            _ => source.update(cx, |_, cx| {
                cx.emit(AppCommand::SidebarSectionRequested(section))
            }),
        }
    }
}

/// Bottom navigation dock. When the current page has a primary command (for
/// example "New host"), it is docked at the trailing end of the same pill so
/// navigation and the page's main action form one control surface.
pub(in crate::ui::shell) fn render_sidebar(
    app: &AppView,
    command_source: Entity<SettingsController>,
    primary_action: Option<DockAction>,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let navigate = Rc::new(navigation_handler(app, command_source, cx));
    let layout = NavigationLayout::for_window(window);
    let colors = ShellColors::current();
    let sections = SidebarSection::all()
        .into_iter()
        .chain([SidebarSection::Settings]);
    let selected = app.shell.shell_state.sidebar_section;
    let motion = app.shell.dock_action_motion.borrow().selection.clone();
    let selected_index = sections
        .clone()
        .position(|section| section == selected)
        .unwrap_or_default();
    div()
        .w_full()
        .h(space(ShellMetrics::NAV_BAR_HEIGHT))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .px(space(8.0))
        .child(
            h_flex()
                .id("bottom-navigation-dock")
                .test_support()
                .occlude()
                .max_w_full()
                .min_w_0()
                .h(space(ShellMetrics::NAV_PILL_HEIGHT))
                .items_center()
                .rounded(space(999.0))
                .bg(colors.navigation_bar)
                .p(space(5.0))
                .child(
                    h_flex()
                        .min_w_0()
                        .h_full()
                        .items_center()
                        .overflow_x_scrollbar()
                        .child(
                            h_flex()
                                .relative()
                                .h_full()
                                .flex_none()
                                .items_center()
                                .gap(space(layout.gap))
                                .child(NavigationIndicator {
                                    motion,
                                    selected: selected_index,
                                    layout,
                                })
                                .children(sections.map(move |section| {
                                    let navigate = navigate.clone();
                                    div()
                                        .w(space(layout.item_width))
                                        .h_full()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .child(sidebar_item(
                                            section,
                                            selected == section,
                                            layout,
                                            cx,
                                            move |window, cx| navigate(section, window, cx),
                                        ))
                                })),
                        ),
                )
                .child(render_dock_action_slot(
                    primary_action,
                    app.shell.dock_action_motion.clone(),
                    cx,
                )),
        )
}

/// The trailing page-command slot of the bottom navigation dock.
///
/// Its width springs toward the measured natural width of the current command,
/// so the dock grows, shrinks, or collapses smoothly when the page changes,
/// while the incoming command fades and slides in. Reduced motion snaps to the
/// end state.
fn render_dock_action_slot(
    action: Option<DockAction>,
    motion: Rc<RefCell<DockActionMotion>>,
    cx: &App,
) -> AnyElement {
    let colors = ShellColors::current();
    let (width, enter) = motion.borrow_mut().advance(
        action.as_ref().map(|action| action.key),
        Instant::now(),
        cx.reduce_motion(),
    );
    let content = action.map(|DockAction { element, .. }| {
        h_flex()
            .flex_none()
            .h_full()
            .items_center()
            // The dock gap, the divider, and the trailing inset belong to the
            // slot so that an empty slot collapses to exactly zero width.
            .pl(space(8.0))
            .pr(space(4.0))
            .gap(space(8.0))
            .child(
                // Separates destinations from the page command without
                // breaking the dock into two surfaces.
                div()
                    .flex_shrink_0()
                    .w(px(1.0))
                    .h(space(24.0))
                    .bg(colors.on_navigation_bar.opacity(0.24)),
            )
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .opacity(enter)
                    .left(px((1.0 - enter) * DOCK_ACTION_ENTER_OFFSET))
                    .child(element),
            )
    });
    let has_content = content.is_some();

    h_flex()
        .flex_shrink_0()
        .h_full()
        .items_center()
        .overflow_hidden()
        // Until the first command is measured it keeps its natural width.
        .when_some(width, |slot, width| slot.w(px(width)))
        .children(content)
        .on_children_prepainted(move |bounds, window, _| {
            let mut motion = motion.borrow_mut();
            if has_content
                && let Some(measured) = bounds.first().map(|bounds| bounds.size.width)
                && motion.measured != Some(measured)
            {
                motion.measured = Some(measured);
                window.refresh();
            }
            if motion.is_animating() {
                window.request_animation_frame();
            }
        })
        .into_any_element()
}

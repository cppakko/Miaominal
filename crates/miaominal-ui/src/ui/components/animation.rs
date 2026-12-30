#![allow(dead_code)]

use crate::ui::components::tokens::color_with_alpha;
use crate::ui::components::{BasicDialogHeaderAlignment, BasicDialogIcon, basic_dialog_panel};
use crate::ui::contracts::navigation::SidebarSection;
use gpui_kit::base::motion::Transition;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{Animation, AnimationExt as _, ease_in_out, linear};
use gpui_kit::{AnyElement, App, MouseButton, SharedString, Window, div, prelude::*, px};
use std::time::{Duration, Instant};

/// One clock drives the shared panorama, tab strip, host cards and dock.
#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct WorkspaceEntrance(f32);

impl WorkspaceEntrance {
    pub const COMPLETE: Self = Self(1.0);
    const DURATION: Duration = Duration::from_millis(820);

    pub fn sample(start: Instant, now: Instant, reduced: bool) -> Self {
        let elapsed = now.saturating_duration_since(start);
        if reduced || elapsed >= Self::DURATION {
            return Self::COMPLETE;
        }
        Self(elapsed.as_secs_f32() / Self::DURATION.as_secs_f32())
    }

    pub fn active(self) -> bool {
        self.0 < 1.0
    }

    pub fn reveal(self, start: f32, end: f32) -> f32 {
        let t = ((self.0 - start) / (end - start)).clamp(0.0, 1.0);
        1.0 - (1.0 - t).powi(3)
    }

    pub fn glide(self) -> f32 {
        let t = ((self.0 - 0.02) / 0.58).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

pub(in crate::ui) const SHORT_FEEDBACK_DURATION: Duration = Duration::from_millis(120);
pub(in crate::ui) const CONTAINER_TRANSITION_DURATION: Duration = Duration::from_millis(180);
pub(in crate::ui) const OVERLAY_ENTER_DURATION: Duration = Duration::from_millis(220);
pub(in crate::ui) const EDITOR_SIDEBAR_TRANSITION_DURATION: Duration = Duration::from_millis(260);
pub(in crate::ui) const LIST_ENTER_DURATION: Duration = Duration::from_millis(160);

const PAGE_CONTAINER_SCENE: &str = "page-container";
const OVERLAY_SCENE: &str = "overlay";
const BOTTOM_POPUP_SCENE: &str = "bottom-popup";
const EMPTY_STATE_SCENE: &str = "empty-state";
const STATUS_INDICATOR_SCENE: &str = "status-indicator";
const PAGE_CONTAINER_ENTER_OFFSET: f32 = 10.0;
const BOTTOM_POPUP_ENTER_OFFSET: f32 = 32.0;
const DIALOG_ENTER_OFFSET: f32 = 6.0;

/// The controller can discard its selection immediately when an editor closes.
/// Retain only the display mode or item identifiers until the last frame of
/// the mounted drawer. A new open always replaces an interrupted exit.
pub(in crate::ui) fn drawer_presentation<T: Clone + 'static>(
    id: &'static str,
    open: bool,
    current: T,
    window: &mut Window,
) -> T {
    window.with_global_id(id.into(), |id, window| {
        window.with_element_state(id, |previous: Option<T>, _| {
            let value = if open {
                current
            } else {
                previous.unwrap_or(current)
            };
            (value.clone(), value)
        })
    })
}

/// A reversible transient layer. Only a small presentation key survives dismissal.
/// Re-resolve it against the current model before painting the exit.
pub(in crate::ui) fn transient_layer<K: Copy + 'static>(
    id: impl Into<gpui_kit::ElementId>,
    active: Option<K>,
    duration: Duration,
    window: &mut Window,
    cx: &App,
) -> Option<(K, f32)> {
    let now = cx.background_executor().now();
    window.with_global_id(id.into(), |id, window| {
        window.with_element_state(
            id,
            |state: Option<(Option<K>, VisibilityMotion)>, window| {
                let (old, mut motion) = state.unwrap_or_default();
                let p = motion.sample(active.is_some(), duration, now, cx.reduce_motion());
                if motion.is_animating() {
                    window.request_animation_frame();
                }
                let key = active.or_else(|| old.filter(|_| p > 0.));
                (key.map(|key| (key, p)), (key, motion))
            },
        )
    })
}

pub(in crate::ui) fn indicator_motion(cx: &App) -> Transition {
    Transition::new(CONTAINER_TRANSITION_DURATION)
        .easing(cx.theme().motion_tokens().easing_move.clone())
}

pub(in crate::ui) fn reversed_start(
    started_at: Instant,
    duration: Duration,
    now: Instant,
) -> Instant {
    let elapsed = now.saturating_duration_since(started_at);
    now.checked_sub(duration.saturating_sub(elapsed))
        .unwrap_or(now)
}

pub(in crate::ui) fn transition_progress(
    started_at: Instant,
    duration: Duration,
    now: Instant,
    reduce_motion: bool,
) -> f32 {
    let elapsed = now.saturating_duration_since(started_at);
    if reduce_motion {
        return 1.0;
    }
    smoothstep(elapsed, duration)
}

fn smoothstep(elapsed: Duration, duration: Duration) -> f32 {
    if elapsed >= duration {
        return 1.0;
    }
    let progress = elapsed.as_secs_f32() / duration.as_secs_f32();
    progress * progress * (3.0 - 2.0 * progress)
}

/// A reversible timeline shared by the two directions of a visibility change.
/// Direction changes preserve the last painted position, even on a slow frame.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::ui) struct VisibilityMotion {
    position: Duration,
    last_frame: Option<(Instant, bool)>,
}

impl VisibilityMotion {
    pub(in crate::ui) fn settled(visible: bool, duration: Duration) -> Self {
        Self {
            position: if visible { duration } else { Duration::ZERO },
            last_frame: None,
        }
    }

    pub(in crate::ui) fn is_animating(self) -> bool {
        self.last_frame.is_some()
    }

    pub(in crate::ui) fn visibility(self, duration: Duration) -> Option<f32> {
        (!self.position.is_zero() || self.is_animating())
            .then(|| smoothstep(self.position, duration))
    }

    pub(in crate::ui) fn sample(
        &mut self,
        visible: bool,
        duration: Duration,
        now: Instant,
        reduce_motion: bool,
    ) -> f32 {
        if reduce_motion || duration.is_zero() {
            *self = Self::settled(visible, duration);
            return if visible { 1.0 } else { 0.0 };
        }
        self.sample_bounded(visible, duration, now, duration)
    }

    /// Limit travel per frame when mounting a heavy subtree so cold layout
    /// cannot consume the first half of a reveal.
    pub(in crate::ui) fn sample_bounded(
        &mut self,
        visible: bool,
        duration: Duration,
        now: Instant,
        max_step: Duration,
    ) -> f32 {
        if let Some((previous, direction)) = self.last_frame
            && direction == visible
        {
            let delta = now.saturating_duration_since(previous).min(max_step);
            self.position = if visible {
                self.position.saturating_add(delta).min(duration)
            } else {
                self.position.saturating_sub(delta)
            };
        }
        let target = if visible { duration } else { Duration::ZERO };
        self.last_frame = (self.position != target).then_some((now, visible));
        smoothstep(self.position, duration)
    }
}

#[cfg(test)]
mod motion_tests {
    use super::*;

    #[test]
    fn workspace_entrance_lands_before_the_dock_and_respects_reduced_motion() {
        let start = Instant::now();
        let at = |ms| WorkspaceEntrance::sample(start, start + Duration::from_millis(ms), false);
        assert_eq!(at(0).glide(), 0.0);
        assert!((0.0..1.0).contains(&at(250).glide()));
        assert_eq!(at(500).glide(), 1.0);
        assert!(at(500).reveal(0.60, 1.0) < 1.0);
        assert!(!at(820).active());
        assert!(!WorkspaceEntrance::sample(start, start, true).active());
    }

    #[gpui_kit::test]
    fn exiting_drawer_keeps_only_the_last_mounted_selection(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{
            AppContext as _, Context, Render, component::Root, test::TestWindowExt as _,
        };
        use std::{cell::Cell, rc::Rc};
        struct Harness {
            // None means the drawer has left the tree. A false flag is a
            // closed controller whose drawer is still moving out of view.
            model: Rc<Cell<Option<(bool, usize)>>>,
            displayed: Rc<Cell<usize>>,
        }
        impl Render for Harness {
            fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                if let Some((open, selection)) = self.model.get() {
                    self.displayed
                        .set(drawer_presentation("selection", open, selection, window));
                }
                div()
            }
        }
        cx.update(gpui_kit::init);
        let model = Rc::new(Cell::new(None));
        let displayed = Rc::new(Cell::new(0));
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| Harness {
                model: model.clone(),
                displayed: displayed.clone(),
            });
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| {
            for (state, expected) in [
                (Some((true, 1)), 1),
                (Some((false, 0)), 1),
                (Some((true, 2)), 2),
                (Some((false, 0)), 2),
                (None, 2),
                (Some((false, 0)), 0),
            ] {
                model.set(state);
                window.render_frame(cx);
                assert_eq!(displayed.get(), expected);
            }
        });
    }

    #[test]
    fn interrupted_visibility_uses_painted_position_and_only_remaining_time() {
        let mut motion = VisibilityMotion::default();
        let start = Instant::now();
        let d = OVERLAY_ENTER_DURATION;
        let mut frame = |visible, tick| motion.sample(visible, d, start + d / 4 * tick, false);
        assert_eq!(frame(true, 0), 0.0);
        assert_eq!(frame(true, 2), 0.5);
        assert_eq!(frame(false, 3), 0.5);
        assert_eq!(frame(false, 4), 0.15625);
        assert_eq!(frame(true, 5), 0.15625);
        assert_eq!(frame(true, 8), 1.0);
        assert!(!motion.is_animating());
        assert_eq!(motion.sample(false, d, start + d * 3, true), 0.0);
        assert!(!motion.is_animating());
        assert_eq!(motion.sample(true, Duration::ZERO, start, false), 1.0);
        assert!(!motion.is_animating());
    }

    #[test]
    fn slow_mount_does_not_skip_the_reveal_or_jump_on_reversal() {
        let mut motion = VisibilityMotion::default();
        let start = Instant::now();
        let d = EDITOR_SIDEBAR_TRANSITION_DURATION;
        let step = d / 8;
        let mut sample = |open, t| motion.sample_bounded(open, d, start + t, step);
        assert_eq!(sample(true, Duration::ZERO), 0.0);
        assert_eq!(sample(true, d / 2), smoothstep(step, d));
        assert_eq!(sample(false, d), smoothstep(step, d));
        assert_eq!(sample(false, d + step), 0.0);
        assert!(!motion.is_animating());
    }

    #[test]
    fn reversing_preserves_position_and_remaining_travel_time() {
        let start = Instant::now();
        let duration = CONTAINER_TRANSITION_DURATION;
        let now = start + duration / 4;
        let reversed = reversed_start(start, duration, now);
        assert_eq!(
            transition_progress(start, duration, now, false),
            1.0 - transition_progress(reversed, duration, now, false)
        );
        assert_eq!(
            transition_progress(reversed, duration, now + duration / 4, false),
            1.0
        );
        assert_eq!(reversed_start(reversed, duration, now), start);
        assert_eq!(
            reversed_start(start, duration, start + duration * 2),
            start + duration * 2
        );
    }

    #[test]
    fn immediate_and_reduced_motion_settle_without_a_frame() {
        let start = Instant::now();
        assert_eq!(
            transition_progress(start, Duration::ZERO, start, false),
            1.0
        );
        assert_eq!(
            transition_progress(start, OVERLAY_ENTER_DURATION, start, true),
            1.0
        );
    }
}

pub(in crate::ui) fn short_feedback_animation() -> Animation {
    Animation::new(SHORT_FEEDBACK_DURATION).with_easing(linear)
}

pub(in crate::ui) fn container_transition_animation() -> Animation {
    Animation::new(CONTAINER_TRANSITION_DURATION).with_easing(ease_in_out)
}

pub(in crate::ui) fn overlay_enter_animation() -> Animation {
    Animation::new(OVERLAY_ENTER_DURATION).with_easing(ease_in_out)
}

pub(in crate::ui) fn list_enter_animation() -> Animation {
    Animation::new(LIST_ENTER_DURATION).with_easing(ease_in_out)
}

pub(in crate::ui) fn shell_animation_id(
    scene: &'static str,
    stable_key: impl AsRef<str>,
) -> SharedString {
    SharedString::from(format!("{scene}-{}", stable_key.as_ref()))
}

pub(in crate::ui) fn page_container_animation_id(section: SidebarSection) -> SharedString {
    shell_animation_id(PAGE_CONTAINER_SCENE, sidebar_section_animation_key(section))
}

pub(in crate::ui) fn overlay_animation_id(stable_key: impl AsRef<str>) -> SharedString {
    shell_animation_id(OVERLAY_SCENE, stable_key)
}

pub(in crate::ui) fn bottom_popup_animation_id(stable_key: impl AsRef<str>) -> SharedString {
    shell_animation_id(BOTTOM_POPUP_SCENE, stable_key)
}

pub(in crate::ui) fn empty_state_animation_id(stable_key: impl AsRef<str>) -> SharedString {
    shell_animation_id(EMPTY_STATE_SCENE, stable_key)
}

pub(in crate::ui) fn status_indicator_animation_id(stable_key: impl AsRef<str>) -> SharedString {
    shell_animation_id(STATUS_INDICATOR_SCENE, stable_key)
}

pub(in crate::ui) fn render_sidebar_page_container(
    panel: AnyElement,
    section: SidebarSection,
    animate: bool,
) -> AnyElement {
    let container = div()
        .relative()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(panel);

    if !animate {
        return container.into_any_element();
    }

    container
        .with_animation(
            page_container_animation_id(section),
            container_transition_animation(),
            |element, delta| {
                element
                    .opacity(delta)
                    .top(px((1.0 - delta) * PAGE_CONTAINER_ENTER_OFFSET))
            },
        )
        .into_any_element()
}

pub(in crate::ui) fn render_prompt_overlay(
    panel: AnyElement,
    stable_key: impl AsRef<str>,
    exit_progress: Option<f32>,
) -> AnyElement {
    render_prompt_overlay_with_radius(panel, stable_key, exit_progress, None)
}

pub(in crate::ui) fn render_rounded_prompt_overlay(
    panel: AnyElement,
    stable_key: impl AsRef<str>,
    exit_progress: Option<f32>,
    radius: f32,
) -> AnyElement {
    render_prompt_overlay_with_radius(panel, stable_key, exit_progress, Some(radius))
}

fn render_prompt_overlay_with_radius(
    panel: AnyElement,
    stable_key: impl AsRef<str>,
    exit_progress: Option<f32>,
    radius: Option<f32>,
) -> AnyElement {
    let stable_key = stable_key.as_ref().to_string();
    let scrim = miaominal_settings::current_theme().material.roles.scrim;
    let overlay = div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .when_some(radius, |this, radius| {
            this.rounded(px(radius)).overflow_hidden()
        });

    if let Some(exit_progress) = exit_progress {
        let delta = (1.0 - exit_progress).clamp(0.0, 1.0);
        return overlay
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .when_some(radius, |this, radius| this.rounded(px(radius)))
                    .bg(color_with_alpha(scrim, (136.0 * delta).round() as u8)),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .opacity(delta)
                    .top(px((1.0 - delta) * DIALOG_ENTER_OFFSET))
                    .child(panel),
            )
            .into_any_element();
    }

    overlay
        .child(
            div()
                .absolute()
                .inset_0()
                .when_some(radius, |this, radius| this.rounded(px(radius)))
                .with_animation(
                    overlay_animation_id(format!("{stable_key}-backdrop")),
                    overlay_enter_animation(),
                    move |element, delta| {
                        element.bg(color_with_alpha(scrim, (136.0 * delta).round() as u8))
                    },
                ),
        )
        .child(div().relative().w_full().child(panel).with_animation(
            overlay_animation_id(format!("{stable_key}-panel")),
            overlay_enter_animation(),
            |element, delta| {
                element
                    .opacity(delta)
                    .top(px((1.0 - delta) * DIALOG_ENTER_OFFSET))
            },
        ))
        .into_any_element()
}

pub(in crate::ui) fn render_basic_dialog(
    stable_key: impl AsRef<str>,
    title: String,
    supporting_text: Option<String>,
    body: Option<AnyElement>,
    actions: AnyElement,
    exit_progress: Option<f32>,
) -> AnyElement {
    render_basic_dialog_with_config(
        stable_key,
        BasicDialogConfig {
            title,
            supporting_text,
            body,
            actions,
            icon: None,
            header_alignment: BasicDialogHeaderAlignment::Start,
            exit_progress,
        },
    )
}

pub(in crate::ui) struct BasicDialogConfig {
    pub title: String,
    pub supporting_text: Option<String>,
    pub body: Option<AnyElement>,
    pub actions: AnyElement,
    pub icon: Option<BasicDialogIcon>,
    pub header_alignment: BasicDialogHeaderAlignment,
    pub exit_progress: Option<f32>,
}

pub(in crate::ui) fn render_basic_dialog_with_config(
    stable_key: impl AsRef<str>,
    config: BasicDialogConfig,
) -> AnyElement {
    let BasicDialogConfig {
        title,
        supporting_text,
        body,
        actions,
        icon,
        header_alignment,
        exit_progress,
    } = config;

    render_prompt_overlay(
        basic_dialog_panel(
            title,
            supporting_text,
            body,
            actions,
            icon,
            header_alignment,
        ),
        stable_key,
        exit_progress,
    )
}

pub(in crate::ui) fn render_bottom_popup(
    panel: AnyElement,
    stable_key: impl AsRef<str>,
    exit_progress: Option<f32>,
    on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let stable_key = stable_key.as_ref().to_string();
    let scrim = miaominal_settings::current_theme().material.roles.scrim;
    let overlay = div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_end()
        .justify_center()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            on_dismiss(window, cx);
            cx.stop_propagation();
        });

    if let Some(exit_progress) = exit_progress {
        let delta = (1.0 - exit_progress).clamp(0.0, 1.0);
        return overlay
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(color_with_alpha(scrim, (136.0 * delta).round() as u8)),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .top(px((1.0 - delta) * BOTTOM_POPUP_ENTER_OFFSET))
                    .opacity(delta)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(panel),
            )
            .into_any_element();
    }

    overlay
        .child(div().absolute().inset_0().with_animation(
            bottom_popup_animation_id(format!("{stable_key}-backdrop")),
            overlay_enter_animation(),
            move |element, delta| {
                element.bg(color_with_alpha(scrim, (136.0 * delta).round() as u8))
            },
        ))
        .child(
            div()
                .relative()
                .w_full()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(panel)
                .with_animation(
                    bottom_popup_animation_id(format!("{stable_key}-panel")),
                    overlay_enter_animation(),
                    |element, delta| {
                        element
                            .opacity(delta)
                            .top(px((1.0 - delta) * BOTTOM_POPUP_ENTER_OFFSET))
                    },
                ),
        )
        .into_any_element()
}

fn sidebar_section_animation_key(section: SidebarSection) -> &'static str {
    match section {
        SidebarSection::Hosts => "hosts",
        SidebarSection::Keychain => "keychain",
        SidebarSection::PortForwarding => "port-forwarding",
        SidebarSection::Snippets => "snippets",
        SidebarSection::KnownHosts => "known-hosts",
        SidebarSection::Settings => "settings",
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct TerminalSearchAnimation {
    started_at: Instant,
    duration: Duration,
    from: f32,
    to: f32,
}

impl TerminalSearchAnimation {
    pub(in crate::ui) fn new(from: f32, to: f32) -> Self {
        Self {
            started_at: Instant::now(),
            duration: OVERLAY_ENTER_DURATION.mul_f32((to - from).abs().clamp(0.0, 1.0)),
            from,
            to,
        }
    }

    pub(in crate::ui) fn advance(
        animation: &mut Option<Self>,
        visibility: &mut f32,
        window: &mut Window,
        reduce_motion: bool,
    ) {
        let Some(active) = *animation else {
            return;
        };
        let progress = transition_progress(
            active.started_at,
            active.duration,
            Instant::now(),
            reduce_motion,
        );
        if progress >= 1.0 {
            *visibility = active.to;
            *animation = None;
        } else {
            *visibility = active.from + (active.to - active.from) * progress;
            window.request_animation_frame();
        }
    }
}

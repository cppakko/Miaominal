use super::*;
use crate::ui::components::button::ButtonCustomVariant;
use crate::ui::components::shell_tokens::{ShellColors, ShellMetrics, space};
use crate::ui::components::topbar_drag_surface;
use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Size};
use gpui_kit::{Div, ScrollHandle, TestSupportExt as _, rems};
use miaominal_settings::ThemeId;
use std::rc::Rc;

mod import;
mod panorama;
mod preferences;
pub(super) use panorama::preload_artwork;
pub(in crate::ui) use panorama::render_workspace_entrance;

const ONBOARDING_TITLE_BAR_HEIGHT: f32 = ShellMetrics::TOPBAR_HEIGHT;
const ONBOARDING_STEP_TRANSITION_OFFSET: f32 = 22.0;
const ONBOARDING_STEP_EXIT_DURATION: Duration = Duration::from_millis(120);
const ONBOARDING_STEP_ENTER_DURATION: Duration = Duration::from_millis(310);
const ONBOARDING_TRAFFIC_LIGHT_PADDING: f32 = 71.0;

#[derive(Clone, Copy)]
struct OnboardingStepRenderState {
    step: OnboardingStep,
    visibility: f32,
    offset_x: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OnboardingStepStatus {
    Completed,
    Current,
    PendingReachable,
    PendingBlocked,
}

fn onboarding_window_controls_on_left() -> bool {
    cfg!(target_os = "macos")
}

fn show_onboarding_macos_traffic_light_space(window: &Window) -> bool {
    cfg!(target_os = "macos") && !window.is_fullscreen()
}

// Keep the clock mounted across steps so returning with Back uses only
// the normal step transition. A new wizard starts a fresh entrance.
fn welcome_entrance(welcome: bool, window: &mut Window, cx: &mut App) -> (f32, f32) {
    let now = cx.background_executor().now();
    let start = window.use_keyed_state("onboarding-welcome-start", cx, |_, _| {
        std::cell::Cell::new(Some(now))
    });
    let start = start.read(cx);
    let Some(since) = start.get() else {
        return (1.0, 1.0);
    };
    let elapsed = now.saturating_duration_since(since).as_secs_f32();
    if !welcome || cx.reduce_motion() || elapsed >= 0.48 {
        start.set(None);
        return (1.0, 1.0);
    }
    window.request_animation_frame();
    let reveal = |delay: f32| 1.0 - (1.0 - ((elapsed - delay) / 0.38).clamp(0.0, 1.0)).powi(3);
    (reveal(0.0), reveal(0.10))
}

pub(in crate::ui) fn render_onboarding_page(
    settings_entity: Entity<SettingsController>,
    notification_layer: Option<AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let steps = settings_entity.read(cx).onboarding_steps();
    let portable = steps.contains(&OnboardingStep::Security);
    let state = onboarding_step_render_state(&settings_entity, portable, window, cx);
    let step = state.step;
    let scroll = window
        .use_keyed_state(("onboarding-scroll", step as usize), cx, |_, _| {
            ScrollHandle::new()
        })
        .read(cx)
        .clone();
    let welcome = step == OnboardingStep::Welcome;
    let (title_progress, actions_progress) = welcome_entrance(welcome, window, cx);
    let colors = transition(
        "onboarding-colors",
        ShellColors::current(),
        Transition::new(Duration::from_millis(180)),
        window,
        cx,
    );
    let controller = settings_entity.read(cx);
    let onboarding = controller.onboarding_state();
    let ready = controller.local_vault_status() == LocalVaultStatus::Unlocked;
    let scale = f32::from(window.rem_size()) / 14.0;
    let width = f32::from(window.viewport_size().width) / scale;
    let height = f32::from(window.viewport_size().height) / scale;
    let short = height < 600.0;
    let gap = if short { 10.0 } else { 17.0 };
    let scene_gap = if welcome { 26.0 } else { gap };
    let stacked = width < if portable { 790.0 } else { 690.0 };
    // Center a fixed-height stage, never the varying contents of each step.
    // Reserve the second header row even when the welcome screen hides it.
    let top_gap = ((height - 570.0) * 0.5).max(if stacked { 40.0 } else { 6.0 });
    let controls = theme_switch(
        controller.onboarding_theme(),
        settings_entity.clone(),
        colors,
        cx,
    );
    let steps_bar = || {
        div()
            .id("onboarding-stepper-bar")
            .test_support()
            .child(build_onboarding_stepper(
                onboarding.onboarding_step,
                steps,
                ready,
                width,
                colors,
                {
                    let entity = settings_entity.clone();
                    move |next, cx| {
                        entity.update(cx, |controller, cx| {
                            if next == OnboardingStep::Import && controller.import_report.is_some()
                            {
                                controller.import_report = None;
                                cx.notify();
                            } else {
                                controller.set_onboarding_step(next, cx);
                            }
                        })
                    }
                },
            ))
    };
    let header = topbar_drag_surface()
        .test_support()
        .flex()
        .relative()
        .h(space(ONBOARDING_TITLE_BAR_HEIGHT))
        .w_full()
        .flex_shrink_0()
        .items_center()
        .pl(space(16.0))
        .pr(space(8.0))
        .gap(space(12.0))
        .when(show_onboarding_macos_traffic_light_space(window), |this| {
            this.child(onboarding_window_controls(window))
        })
        .when(!welcome && !stacked, |this| this.child(steps_bar()))
        .when(!welcome || cfg!(target_os = "macos"), |this| {
            this.child(div().flex_1())
        })
        .child(controls)
        .when(welcome && !cfg!(target_os = "macos"), |this| {
            this.child(div().flex_1())
        })
        .when(!onboarding_window_controls_on_left(), |this| {
            this.child(onboarding_window_controls(window))
        });

    let status = h_flex()
        .id("onboarding-status")
        .test_support()
        .w_full()
        .flex_shrink_0()
        .h(space(34.0))
        .px(space(20.0))
        .items_center()
        .gap(space(10.0))
        .text_size(space(12.0))
        .text_color(colors.muted)
        .child(div().size(space(6.0)).rounded_full().bg(colors.muted))
        .child(i18n::string("hosts.home.ready"))
        .child(i18n::string_args(
            "onboarding.navigation.step_counter",
            &[
                (
                    "current",
                    &(step.index(portable).unwrap_or_default() + 1).to_string(),
                ),
                ("total", &steps.len().to_string()),
            ],
        ));
    let content = match step {
        OnboardingStep::Welcome => div()
            .id("onboarding-welcome-title")
            .test_support()
            .w_full()
            .relative()
            .top(space(12.0 * (1.0 - title_progress)))
            .opacity(title_progress)
            .child(heading(
                "onboarding.hero.title",
                Some("onboarding.hero.subtitle"),
                step,
                colors,
            ))
            .into_any_element(),
        OnboardingStep::Preferences => {
            preferences::render(settings_entity.clone(), short, &scroll, colors, window, cx)
        }
        OnboardingStep::Security => security_step(settings_entity.clone(), colors, cx),
        OnboardingStep::Import => import::render(settings_entity.clone(), colors, window, cx),
        OnboardingStep::Finish => finish_step(settings_entity.clone(), portable, colors, cx),
    };
    let footer = render_footer(step, settings_entity.clone(), colors, actions_progress, cx);
    let body = v_flex()
        .w_full()
        .flex_shrink_0()
        .px(space(24.0))
        .pb(space(if short { 6.0 } else { 12.0 }))
        .items_center()
        .child(
            v_flex()
                .w_full()
                .max_w(space(680.0))
                .items_center()
                .relative()
                .left(px(state.offset_x))
                .opacity(state.visibility)
                .gap(space(if welcome { 24.0 } else { gap }))
                .child(content)
                .child(footer)
                .when(step != onboarding.onboarding_step, |this| {
                    this.child(div().absolute().inset_0().occlude())
                }),
        );
    v_flex()
        .size_full()
        .relative()
        .font(miaominal_settings::interface_font())
        .text_size(space(14.0))
        .line_height(space(21.0))
        .text_color(colors.foreground)
        .bg(colors.canvas)
        .overflow_hidden()
        .child(header)
        .child(
            v_flex()
                .flex_shrink_0()
                .w_full()
                .items_center()
                .child(
                    h_flex()
                        .w_full()
                        .h(space(top_gap))
                        .justify_center()
                        .items_start()
                        .when(!welcome && stacked, |row| row.child(steps_bar())),
                )
                .child(panorama::panorama(
                    onboarding.onboarding_step,
                    !onboarding.show_onboarding,
                    window,
                    cx,
                )),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .mt(space(scene_gap))
                .overflow_hidden()
                .child(
                    v_flex()
                        .id("onboarding-content")
                        .test_support()
                        .size_full()
                        .track_scroll(&scroll)
                        .overflow_y_scroll()
                        .child(body),
                )
                .vertical_scrollbar(&scroll),
        )
        .when(!welcome && !short, |this| this.child(status))
        .when(welcome, |this| {
            this.child(div().h(space(ONBOARDING_TITLE_BAR_HEIGHT)).flex_shrink_0())
        })
        .when_some(notification_layer, |this, layer| this.child(layer))
        .into_any_element()
}

fn heading(
    title: &'static str,
    subtitle: Option<&'static str>,
    step: OnboardingStep,
    colors: ShellColors,
) -> AnyElement {
    let hero = step == OnboardingStep::Welcome;
    v_flex()
        .w_full()
        .items_center()
        .gap(space(7.0))
        .child(
            h_flex()
                .items_center()
                .justify_center()
                .gap(space(10.0))
                .when(step == OnboardingStep::Finish, |row| {
                    row.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .size(space(32.0))
                            .bg(colors.selected)
                            .text_color(colors.on_selected)
                            .child(Icon::new(AppIcon::Check).size(space(18.0))),
                    )
                })
                .child(
                    div()
                        .text_size(space(if hero { 29.0 } else { 22.0 }))
                        .line_height(space(if hero { 38.0 } else { 30.0 }))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_center()
                        .child(i18n::string(title)),
                ),
        )
        .when_some(subtitle, |this, key| {
            this.child(
                div()
                    .text_center()
                    .text_color(colors.muted)
                    .child(i18n::string(key)),
            )
        })
        .into_any_element()
}

fn theme_switch(
    theme: ThemeId,
    settings: Entity<SettingsController>,
    colors: ShellColors,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .rounded_full()
        .bg(colors.chip)
        .gap(space(2.0))
        .p(space(3.0))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .children(
            [
                (ThemeId::Light, IconName::Sun, "onboarding-light"),
                (ThemeId::Dark, IconName::Moon, "onboarding-dark"),
            ]
            .into_iter()
            .map(|(mode, icon, id)| {
                let entity = settings.clone();
                let active = theme == mode;
                Button::new(id)
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .color(if active { colors.selected } else { colors.chip })
                            .foreground(if active {
                                colors.on_selected
                            } else {
                                colors.muted
                            })
                            .hover(colors.hover),
                    )
                    .bg(if active { colors.selected } else { colors.chip })
                    .h(space(29.0))
                    .w(space(38.0))
                    .p_0()
                    .rounded(px(999.0))
                    .aria_selected(active)
                    .accessibility_label(theme_id_label(mode))
                    .tooltip(theme_id_label(mode))
                    .child(Icon::new(icon).size(space(16.0)))
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |controller, cx| controller.set_theme(mode, cx))
                    })
            }),
        )
}

fn onboarding_step_render_state(
    settings: &Entity<SettingsController>,
    portable: bool,
    window: &mut Window,
    cx: &mut App,
) -> OnboardingStepRenderState {
    let previous = settings.read(cx).onboarding_state();
    let mut onboarding = previous;
    let direction_state =
        window.use_keyed_state("onboarding-step-motion-direction", cx, |_, _| 1.0_f32);
    if onboarding.visible_onboarding_step != onboarding.onboarding_step {
        let should_update_direction = match onboarding.onboarding_step_transition {
            None => true,
            Some(transition) => transition.phase == OnboardingStepTransitionPhase::Entering,
        };
        if should_update_direction {
            let from_index = onboarding
                .visible_onboarding_step
                .index(portable)
                .unwrap_or_default();
            let to_index = onboarding
                .onboarding_step
                .index(portable)
                .unwrap_or_default();
            let next_direction = if to_index >= from_index { 1.0 } else { -1.0 };
            if (*direction_state.read(cx) - next_direction).abs() > f32::EPSILON {
                direction_state.update(cx, |direction, _| *direction = next_direction);
            }
        }
    }
    let direction = *direction_state.read(cx);
    let render_state = resolve_onboarding_step_render_state(
        &mut onboarding,
        direction,
        window,
        cx.reduce_motion(),
    );
    if onboarding != previous {
        settings.update(cx, |controller, cx| {
            controller.replace_onboarding_state(onboarding);
            cx.notify();
        });
    }
    render_state
}

fn resolve_onboarding_step_render_state(
    onboarding: &mut OnboardingState,
    direction: f32,
    window: &mut Window,
    reduce_motion: bool,
) -> OnboardingStepRenderState {
    let now = Instant::now();
    let desired_step = onboarding.onboarding_step;

    if reduce_motion {
        onboarding.visible_onboarding_step = desired_step;
        onboarding.onboarding_step_transition = None;
        return OnboardingStepRenderState {
            step: onboarding.visible_onboarding_step,
            visibility: 1.0,
            offset_x: 0.0,
        };
    }

    if onboarding.visible_onboarding_step != desired_step {
        match onboarding.onboarding_step_transition {
            Some(transition) if transition.phase == OnboardingStepTransitionPhase::Exiting => {}
            _ => {
                onboarding.onboarding_step_transition = Some(OnboardingStepTransition {
                    phase: OnboardingStepTransitionPhase::Exiting,
                    started_at: now,
                    duration: ONBOARDING_STEP_EXIT_DURATION,
                });
            }
        }
    }

    if let Some(transition) = onboarding.onboarding_step_transition {
        let duration_seconds = transition.duration.as_secs_f32();
        if duration_seconds <= f32::EPSILON {
            onboarding.visible_onboarding_step = desired_step;
            onboarding.onboarding_step_transition = None;

            return OnboardingStepRenderState {
                step: onboarding.visible_onboarding_step,
                visibility: 1.0,
                offset_x: 0.0,
            };
        }

        let elapsed = now.saturating_duration_since(transition.started_at);
        let progress = (elapsed.as_secs_f32() / duration_seconds).clamp(0.0, 1.0);

        if progress >= 1.0 {
            match transition.phase {
                OnboardingStepTransitionPhase::Exiting => {
                    onboarding.visible_onboarding_step = desired_step;
                    onboarding.onboarding_step_transition = Some(OnboardingStepTransition {
                        phase: OnboardingStepTransitionPhase::Entering,
                        started_at: now,
                        duration: ONBOARDING_STEP_ENTER_DURATION,
                    });
                    window.request_animation_frame();

                    return OnboardingStepRenderState {
                        step: onboarding.visible_onboarding_step,
                        visibility: 0.0,
                        offset_x: direction * ONBOARDING_STEP_TRANSITION_OFFSET,
                    };
                }
                OnboardingStepTransitionPhase::Entering => {
                    onboarding.visible_onboarding_step = desired_step;
                    onboarding.onboarding_step_transition = None;

                    return OnboardingStepRenderState {
                        step: onboarding.visible_onboarding_step,
                        visibility: 1.0,
                        offset_x: 0.0,
                    };
                }
            }
        }

        window.request_animation_frame();

        return match transition.phase {
            OnboardingStepTransitionPhase::Exiting => {
                let accelerate = progress * progress;
                let visibility = 1.0 - accelerate;
                OnboardingStepRenderState {
                    step: onboarding.visible_onboarding_step,
                    visibility,
                    offset_x: -direction * accelerate * ONBOARDING_STEP_TRANSITION_OFFSET,
                }
            }
            OnboardingStepTransitionPhase::Entering => {
                let decelerate = 1.0 - (1.0 - progress).powi(3);
                OnboardingStepRenderState {
                    step: onboarding.visible_onboarding_step,
                    visibility: decelerate,
                    offset_x: direction * (1.0 - decelerate) * ONBOARDING_STEP_TRANSITION_OFFSET,
                }
            }
        };
    }

    onboarding.visible_onboarding_step = desired_step;

    OnboardingStepRenderState {
        step: onboarding.visible_onboarding_step,
        visibility: 1.0,
        offset_x: 0.0,
    }
}

fn onboarding_maximize_window_control_button(window: &Window) -> impl IntoElement {
    let is_zoomed = if cfg!(target_os = "macos") {
        window.is_fullscreen()
    } else {
        window.is_maximized()
    };

    let icon = if is_zoomed {
        AppIcon::Restore
    } else {
        AppIcon::Maximize
    };

    onboarding_window_control_button(
        "onboarding-window-maximize",
        icon,
        WindowControlArea::Max,
        |window, _| {
            if cfg!(target_os = "macos") {
                window.toggle_fullscreen();
            } else {
                window.zoom_window();
            }
        },
    )
}

fn onboarding_window_controls(window: &Window) -> impl IntoElement {
    if cfg!(target_os = "macos") {
        return div()
            .w(px(ONBOARDING_TRAFFIC_LIGHT_PADDING))
            .h_full()
            .flex_shrink_0()
            .into_any_element();
    }

    if onboarding_window_controls_on_left() {
        h_flex()
            .relative()
            .items_center()
            .gap(px(8.0))
            .child(onboarding_window_control_button(
                "onboarding-window-close",
                AppIcon::Close,
                WindowControlArea::Close,
                |window, cx| {
                    crate::ui::request_main_window_close(window, cx);
                },
            ))
            .child(onboarding_window_control_button(
                "onboarding-window-minimize",
                AppIcon::Minimize,
                WindowControlArea::Min,
                |window, _| {
                    window.minimize_window();
                },
            ))
            .child(onboarding_maximize_window_control_button(window))
            .into_any_element()
    } else {
        h_flex()
            .relative()
            .items_center()
            .gap(px(8.0))
            .child(onboarding_window_control_button(
                "onboarding-window-minimize",
                AppIcon::Minimize,
                WindowControlArea::Min,
                |window, _| {
                    window.minimize_window();
                },
            ))
            .child(onboarding_maximize_window_control_button(window))
            .child(onboarding_window_control_button(
                "onboarding-window-close",
                AppIcon::Close,
                WindowControlArea::Close,
                |window, cx| {
                    crate::ui::request_main_window_close(window, cx);
                },
            ))
            .into_any_element()
    }
}

fn onboarding_window_control_button(
    id: &'static str,
    icon: AppIcon,
    control_area: WindowControlArea,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let roles = miaominal_settings::current_theme().material.roles;
    let is_windows = cfg!(target_os = "windows");

    div()
        .id(SharedString::from(id))
        .size(space(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .hover(|s| s.bg(rgb(roles.surface_container_highest)))
        .text_color(rgb(roles.on_surface))
        .cursor_pointer()
        .active(|this| this.opacity(0.85))
        .occlude()
        .when(is_windows, |this| this.window_control_area(control_area))
        .when(!is_windows, |this| {
            this.on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_up(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
        })
        .child(Icon::from(icon).small())
        .on_click(move |_, window, cx| on_click(window, cx))
}

fn onboarding_step_status(
    step: OnboardingStep,
    active_step: OnboardingStep,
    portable: bool,
    portable_vault_ready: bool,
) -> OnboardingStepStatus {
    if step == active_step {
        return OnboardingStepStatus::Current;
    }

    let current_index = active_step.index(portable).unwrap_or_default();
    let step_index = step.index(portable).unwrap_or_default();
    if step_index < current_index {
        return OnboardingStepStatus::Completed;
    }

    let security_index = OnboardingStep::Security.index(true).unwrap_or(usize::MAX);
    let can_visit = !portable || portable_vault_ready || step_index <= security_index;
    if can_visit {
        OnboardingStepStatus::PendingReachable
    } else {
        OnboardingStepStatus::PendingBlocked
    }
}

fn step_element_id(step: OnboardingStep) -> &'static str {
    match step {
        OnboardingStep::Welcome => "onboarding-step-welcome",
        OnboardingStep::Preferences => "onboarding-step-preferences",
        OnboardingStep::Security => "onboarding-step-security",
        OnboardingStep::Import => "onboarding-step-import",
        OnboardingStep::Finish => "onboarding-step-finish",
    }
}

fn build_onboarding_stepper(
    active_step: OnboardingStep,
    steps: &'static [OnboardingStep],
    portable_vault_ready: bool,
    width: f32,
    colors: ShellColors,
    on_select: impl Fn(OnboardingStep, &mut App) + 'static,
) -> impl IntoElement {
    let portable = steps.contains(&OnboardingStep::Security);
    let select = Rc::new(on_select);
    h_flex()
        .gap(space(5.0))
        .items_center()
        .flex_wrap()
        .justify_center()
        .children(steps.iter().copied().map(move |step| {
            let status = onboarding_step_status(step, active_step, portable, portable_vault_ready);
            let active = status == OnboardingStepStatus::Current;
            let locked = status == OnboardingStepStatus::PendingBlocked;
            let icon = match status {
                OnboardingStepStatus::Completed => Icon::new(IconName::Check),
                OnboardingStepStatus::PendingBlocked => Icon::new(AppIcon::Lock),
                _ => match step {
                    OnboardingStep::Welcome => Icon::new(IconName::SquareTerminal),
                    OnboardingStep::Preferences => Icon::new(IconName::Palette),
                    OnboardingStep::Security => Icon::new(AppIcon::Lock),
                    OnboardingStep::Import => Icon::new(IconName::Folder),
                    OnboardingStep::Finish => Icon::new(IconName::CircleCheck),
                },
            };
            let select = select.clone();
            h_flex()
                .id(step_element_id(step))
                .test_support()
                .occlude()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .h(space(32.0))
                .px(space(if width < 550.0 { 6.0 } else { 9.0 }))
                .rounded(space(8.0))
                .gap(space(6.0))
                .border_1()
                .text_size(space(13.0))
                .text_color(if active {
                    colors.on_selected
                } else {
                    colors.foreground
                })
                .border_color(if active {
                    colors.selected
                } else {
                    colors.muted.opacity(0.32)
                })
                .when(active, |this| this.bg(colors.selected))
                .when(locked, |this| this.opacity(0.46).cursor_default())
                .when(!locked, |this| {
                    this.hover(|s| s.bg(colors.hover))
                        .on_click(move |_, _, cx| select(step, cx))
                })
                .when(width >= 550.0, |this| {
                    this.child(
                        icon.size(space(15.0))
                            .when(status == OnboardingStepStatus::Completed, |icon| {
                                icon.text_color(colors.primary)
                            }),
                    )
                })
                .child(i18n::string(step_label_key(step)))
        }))
}

fn step_label_key(step: OnboardingStep) -> &'static str {
    match step {
        OnboardingStep::Welcome => "onboarding.steps.welcome",
        OnboardingStep::Preferences => "onboarding.steps.preferences",
        OnboardingStep::Security => "onboarding.steps.security",
        OnboardingStep::Import => "onboarding.steps.import",
        OnboardingStep::Finish => "onboarding.steps.finish",
    }
}

fn pill(
    id: &'static str,
    key: &'static str,
    primary: bool,
    colors: ShellColors,
    cx: &App,
) -> Button {
    let (bg, fg) = if primary {
        (colors.primary_container, colors.on_primary_container)
    } else {
        (colors.card, colors.muted)
    };
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(bg)
                .foreground(fg)
                .hover(bg.blend(fg.opacity(0.09)))
                .active(bg.blend(fg.opacity(0.15))),
        )
        .large()
        .bg(bg)
        .text_color(fg)
        .h(space(40.0))
        .px(space(19.0))
        .rounded(px(999.0))
        .border_0()
        .text_size(space(14.0))
        .font_weight(FontWeight::MEDIUM)
        .accessibility_label(i18n::string(key))
        .child(
            h_flex()
                .gap(space(9.0))
                .items_center()
                .when(!primary || id == "onboarding-import-return", |row| {
                    row.child(Icon::new(AppIcon::ChevronLeft).size(space(15.0)))
                })
                .when(id == "onboarding-import-retry", |row| {
                    row.child(Icon::new(IconName::Folder).size(space(17.0)))
                })
                .child(i18n::string(key))
                .when(primary && !id.starts_with("onboarding-import-"), |row| {
                    row.child(Icon::new(IconName::ArrowRight).size(space(17.0)))
                }),
        )
}

fn render_footer(
    step: OnboardingStep,
    settings: Entity<SettingsController>,
    colors: ShellColors,
    progress: f32,
    cx: &App,
) -> AnyElement {
    let controller = settings.read(cx);
    let state = controller.onboarding_state();
    let footer = h_flex()
        .id("onboarding-footer")
        .test_support()
        .relative()
        .top(space(9.0 * (1.0 - progress)))
        .opacity(progress)
        .w_full()
        .items_center()
        .justify_center()
        .flex_wrap()
        .gap(space(12.0));
    if step == OnboardingStep::Import {
        if state.importing {
            return footer.into_any_element();
        }
        if let Some(report) = controller.import_report.as_ref() {
            let failed = report.imported == 0;
            let source = report.source;
            let back = settings.clone();
            return footer
                .child(
                    pill(
                        "onboarding-import-return",
                        "onboarding.import.back",
                        !failed,
                        colors,
                        cx,
                    )
                    .on_click(move |_, _, cx| {
                        back.update(cx, |controller, cx| {
                            controller.import_report = None;
                            cx.notify();
                        })
                    }),
                )
                .when(failed, |this| {
                    this.child(
                        pill(
                            "onboarding-import-retry",
                            "onboarding.import.retry",
                            true,
                            colors,
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            settings.update(cx, |controller, cx| {
                                controller.choose_onboarding_file(source, cx)
                            })
                        }),
                    )
                })
                .into_any_element();
        }
    }
    let finish = step == OnboardingStep::Finish;
    let enabled = if finish {
        controller.can_finish_onboarding()
    } else {
        controller.can_advance_onboarding()
    };
    let key = match step {
        OnboardingStep::Welcome => "onboarding.navigation.get_started",
        OnboardingStep::Finish => "onboarding.navigation.finish",
        _ => "onboarding.navigation.next",
    };
    let back = settings.clone();
    let lang = controller.forms.language_select.clone();
    footer
        .when(step == OnboardingStep::Welcome, |this| {
            this.child(
                div()
                    .id("onboarding-language")
                    .test_support()
                    .w(space(154.0))
                    .child(md3_select(&lang).with_size(Size::Large).w_full()),
            )
        })
        .when(controller.can_go_back_onboarding(), |this| {
            this.child(
                pill(
                    "onboarding-back",
                    "onboarding.navigation.back",
                    false,
                    colors,
                    cx,
                )
                .on_click(move |_, _, cx| {
                    back.update(cx, |controller, cx| {
                        controller.previous_onboarding_step(cx);
                    })
                }),
            )
        })
        .child(
            pill(
                if finish {
                    "onboarding-finish-enter-app"
                } else {
                    "onboarding-next"
                },
                key,
                true,
                colors,
                cx,
            )
            .disabled(!enabled || state.onboarding_step != step)
            .on_click(move |_, _, cx| {
                settings.update(cx, |controller, cx| {
                    if finish {
                        controller.finish_onboarding(cx);
                    } else {
                        controller.advance_onboarding_step(cx);
                    }
                })
            }),
        )
        .into_any_element()
}

fn summary(
    colors: ShellColors,
    icon: impl gpui_kit::component::IconNamed,
    text: String,
) -> impl IntoElement {
    h_flex()
        .items_center()
        .gap(space(6.0))
        .bg(colors.chip)
        .rounded(space(12.0))
        .px(space(12.0))
        .py(space(6.0))
        .text_size(space(13.0))
        .text_color(colors.muted)
        .child(Icon::new(icon).size(space(15.0)).text_color(colors.primary))
        .child(text)
}

fn finish_step(
    settings: Entity<SettingsController>,
    portable: bool,
    colors: ShellColors,
    cx: &App,
) -> AnyElement {
    let controller = settings.read(cx);
    let total = controller.onboarding_state().imported;
    let prefs = controller.settings();
    v_flex()
        .w_full()
        .items_center()
        .gap(space(16.0))
        .child(heading(
            "onboarding.finish.title",
            Some("onboarding.finish.congratulations_description"),
            OnboardingStep::Finish,
            colors,
        ))
        .child(
            h_flex()
                .flex_wrap()
                .justify_center()
                .gap(space(7.0))
                .child(summary(
                    colors,
                    IconName::Globe,
                    prefs.language.native_name().to_string(),
                ))
                .child(summary(
                    colors,
                    IconName::Palette,
                    format!(
                        "{} · {}",
                        theme_id_label(controller.onboarding_theme()),
                        preferences::color_name(controller.onboarding_seed())
                    ),
                ))
                .child(summary(
                    colors,
                    IconName::SquareTerminal,
                    format!("{} px", prefs.terminal_font_size),
                ))
                .when(portable, |row| {
                    row.child(summary(
                        colors,
                        AppIcon::Lock,
                        i18n::string(if controller.can_finish_onboarding() {
                            "onboarding.finish.summary_security_ready"
                        } else {
                            "onboarding.security.status_locked"
                        }),
                    ))
                })
                .child(summary(
                    colors,
                    IconName::Folder,
                    if total == 0 {
                        i18n::string("onboarding.import.later")
                    } else {
                        i18n::string_args(
                            "onboarding.import.done",
                            &[("count", &total.to_string())],
                        )
                    },
                )),
        )
        .into_any_element()
}

fn security_step(
    settings: Entity<SettingsController>,
    colors: ShellColors,
    cx: &App,
) -> AnyElement {
    let (description, action, status) = match settings.read(cx).local_vault_status() {
        LocalVaultStatus::Disabled => (
            "onboarding.security.create_description",
            Some("onboarding.security.create_action"),
            "onboarding.security.status_setup_required",
        ),
        LocalVaultStatus::Locked => (
            "onboarding.security.unlock_description",
            Some("onboarding.security.unlock_action"),
            "onboarding.security.status_locked",
        ),
        LocalVaultStatus::Unlocked => (
            "onboarding.security.ready_description",
            None,
            "onboarding.security.status_ready",
        ),
    };
    v_flex()
        .w_full()
        .items_center()
        .gap(space(14.0))
        .child(heading(
            "onboarding.security.title",
            Some("onboarding.security.subtitle"),
            OnboardingStep::Security,
            colors,
        ))
        .child(
            v_flex()
                .w_full()
                .rounded(space(20.0))
                .p(space(16.0))
                .gap(space(12.0))
                .bg(colors.card)
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(space(8.0))
                        .flex_wrap()
                        .child(summary(colors, AppIcon::Lock, i18n::string(status)))
                        .when_some(action, |row, key| {
                            row.child(
                                pill("onboarding-portable-vault-action", key, true, colors, cx)
                                    .on_click(move |_, window, cx| {
                                        settings.update(cx, |controller, cx| {
                                            controller.open_local_vault_passphrase_popup(
                                                LocalVaultPassphrasePopupMode::PrimaryAction,
                                                window,
                                                cx,
                                            );
                                        })
                                    }),
                            )
                        }),
                )
                .child(
                    div()
                        .text_color(colors.muted)
                        .child(i18n::string(description)),
                ),
        )
        .into_any_element()
}
#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::ui::contracts::catalog::CatalogReader;
    use crate::ui::contracts::proxies::{ProxyCommitOperation, ProxyCommitter};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Bounds, Render, TestAppContext, WindowBounds, WindowOptions, size};
    use miaominal_core::profile::SessionProfile;
    use miaominal_core::proxy::ProxyProfile;
    use miaominal_secrets::{CredentialStore, LockedCredentialBackend, SecretStore};
    use miaominal_services::{OpenSshIntegrationService, SshBridgeService};
    use miaominal_settings::SshBridgeConfig;
    use miaominal_ssh::SshBridgeEndpoint;
    use miaominal_storage::{
        BridgeAuditLog, BridgeSecuritySettingsStore, KnownHostsStore, SettingsStore,
    };
    use miaominal_sync::{SyncConfig, SyncConfigStore, SyncEngine};

    struct OnboardingStepperHarness {
        active_step: OnboardingStep,
        steps: &'static [OnboardingStep],
        portable_vault_ready: bool,
        base_font: f32,
        selection_count: usize,
    }

    impl Render for OnboardingStepperHarness {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            window.set_rem_size(px(self.base_font));
            let entity = cx.entity();

            div().size_full().child(
                div()
                    .id("onboarding-stepper")
                    .test_support()
                    .w_full()
                    .max_w(rems(48.0))
                    .mx_auto()
                    .px_4()
                    .py_3()
                    .child(build_onboarding_stepper(
                        self.active_step,
                        self.steps,
                        self.portable_vault_ready,
                        f32::from(window.viewport_size().width) * 14.0 / self.base_font,
                        ShellColors::current(),
                        move |step, cx| {
                            entity.update(cx, |this, cx| {
                                let portable = this.steps.contains(&OnboardingStep::Security);
                                if matches!(
                                    onboarding_step_status(
                                        step,
                                        this.active_step,
                                        portable,
                                        this.portable_vault_ready,
                                    ),
                                    OnboardingStepStatus::Completed
                                        | OnboardingStepStatus::PendingReachable
                                ) {
                                    this.active_step = step;
                                    this.selection_count += 1;
                                    cx.notify();
                                }
                            });
                        },
                    )),
            )
        }
    }

    pub(in crate::ui::features::settings) struct EmptyCatalog;
    impl CatalogReader for EmptyCatalog {
        fn profiles(&self) -> Vec<SessionProfile> {
            Vec::new()
        }
        fn profile(&self, _: &str) -> Option<SessionProfile> {
            None
        }
        fn proxies(&self) -> Vec<ProxyProfile> {
            Vec::new()
        }
    }

    struct UnusedProxyCommitter;
    impl ProxyCommitter for UnusedProxyCommitter {
        fn commit(
            &self,
            _: &mut App,
            _: ProxyCommitOperation,
        ) -> crate::ui::application::persistence::Commit<Vec<ProxyProfile>> {
            crate::ui::application::persistence::Commit::ready((|| {
                anyhow::bail!("unused in onboarding test")
            })())
        }
    }

    struct OnboardingPageHarness {
        settings: Entity<SettingsController>,
    }

    impl Render for OnboardingPageHarness {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            if self.settings.read(cx).show_onboarding() {
                render_onboarding_page(self.settings.clone(), None, window, cx)
            } else {
                let target = Bounds::new(
                    gpui_kit::point(px(32.0), px(56.0)),
                    size(px(804.0), px(44.0)),
                );
                render_workspace_entrance(
                    self.settings.clone(),
                    self.settings.read(cx).workspace_entrance(cx),
                    target,
                    window,
                    cx,
                )
            }
        }
    }

    pub(in crate::ui::features::settings) fn test_settings_args(
        root: &std::path::Path,
        runtime: &tokio::runtime::Runtime,
        settings_store: SettingsStore,
        persistence: SettingsPersistencePort,
    ) -> SettingsControllerArgs {
        let bridge = SshBridgeService::new_with_stores(
            runtime.handle().clone(),
            SshBridgeEndpoint::derive(root).unwrap(),
            SshBridgeEndpoint::instance_id(root).unwrap(),
            root.join("bridge_known_hosts"),
            SshBridgeConfig::default(),
            SecretStore::new_locked_vault(),
            KnownHostsStore::with_path(root.join("known_hosts")),
            BridgeSecuritySettingsStore::open(&root.join("settings.toml"))
                .map_err(|error| format!("{error:#}")),
            BridgeAuditLog::open(&root.join("bridge_audit.log"))
                .map_err(|error| format!("{error:#}")),
        );
        SettingsControllerArgs {
            runtime: runtime.handle().clone(),
            proxy_store: None,
            proxies: Vec::new(),
            settings_store,
            secrets: SecretStore::new_locked_vault(),
            sync_engine: SyncEngine {
                config_store: SyncConfigStore::with_credentials(
                    root.join("sync.toml"),
                    SyncConfig::default(),
                    CredentialStore::with_backend("onboarding-ui-test", LockedCredentialBackend),
                ),
                last_capability_report: None,
            },
            local_vault_status: LocalVaultStatus::Disabled,
            open_ssh_integration_service: OpenSshIntegrationService::new(
                bridge.clone(),
                root.join("ssh"),
                SshBridgeEndpoint::instance_id(root).unwrap(),
            ),
            ssh_bridge_service: bridge,
            sync_executor: None,
            auto_sync: miaominal_services::AutoSyncSnapshot {
                capability: Default::default(),
                capability_notice_id: None,
                updated_config: None,
                revision: 0,
                enabled: false,
                phase: miaominal_services::AutoSyncPhase::Disabled,
                message: None,
                last_result: None,
                last_result_id: None,
                dirty: false,
                retry_at_unix: None,
                intervention: None,
            },
            proxy_commit: ProxyCommitPort::new(UnusedProxyCommitter),
            auto_sync_control: AutoSyncControlPort::new(|_, _, _| false, |_| {}),
            persistence,
        }
    }

    #[test]
    fn onboarding_step_status_distinguishes_completed_current_and_blocked_steps() {
        assert_eq!(
            onboarding_step_status(
                OnboardingStep::Welcome,
                OnboardingStep::Preferences,
                false,
                false,
            ),
            OnboardingStepStatus::Completed
        );
        assert_eq!(
            onboarding_step_status(
                OnboardingStep::Preferences,
                OnboardingStep::Preferences,
                false,
                false,
            ),
            OnboardingStepStatus::Current
        );
        assert_eq!(
            onboarding_step_status(
                OnboardingStep::Import,
                OnboardingStep::Preferences,
                false,
                false,
            ),
            OnboardingStepStatus::PendingReachable
        );

        assert_eq!(
            onboarding_step_status(
                OnboardingStep::Welcome,
                OnboardingStep::Security,
                true,
                false,
            ),
            OnboardingStepStatus::Completed
        );
        assert_eq!(
            onboarding_step_status(
                OnboardingStep::Security,
                OnboardingStep::Security,
                true,
                false,
            ),
            OnboardingStepStatus::Current
        );
        assert_eq!(
            onboarding_step_status(
                OnboardingStep::Security,
                OnboardingStep::Welcome,
                true,
                false,
            ),
            OnboardingStepStatus::PendingReachable
        );
        assert_eq!(
            onboarding_step_status(OnboardingStep::Import, OnboardingStep::Welcome, true, false),
            OnboardingStepStatus::PendingBlocked
        );
        assert_eq!(
            onboarding_step_status(
                OnboardingStep::Finish,
                OnboardingStep::Security,
                true,
                false,
            ),
            OnboardingStepStatus::PendingBlocked
        );
        assert_eq!(
            onboarding_step_status(OnboardingStep::Import, OnboardingStep::Security, true, true),
            OnboardingStepStatus::PendingReachable
        );
    }

    #[gpui_kit::test]
    fn portable_stepper_blocks_steps_after_security_until_vault_is_ready(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            miaominal_settings::sync_component_theme(cx);
        });

        let steps = OnboardingStep::steps(true);
        let (handle, harness) = crate::ui::windowing::open_test_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(960.0), px(640.0)),
                ))),
                ..Default::default()
            },
            cx,
            |_, cx| {
                cx.new(|_| OnboardingStepperHarness {
                    active_step: OnboardingStep::Welcome,
                    steps,
                    portable_vault_ready: false,
                    base_font: 14.0,
                    selection_count: 0,
                })
            },
        );

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("onboarding-stepper").visible());

            // Locked steps after Security reject clicks before the vault is ready.
            window.click("onboarding-step-import", cx);
            window.click("onboarding-step-finish", cx);
            assert_eq!(harness.read(cx).active_step, OnboardingStep::Welcome);
            assert_eq!(harness.read(cx).selection_count, 0);

            // Clicking current step is also a no-op.
            window.click("onboarding-step-welcome", cx);
            assert_eq!(harness.read(cx).active_step, OnboardingStep::Welcome);
            assert_eq!(harness.read(cx).selection_count, 0);

            // Reachable step (Security) can be selected directly.
            window.click("onboarding-step-security", cx);
            assert_eq!(harness.read(cx).active_step, OnboardingStep::Security);
            assert_eq!(harness.read(cx).selection_count, 1);

            // Steps after Security remain blocked while the vault is not unlocked.
            window.click("onboarding-step-import", cx);
            assert_eq!(harness.read(cx).active_step, OnboardingStep::Security);
            assert_eq!(harness.read(cx).selection_count, 1);

            // Completed steps remain clickable to navigate back.
            window.click("onboarding-step-welcome", cx);
            assert_eq!(harness.read(cx).active_step, OnboardingStep::Welcome);
            assert_eq!(harness.read(cx).selection_count, 2);

            // Unlocking the vault makes Import and Finish reachable.
            harness.update(cx, |this, cx| {
                this.portable_vault_ready = true;
                cx.notify();
            });
            window.render_frame(cx);

            window.click("onboarding-step-import", cx);
            assert_eq!(harness.read(cx).active_step, OnboardingStep::Import);
            window.click("onboarding-step-finish", cx);
            assert_eq!(harness.read(cx).active_step, OnboardingStep::Finish);
            window.click("onboarding-step-preferences", cx);
            assert_eq!(harness.read(cx).active_step, OnboardingStep::Preferences);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn onboarding_stepper_layout_adapts_cleanly_across_window_sizes(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            miaominal_settings::sync_component_theme(cx);
        });

        let steps = OnboardingStep::steps(true);
        for base_font in [14.0, 22.0] {
            for (width, height) in [(720.0, 480.0), (1040.0, 800.0)] {
                let (handle, _) = crate::ui::windowing::open_test_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Default::default(),
                            size(px(width), px(height)),
                        ))),
                        ..Default::default()
                    },
                    cx,
                    |_, cx| {
                        cx.new(|_| OnboardingStepperHarness {
                            active_step: OnboardingStep::Security,
                            steps,
                            portable_vault_ready: false,
                            base_font,
                            selection_count: 0,
                        })
                    },
                );

                cx.update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    let bounds: Vec<_> = steps
                        .iter()
                        .map(|step| {
                            let element = window.find(step_element_id(*step));
                            assert!(
                                element.visible(),
                                "step {:?} must be visible at {width}x{height} font={base_font}",
                                step
                            );
                            element.bounds()
                        })
                        .collect();

                    let first_top = f32::from(bounds[0].top());
                    for (ix, step_bounds) in bounds.iter().enumerate() {
                        assert!(
                            f32::from(step_bounds.left()) >= 0.0
                                && f32::from(step_bounds.right()) <= width + 1.0,
                            "horizontal step {ix} clipped outside {width}: {:?}",
                            step_bounds
                        );
                        assert!(
                            (f32::from(step_bounds.top()) - first_top).abs() <= 1.0,
                            "horizontal step {ix} misaligned vertically: top={:?} vs {first_top}",
                            step_bounds.top()
                        );
                        if ix > 0 {
                            assert!(
                                step_bounds.left() > bounds[ix - 1].right(),
                                "horizontal step {ix} overlaps or reorders previous step: {:?} vs {:?}",
                                bounds[ix - 1],
                                step_bounds
                            );
                        }
                    }
                })
                .unwrap();
            }
        }
    }

    #[gpui_kit::test]
    fn render_onboarding_page_drives_navigation_disclosure_and_responsive_chrome(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            miaominal_settings::sync_component_theme(cx);
        });

        let runtime = tokio::runtime::Runtime::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let settings_path = directory.path().join("settings.toml");
        let store = SettingsStore::load_with_path(settings_path).unwrap();
        let args = test_settings_args(
            directory.path(),
            &runtime,
            store,
            SettingsPersistencePort::new(|_, _| {}),
        );

        let (handle, harness) = crate::ui::windowing::open_test_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(1040.0), px(920.0)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                let settings = cx.new(|cx| {
                    SettingsController::new(
                        args,
                        CatalogQueryPort::new(Rc::new(EmptyCatalog)),
                        window,
                        cx,
                    )
                });
                cx.new(|_| OnboardingPageHarness { settings })
            },
        );
        let settings = cx.update(|cx| harness.read(cx).settings.clone());
        let sample_welcome = |cx: &mut TestAppContext, after_ms| {
            cx.background_executor
                .advance_clock(Duration::from_millis(after_ms));
            cx.update_window(handle, |_, window, cx| {
                window.simulate_next_frame(cx);
                window.render_frame(cx);
                (
                    window.find("onboarding-panorama").bounds(),
                    window.find("onboarding-welcome-title").bounds().top(),
                    window.find("onboarding-footer").bounds().top(),
                )
            })
            .unwrap()
        };
        let start = sample_welcome(cx, 0);
        let rising = sample_welcome(cx, 80);
        let settled = sample_welcome(cx, 420);
        assert_eq!(start.0, rising.0);
        assert_eq!(rising.0, settled.0);
        assert!(
            start.1 > rising.1 && rising.1 > settled.1,
            "{start:?} {rising:?} {settled:?}"
        );
        assert_eq!(start.2, rising.2);
        assert!(rising.2 > settled.2);

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            cx.set_reduce_motion(true);
            let drag_bounds = window.find("topbar-window-drag").bounds();
            assert_eq!(drag_bounds.origin, Default::default());
            assert_eq!(drag_bounds.size.width, window.viewport_size().width);
            assert_eq!(drag_bounds.size.height, px(ONBOARDING_TITLE_BAR_HEIGHT));
            assert!(window.try_find("onboarding-stepper-bar").is_none());
            assert!(window.try_find("onboarding-status").is_none());
            assert!(window.find("onboarding-panorama").visible());
            let welcome_scene = window.find("onboarding-panorama").bounds();
            assert!(window.try_find("onboarding-rail").is_none());
            assert!(window.find("onboarding-footer").visible());
            assert!(window.try_find("onboarding-back").is_none());

            let footer = window.find("onboarding-footer").bounds();
            let language = window.find("onboarding-language").bounds();
            let next = window.find("onboarding-next").bounds();
            assert!(language.right() < next.left());
            assert!(
                (f32::from(language.left() + next.right() - footer.center().x * 2.0)).abs() < 4.0
            );
            assert_eq!(
                settings.read(cx).onboarding_state().onboarding_step,
                OnboardingStep::Welcome
            );

            window.click("onboarding-next", cx);
            assert_eq!(
                settings.read(cx).onboarding_state().onboarding_step,
                OnboardingStep::Preferences
            );
            assert!(window.find("onboarding-back").visible());
            assert_eq!(
                window.find("onboarding-panorama").bounds().origin,
                welcome_scene.origin
            );
        })
        .unwrap();

        cx.update_window(handle, |_, window, cx| {
            let before = settings.read(cx).settings().seed_color.clone();
            window.click("onboarding.preferences.amber", cx);
            assert_eq!(settings.read(cx).onboarding_seed(), "#a75b23");
            window.click("onboarding-dark", cx);
            window.click("onboarding.preferences.jade", cx);
            // The latest choice is visible before the writer has run.
            assert_eq!(settings.read(cx).onboarding_seed(), "#24785d");
            assert_eq!(settings.read(cx).onboarding_theme(), ThemeId::Dark);
            assert_ne!(settings.read(cx).settings().seed_color, before);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let controller = settings.read(cx);
            let persisted = controller.settings_store.read_current().unwrap();
            assert_eq!(persisted.seed_color, "#24785d");
            assert_eq!(persisted.theme_id, ThemeId::Dark);
            assert_eq!(
                persisted.terminal_color_scheme,
                miaominal_settings::TerminalColorScheme::ThemeDefault
            );
            assert_eq!(controller.settings().seed_color, persisted.seed_color);
        });

        cx.simulate_window_resize(handle, size(px(720.0), px(480.0)));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let scene = window.find("onboarding-panorama").bounds();
            let next = window.find("onboarding-next").bounds();
            assert!(scene.top() >= px(ONBOARDING_TITLE_BAR_HEIGHT));
            assert!(next.bottom() <= window.viewport_size().height);
            assert!(window.try_find("onboarding-status").is_none());
            window.click("onboarding-preferences-advanced-toggle", cx);
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            assert_eq!(window.find("onboarding-panorama").bounds(), scene);
            assert!(window.find("onboarding-advanced-options").visible());
            window.click("onboarding-preferences-advanced-toggle", cx);
            assert!(window.try_find("onboarding-advanced-options").is_none());
        })
        .unwrap();

        cx.simulate_window_resize(handle, size(px(1040.0), px(920.0)));
        let height = |window: &mut Window| {
            window
                .find("onboarding-advanced-disclosure")
                .bounds()
                .size
                .height
        };
        let (scene, closed) = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                assert!(window.find("onboarding-status").visible());
                let footer = window.find("onboarding-footer").bounds();
                let back = window.find("onboarding-back").bounds();
                let next = window.find("onboarding-next").bounds();
                assert!(back.center().x < footer.center().x);
                assert!(next.center().x > footer.center().x);

                let scene = window.find("onboarding-panorama").bounds();
                let closed = height(window);
                cx.set_reduce_motion(false);
                window.click("onboarding-preferences-advanced-toggle", cx);
                (scene, closed)
            })
            .unwrap();
        let advance = |cx: &mut TestAppContext| {
            cx.background_executor
                .advance_clock(Duration::from_millis(130));
            cx.update_window(handle, |_, window, cx| {
                window.simulate_next_frame(cx);
                window.render_frame(cx);
                assert_eq!(window.find("onboarding-panorama").bounds(), scene);
                height(window)
            })
            .unwrap()
        };
        let opening = advance(cx);
        let opened = advance(cx);
        assert!(
            closed < opening && opening < opened,
            "{closed:?} {opening:?} {opened:?}"
        );
        cx.update_window(handle, |_, window, cx| {
            assert!(window.find("onboarding-stepper-bar").visible());
            window.click("onboarding-preferences-advanced-toggle", cx);
        })
        .unwrap();
        let closing = advance(cx);
        assert!(closed < closing && closing < opened);
        assert_eq!(advance(cx), closed);
        cx.update_window(handle, |_, window, cx| {
            cx.set_reduce_motion(true);
            window.click("onboarding-back", cx);
            assert_eq!(
                settings.read(cx).onboarding_state().onboarding_step,
                OnboardingStep::Welcome
            );
            window.render_frame(cx);
            assert!(window.try_find("onboarding-back").is_none());
            assert_eq!(
                window.find("onboarding-panorama").bounds().origin,
                scene.origin
            );

            assert!(window.try_find("onboarding-stepper-bar").is_none());
            window.click("onboarding-next", cx);
            window.click("onboarding-step-import", cx);
            assert_eq!(window.find("onboarding-panorama").bounds(), scene);
            assert_eq!(
                settings.read(cx).onboarding_state().onboarding_step,
                OnboardingStep::Import
            );

            use crate::ui::contracts::settings::ProfileImportReport;
            use miaominal_core::profile::ImportSourceKind;
            let finish_import = |count, issues: Vec<String>, cx: &mut App| {
                let callback = settings
                    .read(cx)
                    .onboarding_import_callback(settings.clone())
                    .unwrap();
                callback(
                    Some(ProfileImportReport {
                        source: ImportSourceKind::OpenSshConfig,
                        file: "config".into(),
                        imported: count,
                        names: vec![],
                        issues,
                    }),
                    cx,
                );
            };
            window.click("onboarding-openssh", cx);
            assert!(settings.read(cx).onboarding_state().importing);
            let cancel = settings
                .read(cx)
                .onboarding_import_callback(settings.clone())
                .unwrap();
            cancel(None, cx);
            window.render_frame(cx);
            assert!(!settings.read(cx).onboarding_state().importing);
            assert!(window.try_find("onboarding-import-report").is_none());
            assert!(window.find("onboarding-next").visible());
            window.click("onboarding-openssh", cx);
            finish_import(0, vec!["Invalid config".into()], cx);
            window.render_frame(cx);
            assert_eq!(window.find("onboarding-panorama").bounds(), scene);
            assert!(window.try_find("onboarding-next").is_none());
            assert!(window.find("onboarding-import-return").visible());
            window.click("onboarding-import-retry", cx);
            finish_import(2, vec!["Invalid entry".into()], cx);
            window.render_frame(cx);
            assert!(window.try_find("onboarding-import-retry").is_none());
            assert!(window.try_find("onboarding-next").is_none());
            window.click("onboarding-import-return", cx);
            window.click("onboarding-openssh", cx);
            finish_import(3, vec![], cx);
            window.render_frame(cx);
            assert_eq!(window.find("onboarding-panorama").bounds(), scene);
            assert!(window.try_find("onboarding-import-retry").is_none());
            window.click("onboarding-import-return", cx);
            assert_eq!(settings.read(cx).onboarding_state().imported, 5);
            window.click("onboarding-next", cx);
            assert!(window.find("onboarding-finish-enter-app").visible());
            assert_eq!(
                window.find("onboarding-panorama").bounds().origin,
                scene.origin
            );
            window.click("onboarding-step-welcome", cx);
            assert_eq!(
                settings.read(cx).onboarding_state().onboarding_step,
                OnboardingStep::Welcome
            );
            window.click("onboarding-next", cx);
            window.click("onboarding-step-finish", cx);
            cx.set_reduce_motion(false);
            window.click("onboarding-finish-enter-app", cx);
            window.render_frame(cx);
            assert!(!settings.read(cx).show_onboarding());
            assert!(!settings.read(cx).settings().should_show_onboarding());
            assert!(settings.read(cx).workspace_entrance(cx).active());
            settings.update(cx, |controller, cx| controller.open_onboarding(cx));
            cx.set_reduce_motion(true);
            window.render_frame(cx);
            assert_eq!(settings.read(cx).onboarding_state().imported, 0);
            window.click("onboarding-next", cx);
            window.click("onboarding-step-finish", cx);
            window.click("onboarding-finish-enter-app", cx);
            assert!(!settings.read(cx).workspace_entrance(cx).active());
        })
        .unwrap();
    }
}

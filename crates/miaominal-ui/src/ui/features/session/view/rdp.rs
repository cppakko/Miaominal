use crate::ui::assets::AppIcon;
use crate::ui::components::animation::{
    SHORT_FEEDBACK_DURATION, indicator_motion, render_basic_dialog, render_prompt_overlay,
};
use crate::ui::components::button::{Button, ButtonCustomVariant, mix};
use crate::ui::components::overlay_target::OverlayTarget;
use crate::ui::components::shell_tokens::space;
use crate::ui::components::tokens::color_with_alpha;
use crate::ui::components::{
    BasicDialogActionTone, ContentMotion, HintedInput, basic_dialog_action_button,
};
use crate::ui::contracts::overlay::OverlaySnapshot;
use crate::ui::features::session::controller::rdp::RdpLaunchDraft;
use crate::ui::features::session::{RdpAction, SessionController};
use crate::ui::i18n;
use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::base::{
    Checkbox, CheckboxState, MotionReveal, Radio, RadioGroup, TestSupportExt as _,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable, Icon, IconName, h_flex, input::InputState,
    scroll::ScrollableElement, tooltip::Tooltip, v_flex,
};
use gpui_kit::{
    AnyElement, App, Axis, ElementId, Entity, Focusable, FontWeight, Hsla, RenderOnce,
    SharedString, Window, div, prelude::*, px, radians, rgb,
};
use miaominal_services::{RdpConnectionMode, RdpRuntimeState, RdpSessionSnapshot};
use miaominal_settings::{FontSize, scaled_line_height};

/// Keep the native radio group's single tab stop and arrow navigation for both pairs.
fn launch_choices(
    id: &'static str,
    label: &str,
    options: [(ElementId, String, Icon); 2],
    selected: usize,
    position: f32,
    on_select: impl Fn(usize, &mut App) + Clone + 'static,
) -> RadioGroup {
    let roles = miaominal_settings::current_theme().material.roles;
    let opening = id == "rdp-shortcut-open";
    RadioGroup::new(id)
        .axis(Axis::Horizontal)
        .aria_label(i18n::string(label))
        .flex()
        .flex_row()
        .w_full()
        .min_w_0()
        .gap(space(3.))
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, (key, text, icon))| {
                    let select = on_select.clone();
                    let checked = index == selected;
                    let t = if index == 0 { 1. - position } else { position };
                    let idle = if opening {
                        roles.surface_container_highest
                    } else {
                        roles.surface_container_low
                    };
                    let tint = mix(rgb(idle).into(), rgb(roles.primary_container).into(), t);
                    let ink = mix(
                        rgb(roles.on_surface_variant).into(),
                        rgb(roles.on_primary_container).into(),
                        t,
                    );
                    let radius = space(6. + 16. * t);
                    Radio::new(key)
                        .accessibility_label(text.clone())
                        .checked(checked)
                        .set_position(index + 1, 2)
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .justify_center()
                        .gap(space(8.))
                        .px(space(8.))
                        .h(space(if opening { 44. } else { 40. }))
                        .rounded_full()
                        .when(index == 0, |r| r.rounded_r(radius))
                        .when(index == 1, |r| r.rounded_l(radius))
                        .bg(tint)
                        .text_color(ink)
                        .text_size(FontSize::Heading.scaled())
                        .font_weight(if checked {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .cursor_pointer()
                        .hover(move |s| s.bg(tint.blend(ink.opacity(0.08))))
                        .active(move |s| s.bg(tint.blend(ink.opacity(0.12))))
                        .focus_visible(move |s| {
                            s.bg(rgb(roles.primary)).text_color(rgb(roles.on_primary))
                        })
                        .child(
                            div()
                                .relative()
                                .size(space(18.))
                                .flex_none()
                                .child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .opacity(1. - t)
                                        .child(icon.size(space(18.))),
                                )
                                .child(
                                    div().absolute().inset_0().opacity(t).child(
                                        Icon::new(AppIcon::Check)
                                            .size(space(18.))
                                            .rotate(radians((t - 1.) * 0.6)),
                                    ),
                                ),
                        )
                        .child(div().min_w_0().truncate().child(text))
                        .on_change(move |_, _, _, cx| select(index, cx))
                }),
        )
}

fn supporting_text(text: String, color: u32) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .text_size(FontSize::Subheading.scaled())
        .line_height(scaled_line_height(20.))
        .text_color(rgb(color))
        .child(text)
        .into_any_element()
}

fn launch_login(
    draft: &RdpLaunchDraft,
    progress: f32,
    target: OverlayTarget<SessionController>,
) -> AnyElement {
    let embedded = draft.embedded;
    let unavailable = draft.reuse_unavailable;
    let roles = miaominal_settings::current_theme().material.roles;
    let label = i18n::string("rdp.reuse_password");
    let supporting = match unavailable {
        Some(reason) => i18n::string(reason),
        None => i18n::string_args("rdp.reuse_supporting", &[("user", &draft.username)]),
    };
    let enabled = unavailable.is_none();
    if embedded && !enabled {
        return h_flex()
            .w_full()
            .items_start()
            .gap(space(10.))
            .px(space(4.))
            .text_color(rgb(roles.on_surface_variant))
            .child(Icon::new(gpui_kit::assets::IconName::User).size(space(18.)))
            .child(div().flex_1().min_w_0().child(supporting_text(
                format!("{}\n{}", i18n::string("rdp.launch_sign_in"), supporting),
                roles.on_surface_variant,
            )))
            .into_any_element();
    }
    let checked = enabled && draft.reuse;
    // Password reuse is an opt-in for this launch, including the embedded client.
    Checkbox::new("rdp-reuse-password")
        .accessibility_label(label.clone())
        .checked(checked)
        .disabled(!enabled)
        .flex()
        .w_full()
        .min_w_0()
        .gap(space(10.))
        .px(space(4.))
        .rounded(space(8.))
        .when(enabled, |row| {
            row.cursor_pointer()
                .hover(|s| s.bg(color_with_alpha(roles.on_surface, 0x10)))
                .focus_visible(|s| s.bg(rgb(roles.secondary_container)))
                .tooltip(move |window, cx| {
                    Tooltip::new(i18n::string(if embedded {
                        "rdp.desktop.shortcut_login"
                    } else {
                        "rdp.password_hint"
                    }))
                    .build(window, cx)
                })
        })
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .mt(space(1.))
                .rounded(space(5.))
                .size(space(18.))
                .bg(mix(
                    color_with_alpha(roles.on_surface, if enabled { 0x45 } else { 0x1f }).into(),
                    rgb(roles.primary).into(),
                    progress,
                ))
                .when(progress > 0., |box_| {
                    box_.opacity(0.65 + 0.35 * progress).child(
                        Icon::new(AppIcon::Check)
                            .size(space(8. + 7. * progress))
                            .text_color(rgb(roles.on_primary)),
                    )
                }),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(FontSize::Heading.scaled())
                        .line_height(scaled_line_height(20.))
                        .text_color(if enabled {
                            rgb(roles.on_surface)
                        } else {
                            color_with_alpha(roles.on_surface, 0x61)
                        })
                        .child(label),
                )
                .child(supporting_text(supporting, roles.on_surface_variant)),
        )
        .on_change(move |value, _, _, cx| {
            target.update(cx, |owner, cx| {
                owner.set_rdp_launch(None, Some(value == CheckboxState::Checked), cx)
            });
        })
        .into_any_element()
}

#[derive(IntoElement)]
struct LaunchPort {
    input: Entity<InputState>,
    invalid: bool,
}

impl RenderOnce for LaunchPort {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let roles = miaominal_settings::current_theme().material.roles;
        let (fill, ink) = if self.invalid {
            (roles.error_container, roles.on_error_container)
        } else if self.input.focus_handle(cx).is_focused(window) {
            (roles.primary_container, roles.on_primary_container)
        } else {
            (roles.surface_container_low, roles.on_surface)
        };
        h_flex()
            .w_full()
            .mt(space(6.))
            .justify_between()
            .text_size(FontSize::Heading.scaled())
            .text_color(rgb(roles.on_surface))
            .child(i18n::string("rdp.port_label"))
            .child(
                div()
                    .id("rdp-port-input")
                    .test_support()
                    .w(space(116.))
                    .child(
                        HintedInput::new(&self.input)
                            .w_full()
                            .h(space(40.))
                            .rounded(space(12.))
                            .text_metrics(FontSize::Heading.scaled(), scaled_line_height(20.))
                            .bg(rgb(fill))
                            .text_color(rgb(ink)),
                    ),
            )
    }
}

fn launch_details(
    draft: &RdpLaunchDraft,
    input: Option<Entity<InputState>>,
    invalid: bool,
    mode_position: f32,
    target: OverlayTarget<SessionController>,
) -> AnyElement {
    let direct = draft.mode == RdpConnectionMode::Direct;
    let roles = miaominal_settings::current_theme().material.roles;
    let modes = launch_choices(
        "rdp-mode",
        "rdp.mode_label",
        [
            (
                "rdp-mode-tunnel".into(),
                i18n::string("rdp.tunnel"),
                Icon::new(AppIcon::Lock),
            ),
            (
                "rdp-mode-direct".into(),
                i18n::string("rdp.direct"),
                Icon::new(IconName::ArrowRight),
            ),
        ],
        usize::from(direct),
        mode_position,
        move |index, cx| {
            let mode = if index == 0 {
                RdpConnectionMode::SshTunnel
            } else {
                RdpConnectionMode::Direct
            };
            target.update(cx, |owner, cx| owner.set_rdp_launch(Some(mode), None, cx));
        },
    );
    let hint = if invalid {
        i18n::string("rdp.port_invalid")
    } else if direct {
        i18n::string_args("rdp.direct_supporting", &[("host", &draft.host)])
    } else {
        i18n::string_args("rdp.tunnel_supporting", &[("target", &draft.ssh_target)])
    };
    v_flex()
        .w_full()
        .min_w_0()
        .px(space(14.))
        .pb(space(14.))
        .gap(space(8.))
        .child(modes)
        .child(ContentMotion::fields(
            "rdp-route-hint",
            if invalid { 2 } else { usize::from(direct) },
            supporting_text(
                hint,
                if invalid {
                    roles.error
                } else {
                    roles.on_surface_variant
                },
            ),
        ))
        .when_some(input, |section, input| {
            section.child(LaunchPort { input, invalid })
        })
        .into_any_element()
}

fn launch_settings(
    reveal: f32,
    reduced: bool,
    mode_position: f32,
    draft: &RdpLaunchDraft,
    port: Option<u16>,
    input: Option<Entity<InputState>>,
    target: OverlayTarget<SessionController>,
) -> AnyElement {
    let roles = miaominal_settings::current_theme().material.roles;
    let expanded = draft.expanded || port.is_none();
    let direct = draft.mode == RdpConnectionMode::Direct;
    let title = if expanded {
        i18n::string("rdp.launch_settings")
    } else {
        format!(
            "{} · {}",
            i18n::string(if direct { "rdp.direct" } else { "rdp.tunnel" }),
            port.unwrap_or_default()
        )
    };
    let action = i18n::string(if expanded {
        "rdp.launch_collapse"
    } else {
        "rdp.launch_edit"
    });
    let toggle = target.clone();
    v_flex()
        .w_full()
        .min_w_0()
        .rounded(space(18.))
        .bg(rgb(roles.surface_container_highest))
        .child(
            Button::new("rdp-launch-settings")
                .ghost()
                .border_0()
                .rounded(px(18.))
                .p_0()
                .w_full()
                .h(space(56.))
                .aria_expanded(expanded)
                .accessibility_label(format!("{title} · {action}"))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .px(space(16.))
                        .gap(space(10.))
                        .text_size(FontSize::Heading.scaled())
                        .text_color(rgb(roles.on_surface))
                        .child(
                            (if direct {
                                Icon::new(IconName::ArrowRight)
                            } else {
                                Icon::new(AppIcon::Lock)
                            })
                            .size(space(20.))
                            .text_color(rgb(roles.on_surface_variant)),
                        )
                        .child(div().flex_1().min_w_0().child(ContentMotion::row(
                            "rdp-summary",
                            usize::from(expanded),
                            div().truncate().child(title),
                        )))
                        .child(
                            h_flex()
                                .flex_none()
                                .gap(space(4.))
                                .text_color(rgb(roles.primary))
                                .child(action)
                                .child(
                                    Icon::new(AppIcon::ChevronDown)
                                        .rotate(radians(-std::f32::consts::PI * reveal))
                                        .size(space(18.)),
                                ),
                        ),
                )
                .on_click(move |_, _, cx| {
                    toggle.update(cx, |owner, cx| owner.toggle_rdp_settings(cx));
                }),
        )
        .when(expanded || reveal > 0., |section| {
            let details = launch_details(draft, input, port.is_none(), mode_position, target);
            if reduced {
                return section.child(details);
            }
            section.child(MotionReveal::new(
                "rdp-details-reveal",
                reveal,
                div()
                    .w_full()
                    .opacity(reveal)
                    .child(details)
                    .into_any_element(),
            ))
        })
        .into_any_element()
}

#[derive(IntoElement)]
struct LaunchBody {
    draft: RdpLaunchDraft,
    input: Option<Entity<InputState>>,
    port: Option<u16>,
    compact: bool,
    target: OverlayTarget<SessionController>,
}

impl RenderOnce for LaunchBody {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            draft,
            input,
            port,
            compact,
            target,
        } = self;
        let expanded = draft.expanded || port.is_none();
        let reveal = transition(
            "rdp-expand",
            if expanded { 1f32 } else { 0. },
            Transition::new(std::time::Duration::from_millis(260))
                .easing(cx.theme().motion_tokens().easing_move.clone()),
            window,
            cx,
        )
        .clamp(0., 1.);
        let mode_position = transition(
            "rdp-route",
            if draft.mode == RdpConnectionMode::Direct {
                1f32
            } else {
                0.
            },
            indicator_motion(cx),
            window,
            cx,
        )
        .clamp(0., 1.);
        #[cfg(feature = "embedded-rdp")]
        let client_position = transition(
            "rdp-client",
            if draft.embedded { 0f32 } else { 1. },
            indicator_motion(cx),
            window,
            cx,
        )
        .clamp(0., 1.);
        let reuse = transition(
            "rdp-reuse",
            if draft.reuse { 1f32 } else { 0. },
            Transition::new(SHORT_FEEDBACK_DURATION),
            window,
            cx,
        )
        .clamp(0., 1.);
        let settings = launch_settings(
            reveal,
            cx.reduce_motion(),
            mode_position,
            &draft,
            port,
            input,
            target.clone(),
        );
        let body = v_flex()
            .w_full()
            .min_w_0()
            .gap(space(if compact { 10. } else { 16. }));
        #[cfg(feature = "embedded-rdp")]
        let body = {
            let client = target.clone();
            let key = |i: usize| {
                ElementId::from((ElementId::from("rdp-shortcut-open"), format!("item-{i}")))
            };
            body.child(launch_choices(
                "rdp-shortcut-open",
                "rdp.desktop.open_mode",
                [
                    (
                        key(0),
                        i18n::string("rdp.desktop.embedded"),
                        Icon::new(AppIcon::LaptopMinimal),
                    ),
                    (
                        key(1),
                        i18n::string("rdp.desktop.external_client"),
                        Icon::new(IconName::ExternalLink),
                    ),
                ],
                usize::from(!draft.embedded),
                client_position,
                move |index, cx| {
                    client.update(cx, |owner, cx| owner.select_rdp_client(index == 0, cx));
                },
            ))
        };
        body.child(settings).child(ContentMotion::fields(
            "rdp-login-change",
            usize::from(!draft.embedded),
            launch_login(&draft, reuse, target),
        ))
    }
}

pub(in crate::ui::features::session) fn launch_overlay(
    entity: Entity<SessionController>,
    revision: u64,
    closing: Option<(RdpLaunchDraft, Option<Entity<InputState>>, Option<u16>)>,
) -> OverlaySnapshot {
    let target = OverlayTarget::new(entity.clone(), move |owner| {
        owner.is_rdp_launch_current(revision)
    });
    let dismiss = target.clone();
    let submit = target.clone();
    OverlaySnapshot::new(
        "rdp-launch",
        revision,
        move |exit, height, cx| {
            let (draft, input, port) = if let Some(closing) = &closing {
                closing.clone()
            } else {
                let owner = entity.read(cx);
                let Some(draft) = owner.rdp_launch_draft() else {
                    return div().into_any_element();
                };
                (draft, owner.rdp_port_input(), owner.rdp_launch_port(cx))
            };
            let roles = miaominal_settings::current_theme().material.roles;
            // Keep the editable port and footer in view on short windows and at larger UI scales.
            let compact = px(height) < scaled_line_height(610.);
            let gap = space(if compact { 12. } else { 24. });
            let name = draft.name.clone();
            let body = LaunchBody {
                draft,
                input,
                port,
                compact,
                target: target.clone(),
            };
            let primary = Hsla::from(rgb(roles.primary));
            let on_primary = Hsla::from(rgb(roles.on_primary));
            let cancel = target.clone();
            let launch = target.clone();
            let actions = h_flex()
                .w_full()
                .flex_none()
                .gap(space(8.))
                .justify_end()
                .child(
                    basic_dialog_action_button(
                        "rdp-launch-cancel",
                        i18n::string("dialogs.common.cancel"),
                        BasicDialogActionTone::Default,
                    )
                    .text_size(FontSize::Heading.scaled())
                    .min_w(space(72.))
                    .h(space(40.))
                    .on_click(move |_, _, cx| {
                        cancel.update(cx, |owner, cx| owner.dismiss_rdp_launch(cx));
                    }),
                )
                .child(
                    Button::new("rdp-launch-submit")
                        .custom(
                            ButtonCustomVariant::new(cx)
                                .color(primary)
                                .foreground(on_primary)
                                .hover(primary.blend(on_primary.opacity(0.08)))
                                .active(primary.blend(on_primary.opacity(0.12))),
                        )
                        .map(|b| {
                            if port.is_some() {
                                b.bg(primary).text_color(on_primary)
                            } else {
                                b.bg(color_with_alpha(roles.on_surface, 0x1f))
                                    .text_color(color_with_alpha(roles.on_surface, 0x61))
                            }
                        })
                        .text_size(FontSize::Heading.scaled())
                        .border_0()
                        .rounded_full()
                        .label(i18n::string("rdp.connect"))
                        .min_w(space(88.))
                        .h(space(40.))
                        .disabled(port.is_none())
                        .on_click(move |_, _, cx| {
                            launch.update(cx, |owner, cx| owner.submit_rdp_launch(cx));
                        }),
                );
            let header = v_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .text_center()
                .when(!compact, |header| {
                    header.child(
                        Icon::new(AppIcon::Rdp)
                            .size(space(28.))
                            .text_color(rgb(roles.primary)),
                    )
                })
                .child(
                    div()
                        .when(!compact, |title| title.mt(space(14.)))
                        .text_size(FontSize::DisplayLarge.scaled())
                        .line_height(scaled_line_height(32.))
                        .child(i18n::string("rdp.launch_title")),
                )
                .child(
                    div()
                        .w_full()
                        .mt(space(6.))
                        .text_color(rgb(roles.on_surface_variant))
                        .text_size(FontSize::Heading.scaled())
                        .line_height(scaled_line_height(20.))
                        .child(name),
                );
            let content = v_flex().w_full().min_w_0().gap(gap).child(header).child(
                div()
                    .id(("rdp-body", revision as usize))
                    .w_full()
                    .child(body),
            );
            let panel = v_flex()
                .w_full()
                .min_w_0()
                .max_w(space(400.))
                .mx_auto()
                .max_h(px((height - 24.).max(1.)))
                .px(space(24.))
                .py(space(if compact { 16. } else { 24. }))
                .gap(gap)
                .rounded(space(28.))
                .bg(rgb(roles.surface_container_high))
                .text_color(rgb(roles.on_surface))
                .child(
                    div()
                        .w_full()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .child(content),
                )
                .child(actions);
            render_prompt_overlay(
                div().w_full().px_4().child(panel).into_any_element(),
                "rdp-launch-dialog",
                exit,
            )
        },
        move |_, cx| {
            dismiss.update(cx, |owner, cx| owner.dismiss_rdp_launch(cx));
        },
    )
    .with_submit(move |_, cx| {
        submit.update(cx, |owner, cx| owner.submit_rdp_launch(cx));
    })
}

impl SessionController {
    /// Footer status-center section: the remote desktops this window launched, with their
    /// commands. `None` when there are none, so the center shows notifications only.
    pub(in crate::ui) fn render_rdp_status_section(
        &self,
        entity: Entity<Self>,
    ) -> Option<AnyElement> {
        let sessions = self.rdp_sessions();
        if sessions.is_empty() {
            return None;
        }
        let roles = miaominal_settings::current_theme().material.roles;
        let has_ended = sessions.iter().any(|runtime| !runtime.state().is_active());
        let clear = entity.clone();
        Some(
            v_flex()
                .id("rdp-panel")
                .test_support()
                .w_full()
                .gap_2()
                .text_color(rgb(roles.on_surface))
                .child(
                    h_flex()
                        .w_full()
                        .min_h(px(32.0))
                        .px_2()
                        .justify_between()
                        .child(crate::ui::components::notifications::section_label(
                            i18n::string("rdp.title"),
                            roles,
                        ))
                        .when(has_ended, |row| {
                            row.child(
                                Button::new("rdp-clear-ended")
                                    .label(i18n::string("rdp.clear_ended"))
                                    .ghost()
                                    .compact()
                                    .rounded(px(20.0))
                                    .on_click(move |_, _, cx| {
                                        clear.update(cx, |owner, cx| owner.clear_ended_rdp(cx));
                                    }),
                            )
                        }),
                )
                .child(
                    // The popover has no definite height, so a flex-filled list would
                    // collapse to nothing; the list sizes to its rows and scrolls past a limit.
                    div()
                        .id("rdp-panel-list")
                        .w_full()
                        .max_h(px(LIST_MAX_HEIGHT))
                        .overflow_y_scrollbar()
                        .child(
                            v_flex().gap_1().children(
                                sessions
                                    .iter()
                                    .map(|runtime| self.render_rdp_row(&entity, runtime, roles)),
                            ),
                        ),
                )
                .into_any_element(),
        )
    }

    /// One remote desktop: a status dot, its name, a one-line summary and the main actions.
    /// Technical detail (port mapping, keep-tunnel, explanations, log) sits behind Details.
    fn render_rdp_row(
        &self,
        entity: &Entity<Self>,
        runtime: &RdpSessionSnapshot,
        roles: miaominal_settings::theme::Md3Roles,
    ) -> AnyElement {
        let id = runtime.id().to_string();
        let tunnel = runtime.mode() == RdpConnectionMode::SshTunnel;
        let running = runtime.state().is_active();
        let failed = matches!(runtime.state(), RdpRuntimeState::Failed(_));
        let ready = runtime.local_port().is_some()
            && !matches!(runtime.state(), RdpRuntimeState::Reconnecting);
        let details_open = self.is_rdp_log_open(&id);

        // Summary: state, then the one fact that changes what happens next.
        let mut summary = super::super::controller::rdp::status(runtime);
        if failed {
            // The full error is in the log under Details.
            summary = i18n::string("rdp.failed_short");
        } else if running && tunnel {
            if runtime.keep_tunnel() {
                summary = format!("{summary} · {}", i18n::string("rdp.held"));
            } else if let Some(seconds) = runtime.release_in() {
                let release =
                    i18n::string_args("rdp.release_in", &[("seconds", &seconds.to_string())]);
                summary = format!("{summary} · {release}");
            }
        }
        let dot = if failed {
            roles.error
        } else if running {
            roles.primary
        } else {
            roles.outline
        };

        let action = |key: &'static str, label: String, enabled: bool, action: RdpAction| {
            let entity = entity.clone();
            let id = id.clone();
            Button::new(SharedString::from(format!("rdp-{key}-{id}")))
                .label(label)
                .ghost()
                .compact()
                .disabled(!enabled)
                .on_click(move |_, _, cx| {
                    entity.update(cx, |owner, cx| owner.rdp_action(&id, action, cx));
                })
        };
        let mut buttons = h_flex().flex_wrap().gap_1();
        if running && tunnel {
            buttons = buttons
                .child(action(
                    "reopen",
                    i18n::string("rdp.reopen"),
                    ready,
                    RdpAction::Reopen,
                ))
                .child(action(
                    "stop",
                    i18n::string("rdp.disconnect"),
                    true,
                    RdpAction::Disconnect,
                ));
        } else if !running {
            buttons = buttons
                .child(action(
                    "restart",
                    i18n::string("rdp.reconnect"),
                    true,
                    RdpAction::Reconnect,
                ))
                .child(action(
                    "remove",
                    i18n::string("rdp.remove"),
                    true,
                    RdpAction::Remove,
                ));
        }
        let toggle_entity = entity.clone();
        let toggle_id = id.clone();
        buttons = buttons.child(
            Button::new(SharedString::from(format!("rdp-log-{id}")))
                .label(i18n::string(if details_open {
                    "rdp.hide_log"
                } else {
                    "rdp.show_log"
                }))
                .ghost()
                .compact()
                .on_click(move |_, _, cx| {
                    toggle_entity.update(cx, |owner, cx| owner.toggle_rdp_log(&toggle_id, cx));
                }),
        );

        let details = details_open.then(|| {
            let mut lines = Vec::new();
            if let Some(port) = runtime.local_port() {
                let host = if runtime.local_host().is_empty() {
                    "127.0.0.1"
                } else {
                    runtime.local_host()
                };
                let target = runtime.remote_host();
                let target = if target.contains(':') {
                    format!("[{target}]")
                } else {
                    target.to_owned()
                };
                lines.push(format!(
                    "{host}:{port} → {target}:{}",
                    runtime.remote_port()
                ));
            }
            if runtime.client_handed_off() {
                lines.push(i18n::string("rdp.handed_off"));
            }
            v_flex()
                .w_full()
                .gap_1()
                .pt_1()
                .text_xs()
                .text_color(rgb(roles.on_surface_variant))
                .children(lines.into_iter().map(|line| div().child(line)))
                .when(running && tunnel, |details| {
                    details.child(h_flex().child(action(
                        "hold",
                        i18n::string(if runtime.keep_tunnel() {
                            "rdp.release_hold"
                        } else {
                            "rdp.hold"
                        }),
                        true,
                        RdpAction::ToggleHold,
                    )))
                })
                .when(!runtime.log().is_empty(), |details| {
                    details.child(
                        div()
                            .id(SharedString::from(format!("rdp-log-lines-{id}")))
                            .max_h(px(LOG_MAX_HEIGHT))
                            .overflow_y_scrollbar()
                            .child(v_flex().gap_1().children(
                                runtime.log().iter().map(|line| div().child(line.clone())),
                            )),
                    )
                })
        });

        v_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_1()
            .rounded(px(ROW_RADIUS))
            .bg(rgb(roles.surface_container_high))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(div().flex_none().size(px(8.0)).rounded_full().bg(rgb(dot)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::NORMAL)
                            .child(runtime.profile_name().to_string()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(rgb(roles.on_surface_variant))
                            .child(i18n::string(if tunnel {
                                "rdp.tunnel"
                            } else {
                                "rdp.direct"
                            })),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(rgb(if failed {
                        roles.error
                    } else {
                        roles.on_surface_variant
                    }))
                    .child(summary),
            )
            .when(runtime.reopen_required(), |row| {
                row.child(
                    div()
                        .text_sm()
                        .text_color(rgb(roles.error))
                        .child(i18n::string("rdp.port_changed")),
                )
            })
            .child(buttons)
            .children(details)
            .into_any_element()
    }
}

/// Matches the notification history entries below the section.
const ROW_RADIUS: f32 = 18.0;
/// Session list height before it scrolls, leaving room for notifications below.
const LIST_MAX_HEIGHT: f32 = 240.0;
const LOG_MAX_HEIGHT: f32 = 160.0;

pub(in crate::ui::features::session) fn confirmation_overlay(
    entity: Entity<SessionController>,
    revision: u64,
) -> OverlaySnapshot {
    let target = OverlayTarget::new(entity, move |owner| {
        owner.is_rdp_confirmation_current(revision)
    });
    let dismiss = target.clone();
    let submit = target.clone();
    OverlaySnapshot::new(
        "rdp-disconnect",
        revision,
        move |exit, _, _| {
            let confirm = target.clone();
            let cancel = target.clone();
            render_basic_dialog(
                "rdp-confirm-dialog",
                i18n::string("rdp.confirm_title"),
                Some(i18n::string("rdp.confirm_message")),
                None,
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        basic_dialog_action_button(
                            "rdp-confirm-cancel",
                            i18n::string("dialogs.common.cancel"),
                            BasicDialogActionTone::Default,
                        )
                        .on_click(move |_, _, cx| {
                            cancel.update(cx, |owner, cx| owner.finish_rdp_confirmation(false, cx));
                        }),
                    )
                    .child(
                        basic_dialog_action_button(
                            "rdp-confirm-disconnect",
                            i18n::string("rdp.disconnect"),
                            BasicDialogActionTone::Destructive,
                        )
                        .on_click(move |_, _, cx| {
                            confirm.update(cx, |owner, cx| owner.finish_rdp_confirmation(true, cx));
                        }),
                    )
                    .into_any_element(),
                exit,
            )
        },
        move |_, cx| {
            dismiss.update(cx, |owner, cx| owner.finish_rdp_confirmation(false, cx));
        },
    )
    .with_submit(move |_, cx| {
        submit.update(cx, |owner, cx| owner.finish_rdp_confirmation(true, cx));
    })
}

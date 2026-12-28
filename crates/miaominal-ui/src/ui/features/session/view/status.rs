use super::super::controller::{MAX_RECONNECT_ATTEMPTS, SshProgress, reconnect_delay};
use crate::ui::assets::AppIcon;
use crate::ui::components::animation::{
    BasicDialogConfig, list_enter_animation, render_basic_dialog_with_config,
    status_indicator_animation_id,
};
use crate::ui::components::button::Button;
use crate::ui::components::connection;
use crate::ui::components::icon_button;
use crate::ui::components::shell_tokens::{ShellMetrics, space};
use crate::ui::components::tokens::color_with_alpha;
use crate::ui::components::{
    BasicDialogActionTone, BasicDialogHeaderAlignment, BasicDialogIcon, basic_dialog_action_button,
};
use crate::ui::components::{
    EditorFooterActionTone, editor_footer_button, fab_icon_button, md3_spinner,
};
use crate::ui::contracts::workspace::TabKindTag;
use crate::ui::contracts::{AppCommand, SessionTabDescriptor, TabId, TabOpenRequest};
use crate::ui::features::session::{
    SessionConnectionState, SessionController, SessionFailureStatus, SessionPurpose,
    SessionTabState,
};
use crate::ui::i18n;
use gpui_kit::AnimationExt as _;
use gpui_kit::Window;
use gpui_kit::component::Disableable;
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::{Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::{Context, FontWeight, IntoElement, SharedString, Styled, div, prelude::*, px, rgb};
use miaominal_core::profile::SessionProfile;

mod reconnect;

struct SessionFailureView {
    title: String,
    summary: String,
    error: String,
    failure_status: Option<SessionFailureStatus>,
    profile_id: String,
    purpose: SessionPurpose,
    tab_id: TabId,
}

// The worker joins anyhow contexts with ": ". Promote the final cause for
// single-line failures without splitting host:port, IPv6 or multiline output.
fn opening_error_lines(error: &str) -> (&str, Option<&str>) {
    if !error.contains('\n')
        && let Some((context, cause)) = error.rsplit_once(": ")
        && context.contains("failed")
        && !cause.trim().is_empty()
    {
        return (cause, Some(context));
    }
    (error, None)
}

pub(crate) fn session_summary(
    tab: &SessionTabDescriptor,
    session: &SessionTabState,
    sessions: &[SessionProfile],
) -> String {
    if let Some(profile) = sessions
        .iter()
        .find(|profile| profile.id == session.profile_id)
    {
        if profile.is_local() {
            return tab.title().to_owned();
        }
        return profile.summary();
    }

    if let Some(profile) = session.pending_profile.as_ref() {
        if profile.is_local() {
            return tab.title().to_owned();
        }
        return profile.summary();
    }

    tab.title().to_owned()
}

fn copy_error_button(
    id: SharedString,
    original_error: SharedString,
    weak: gpui_kit::WeakEntity<SessionController>,
) -> Button {
    let roles = miaominal_settings::current_theme().material.roles;
    let copy_label = SharedString::from(i18n::string("session.workspace.copy_error"));
    Button::new(id)
        .ghost()
        .size(space(32.))
        .rounded_full()
        .self_center()
        .flex_shrink_0()
        .p_0()
        .accessibility_label(copy_label.clone())
        .tooltip(copy_label)
        .child(
            Icon::new(AppIcon::Copy)
                .size(space(16.))
                .text_color(rgb(roles.on_surface_variant)),
        )
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                original_error.to_string(),
            ));
            let _ = weak.update(cx, |_, cx| {
                cx.emit(AppCommand::Feedback(i18n::string(
                    "session.workspace.error_copied",
                )));
            });
        })
}

impl SessionController {
    fn hide_preserved_history_popup(&mut self, tab_id: TabId, cx: &mut Context<Self>) {
        let Some(mut session) = self.tab_mut(tab_id) else {
            return;
        };

        session.hide_preserved_history_popup();
        drop(session);
        cx.notify();
    }

    pub(crate) fn reconnect_session_tab(
        &mut self,
        tab_id: TabId,
        profile_id: &str,
        write_marker: bool,
        cx: &mut Context<Self>,
    ) {
        let profile = self
            .profiles()
            .iter()
            .find(|profile| profile.id == profile_id)
            .cloned();

        if let Some(mut session) = self.tab_mut(tab_id)
            && let Some(profile) = profile
        {
            session.commands = None;
            session.pending_profile = Some(profile);
            session.set_connection_state(SessionConnectionState::Connecting);
            session.reconnect_attempt = 0;
            if let Some(progress) = &session.ssh_progress {
                cx.emit(AppCommand::TabStatusChanged {
                    tab_id,
                    status: progress.label(),
                });
            }
            if write_marker {
                session.terminal.push_text(&format!(
                    "{}\r\n",
                    i18n::string("session.terminal.reconnecting_marker")
                ));
            }
        }

        cx.notify();
    }

    pub(crate) fn render_session_placeholder(
        &self,
        tab: &SessionTabDescriptor,
        rounded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let (summary, profile_id, purpose, connection_state) = {
            let session = self.tab(tab.id())?;
            if tab.kind() == TabKindTag::Session
                && session.purpose == SessionPurpose::Terminal
                && let Some(progress) = &session.ssh_progress
            {
                if progress.reconnecting {
                    return self.render_ssh_reconnect(tab.id(), &session, progress, window, cx);
                }
                let details = match &session.connection_state {
                    SessionConnectionState::Connecting | SessionConnectionState::Ready => None,
                    SessionConnectionState::Failed { error, .. } if session.shows_ssh_failure() => {
                        Some(self.opening_error_details(tab.id(), &session.profile_id, error, cx))
                    }
                    _ => return None,
                };
                return connection::render(
                    tab.id(),
                    &connection::Progress::workspace(
                        progress.started,
                        progress.finished,
                        || progress.label(),
                        progress.stage.phase == miaominal_ssh::SessionPhase::Failed,
                        progress.retry,
                    )?,
                    || session_summary(tab, &session, &self.profiles()),
                    details,
                    if rounded {
                        connection::Mask::Rounded
                    } else {
                        connection::Mask::Square
                    },
                    window,
                    cx,
                );
            }
            if !session.uses_blocking_placeholder() {
                return None;
            }
            (
                session_summary(tab, &session, &self.profiles()),
                session.profile_id.clone(),
                session.purpose,
                session.connection_state.clone(),
            )
        };

        match connection_state {
            SessionConnectionState::Connecting => Some(self.render_session_connecting_surface(
                if purpose == SessionPurpose::PortForwarding {
                    i18n::string("session.workspace.connecting_forwarding_rule")
                } else {
                    i18n::string("session.workspace.connecting_to_host")
                },
                tab.status().to_owned().into(),
                summary.into(),
                rounded,
            )),
            SessionConnectionState::Failed { error, status } => {
                Some(self.render_session_failure_surface(
                    SessionFailureView {
                        title: if purpose == SessionPurpose::PortForwarding {
                            i18n::string("session.workspace.forwarding_connection_failed")
                        } else {
                            i18n::string("session.workspace.connection_failed")
                        },
                        summary,
                        error,
                        failure_status: status,
                        profile_id,
                        purpose,
                        tab_id: tab.id(),
                    },
                    rounded,
                    cx,
                ))
            }
            SessionConnectionState::Reconnecting { error, attempt } => {
                Some(self.render_session_reconnecting_surface(
                    summary,
                    error,
                    attempt,
                    tab.id(),
                    rounded,
                    cx,
                ))
            }
            SessionConnectionState::Ready => None,
            SessionConnectionState::Exited { .. } => None,
            SessionConnectionState::Disconnected => Some(self.render_session_disconnected_surface(
                summary,
                profile_id,
                purpose,
                tab.id(),
                rounded,
                cx,
            )),
        }
    }

    fn opening_error_details(
        &self,
        tab_id: TabId,
        profile_id: &str,
        error: &str,
        cx: &Context<Self>,
    ) -> gpui_kit::AnyElement {
        use gpui_kit::component::scroll::ScrollableElement;
        let roles = miaominal_settings::current_theme().material.roles;
        let retry_owner = cx.entity().downgrade();
        let available = self.profiles().iter().any(|p| p.id == profile_id);
        let profile_id = profile_id.to_owned();

        let copy = copy_error_button(
            SharedString::from(format!("ssh-copy-error-{tab_id}")),
            error.to_owned().into(),
            cx.entity().downgrade(),
        );
        let retry = editor_footer_button(
            SharedString::from(format!("session-reconnect-{tab_id}")),
            i18n::string("session.workspace.retry"),
            Some(AppIcon::Rotate),
            EditorFooterActionTone::Primary,
            cx,
            move |_, cx| {
                let _ = retry_owner.update(cx, |controller, cx| {
                    if controller.shows_ssh_failure(tab_id) {
                        controller.reconnect_session_tab(tab_id, &profile_id, false, cx);
                    }
                });
            },
        )
        .flex_shrink_0()
        .min_w(space(104.))
        .disabled(!available);

        let (cause, context) = opening_error_lines(error);
        let message = v_flex()
            .w_full()
            .gap(space(3.))
            .text_left()
            .child(
                div()
                    .w_full()
                    .text_size(space(14.))
                    .line_height(space(21.))
                    .text_color(rgb(roles.on_surface))
                    .font_weight(FontWeight::MEDIUM)
                    .child(cause.to_owned()),
            )
            .when_some(context, |this, context| {
                this.child(
                    div()
                        .w_full()
                        .text_size(space(13.))
                        .line_height(space(19.))
                        .text_color(rgb(roles.on_surface_variant))
                        .child(context.to_owned()),
                )
            });
        v_flex()
            .w_full()
            .max_w(space(416.))
            .min_w_0()
            .min_h_0()
            .items_center()
            .gap(space(18.))
            .child(
                h_flex()
                    .w_full()
                    .min_h_0()
                    .items_stretch()
                    .pl(space(16.))
                    .pr(space(10.))
                    .rounded(space(14.))
                    .bg(rgb(roles.surface_container))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h(space(56.))
                            .justify_center()
                            .h_auto()
                            .pr(space(10.))
                            .py(space(12.))
                            .max_h(space(128.))
                            .overflow_y_scrollbar()
                            .id(("ssh-error-message", tab_id.raw()))
                            .child(message),
                    )
                    .child(copy),
            )
            .child(retry)
            .into_any_element()
    }

    pub(crate) fn render_session_history_banner(
        &self,
        tab: &SessionTabDescriptor,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let (summary, popup_hidden, profile_id, purpose, connection_state) = {
            let session = self.tab(tab.id())?;
            if !session.preserves_terminal_history() {
                return None;
            }
            if !session.preserved_history_popup_hidden()
                && let SessionConnectionState::Failed { error, .. } = &session.connection_state
                && let Some(progress) = session.ssh_progress.as_ref().filter(|p| p.reconnecting)
            {
                let profiles = self.profiles();
                return Some(
                    reconnect::Notice {
                        tab_id: tab.id(),
                        owner: cx.entity().downgrade(),
                        profile_id: profiles
                            .iter()
                            .find(|p| p.id == session.profile_id)
                            .map(|p| p.id.clone()),
                        summary: session_summary(tab, &session, &profiles),
                        error: error.clone().into(),
                        finished: progress.finished,
                    }
                    .into_any_element(),
                );
            }
            (
                session_summary(tab, &session, &self.profiles()),
                session.preserved_history_popup_hidden(),
                session.profile_id.clone(),
                session.purpose,
                session.connection_state.clone(),
            )
        };

        match connection_state {
            SessionConnectionState::Failed { error, status } => Some(if popup_hidden {
                self.render_session_reconnect_fab(profile_id, true, tab.id(), cx)
            } else {
                self.render_session_failure_banner(
                    SessionFailureView {
                        title: i18n::string("session.workspace.connection_failed"),
                        summary,
                        error,
                        failure_status: status,
                        profile_id,
                        purpose,
                        tab_id: tab.id(),
                    },
                    cx,
                )
            }),
            SessionConnectionState::Exited { .. } | SessionConnectionState::Disconnected => {
                Some(if popup_hidden {
                    self.render_session_reconnect_fab(profile_id, false, tab.id(), cx)
                } else {
                    self.render_session_disconnected_banner(
                        summary,
                        profile_id,
                        purpose,
                        tab.id(),
                        cx,
                    )
                })
            }
            SessionConnectionState::Connecting
            | SessionConnectionState::Ready
            | SessionConnectionState::Reconnecting { .. } => None,
        }
    }

    fn render_session_disconnected_surface(
        &self,
        summary: String,
        profile_id: String,
        purpose: SessionPurpose,
        tab_id: TabId,
        rounded: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let text_muted = crate::ui::theme::palette_tone_rgb(
            material.palettes.neutral_variant,
            if material.dark { 65 } else { 50 },
        );
        let weak = cx.entity().downgrade();
        let is_port_forward = purpose == SessionPurpose::PortForwarding;
        let profile_exists = self.profiles().iter().any(|p| p.id == profile_id);

        div()
            .size_full()
            .when(rounded, |this| this.rounded(px(16.0)))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(roles.background))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(560.0))
                    .items_center()
                    .gap_4()
                    .px_6()
                    .py_8()
                    .child(
                        div()
                            .size(px(56.0))
                            .rounded(px(18.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(color_with_alpha(text_muted, 0x18))
                            .child(
                                Icon::new(IconName::Minus)
                                    .large()
                                    .text_color(rgb(roles.on_surface_variant)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(miaominal_settings::FontSize::Display.scaled())
                            .text_color(rgb(roles.on_surface))
                            .child(i18n::string("session.workspace.session_closed")),
                    )
                    .when(!summary.is_empty(), |this| {
                        this.child(
                            div()
                                .text_size(miaominal_settings::FontSize::Input.scaled())
                                .text_color(rgb(roles.on_surface_variant))
                                .child(summary),
                        )
                    })
                    .child(
                        h_flex()
                            .gap_3()
                            .when(!is_port_forward && profile_exists, |this| {
                                this.child(icon_button(
                                    AppIcon::Rotate,
                                    36.0,
                                    12.0,
                                    Some(roles.primary),
                                    Some(roles.on_primary),
                                    None,
                                    {
                                        let weak = weak.clone();
                                        let profile_id = profile_id.clone();
                                        move |_window, cx| {
                                            weak.update(cx, |this, cx| {
                                                let profile = this
                                                    .profiles()
                                                    .iter()
                                                    .find(|p| p.id == profile_id)
                                                    .cloned();
                                                if let Some(mut session) = this.tab_mut(tab_id)
                                                    && let Some(profile) = profile
                                                {
                                                    session.commands = None;
                                                    session.pending_profile = Some(profile);
                                                    session.set_connection_state(
                                                        SessionConnectionState::Connecting,
                                                    );
                                                    session.reconnect_attempt = 0;
                                                }
                                                cx.notify();
                                            })
                                            .ok();
                                        }
                                    },
                                ))
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_session_connecting_surface(
        &self,
        title: String,
        status: SharedString,
        summary: SharedString,
        rounded: bool,
    ) -> gpui_kit::AnyElement {
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let text_muted = crate::ui::theme::palette_tone_rgb(
            material.palettes.neutral_variant,
            if material.dark { 65 } else { 50 },
        );

        div()
            .size_full()
            .when(rounded, |this| this.rounded(px(16.0)))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(roles.background))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(560.0))
                    .items_center()
                    .gap_4()
                    .px_6()
                    .py_8()
                    .child(md3_spinner(64.0).ease(gpui_kit::linear))
                    .child(
                        div()
                            .text_size(miaominal_settings::FontSize::Display.scaled())
                            .text_color(rgb(roles.on_surface))
                            .child(title),
                    )
                    .when(!summary.is_empty(), |this| {
                        this.child(
                            div()
                                .text_size(miaominal_settings::FontSize::Input.scaled())
                                .text_color(rgb(roles.on_surface_variant))
                                .child(summary),
                        )
                    })
                    .when(!status.is_empty(), |this| {
                        this.child(
                            div()
                                .w_full()
                                .px_4()
                                .py_3()
                                .rounded(px(16.0))
                                .bg(color_with_alpha(text_muted, 0x10))
                                .child(
                                    div()
                                        .text_size(miaominal_settings::FontSize::Input.scaled())
                                        .text_color(rgb(roles.on_surface_variant))
                                        .child(status),
                                ),
                        )
                    }),
            )
            .into_any_element()
    }

    // Only the pill intercepts clicks. History stays scrollable and selectable
    // while the controller blocks writes until the shell is ready again.
    fn render_ssh_reconnect(
        &self,
        tab_id: TabId,
        session: &SessionTabState,
        progress: &SshProgress,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let reduced = cx.reduce_motion();
        let mut opacity = 1.;
        let (label, ready) = match session.connection_state {
            SessionConnectionState::Reconnecting { attempt, .. } => {
                let seconds = reconnect_delay(attempt)
                    .as_secs()
                    .saturating_sub(progress.started.elapsed().as_secs())
                    .max(1);
                let retry = i18n::string_args(
                    "session.workspace.retry_in",
                    &[("seconds", &seconds.to_string())],
                );
                (
                    format!(
                        "{} · {retry}",
                        i18n::string("session.workspace.interrupted")
                    ),
                    false,
                )
            }
            SessionConnectionState::Connecting => (progress.label(), false),
            SessionConnectionState::Ready => {
                let age = progress.finished?.elapsed().as_secs_f32();
                if age >= 1.6 {
                    return None;
                }
                if !reduced {
                    opacity = ((1.6 - age) / 0.24).min(1.);
                }
                window.request_animation_frame();
                (progress.label(), true)
            }
            _ => return None,
        };
        let accent = if !ready {
            roles.primary
        } else if material.dark {
            0x83e8be
        } else {
            0x147555
        };
        let mut pill = h_flex()
            .max_w_full()
            .h(space(44.))
            .pl(space(16.))
            .pr(space(if ready { 16. } else { 6. }))
            .gap(space(10.))
            .rounded_full()
            .shadow_md()
            .bg(rgb(roles.surface_container_highest))
            .text_color(rgb(roles.on_surface))
            .text_size(miaominal_settings::FontSize::Input.scaled())
            .when(!ready, |this| this.occlude())
            .child(if ready || reduced {
                Icon::new(if ready {
                    AppIcon::Check
                } else {
                    AppIcon::Rotate
                })
                .size(space(18.))
                .text_color(rgb(accent))
                .into_any_element()
            } else {
                md3_spinner(18.).ease(gpui_kit::linear).into_any_element()
            })
            .child(
                div()
                    .min_w(px(0.))
                    .when(!ready, |this| {
                        // Reserve space for the longest countdown so the cancel target
                        // stays under the pointer when the next phase arrives.
                        this.w(space(match i18n::current_language() {
                            miaominal_settings::AppLanguage::English => 220.,
                            miaominal_settings::AppLanguage::SimplifiedChinese => 136.,
                        }))
                    })
                    .truncate()
                    .child(LiveRegion::new(
                        SharedString::from(format!("ssh-reconnect-label-{tab_id}")),
                        label,
                    )),
            );
        if !ready {
            let attempt = session.reconnect_attempt;
            let stop = SharedString::from(i18n::string("session.workspace.stop_reconnect"));
            let weak = cx.entity().downgrade();
            pill = pill
                .when(attempt > 0, |this| {
                    this.child(
                        div()
                            .flex_shrink_0()
                            .text_color(rgb(roles.on_surface_variant))
                            .child(format!("{attempt}/{MAX_RECONNECT_ATTEMPTS}")),
                    )
                })
                .child(
                    Button::new(SharedString::from(format!("ssh-cancel-reconnect-{tab_id}")))
                        .ghost()
                        .rounded_full()
                        .size(space(32.))
                        .p_0()
                        .accessibility_label(stop.clone())
                        .tooltip(stop)
                        .child(Icon::new(AppIcon::Close).size(space(16.)))
                        .on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |controller, cx| {
                                controller.cancel_ssh_reconnect(tab_id, cx)
                            });
                        }),
                );
        }
        let overlay = div()
            .absolute()
            .bottom(space(20.))
            .left(space(8.))
            .right(space(8.))
            .flex()
            .justify_center()
            .opacity(opacity)
            .child(pill);
        if reduced {
            return Some(overlay.into_any_element());
        }
        Some(
            overlay
                .with_animation(
                    status_indicator_animation_id(format!("ssh-recover-{tab_id}-{ready}")),
                    list_enter_animation(),
                    move |this, t| this.opacity(opacity * t).bottom(space(14. + 6. * t)),
                )
                .into_any_element(),
        )
    }

    fn render_session_reconnecting_surface(
        &self,
        summary: String,
        error: String,
        attempt: u32,
        tab_id: TabId,
        rounded: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let text_muted = crate::ui::theme::palette_tone_rgb(
            material.palettes.neutral_variant,
            if material.dark { 65 } else { 50 },
        );
        let weak = cx.entity().downgrade();
        let error_for_cancel = error.clone();
        div()
            .size_full()
            .when(rounded, |this| this.rounded(px(16.0)))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(roles.background))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(560.0))
                    .items_center()
                    .gap_4()
                    .px_6()
                    .py_8()
                    .child(md3_spinner(64.0))
                    .child(
                        div()
                            .text_size(miaominal_settings::FontSize::Display.scaled())
                            .text_color(rgb(roles.on_surface))
                            .child(i18n::string("session.workspace.reconnecting")),
                    )
                    .when(!summary.is_empty(), |this| {
                        this.child(
                            div()
                                .text_size(miaominal_settings::FontSize::Input.scaled())
                                .text_color(rgb(roles.on_surface_variant))
                                .child(summary),
                        )
                    })
                    .child(
                        LiveRegion::new(
                            SharedString::from(format!("session-reconnect-attempt-{tab_id}")),
                            i18n::string_args(
                                "session.workspace.reconnect_attempt",
                                &[
                                    ("attempt", &attempt.to_string()),
                                    ("max", &MAX_RECONNECT_ATTEMPTS.to_string()),
                                ],
                            ),
                        )
                        .text_size(miaominal_settings::FontSize::Input.scaled())
                        .text_color(rgb(text_muted)),
                    )
                    .child(
                        div().w_full().p_4().child(
                            div()
                                .text_size(miaominal_settings::FontSize::Subheading.scaled())
                                .text_color(rgb(roles.on_surface))
                                .child(error.clone()),
                        ),
                    )
                    .child(icon_button(
                        AppIcon::Close,
                        36.0,
                        12.0,
                        None,
                        None,
                        None,
                        move |_window, cx| {
                            weak.update(cx, |this, cx| {
                                if let Some(mut session) = this.tab_mut(tab_id) {
                                    session.reconnect_task = None;
                                    session.reconnect_attempt = 0;
                                    session.set_connection_state(SessionConnectionState::Failed {
                                        error: error_for_cancel.clone(),
                                        status: None,
                                    });
                                }
                                cx.notify();
                            })
                            .ok();
                        },
                    )),
            )
            .into_any_element()
    }

    fn render_session_failure_surface(
        &self,
        failure: SessionFailureView,
        rounded: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let SessionFailureView {
            title,
            summary,
            error,
            failure_status,
            profile_id,
            purpose,
            tab_id,
        } = failure;

        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let text_muted = crate::ui::theme::palette_tone_rgb(
            material.palettes.neutral_variant,
            if material.dark { 65 } else { 50 },
        );
        let weak = cx.entity().downgrade();
        let profile_controller = cx.entity();
        let profile_id_retry = profile_id.clone();
        let profile_id_edit = profile_id.clone();
        let is_port_forward = purpose == SessionPurpose::PortForwarding;
        let profile_exists = self.profiles().iter().any(|p| p.id == profile_id);

        div()
            .size_full()
            .when(rounded, |this| this.rounded(px(16.0)))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(roles.background))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(620.0))
                    .items_center()
                    .gap_4()
                    .px_6()
                    .py_8()
                    .child(
                        div()
                            .size(px(56.0))
                            .rounded(px(18.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(color_with_alpha(roles.error, 0x18))
                            .child(
                                Icon::new(IconName::CircleX)
                                    .large()
                                    .text_color(rgb(roles.error)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(miaominal_settings::FontSize::Display.scaled())
                            .text_color(rgb(roles.on_surface))
                            .child(title),
                    )
                    .when(!summary.is_empty(), |this| {
                        this.child(
                            div()
                                .text_size(miaominal_settings::FontSize::Input.scaled())
                                .text_color(rgb(roles.on_surface_variant))
                                .child(summary),
                        )
                    })
                    .when_some(failure_status, |this, failure_status| {
                        let status = match failure_status {
                            SessionFailureStatus::Closed => i18n::string("session.status.closed"),
                        };

                        this.child(
                            div()
                                .text_size(miaominal_settings::FontSize::Input.scaled())
                                .text_color(rgb(text_muted))
                                .child(status),
                        )
                    })
                    .child(
                        div().w_full().p_4().child(
                            div()
                                .text_size(miaominal_settings::FontSize::Subheading.scaled())
                                .text_color(rgb(roles.on_surface))
                                .child(error),
                        ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .when(profile_exists, |this| {
                                this.child(icon_button(
                                    AppIcon::Rotate,
                                    36.0,
                                    12.0,
                                    Some(roles.primary),
                                    Some(roles.on_primary),
                                    None,
                                    {
                                        let weak = weak.clone();
                                        move |_window, cx| {
                                            weak.update(cx, |this, cx| {
                                                let profile = this
                                                    .profiles()
                                                    .iter()
                                                    .find(|p| p.id == profile_id_retry)
                                                    .cloned();
                                                if let Some(mut session) = this.tab_mut(tab_id)
                                                    && let Some(profile) = profile
                                                {
                                                    session.commands = None;
                                                    session.pending_profile = Some(profile);
                                                    session.set_connection_state(
                                                        SessionConnectionState::Connecting,
                                                    );
                                                    session.reconnect_attempt = 0;
                                                    session.terminal.push_text(&format!(
                                                        "{}\r\n",
                                                        i18n::string(
                                                            "session.terminal.reconnecting_marker"
                                                        )
                                                    ));
                                                }
                                                cx.notify();
                                            })
                                            .ok();
                                        }
                                    },
                                ))
                            })
                            .when(!is_port_forward && profile_exists, |this| {
                                this.child(icon_button(
                                    AppIcon::Edit,
                                    36.0,
                                    12.0,
                                    None,
                                    None,
                                    None,
                                    {
                                        move |_window, cx| {
                                            profile_controller.update(cx, |_controller, cx| {
                                                cx.emit(AppCommand::OpenTab(
                                                    TabOpenRequest::ProfileEditor {
                                                        profile_id: profile_id_edit.clone(),
                                                        open_hosts_tab: true,
                                                    },
                                                ));
                                            });
                                        }
                                    },
                                ))
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_session_disconnected_banner(
        &self,
        summary: String,
        profile_id: String,
        purpose: SessionPurpose,
        tab_id: TabId,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let weak = cx.entity().downgrade();
        let is_port_forward = purpose == SessionPurpose::PortForwarding;
        let profile_exists = self.profiles().iter().any(|p| p.id == profile_id);
        let supporting_text = (!summary.is_empty()).then_some(summary);

        let hide_action = {
            let weak = weak.clone();
            basic_dialog_action_button(
                SharedString::from(format!("session-hide-{tab_id}")),
                i18n::string("session.workspace.hide_action"),
                BasicDialogActionTone::Default,
            )
            .on_click(move |_, _, cx| {
                weak.update(cx, |this, cx| {
                    this.hide_preserved_history_popup(tab_id, cx);
                })
                .ok();
            })
        };

        let reconnect_action = {
            let mut button = basic_dialog_action_button(
                SharedString::from(format!("session-reconnect-{tab_id}")),
                i18n::string("session.workspace.reconnect_action"),
                BasicDialogActionTone::Default,
            );
            button = button.disabled(is_port_forward || !profile_exists);
            if is_port_forward || !profile_exists {
                button = button.opacity(0.48);
            }

            let weak = weak.clone();
            button.on_click(move |_, _, cx| {
                weak.update(cx, |this, cx| {
                    this.reconnect_session_tab(tab_id, &profile_id, false, cx);
                })
                .ok();
            })
        };

        let body = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap_3()
            .child(
                div()
                    .w_full()
                    .text_center()
                    .text_size(miaominal_settings::FontSize::Heading.scaled())
                    .line_height(miaominal_settings::scaled_line_height(20.0))
                    .text_color(rgb(roles.on_surface_variant))
                    .child(i18n::string("session.terminal_messages.read_only_history")),
            )
            .into_any_element();

        let actions = h_flex()
            .w_full()
            .gap_2()
            .justify_end()
            .child(hide_action)
            .child(reconnect_action)
            .into_any_element();

        render_basic_dialog_with_config(
            format!("session-disconnected-{tab_id}"),
            BasicDialogConfig {
                title: i18n::string("session.workspace.session_closed"),
                supporting_text,
                body: Some(body),
                actions,
                icon: Some(BasicDialogIcon {
                    icon: AppIcon::Minimize,
                    tint: roles.on_surface_variant,
                }),
                header_alignment: BasicDialogHeaderAlignment::Center,
                exit_progress: None,
            },
        )
    }

    fn render_session_failure_banner(
        &self,
        failure: SessionFailureView,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let SessionFailureView {
            title,
            summary,
            error,
            failure_status,
            profile_id,
            purpose,
            tab_id,
        } = failure;

        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let weak = cx.entity().downgrade();
        let profile_id_retry = profile_id.clone();
        let is_port_forward = purpose == SessionPurpose::PortForwarding;
        let profile_exists = self.profiles().iter().any(|p| p.id == profile_id);
        let supporting_text = (!summary.is_empty()).then_some(summary);

        let hide_action = {
            let weak = weak.clone();
            basic_dialog_action_button(
                SharedString::from(format!("session-hide-{tab_id}")),
                i18n::string("session.workspace.hide_action"),
                BasicDialogActionTone::Default,
            )
            .on_click(move |_, _, cx| {
                weak.update(cx, |this, cx| {
                    this.hide_preserved_history_popup(tab_id, cx);
                })
                .ok();
            })
        };

        let reconnect_action = {
            let mut button = basic_dialog_action_button(
                SharedString::from(format!("session-reconnect-{tab_id}")),
                i18n::string("session.workspace.reconnect_action"),
                BasicDialogActionTone::Default,
            );
            button = button.disabled(is_port_forward || !profile_exists);
            if is_port_forward || !profile_exists {
                button = button.opacity(0.48);
            }

            let weak = weak.clone();
            button.on_click(move |_, _, cx| {
                weak.update(cx, |this, cx| {
                    this.reconnect_session_tab(tab_id, &profile_id_retry, true, cx);
                })
                .ok();
            })
        };

        let body = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap_3()
            .when_some(failure_status, |this, failure_status| {
                let status = match failure_status {
                    SessionFailureStatus::Closed => i18n::string("session.status.closed"),
                };

                this.child(
                    div()
                        .w_full()
                        .text_center()
                        .text_size(miaominal_settings::FontSize::Input.scaled())
                        .text_color(rgb(roles.on_surface_variant))
                        .child(status),
                )
            })
            .child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded(px(12.0))
                    .bg(color_with_alpha(roles.error, 0x10))
                    .child(
                        div()
                            .w_full()
                            .text_size(miaominal_settings::FontSize::Subheading.scaled())
                            .line_height(miaominal_settings::scaled_line_height(18.0))
                            .text_color(rgb(roles.on_surface))
                            .child(error),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .text_center()
                    .text_size(miaominal_settings::FontSize::Heading.scaled())
                    .line_height(miaominal_settings::scaled_line_height(20.0))
                    .text_color(rgb(roles.on_surface_variant))
                    .child(i18n::string("session.terminal_messages.read_only_history")),
            )
            .into_any_element();

        let actions = h_flex()
            .w_full()
            .gap_2()
            .justify_end()
            .child(hide_action)
            .child(reconnect_action)
            .into_any_element();

        render_basic_dialog_with_config(
            format!("session-failure-{tab_id}"),
            BasicDialogConfig {
                title,
                supporting_text,
                body: Some(body),
                actions,
                icon: Some(BasicDialogIcon {
                    icon: AppIcon::Close,
                    tint: roles.error,
                }),
                header_alignment: BasicDialogHeaderAlignment::Center,
                exit_progress: None,
            },
        )
    }

    fn render_session_reconnect_fab(
        &self,
        profile_id: String,
        write_marker: bool,
        tab_id: TabId,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let weak = cx.entity().downgrade();

        div()
            .absolute()
            .right(space(ShellMetrics::FAB_RIGHT_INSET))
            .bottom(space(ShellMetrics::FAB_BOTTOM_INSET))
            .child(fab_icon_button(
                SharedString::from(format!("session-reconnect-fab-{tab_id}")),
                AppIcon::Rotate,
                i18n::string("session.workspace.reconnect_action"),
                cx,
                move |_window, cx| {
                    weak.update(cx, |this, cx| {
                        this.reconnect_session_tab(tab_id, &profile_id, write_marker, cx);
                    })
                    .ok();
                },
            ))
            .with_animation(
                status_indicator_animation_id(format!("reconnect-{tab_id}")),
                list_enter_animation(),
                |button, progress| {
                    button.opacity(progress).bottom(space(
                        ShellMetrics::FAB_BOTTOM_INSET - 6.0 * (1.0 - progress),
                    ))
                },
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::opening_error_lines;

    #[test]
    fn failure_details_preserve_addresses_and_unstructured_errors() {
        let context = "failed to connect via jump: failed to establish TCP connection to [::1]:22";
        let cause = "Connection refused (os error 61)";
        let error = format!("{context}: {cause}");
        assert_eq!(opening_error_lines(&error), (cause, Some(context)));
        for message in [
            "server rejected the interactive shell request",
            "failed to connect to [::1]:22",
            "failed to load private key: /home/test/key\nline 3: invalid format",
            "Host key: SHA256:example",
        ] {
            assert_eq!(opening_error_lines(message), (message, None));
        }
    }
}

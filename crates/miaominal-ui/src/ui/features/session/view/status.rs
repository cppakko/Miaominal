use crate::ui::assets::AppIcon;
use crate::ui::components::animation::{
    BasicDialogConfig, CONTAINER_TRANSITION_DURATION, list_enter_animation,
    render_basic_dialog_with_config, status_indicator_animation_id, transition_progress,
};
use crate::ui::components::icon_button;
use crate::ui::components::shell_tokens::{ShellMetrics, space};
use crate::ui::components::tokens::color_with_alpha;
use crate::ui::components::{
    BasicDialogActionTone, BasicDialogHeaderAlignment, BasicDialogIcon, basic_dialog_action_button,
};
use crate::ui::components::{fab_icon_button, md3_spinner};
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
use gpui_kit::{Context, IntoElement, SharedString, Styled, div, prelude::*, px, rgb};
use miaominal_core::profile::SessionProfile;
use std::time::Instant;

// Only a pane that painted the connecting screen has anything to fade out.
// Keep the outgoing text stable even after the tab status changes to connected.
#[derive(Clone)]
struct SshConnectingSurface {
    summary: SharedString,
    status: SharedString,
    exit_started: Option<Instant>,
}

impl SshConnectingSurface {
    fn frame(
        window: &mut Window,
        tab_id: TabId,
        connecting: Option<Self>,
        now: Instant,
    ) -> Option<(Self, f32)> {
        let id = ("ssh-connecting", tab_id.raw()).into();
        window.with_global_id(id, |id, window| {
            window.with_element_state::<Option<Self>, _>(id, |previous, window| {
                if let Some(surface) = connecting {
                    return (Some((surface.clone(), 1.0)), Some(surface));
                }
                let Some(mut surface) = previous.flatten() else {
                    return (None, None);
                };
                let start = *surface.exit_started.get_or_insert(now);
                let opacity =
                    1.0 - transition_progress(start, CONTAINER_TRANSITION_DURATION, now, false);
                if opacity <= 0.0 {
                    return (None, None);
                }
                window.request_animation_frame();
                (Some((surface.clone(), opacity)), Some(surface))
            })
        })
    }
}

struct SessionFailureView {
    title: String,
    summary: String,
    error: String,
    failure_status: Option<SessionFailureStatus>,
    profile_id: String,
    purpose: SessionPurpose,
    tab_id: TabId,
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
                && matches!(
                    session.connection_state,
                    SessionConnectionState::Connecting | SessionConnectionState::Ready
                )
                && !cx.reduce_motion()
            {
                let connecting =
                    matches!(session.connection_state, SessionConnectionState::Connecting).then(
                        || SshConnectingSurface {
                            summary: session_summary(tab, &session, &self.profiles()).into(),
                            status: tab.status().to_owned().into(),
                            exit_started: None,
                        },
                    );
                let (surface, opacity) =
                    SshConnectingSurface::frame(window, tab.id(), connecting, Instant::now())?;
                return Some(self.render_session_connecting_surface(
                    i18n::string("session.workspace.connecting_to_host"),
                    surface.status,
                    surface.summary,
                    rounded,
                    opacity,
                ));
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
                1.0,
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
        opacity: f32,
    ) -> gpui_kit::AnyElement {
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let text_muted = crate::ui::theme::palette_tone_rgb(
            material.palettes.neutral_variant,
            if material.dark { 65 } else { 50 },
        );

        div()
            .size_full()
            .opacity(opacity)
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

    fn render_session_reconnecting_surface(
        &self,
        summary: String,
        error: String,
        attempt: u32,
        tab_id: TabId,
        rounded: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        const MAX_RECONNECT_ATTEMPTS: u32 = 10;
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
    use super::*;

    #[gpui_kit::test]
    fn ssh_exit_is_scoped_to_visible_tabs_and_does_not_replay(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{Render, test::TestWindowExt as _};
        struct Probe {
            step: usize,
            now: Instant,
        }
        impl Render for Probe {
            fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let now = self.now + CONTAINER_TRANSITION_DURATION * self.step as u32 / 2;
                let connecting = matches!(self.step, 1 | 6).then(|| SshConnectingSurface {
                    summary: "host".into(),
                    status: "connecting".into(),
                    exit_started: None,
                });
                let frame = SshConnectingSurface::frame(window, TabId::new(1), connecting, now);
                let expected = match self.step {
                    1 | 2 | 6 => Some(1.0),
                    3 => Some(0.5),
                    _ => None,
                };
                assert_eq!(frame.map(|(_, opacity)| opacity), expected);
                assert!(SshConnectingSurface::frame(window, TabId::new(2), None, now).is_none());
                div()
            }
        }
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|_, _| Probe {
            step: 0,
            now: Instant::now(),
        });
        for step in 1..=6 {
            cx.update(|window, cx| {
                view.update(cx, |probe, cx| {
                    probe.step = step;
                    cx.notify();
                });
                window.render_frame(cx);
            });
        }
    }
}

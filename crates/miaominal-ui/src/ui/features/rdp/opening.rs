//! The desktop shares the workspace opening clock and first-frame reveal with SSH and SFTP.
use super::*;
use crate::ui::{
    assets::AppIcon,
    components::{EditorFooterActionTone, connection, editor_footer_button},
    contracts::TabId,
};
use std::time::Instant;

pub(super) struct Opening {
    pub(super) started: Instant,
    pub(super) finished: Option<Instant>,
    pub(super) capture_on_reveal: bool,
    retry: bool,
}

impl Opening {
    pub(super) fn new(retry: bool) -> Self {
        Self {
            started: Instant::now(),
            finished: None,
            capture_on_reveal: false,
            retry,
        }
    }
}

impl Desktop {
    pub(super) fn tab_id(&self) -> TabId {
        self.workspace
            .as_ref()
            .map(|workspace| workspace.tab_id)
            .unwrap_or_default()
    }

    pub(in crate::ui) fn is_opening(&self) -> bool {
        !self.opening.retry && self.opening.finished.is_none() && self.is_running()
    }

    pub(super) fn summary(&self, cx: &App) -> String {
        let (host, port) = match &self.profile {
            Some(profile) => (profile.host.clone(), profile.port.to_string()),
            None => (
                self.host.read(cx).value().to_string(),
                self.port.read(cx).value().to_string(),
            ),
        };
        let endpoint = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        let value = self.user.read(cx).value();
        let user = value.trim();
        if matches!(self.prompt, Some(Prompt::Password)) || user.is_empty() {
            endpoint
        } else {
            format!("{user}@{endpoint}")
        }
    }

    fn opening_label(&self) -> String {
        if let Some(prompt) = &self.prompt {
            return tr(match prompt {
                Prompt::Password => "rdp.credentials_label",
                Prompt::Certificate(_) => "rdp.desktop.verify_certificate",
            });
        }
        match self.status {
            Status::Failed(_) if self.interrupted() => tr("rdp.stopped"),
            Status::Failed(_) => tr("session.workspace.connection_failed"),
            Status::Disconnected => tr("rdp.desktop.preparing"),
            Status::Active(_) if self.screen.is_some() => tr("rdp.desktop.connected"),
            Status::Active(_) if self.session.is_none() && self.tunnel.is_some() => {
                tr("rdp.connecting_tunnel")
            }
            Status::Active(_) if self.session.is_none() => tr("rdp.desktop.preparing"),
            Status::Active(stage) => step_text(stage),
        }
    }

    fn retry_actions(&self, cx: &Context<Self>) -> Div {
        let external = cx.weak_entity();
        let retry = cx.weak_entity();
        let password = cx.weak_entity();
        let saved = self.profile.as_ref().is_some_and(|p| p.has_stored_password);
        let rejected = matches!(
            self.status,
            Status::Failed(
                Failure::NlaStatus(0xC000_0064 | 0xC000_006A | 0xC000_006D) | Failure::Credentials
            )
        );
        h_flex()
            .flex_wrap()
            .justify_center()
            .gap_2()
            .child(editor_footer_button(
                "rdp-external",
                tr("rdp.desktop.external"),
                None,
                EditorFooterActionTone::Text,
                cx,
                move |_, cx| {
                    let _ = external.update(cx, |_, cx| cx.emit(DesktopEvent::External));
                },
            ))
            .when(!self.interrupted() && (saved || rejected), |actions| {
                actions.child(editor_footer_button(
                    "rdp-enter-credentials",
                    tr("rdp.desktop.enter_credentials"),
                    None,
                    if rejected {
                        EditorFooterActionTone::Primary
                    } else {
                        EditorFooterActionTone::Tonal
                    },
                    cx,
                    move |window, cx| {
                        let _ = password.update(cx, |desktop, cx| {
                            desktop.end(Status::Disconnected, window, cx);
                            desktop.opening = Opening::new(true);
                            desktop.ask_password(window, cx);
                        });
                    },
                ))
            })
            .when(!rejected, |actions| {
                actions.child(editor_footer_button(
                    "rdp-reconnect",
                    tr("rdp.reconnect"),
                    Some(AppIcon::Rotate),
                    EditorFooterActionTone::Primary,
                    cx,
                    move |_, cx| {
                        let _ = retry.update(cx, |_, cx| cx.emit(DesktopEvent::Reconnect));
                    },
                ))
            })
    }

    pub(super) fn opening_layer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.status == Status::Disconnected && self.prompt.is_none() {
            return None;
        }
        let id = self.tab_id();
        let progress = connection::Progress::workspace(
            self.opening.started,
            self.opening.finished,
            || self.opening_label(),
            matches!(self.status, Status::Failed(_)),
            self.opening.retry,
        )?;
        let details = if let Status::Failed(error) = self.status {
            Some(desktop::opening_error(
                id,
                "rdp-copy-error",
                error_text(error),
                self.retry_actions(cx),
                cx,
            ))
        } else {
            None
        };
        desktop::opening_layer(
            id,
            &progress,
            || self.summary(cx),
            details,
            || {
                (self.is_running() && self.screen.is_none() && self.prompt.is_none()).then(|| {
                    let owner = cx.weak_entity();
                    editor_footer_button(
                        "rdp-cancel",
                        tr("dialogs.common.cancel"),
                        None,
                        EditorFooterActionTone::Text,
                        cx,
                        move |window, cx| {
                            let _ = owner.update(cx, |desktop, cx| desktop.disconnect(window, cx));
                        },
                    )
                })
            },
            window,
            cx,
        )
    }
}

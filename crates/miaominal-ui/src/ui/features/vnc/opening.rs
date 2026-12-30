use super::*;
use crate::ui::{
    assets::AppIcon,
    components::{EditorFooterActionTone, connection, editor_footer_button},
    contracts::TabId,
};
use std::time::Instant;

pub(super) struct Opening {
    id: TabId,
    started: Instant,
    pub(super) finished: Option<Instant>,
    retry: bool,
}

impl Default for Opening {
    fn default() -> Self {
        Self::new(TabId::default(), false)
    }
}

impl Opening {
    pub(super) fn new(id: TabId, retry: bool) -> Self {
        Self {
            id,
            started: Instant::now(),
            finished: None,
            retry,
        }
    }
}

impl Desktop {
    fn retry_actions(&self, cx: &Context<Self>) -> Div {
        let generation = self.generation;
        let close = cx.weak_entity();
        let retry = |id, label, ask: bool| {
            let owner = cx.weak_entity();
            editor_footer_button(
                id,
                tr(label),
                (!ask).then_some(AppIcon::Rotate),
                if ask {
                    EditorFooterActionTone::Tonal
                } else {
                    EditorFooterActionTone::Primary
                },
                cx,
                move |_, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if this.active && this.current(generation) && this.can_reconnect() {
                            this.request_connection(None, ask, cx);
                        }
                    });
                },
            )
        };
        let saved = self
            .profile
            .as_ref()
            .is_some_and(|target| target.has_stored_password);
        h_flex()
            .gap_2()
            .flex_wrap()
            .justify_center()
            .child(editor_footer_button(
                "vnc-cancel",
                tr("dialogs.common.close"),
                None,
                EditorFooterActionTone::Text,
                cx,
                move |_, cx| {
                    let _ = close.update(cx, |this, cx| {
                        if this.active && this.current(generation) {
                            cx.emit(DesktopEvent::Close);
                        }
                    });
                },
            ))
            .when(self.can_reconnect(), |row| {
                row.when(saved, |row| {
                    row.child(retry("vnc-ask", "vnc.enter_password", true))
                })
                .child(retry("vnc-reconnect", "rdp.reconnect", false))
            })
    }

    pub(super) fn opening_layer(
        &self,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        // A vault unlock is still pending before a session exists. A cancelled
        // or closed tab keeps its reconnect actions without an error message.
        let stopped = !self.is_running() && self.status != Status::Connecting;
        let id = self.opening.id;
        let progress = connection::Progress::workspace(
            self.opening.started,
            self.opening.finished,
            || {
                if self.failure.is_some() {
                    tr("session.workspace.connection_failed")
                } else {
                    self.status_text()
                }
            },
            stopped,
            self.opening.retry,
        )?;
        let details = stopped.then(|| {
            let actions = self.retry_actions(cx);
            if let Some(error) = self.failure_message() {
                desktop::opening_error(id, "vnc-copy-error", error, actions, cx)
            } else {
                actions.into_any_element()
            }
        });
        desktop::opening_layer(
            id,
            &progress,
            || match &self.profile {
                Some(target) => format!("{} · VNC · {}", target.name, target.endpoint()),
                None => format!(
                    "{}:{}",
                    self.host.read(cx).value(),
                    self.port.read(cx).value()
                ),
            },
            details,
            || {
                self.is_opening().then(|| {
                    let owner = cx.weak_entity();
                    let generation = self.generation;
                    editor_footer_button(
                        "vnc-cancel",
                        tr("dialogs.common.cancel"),
                        None,
                        EditorFooterActionTone::Text,
                        cx,
                        move |window, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if this.active && this.generation == generation && this.is_opening()
                                {
                                    this.disconnect(window, cx);
                                }
                            });
                        },
                    )
                })
            },
            window,
            cx,
        )
    }
}

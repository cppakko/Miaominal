use super::*;
use gpui_kit::component::{
    IconName,
    menu::{DropdownMenu, PopupMenuItem},
};
use miaominal_services::embedded_rdp::Input as RemoteInput;
use surface::DisplayMode;

#[derive(Clone, Copy)]
enum Command {
    CtrlAltDel,
    Reconnect,
    SendText,
    ReceiveText,
}

impl DisplayMode {
    fn label(self) -> String {
        tr(match self {
            Self::Fit => "rdp.desktop.fit",
            Self::Actual => "rdp.desktop.actual",
            Self::Dynamic => "rdp.desktop.dynamic",
        })
    }
}

impl Desktop {
    pub(super) fn foreground(&self, window: &Window) -> bool {
        self.active
            && window.is_window_active()
            && window.is_visible()
            && self.focus.is_rendered(window)
    }

    pub(super) fn display_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.display;
        let generation = self.generation;
        let owner = cx.weak_entity();
        Button::new(("rdp-display-mode", cx.entity_id()))
            .small()
            .ghost()
            .track_focus(&self.toolbar_focus)
            .label(current.label())
            .dropdown_caret(true)
            .tooltip(tr(if current == DisplayMode::Actual {
                "rdp.desktop.pan_hint"
            } else {
                "rdp.desktop.dynamic_hint"
            }))
            .dropdown_menu(move |mut menu, _, _| {
                for mode in [DisplayMode::Fit, DisplayMode::Actual, DisplayMode::Dynamic] {
                    let owner = owner.clone();
                    menu = menu.item(
                        PopupMenuItem::new(mode.label())
                            .checked(current == mode)
                            .on_click(move |_, window, cx| {
                                let _ = owner.update(cx, |this, cx| {
                                    if this.generation != generation || !this.foreground(window) {
                                        return;
                                    }
                                    this.display = mode;
                                    this.pan.set_offset(Point::default());
                                    if mode != DisplayMode::Dynamic
                                        && let Some(session) = &this.session
                                    {
                                        session.set_resolution(None);
                                    }
                                    window.focus(&this.toolbar_focus, cx);
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
    }

    pub(super) fn fullscreen_button(&self, window: &Window, cx: &mut Context<Self>) -> Button {
        let (icon, label) = if window.is_fullscreen() {
            (IconName::Minimize, tr("rdp.desktop.exit_fullscreen"))
        } else {
            (IconName::Maximize, tr("rdp.desktop.fullscreen"))
        };
        Button::new(("rdp-fullscreen", cx.entity_id()))
            .small()
            .ghost()
            .icon(icon)
            .accessibility_label(label.clone())
            .tooltip(label)
            .on_click(|_, window, _| window.toggle_fullscreen())
    }

    pub(super) fn desktop_commands(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // Replace, rather than append to, the actions menu: wrapping to another
        // row could otherwise trigger a Display Control resize mid-transfer.
        if let Some(transfer) = &self.transfer {
            let hint = transfer.label();
            return Button::new(("rdp-cancel-clipboard", cx.entity_id()))
                .small()
                .outline()
                .icon(IconName::Close)
                .label(tr("dialogs.common.cancel"))
                .accessibility_label(tr("rdp.desktop.cancel_transfer"))
                .tooltip(hint)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.cancel_clipboard();
                    cx.notify();
                }))
                .into_any_element();
        }
        let owner = cx.weak_entity();
        let generation = self.generation;
        Button::new(("rdp-actions", cx.entity_id()))
            .small()
            .ghost()
            .label(tr("rdp.desktop.commands"))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let item = |key, command| {
                    let owner = owner.clone();
                    PopupMenuItem::new(tr(key)).on_click(move |_, window, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if this.generation != generation || !this.foreground(window) {
                                return;
                            }
                            match command {
                                Command::Reconnect => {
                                    this.disconnect(window, cx);
                                    if this.profile.is_some() {
                                        cx.emit(DesktopEvent::Reconnect);
                                    } else {
                                        window.focus(&this.password.focus_handle(cx), cx);
                                    }
                                }
                                Command::SendText | Command::ReceiveText => {
                                    this.capture(window, cx);
                                    this.transfer_text(
                                        matches!(command, Command::SendText),
                                        window,
                                        cx,
                                    );
                                }
                                Command::CtrlAltDel => {
                                    this.capture(window, cx);
                                    this.send(RemoteInput::CtrlAltDel, window, cx)
                                }
                            }
                        });
                    })
                };
                menu.item(item("rdp.reconnect", Command::Reconnect))
                    .item(item("rdp.desktop.send_ctrl_alt_del", Command::CtrlAltDel))
                    .separator()
                    .label(tr("rdp.desktop.clipboard_once"))
                    .item(item("rdp.desktop.send_text", Command::SendText))
                    .item(item("rdp.desktop.receive_text", Command::ReceiveText))
            })
            .into_any_element()
    }

    pub(super) fn pan_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.captured
            || self.display != DisplayMode::Actual
            || !self.toolbar_focus.is_focused(window)
        {
            return;
        }
        let step = window.line_height() * 3.;
        let zero = Pixels::ZERO;
        let delta = match event.keystroke.key.as_str() {
            "up" => point(zero, step),
            "down" => point(zero, -step),
            "left" => point(step, zero),
            "right" => point(-step, zero),
            _ => return,
        };
        self.pan.set_offset(self.pan.offset() + delta);
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}

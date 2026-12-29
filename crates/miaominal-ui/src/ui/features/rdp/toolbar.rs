use super::*;
use crate::ui::{
    assets::AppIcon,
    components::{
        footer_tool_button,
        shell_tokens::{ShellMetrics, space},
    },
};
use gpui_kit::component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use miaominal_services::embedded_rdp::Input as RemoteInput;
use surface::DisplayMode;

#[derive(Clone, Copy)]
enum Command {
    CtrlAltDel,
    Reconnect,
    External,
    SendText,
    ReceiveText,
}

fn display_label(mode: DisplayMode) -> String {
    tr(match mode {
        DisplayMode::Fit => "rdp.desktop.fit",
        DisplayMode::Actual => "rdp.desktop.actual",
        DisplayMode::Dynamic => "rdp.desktop.dynamic",
    })
}

impl Desktop {
    pub(super) fn foreground(&self, window: &Window) -> bool {
        self.active
            && window.is_window_active()
            && window.is_visible()
            && self.focus.is_rendered(window)
    }

    pub(in crate::ui) fn display_hint(&self) -> String {
        let hint = tr(match self.display {
            DisplayMode::Fit => "rdp.desktop.fit_hint",
            DisplayMode::Actual => "rdp.desktop.pan_hint",
            DisplayMode::Dynamic => "rdp.desktop.dynamic_hint",
        });
        format!("{} · {hint}", display_label(self.display))
    }

    pub(in crate::ui) fn display_menu(
        entity: &Entity<Self>,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let current = entity.read(cx).display;
        let owner = entity.downgrade();
        menu.submenu(
            tr("rdp.desktop.resolution"),
            window,
            cx,
            move |mut menu, _, _| {
                for mode in [DisplayMode::Fit, DisplayMode::Actual, DisplayMode::Dynamic] {
                    let owner = owner.clone();
                    menu = menu.item(
                        PopupMenuItem::new(display_label(mode))
                            .checked(current == mode)
                            .on_click(move |_, _, cx| {
                                let _ = owner.update(cx, |this, cx| {
                                    if this.display == mode || this.is_immersive() {
                                        return;
                                    }
                                    this.display = mode;
                                    this.pan.set_offset(Point::default());
                                    if mode != DisplayMode::Dynamic
                                        && let Some(session) = &this.session
                                    {
                                        session.set_resolution(None);
                                    }
                                    cx.emit(DesktopEvent::ChromeChanged);
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            },
        )
    }

    pub(super) fn example_footer(&self, screen: &Screen, cx: &Context<Self>) -> impl IntoElement {
        h_flex()
            .h(space(ShellMetrics::FOOTER_HEIGHT))
            .flex_shrink_0()
            .justify_end()
            .px_3()
            .gap_2()
            .text_sm()
            .child(format!("{} × {}", screen.width, screen.height))
            .child(self.footer_tools(&cx.entity(), cx))
    }

    pub(in crate::ui) fn footer_tools(&self, entity: &Entity<Self>, cx: &App) -> AnyElement {
        let owner = entity.downgrade();
        let generation = self.generation;
        let label = tr("rdp.desktop.fullscreen");
        h_flex()
            .gap(space(4.))
            .child(self.quality_button(entity, cx))
            .child(self.desktop_commands(entity, cx))
            .child(
                footer_tool_button(("rdp-fullscreen", entity.entity_id()), false, cx)
                    .icon(AppIcon::Maximize)
                    .accessibility_label(label.clone())
                    .tooltip(format!(
                        "{label} · {} Ctrl+Alt+Esc",
                        tr("rdp.desktop.exit_fullscreen")
                    ))
                    .on_click(move |_, window, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if this.generation == generation && this.foreground(window) {
                                this.enter_fullscreen(window, cx);
                            }
                        });
                    }),
            )
            .into_any_element()
    }

    pub(super) fn desktop_commands(&self, entity: &Entity<Self>, cx: &App) -> AnyElement {
        let owner = entity.downgrade();
        let generation = self.generation;
        let immersive = self.is_immersive();
        let size = space(if immersive {
            26.
        } else {
            ShellMetrics::TOOL_SIZE
        });
        if let Some(transfer) = &self.transfer {
            let hint = transfer.label();
            return h_flex()
                .gap_1()
                .child(hint)
                .child(
                    footer_tool_button(("rdp-cancel-clipboard", entity.entity_id()), false, cx)
                        .size(size)
                        .icon(AppIcon::Close)
                        .accessibility_label(tr("rdp.desktop.cancel_transfer"))
                        .tooltip(tr("rdp.desktop.cancel_transfer"))
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if this.generation == generation {
                                    this.cancel_clipboard(cx);
                                    cx.notify();
                                }
                            });
                        }),
                )
                .into_any_element();
        }
        let standalone = self.workspace.is_none();
        let clipboard = self.preferences().clipboard;
        let popup_owner = owner.clone();
        let anchor = if immersive {
            Anchor::TopRight
        } else {
            Anchor::BottomRight
        };
        footer_tool_button(("rdp-actions", entity.entity_id()), false, cx)
            .size(size)
            .icon(AppIcon::MoreHorizontal)
            .accessibility_label(tr("rdp.desktop.commands"))
            .tooltip(tr("rdp.desktop.commands"))
            .dropdown_menu_with_anchor(anchor, move |mut menu, window, cx| {
                let item = |key, command| {
                    let owner = owner.clone();
                    PopupMenuItem::new(tr(key)).on_click(move |_, window, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if this.generation != generation || !this.foreground(window) {
                                return;
                            }
                            match command {
                                Command::External => cx.emit(DesktopEvent::External),
                                Command::Reconnect => {
                                    if this.profile.is_some() {
                                        cx.emit(DesktopEvent::Reconnect);
                                    } else {
                                        this.disconnect(window, cx);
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
                if standalone
                    && !immersive
                    && let Some(entity) = owner.upgrade()
                {
                    menu = Self::display_menu(&entity, menu, window, cx).separator();
                }
                menu.item(item("rdp.reconnect", Command::Reconnect))
                    .when(!standalone, |menu| {
                        menu.item(item("rdp.desktop.external", Command::External))
                    })
                    .item(item("rdp.desktop.send_ctrl_alt_del", Command::CtrlAltDel))
                    .when(clipboard, |menu| {
                        menu.separator()
                            .label(tr("rdp.desktop.clipboard_once"))
                            .item(item("rdp.desktop.send_text", Command::SendText))
                            .item(item("rdp.desktop.receive_text", Command::ReceiveText))
                    })
            })
            .on_open_change(move |open, _, cx| {
                if immersive {
                    let _ = popup_owner.update(cx, |this, cx| {
                        if this.generation == generation {
                            this.set_fullscreen_menu_open(*open, cx);
                        }
                    });
                }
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
            || self.effective_display() != DisplayMode::Actual
            || !self.pan_focus.is_focused(window)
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

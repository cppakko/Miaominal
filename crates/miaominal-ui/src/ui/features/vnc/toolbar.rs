use super::*;
use crate::ui::{
    assets::AppIcon,
    components::{
        footer_tool_button,
        shell_tokens::{ShellColors, ShellMetrics, space},
    },
};
use gpui_kit::component::{
    WindowExt as _,
    menu::{DropdownMenu, PopupMenu, PopupMenuItem},
    notification::Notification,
};
use miaominal_services::embedded_vnc::MAX_CLIPBOARD_BYTES;

pub(super) struct Fullscreen {
    was_fullscreen: bool,
    entered: bool,
    hover: bool,
    menu: bool,
}

#[derive(Clone, Copy)]
enum Action {
    Fit,
    Actual,
    Dynamic,
    CtrlAltDel,
    SendText,
    ReceiveText,
    Refresh,
    Disconnect,
    Reconnect,
}

impl Desktop {
    fn run(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Fit | Action::Actual | Action::Dynamic => {
                self.release(window, cx);
                let next = match action {
                    Action::Fit => desktop::Scale::Fit,
                    Action::Actual => desktop::Scale::Actual,
                    Action::Dynamic => desktop::Scale::Dynamic,
                    _ => unreachable!(),
                };
                self.display = next;
                if next != desktop::Scale::Dynamic {
                    self.set_resolution(None, window, cx);
                }
                cx.emit(DesktopEvent::ChromeChanged);
                self.pan.set_offset(Point::default());
                self.viewport.set(None);
                window.focus(&self.pan_focus, cx);
                cx.notify();
            }
            Action::CtrlAltDel => self.ctrl_alt_del(window, cx),
            Action::SendText => self.send_clipboard_text(window, cx),
            Action::ReceiveText => self.receive_clipboard_text(window, cx),
            Action::Refresh => self.send(RemoteInput::Refresh, window, cx),
            Action::Reconnect if self.profile.is_some() => {
                self.release(window, cx);
                self.request_connection(None, false, cx);
            }
            Action::Reconnect | Action::Disconnect => self.disconnect(window, cx),
        }
    }

    fn send_clipboard_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active || self.view_only || self.screen.is_none() {
            return;
        }
        let mut entries = cx
            .read_from_clipboard()
            .into_iter()
            .flat_map(ClipboardItem::into_entries);
        let (Some(ClipboardEntry::String(text)), None) = (entries.next(), entries.next()) else {
            window.push_notification(Notification::warning(tr("rdp.desktop.local_text_only")), cx);
            return;
        };
        let payload = Zeroizing::new(text.into_text());
        if payload.is_empty() {
            window.push_notification(Notification::warning(tr("rdp.desktop.local_text_only")), cx);
            return;
        }
        if payload.len() > MAX_CLIPBOARD_BYTES {
            window.push_notification(Notification::warning(tr("rdp.desktop.text_too_large")), cx);
            return;
        }
        self.send(RemoteInput::Clipboard(payload), window, cx);
        if self.session.is_some() {
            window.push_notification(Notification::info(tr("rdp.desktop.sent")), cx);
        }
    }

    fn receive_clipboard_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active || self.screen.is_none() {
            return;
        }
        let Some(text) = self.remote_clipboard.as_ref().filter(|s| !s.is_empty()) else {
            window.push_notification(
                Notification::warning(tr("rdp.desktop.remote_text_only")),
                cx,
            );
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string((**text).clone()));
        window.push_notification(Notification::info(tr("rdp.desktop.received")), cx);
    }

    pub(super) fn sync_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.fullscreen {
            if window.is_fullscreen() {
                state.entered = true;
            } else if state.entered {
                self.exit_fullscreen(window, cx);
            }
        }
    }

    fn toggle_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fullscreen.is_some() {
            self.exit_fullscreen(window, cx);
            return;
        }
        if self.screen.is_none() || !self.active {
            return;
        }
        self.release(window, cx);
        let was_fullscreen = window.is_fullscreen();
        if !was_fullscreen {
            window.toggle_fullscreen();
        }
        self.fullscreen = Some(Fullscreen {
            was_fullscreen,
            entered: window.is_fullscreen(),
            hover: false,
            menu: false,
        });
        self.viewport.set(None);
        cx.emit(DesktopEvent::ChromeChanged);
        window.focus(&self.pan_focus, cx);
        cx.notify();
    }

    pub(super) fn exit_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.fullscreen.take() else {
            return;
        };
        self.release(window, cx);
        if !state.was_fullscreen && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        self.viewport.set(None);
        cx.emit(DesktopEvent::ChromeChanged);
        cx.notify();
    }

    pub(super) fn toolbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let colors = ShellColors::current();
        let size = self
            .screen
            .as_ref()
            .map(|s| format!("{} × {}", s.width, s.height))
            .unwrap_or_default();
        let text = self.input_hint();
        h_flex()
            .id("vnc-toolbar")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .px(space(10.))
            .h(space(ShellMetrics::FOOTER_HEIGHT))
            .gap(space(10.))
            .text_size(space(12.))
            .bg(colors.footer)
            .text_color(colors.foreground)
            .child(
                div()
                    .text_color(colors.muted)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(text),
            )
            .child(size)
            .child(self.footer_tools(&cx.entity(), cx))
    }

    pub(super) fn fullscreen_controls(
        &self,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let shown = self.fullscreen.as_ref().is_some_and(|f| f.hover || f.menu);
        let height = space(ShellMetrics::FOOTER_HEIGHT).to_pixels(window.rem_size());
        let motion = crate::ui::components::desktop::toolbar_motion(
            "vnc-fullscreen-motion",
            shown,
            height,
            window,
            cx,
        );
        div()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .flex()
            .justify_center()
            .child(
                div()
                    .relative()
                    .w(space(480.))
                    .max_w_full()
                    .h(motion.hit_height)
                    .when(motion.mounted, |el| {
                        el.child(
                            div()
                                .absolute()
                                .top(motion.top)
                                .opacity(motion.opacity)
                                .when(!shown, |bar| {
                                    bar.capture_any_mouse_down(|_, _, cx| cx.stop_propagation())
                                        .capture_any_mouse_up(|_, _, cx| cx.stop_propagation())
                                })
                                .w_full()
                                .h(height)
                                .rounded(space(8.))
                                .overflow_hidden()
                                .shadow_md()
                                .occlude()
                                .cursor_default()
                                .child(self.toolbar(cx)),
                        )
                    })
                    .child(
                        div()
                            .id("vnc-fullscreen-edge")
                            .test_support()
                            .absolute()
                            .inset_0()
                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                if let Some(state) = &mut this.fullscreen {
                                    state.hover = *hovered;
                                    cx.notify();
                                }
                            })),
                    ),
            )
    }

    fn menu_item(entity: &Entity<Self>, key: &str, action: Action, cx: &App) -> PopupMenuItem {
        let generation = entity.read(cx).generation;
        let owner = entity.downgrade();
        PopupMenuItem::new(tr(key)).on_click(move |_, window, cx| {
            let _ = owner.update(cx, |this, cx| {
                if this.generation == generation && this.active && window.is_window_active() {
                    this.run(action, window, cx);
                }
            });
        })
    }

    pub(in crate::ui) fn display_menu(
        entity: &Entity<Self>,
        menu: PopupMenu,
        cx: &App,
    ) -> PopupMenu {
        let mode = entity.read(cx).display;
        menu.item(
            Self::menu_item(entity, "rdp.desktop.fit", Action::Fit, cx)
                .checked(mode == desktop::Scale::Fit),
        )
        .item(
            Self::menu_item(entity, "rdp.desktop.actual", Action::Actual, cx)
                .checked(mode == desktop::Scale::Actual),
        )
        .item(
            Self::menu_item(entity, "rdp.desktop.dynamic", Action::Dynamic, cx)
                .checked(mode == desktop::Scale::Dynamic),
        )
    }

    pub(in crate::ui) fn footer_tools(&self, entity: &Entity<Self>, cx: &App) -> AnyElement {
        let owner = entity.downgrade();
        let menu_owner = owner.clone();
        let popup_owner = owner.clone();
        let full_owner = owner.clone();
        let generation = self.generation;
        let immersive = self.fullscreen.is_some();
        let anchor = if immersive {
            Anchor::TopRight
        } else {
            Anchor::BottomRight
        };
        let label = tr(if immersive {
            "rdp.desktop.exit_fullscreen"
        } else {
            "rdp.desktop.fullscreen"
        });
        let icon = if immersive {
            AppIcon::Restore
        } else {
            AppIcon::Maximize
        };
        let id = entity.entity_id();
        h_flex()
            .gap(space(4.))
            .child(
                footer_tool_button(("vnc-view-only", id), self.view_only, cx)
                    .icon(if self.view_only {
                        AppIcon::Eye
                    } else {
                        AppIcon::EyeOff
                    })
                    .accessibility_label(tr("vnc.view_only"))
                    .tooltip(tr("vnc.view_only"))
                    .on_click(move |_, window, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if this.generation == generation && this.active {
                                this.toggle_read_only(window, cx);
                            }
                        });
                    }),
            )
            .child(
                footer_tool_button(("vnc-actions", id), false, cx)
                    .icon(AppIcon::MoreHorizontal)
                    .accessibility_label(tr("rdp.desktop.commands"))
                    .tooltip(tr("rdp.desktop.commands"))
                    .dropdown_menu_with_anchor(anchor, move |menu, _, cx| {
                        let Some(entity) = menu_owner.upgrade() else {
                            return menu;
                        };
                        let item = |key, action| Self::menu_item(&entity, key, action, cx);
                        let view_only = entity.read(cx).view_only;
                        let has_profile = entity.read(cx).profile.is_some();
                        Self::display_menu(&entity, menu, cx)
                            .separator()
                            .item(item("vnc.refresh", Action::Refresh))
                            .when(!view_only, |m| {
                                m.item(item("rdp.desktop.send_ctrl_alt_del", Action::CtrlAltDel))
                            })
                            .separator()
                            .label(tr("rdp.desktop.clipboard_once"))
                            .when(!view_only, |m| {
                                m.item(item("rdp.desktop.send_text", Action::SendText))
                            })
                            .item(item("rdp.desktop.receive_text", Action::ReceiveText))
                            .separator()
                            .when(has_profile, |m| {
                                m.item(item("rdp.reconnect", Action::Reconnect))
                            })
                            .item(item("rdp.disconnect", Action::Disconnect))
                    })
                    .on_open_change(move |open, window, cx| {
                        let _ = popup_owner.update(cx, |this, cx| {
                            if this.generation != generation {
                                return;
                            }
                            if *open {
                                this.release(window, cx);
                            }
                            if let Some(full) = &mut this.fullscreen {
                                full.menu = *open;
                                cx.notify();
                            }
                        });
                    }),
            )
            .child(
                footer_tool_button(("vnc-fullscreen", id), false, cx)
                    .icon(icon)
                    .accessibility_label(label.clone())
                    .tooltip(format!("{label}  Ctrl+Alt+Esc"))
                    .on_click(move |_, window, cx| {
                        let _ = full_owner.update(cx, |this, cx| {
                            if this.generation == generation && this.active {
                                this.toggle_fullscreen(window, cx);
                            }
                        });
                    }),
            )
            .into_any_element()
    }
}

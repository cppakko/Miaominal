use super::*;
use crate::ui::{
    assets::AppIcon,
    components::{
        footer_tool_button,
        shell_tokens::{ShellColors, space},
    },
};
use gpui_kit::component::Icon;
use surface::DisplayMode;

pub(super) struct Fullscreen {
    was_fullscreen: bool,
    entered: bool,
    original_size: (u16, u16),
    hovered: bool,
    menu_open: bool,
}

impl Desktop {
    pub(in crate::ui) fn is_immersive(&self) -> bool {
        self.fullscreen.is_some()
    }

    pub(super) fn effective_display(&self) -> DisplayMode {
        if self.is_immersive() && self.preferences().fixed_size().is_none() {
            DisplayMode::Dynamic
        } else {
            self.display
        }
    }

    pub(super) fn enter_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(original_size) = self.resolution() else {
            return;
        };
        if !self.active || self.is_immersive() {
            return;
        }
        let was_fullscreen = window.is_fullscreen();
        if !was_fullscreen {
            window.toggle_fullscreen();
        }
        self.fullscreen = Some(Fullscreen {
            was_fullscreen,
            entered: window.is_fullscreen(),
            original_size,
            hovered: false,
            menu_open: false,
        });
        self.capture(window, cx);
        cx.emit(DesktopEvent::ChromeChanged);
    }

    // Native fullscreen transitions can finish asynchronously. Only react to
    // a system exit once the window has actually entered fullscreen.
    pub(super) fn sync_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.fullscreen {
            if window.is_fullscreen() {
                state.entered = true;
            } else if state.entered {
                self.exit_fullscreen(window, cx);
            }
        }
    }

    pub(super) fn exit_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.fullscreen.take() else {
            return;
        };
        if !state.was_fullscreen && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        self.viewport.set(None);
        if self.display != DisplayMode::Dynamic
            && self.preferences().fixed_size().is_none()
            && let Some(session) = &self.session
        {
            session.set_resolution_with_scale(
                Some(state.original_size),
                Some(surface::desktop_scale_percent(window)),
            );
        }
        cx.emit(DesktopEvent::ChromeChanged);
        cx.notify();
    }

    pub(super) fn set_fullscreen_menu_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.fullscreen {
            state.menu_open = open;
            cx.notify();
        }
    }

    pub(super) fn fullscreen_controls(
        &self,
        screen: &Screen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shown = self
            .fullscreen
            .as_ref()
            .is_some_and(|state| state.hovered || state.menu_open || self.transfer.is_some());
        let height = space(32.).to_pixels(window.rem_size());
        let motion = crate::ui::components::desktop::toolbar_motion(
            "rdp-fullscreen-motion",
            shown,
            height,
            window,
            cx,
        );
        let width = space(416.)
            .to_pixels(window.rem_size())
            .min(window.viewport_size().width);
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
                    .w(width)
                    .h(motion.hit_height)
                    .when(motion.mounted, |layer| {
                        let colors = ShellColors::current();
                        let name = self
                            .profile
                            .as_ref()
                            .map(|profile| profile.name.clone())
                            .unwrap_or_else(|| self.host.read(cx).value().to_string());
                        let exit = tr("rdp.desktop.exit_fullscreen");
                        layer.child(
                            h_flex()
                                .id("rdp-fullscreen-toolbar")
                                .test_support()
                                .absolute()
                                .top(motion.top)
                                .opacity(motion.opacity)
                                .when(!shown, |bar| {
                                    bar.capture_any_mouse_down(|_, _, cx| cx.stop_propagation())
                                        .capture_any_mouse_up(|_, _, cx| cx.stop_propagation())
                                })
                                .w_full()
                                .h(height)
                                .px(space(6.))
                                .pl(space(10.))
                                .gap(space(6.))
                                .rounded(space(10.))
                                .bg(colors.footer)
                                .text_color(colors.foreground)
                                .text_size(space(12.))
                                .line_height(space(16.))
                                .shadow_md()
                                .occlude()
                                .cursor_default()
                                .child(
                                    Icon::new(AppIcon::Rdp)
                                        .size(space(16.))
                                        .text_color(colors.primary),
                                )
                                .child(div().flex_1().min_w_0().truncate().child(name))
                                .when(self.transfer.is_none(), |row| {
                                    row.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(colors.muted)
                                            .child(format!("{} × {}", screen.width, screen.height)),
                                    )
                                })
                                .child(self.quality_button(&cx.entity(), cx))
                                .child(self.desktop_commands(&cx.entity(), cx))
                                .child(
                                    footer_tool_button("rdp-exit-fullscreen", false, cx)
                                        .size(space(26.))
                                        .icon(AppIcon::Restore)
                                        .accessibility_label(exit.clone())
                                        .tooltip(format!("{exit}  Ctrl+Alt+Esc"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.exit_fullscreen(window, cx)
                                        })),
                                ),
                        )
                    })
                    // A transparent hover target above the toolbar bridges the
                    // menu-bar gap without stealing clicks from the desktop.
                    .child(
                        div()
                            .id("rdp-fullscreen-edge")
                            .test_support()
                            .absolute()
                            .inset_0()
                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                if let Some(state) = &mut this.fullscreen {
                                    state.hovered = *hovered;
                                    cx.notify();
                                }
                            })),
                    ),
            )
    }
}

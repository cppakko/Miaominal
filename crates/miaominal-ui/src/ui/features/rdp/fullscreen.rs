use super::*;
use surface::DisplayMode;

pub(super) struct Fullscreen {
    was_fullscreen: bool,
    entered: bool,
    original_size: (u16, u16),
    show_controls: bool,
}

impl Desktop {
    pub(in crate::ui) fn is_immersive(&self) -> bool {
        self.fullscreen.is_some()
    }

    pub(super) fn effective_display(&self) -> DisplayMode {
        if self.is_immersive() {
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
            show_controls: false,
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
            && let Some(session) = &self.session
        {
            session.set_resolution(Some(state.original_size));
        }
        cx.emit(DesktopEvent::ChromeChanged);
        cx.notify();
    }

    pub(super) fn fullscreen_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self
            .fullscreen
            .as_ref()
            .is_some_and(|state| state.show_controls);
        div()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("rdp-fullscreen-edge")
                    .test_support()
                    .w(rems(17.))
                    .h(rems(if shown { 3. } else { 0.35 }))
                    .occlude()
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if let Some(state) = &mut this.fullscreen {
                            state.show_controls = *hovered;
                            cx.notify();
                        }
                    }))
                    .when(shown, |edge| {
                        edge.flex()
                            .items_center()
                            .justify_center()
                            .rounded_b_lg()
                            .bg(cx.theme().background)
                            .shadow_md()
                            .child(
                                Button::new("rdp-exit-fullscreen")
                                    .ghost()
                                    .small()
                                    .label(format!(
                                        "{}   Ctrl+Alt+Esc",
                                        tr("rdp.desktop.exit_fullscreen")
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.exit_fullscreen(window, cx)
                                    })),
                            )
                    }),
            )
    }
}

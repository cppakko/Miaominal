//! GPUI prompts live above the window root, including menus and detached views.
use super::{BasicDialogActionTone, animation::render_basic_dialog, basic_dialog_action_button};
use crate::ui::i18n;
use gpui_kit::{
    App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, PromptButton,
    PromptLevel, PromptResponse, Render, Role, Window, WindowBounds, WindowOptions,
    component::{h_flex, scroll::ScrollableElement as _},
    div,
    prelude::*,
    px, rgb, size,
};

pub(in crate::ui) fn install(cx: &mut App) {
    cx.set_prompt_builder(|level, title, detail, buttons, handle, window, cx| {
        let view = AppPrompt::new(level, title.into(), detail.map(str::to_owned), buttons, cx);
        handle.with_view(view, window, cx)
    });
}

pub(in crate::ui) fn confirm(
    title: String,
    detail: Option<String>,
    action: PromptButton,
    window: &mut Window,
    cx: &mut App,
    proceed: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    if window.has_active_prompt() {
        return;
    }
    let answer = window.prompt(
        PromptLevel::Warning,
        &title,
        detail.as_deref(),
        &[
            PromptButton::cancel(i18n::string("dialogs.common.cancel")),
            action,
        ],
        cx,
    );
    window
        .spawn(cx, async move |cx| {
            if answer.await == Ok(1) {
                let _ = cx.update(proceed);
            }
        })
        .detach();
}

struct AppPrompt {
    level: PromptLevel,
    title: String,
    detail: Option<String>,
    buttons: Vec<(PromptButton, FocusHandle)>,
}

impl AppPrompt {
    fn new(
        level: PromptLevel,
        title: String,
        detail: Option<String>,
        buttons: &[PromptButton],
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            let mut buttons: Vec<_> = buttons
                .iter()
                .cloned()
                .map(|button| (button, cx.focus_handle()))
                .collect();
            if buttons.is_empty() {
                buttons.push((
                    PromptButton::cancel(i18n::string("dialogs.common.close")),
                    cx.focus_handle(),
                ));
            }
            Self {
                level,
                title,
                detail,
                buttons,
            }
        })
    }

    fn cancel_index(&self) -> Option<usize> {
        self.buttons
            .iter()
            .position(|(button, _)| button.is_cancel())
    }

    // A window prompt is painted outside Root's Tab handler. Keep focus on its
    // own buttons and leave Enter and Space to the focused button.
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.buttons.len();
        match event.keystroke.key.as_str() {
            "escape" => {
                if let Some(index) = self.cancel_index() {
                    cx.emit(PromptResponse(index));
                }
            }
            "tab" => {
                let current = self
                    .buttons
                    .iter()
                    .position(|(_, focus)| focus.is_focused(window))
                    .unwrap_or(0);
                let step = if event.keystroke.modifiers.shift {
                    count - 1
                } else {
                    1
                };
                self.buttons[(current + step) % count].1.focus(window, cx);
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }
}

impl EventEmitter<PromptResponse> for AppPrompt {}

impl Focusable for AppPrompt {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.buttons[self.cancel_index().unwrap_or(0)].1.clone()
    }
}

impl Render for AppPrompt {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = miaominal_settings::current_theme().material.roles;
        let actions = h_flex()
            .w_full()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .children(
                self.buttons
                    .iter()
                    .enumerate()
                    .map(|(index, (button, focus))| {
                        let tone = match (self.level, button) {
                            (
                                PromptLevel::Warning | PromptLevel::Critical,
                                PromptButton::Other(_),
                            ) => BasicDialogActionTone::Destructive,
                            _ => BasicDialogActionTone::Default,
                        };
                        basic_dialog_action_button(
                            format!("prompt-action-{index}"),
                            button.label().clone(),
                            tone,
                        )
                        .track_focus(focus)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(PromptResponse(index));
                            cx.stop_propagation();
                        }))
                    }),
            );
        let body = self.detail.as_ref().map(|detail| {
            div()
                .w_full()
                .min_w_0()
                .max_h((window.viewport_size().height - px(220.)).max(px(64.)))
                .overflow_y_scrollbar()
                .text_size(miaominal_settings::FontSize::Heading.scaled())
                .line_height(miaominal_settings::scaled_line_height(20.))
                .text_color(rgb(roles.on_surface_variant))
                .child(detail.clone())
                .into_any_element()
        });
        div()
            .id("app-prompt")
            .role(Role::AlertDialog)
            .aria_label(self.title.clone())
            .when_some(self.detail.clone(), |this, detail| {
                this.aria_description(detail)
            })
            .size_full()
            .relative()
            .font(miaominal_settings::interface_font())
            .capture_key_down(cx.listener(Self::key_down))
            .on_any_mouse_down(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(render_basic_dialog(
                "app-prompt",
                self.title.clone(),
                None,
                body,
                actions.into_any_element(),
                cx.reduce_motion().then_some(0.),
            ))
    }
}

/// Show a startup failure without constructing the workspace or its services.
pub fn open_startup_error(title: String, message: String, cx: &mut App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(600.), px(400.)),
            cx,
        ))),
        window_min_size: Some(size(px(360.), px(320.))),
        ..Default::default()
    };
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        window.set_window_title("Miaominal");
        window.on_window_should_close(cx, |_, cx| {
            cx.quit();
            true
        });
        let view = AppPrompt::new(
            PromptLevel::Critical,
            title,
            Some(message),
            &[PromptButton::cancel(i18n::string("dialogs.common.close"))],
            cx,
        );
        cx.subscribe(&view, |_, _: &PromptResponse, cx| cx.quit())
            .detach();
        window.focus(&view.focus_handle(cx), cx);
        view
    });
    cx.spawn(async move |cx| match opening.await {
        Ok(_) => cx.update(|cx| cx.activate(true)),
        Err(error) => {
            eprintln!("failed to display startup error: {error:#}");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

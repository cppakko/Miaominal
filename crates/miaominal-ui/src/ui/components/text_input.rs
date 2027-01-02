use super::{HintedEditor, HintedInput, icon_button};
use crate::ui::assets::AppIcon;
use gpui_kit::component::{
    Icon, Sizable as _, Size, h_flex,
    input::{EditorState, InputState},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AvailableSpace, Div, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement, Role, SharedString, Styled, Window, canvas, div,
    prelude::FluentBuilder as _, px, rgb,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextInputSurface {
    Low,
    Highest,
    Editor,
}

impl TextInputSurface {
    pub(in crate::ui) fn background(self) -> u32 {
        let roles = miaominal_settings::current_theme().material.roles;

        match self {
            Self::Low => roles.surface_container_low,
            Self::Highest => roles.surface_container_highest,
            Self::Editor if miaominal_settings::current_theme().material.dark => {
                roles.surface_container_high
            }
            Self::Editor => roles.surface_container_lowest,
        }
    }
}

pub(crate) fn surface_text_input(
    input: &Entity<InputState>,
    surface: TextInputSurface,
) -> HintedInput {
    let roles = miaominal_settings::current_theme().material.roles;

    HintedInput::new(input)
        .focus_ring(px(14.0))
        .w_full()
        .border_0()
        .rounded(px(14.0))
        .text_color(rgb(roles.on_surface))
        .bg(rgb(surface.background()))
}

pub(crate) fn field_label(label: impl Into<SharedString>, required: bool) -> impl IntoElement {
    let roles = miaominal_settings::current_theme().material.roles;

    h_flex()
        .items_center()
        .gap_1()
        .child(
            div()
                .text_size(miaominal_settings::FontSize::Input.scaled())
                .text_color(rgb(roles.on_surface_variant))
                .child(label.into()),
        )
        .when(required, |this| {
            this.child(
                div()
                    .text_size(miaominal_settings::FontSize::Input.scaled())
                    .text_color(rgb(roles.error))
                    .child("*"),
            )
        })
}

pub(crate) fn field_stack(
    label: impl Into<SharedString>,
    required: bool,
    field: impl IntoElement,
) -> impl IntoElement {
    v_flex()
        .w_full()
        .gap_2()
        .child(field_label(label, required))
        .child(field)
}

pub(crate) fn surface_text_input_stack(
    label: impl Into<SharedString>,
    input: Entity<InputState>,
    surface: TextInputSurface,
    required: bool,
) -> impl IntoElement {
    field_stack(label, required, surface_text_input(&input, surface).large())
}

pub(crate) fn surface_text_input_action_stack(
    label: impl Into<SharedString>,
    input: Entity<InputState>,
    surface: TextInputSurface,
    required: bool,
    action: AnyElement,
) -> impl IntoElement {
    field_stack(
        label,
        required,
        h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(surface_text_input(&input, surface).large()),
            )
            .child(div().flex_shrink_0().child(action)),
    )
}

fn render_secret_toggle_button(
    icon: AppIcon,
    surface: TextInputSurface,
    disabled: bool,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let roles = miaominal_settings::current_theme().material.roles;

    let size = 30.0;
    let radius = match surface {
        TextInputSurface::Low => size / 2.0,
        TextInputSurface::Editor | TextInputSurface::Highest => 10.0,
    };
    if disabled {
        div()
            .size(px(size))
            .rounded(px(radius))
            .bg(rgb(roles.surface_container_highest))
            .opacity(0.5)
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(roles.on_surface_variant))
            .child(Icon::new(icon).small())
            .into_any_element()
    } else {
        icon_button(
            icon,
            size,
            radius,
            Some(roles.surface_container_highest),
            Some(roles.on_surface_variant),
            Some(roles.outline_variant),
            on_toggle,
        )
        .into_any_element()
    }
}

pub(crate) fn surface_secret_text_input(
    input: Entity<InputState>,
    surface: TextInputSurface,
    size: impl Into<Size>,
    disabled: bool,
    trailing: Option<AnyElement>,
    reveal_icon: AppIcon,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let size = size.into();

    h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .child(
            div().flex_1().min_w(px(0.0)).child(
                surface_text_input(&input, surface)
                    .with_size(size)
                    .disabled(disabled),
            ),
        )
        .child(div().flex_shrink_0().child(trailing.unwrap_or_else(|| {
            render_secret_toggle_button(reveal_icon, surface, disabled, on_toggle)
        })))
}

pub(crate) struct SecretTextInputStackOptions {
    pub surface: TextInputSurface,
    pub size: Size,
    pub required: bool,
    pub disabled: bool,
    pub trailing: Option<AnyElement>,
    pub reveal_icon: AppIcon,
}

pub(crate) fn surface_secret_text_input_stack(
    label: impl Into<SharedString>,
    input: Entity<InputState>,
    options: SecretTextInputStackOptions,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    field_stack(
        label,
        options.required,
        surface_secret_text_input(
            input,
            options.surface,
            options.size,
            options.disabled,
            options.trailing,
            options.reveal_icon,
            on_toggle,
        ),
    )
}

pub(crate) fn surface_text_editor(
    input: &Entity<EditorState>,
    height: f32,
    surface: TextInputSurface,
) -> Div {
    let input = input.clone();
    div()
        .w_full()
        .h(px(height))
        .rounded(px(16.0))
        .bg(rgb(surface.background()))
        .overflow_hidden()
        .child(
            canvas(
                move |bounds, window, cx| {
                    // The first code editor loads the syntax definitions. Keep
                    // the field's height and Tab position without doing that
                    // work for a field below the fold. Only test the vertical
                    // clip so a horizontal reveal never mounts it mid-slide.
                    let focus = input.focus_handle(cx);
                    let visible = window.content_mask().bounds.size.height > px(0.0);
                    let mut element = if visible || focus.contains_focused(window, cx) {
                        HintedEditor::new(&input)
                            .size_full()
                            .appearance(false)
                            .p_3()
                            .outer_padding(px(12.0))
                            .container_h_full()
                            .into_any_element()
                    } else {
                        // The base frame participates in the scroll owner's
                        // keyboard reveal protocol even before the first edit.
                        gpui_kit::base::InputBase::new(("input", input.entity_id()))
                            .track_focus(&focus)
                            .role(Role::MultilineTextInput)
                            .size_full()
                            .into_any_element()
                    };
                    element.prepaint_as_root(
                        bounds.origin,
                        bounds.size.map(AvailableSpace::Definite),
                        window,
                        cx,
                    );
                    element
                },
                |_, mut element, window, cx| element.paint(window, cx),
            )
            .size_full(),
        )
}

pub(crate) fn surface_text_editor_stack(
    label: impl Into<SharedString>,
    input: Entity<EditorState>,
    height: f32,
    surface: TextInputSurface,
    required: bool,
) -> impl IntoElement {
    field_stack(
        label,
        required,
        surface_text_editor(&input, height, surface),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::components::button::Button;
    use gpui_kit::{
        AppContext as _, Context, Render, ScrollDelta, ScrollHandle,
        StatefulInteractiveElement as _, TestAppContext, TestSupportExt as _,
        component::{Root, scroll::ScrollableElement as _},
        point,
        test::TestWindowExt as _,
    };

    struct EditorForm(Entity<EditorState>, ScrollHandle);

    impl Render for EditorForm {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .relative()
                .w(px(400.0))
                .h(px(200.0))
                .child(
                    div()
                        .id("form-scroll")
                        .size_full()
                        .track_scroll(&self.1)
                        .overflow_y_scroll()
                        .test_support()
                        .child(
                            v_flex()
                                .w_full()
                                .child(Button::new("before").label("Before"))
                                .child(div().h(px(300.0)))
                                .child(surface_text_editor(&self.0, 116.0, TextInputSurface::Low))
                                .child(Button::new("after").label("After")),
                        ),
                )
                .vertical_scrollbar(&self.1)
        }
    }

    #[gpui_kit::test]
    fn clipped_editor_skips_layout_but_remains_a_tab_stop_and_keeps_its_draft(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let mut state = None;
        let scroll = ScrollHandle::new();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let editor = cx.new(|cx| EditorState::new(window, cx).language("bash").folding(false));
            state = Some(editor.clone());
            let view = cx.new(|_| EditorForm(editor, scroll.clone()));
            Root::new(view, window, cx)
        });
        let state = state.unwrap();
        let field = ("input", state.entity_id());
        cx.update(|window, cx| {
            window.activate_window();
            window.render_frame(cx);
            assert!(!window.find(field).visible());
            assert!(state.read(cx).prepaint_caret_geometry().is_none());
            window.press("tab", cx);
            window.render_frame(cx);
            assert_eq!(window.find("before").focused(), Some(true));
            window.press("tab", cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(state.focus_handle(cx).is_focused(window));
            assert!(window.find(field).visible(), "Tab must reveal the editor");
            window.input("echo hello", cx);
            assert_eq!(state.read(cx).value().as_ref(), "echo hello");
            window.focus_next(cx);
            window.render_frame(cx);
            assert_eq!(window.find("after").focused(), Some(true));
            scroll.set_offset(Default::default());
            window.render_frame(cx);
            assert!(!window.find(field).visible());
            window.press("shift-tab", cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(state.focus_handle(cx).is_focused(window));
            assert!(
                window.find(field).visible(),
                "Shift+Tab must reveal the editor"
            );
            window.focus_prev(cx);
            scroll.set_offset(Default::default());
            window.render_frame(cx);
            window.scroll(
                "form-scroll",
                ScrollDelta::Pixels(point(px(0.0), px(-800.0))),
                cx,
            );
            window.render_frame(cx);
            assert!(window.find(field).visible());
            window.click(field, cx);
            assert!(state.focus_handle(cx).is_focused(window));
            scroll.set_offset(Default::default());
            window.render_frame(cx);
            assert!(state.focus_handle(cx).is_focused(window));
            assert_eq!(state.read(cx).value().as_ref(), "echo hello");
        });
    }
}

//! Shared structure for the five catalog drawers. Only the middle region scrolls.
mod draft;
use super::{
    HintedInput, TextInputSurface,
    button::Button,
    shell_tokens::{ShellMetrics, space},
};
use crate::ui::{assets::AppIcon, i18n};
pub(in crate::ui) use draft::{Draft, DraftBaseline, close_action, guard};
use gpui_kit::{
    AnimationExt as _, App, Div, Entity, Focusable, FontWeight, IntoElement, SharedString, Window,
    component::{
        Icon, Sizable as _, h_flex,
        input::InputState,
        menu::{DropdownMenu as _, PopupMenuItem},
        scroll::ScrollableElement as _,
        v_flex,
    },
    div,
    prelude::*,
    px, rgb,
};

const INSET: f32 = 20.;
pub(in crate::ui) const CONTENT_WIDTH: f32 = super::metrics::EDITOR_DRAWER_WIDTH - INSET * 2.;

pub(in crate::ui) fn frame(
    selection: impl Into<gpui_kit::ElementId>,
    header: impl IntoElement,
    body: impl IntoElement,
    footer: impl IntoElement,
) -> Div {
    let roles = miaominal_settings::current_theme().material.roles;
    v_flex()
        .size_full()
        .min_w_0()
        .min_h_0()
        .relative()
        .rounded(space(ShellMetrics::CARD_RADIUS))
        .overflow_hidden()
        .bg(rgb(roles.surface_container))
        .child(
            div()
                .flex_shrink_0()
                .pl(px(INSET))
                .pr(px(14.))
                .py(space(14.))
                .child(header),
        )
        // The shell owns the slide and list reflow. Changing the selection only fades
        // the fields, leaving the header, scroll viewport and actions in place.
        .child(div().flex_1().min_h_0().child(body).with_animation(
            selection,
            super::animation::list_enter_animation(),
            |body, progress| body.opacity(0.35 + 0.65 * progress),
        ))
        .child(
            div()
                .flex_shrink_0()
                .px(px(INSET))
                .pt(space(10.))
                .pb(space(16.))
                .child(footer),
        )
}

pub(in crate::ui) fn scroll(content: impl IntoElement) -> impl IntoElement {
    div()
        .size_full()
        .overflow_y_scrollbar()
        .child(stack().child(content))
}

pub(in crate::ui) fn stack() -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .gap(space(12.))
        .px(px(INSET))
        .pt(space(2.))
        .pb(space(6.))
}

pub(in crate::ui) fn header(
    icon: impl IntoElement,
    title: impl IntoElement,
    subtitle: impl IntoElement,
    more: Option<gpui_kit::AnyElement>,
    close: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    h_flex()
        .w_full()
        .gap(space(5.))
        .child(div().flex_shrink_0().mr(space(7.)).child(icon))
        .child(v_flex().flex_1().min_w_0().child(title).child(subtitle))
        .children(more)
        .child(
            icon_action(
                "drawer-close",
                AppIcon::Close,
                i18n::string("editor_drawer.close"),
            )
            .on_click(move |_, window, cx| close(window, cx)),
        )
}

pub(in crate::ui) fn title(text: impl Into<SharedString>) -> Div {
    let roles = miaominal_settings::current_theme().material.roles;
    div()
        .w_full()
        .truncate()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(space(19.))
        .line_height(space(28.))
        .text_color(rgb(roles.on_surface))
        .child(text.into())
}

pub(in crate::ui) fn subtitle(text: impl Into<SharedString>) -> Div {
    let roles = miaominal_settings::current_theme().material.roles;
    div()
        .min_w_0()
        .truncate()
        .text_size(space(12.5))
        .line_height(space(20.))
        .text_color(rgb(roles.on_surface_variant))
        .child(text.into())
}

#[derive(IntoElement)]
struct NameInput {
    input: Entity<InputState>,
    label: Option<String>,
    edit_label: String,
}

impl gpui_kit::RenderOnce for NameInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let roles = miaominal_settings::current_theme().material.roles;
        let focused = self.input.focus_handle(cx).is_focused(window);
        let value = self.input.read(cx).value();
        let preview = !focused && !value.is_empty();
        let input = HintedInput::new(&self.input)
            .xsmall()
            .appearance(false)
            .w_full()
            .p_0()
            .h(space(29.))
            .hint_left(px(0.))
            .text_metrics(
                miaominal_settings::scaled_font_size(17.),
                miaominal_settings::scaled_font_size(26.),
            )
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(roles.on_surface));
        // Keep the actual input mounted for keyboard focus, IME and pointer placement.
        // At rest an ellipsized label avoids cutting off a character at the edge.
        let text = div()
            .relative()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .w_full()
                    .when(preview, |field| field.opacity(0.))
                    .child(input),
            )
            .when(preview, |body| {
                body.child(title(value).text_size(space(17.)).absolute().inset_0())
            });
        let target = self.input;
        let focus = target.focus_handle(cx);
        let surface = rgb(TextInputSurface::Editor.background());
        h_flex()
            .w_full()
            .min_w_0()
            .h(space(42.))
            .pl(space(11.))
            .pr(space(5.))
            .gap(space(6.))
            .rounded(space(14.))
            .bg(surface)
            .border_2()
            .border_color(if focused { rgb(roles.primary) } else { surface })
            .cursor_text()
            .when(!focused, |field| {
                field.hover(|field| field.border_color(rgb(roles.outline_variant)))
            })
            .on_mouse_down(gpui_kit::MouseButton::Left, move |_, window, cx| {
                if !focus.is_focused(window) {
                    window.focus(&focus, cx);
                }
            })
            .when_some(self.label, |field, label| {
                field.child(
                    subtitle(label)
                        .flex_shrink_0()
                        .pr(space(9.))
                        .border_r_1()
                        .border_color(rgb(roles.outline_variant))
                        .mr(space(3.)),
                )
            })
            .child(text)
            .child(
                icon_action("drawer-rename", AppIcon::Edit, self.edit_label)
                    .size(space(28.))
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        window.focus(&target.focus_handle(cx), cx);
                        target.update(cx, |state, cx| state.select_all(window, cx));
                    }),
            )
    }
}

pub(in crate::ui) fn name(input: &Entity<InputState>, edit_label: String) -> Div {
    name_field(input, None, edit_label)
}

pub(in crate::ui) fn name_field(
    input: &Entity<InputState>,
    label: Option<String>,
    edit_label: String,
) -> Div {
    div().w_full().min_w_0().child(NameInput {
        input: input.clone(),
        label,
        edit_label,
    })
}

pub(in crate::ui) fn icon_action(id: &'static str, icon: AppIcon, label: String) -> Button {
    let roles = miaominal_settings::current_theme().material.roles;
    Button::new(id)
        .ghost()
        .rounded_full()
        .p_0()
        .flex_shrink_0()
        .size(space(32.))
        .tooltip(label.clone())
        .accessibility_label(label)
        .child(
            Icon::new(icon)
                .size(space(if icon == AppIcon::Edit { 14. } else { 17. }))
                .text_color(rgb(roles.on_surface_variant)),
        )
}

pub(in crate::ui) fn more(
    id: &'static str,
    label: String,
    delete: impl Fn(&mut App) + 'static,
) -> gpui_kit::AnyElement {
    let delete = std::rc::Rc::new(delete);
    icon_action(
        id,
        AppIcon::MoreHorizontal,
        i18n::string("editor_drawer.more"),
    )
    .dropdown_caret(false)
    .dropdown_menu(move |menu, _, _| {
        let delete = delete.clone();
        menu.item(
            PopupMenuItem::new(label.clone())
                .icon(Icon::new(AppIcon::Trash))
                .on_click(move |_, _, cx| delete(cx)),
        )
    })
    .into_any_element()
}

pub(in crate::ui) fn field(label: String, control: impl IntoElement) -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .gap(space(5.))
        .child(subtitle(label))
        .child(control)
}

pub(in crate::ui) fn line(label: String, value: String) -> Div {
    let roles = miaominal_settings::current_theme().material.roles;
    h_flex()
        .w_full()
        .gap(space(12.))
        .py(space(9.))
        .border_b_1()
        .border_color(rgb(roles.outline_variant).opacity(0.48))
        .child(subtitle(label).flex_shrink_0())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_right()
                .text_size(space(14.))
                .text_color(rgb(roles.on_surface))
                .child(value),
        )
}

pub(in crate::ui) fn footer_with_error(actions: impl IntoElement, error: Option<String>) -> Div {
    let roles = miaominal_settings::current_theme().material.roles;
    v_flex()
        .w_full()
        .gap(space(8.))
        .when_some(error, |footer, error| {
            footer.child(
                div()
                    .w_full()
                    .text_color(rgb(roles.error))
                    .max_h(space(64.))
                    .overflow_y_scrollbar()
                    .text_size(space(13.))
                    .line_height(space(18.))
                    .child(error),
            )
        })
        .child(actions)
}

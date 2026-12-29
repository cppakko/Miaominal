use super::*;
use crate::ui::components::button::Button;
use crate::ui::contracts::AppCommand;
use crate::ui::i18n;
use gpui_kit::EventEmitter;
use gpui_kit::component::{Icon, scroll::ScrollableElement};

// The worker joins anyhow contexts with ": ". Promote the final cause for
// single-line failures without splitting host:port, IPv6 or multiline output.
pub(in crate::ui) fn opening_error_lines(error: &str) -> (&str, Option<&str>) {
    if !error.contains('\n')
        && let Some((context, cause)) = error.rsplit_once(": ")
        && context.contains("failed")
        && !cause.trim().is_empty()
    {
        return (cause, Some(context));
    }
    (error, None)
}

pub(in crate::ui) fn copy_error_button<T: EventEmitter<AppCommand> + 'static>(
    id: SharedString,
    original_error: SharedString,
    weak: gpui_kit::WeakEntity<T>,
) -> Button {
    copy_error_action(id, original_error, move |cx| {
        let _ = weak.update(cx, |_, cx| {
            cx.emit(AppCommand::Feedback(i18n::string(
                "session.workspace.error_copied",
            )));
        });
    })
}

pub(in crate::ui) fn copy_error_action(
    id: SharedString,
    original_error: SharedString,
    copied: impl Fn(&mut App) + 'static,
) -> Button {
    let roles = miaominal_settings::current_theme().material.roles;
    let copy_label = SharedString::from(i18n::string("session.workspace.copy_error"));
    Button::new(id)
        .ghost()
        .size(space(32.))
        .rounded_full()
        .self_center()
        .flex_shrink_0()
        .p_0()
        .accessibility_label(copy_label.clone())
        .tooltip(copy_label)
        .child(
            Icon::new(AppIcon::Copy)
                .size(space(16.))
                .text_color(rgb(roles.on_surface_variant)),
        )
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                original_error.to_string(),
            ));
            copied(cx);
        })
}

pub(in crate::ui) fn opening_error_details(
    tab_id: TabId,
    error: &str,
    copy: Button,
    retry: impl IntoElement + Styled,
) -> AnyElement {
    let roles = miaominal_settings::current_theme().material.roles;
    let (cause, context) = opening_error_lines(error);
    let message = v_flex()
        .w_full()
        .gap(space(3.))
        .text_left()
        .child(
            div()
                .w_full()
                .text_size(space(14.))
                .line_height(space(21.))
                .text_color(rgb(roles.on_surface))
                .font_weight(FontWeight::MEDIUM)
                .child(cause.to_owned()),
        )
        .when_some(context, |this, context| {
            this.child(
                div()
                    .w_full()
                    .text_size(space(13.))
                    .line_height(space(19.))
                    .text_color(rgb(roles.on_surface_variant))
                    .child(context.to_owned()),
            )
        });
    v_flex()
        .w_full()
        .max_w(space(416.))
        .min_w_0()
        .min_h_0()
        .items_center()
        .gap(space(18.))
        .child(
            h_flex()
                .w_full()
                .min_h_0()
                .items_stretch()
                .pl(space(16.))
                .pr(space(10.))
                .rounded(space(14.))
                .bg(rgb(roles.surface_container))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .min_h(space(56.))
                        .justify_center()
                        .h_auto()
                        .pr(space(10.))
                        .py(space(12.))
                        .max_h(space(128.))
                        .overflow_y_scrollbar()
                        .id(("opening-error-message", tab_id.raw()))
                        .child(message),
                )
                .child(copy),
        )
        .child(retry.flex_shrink_0().min_w(space(104.)))
        .into_any_element()
}

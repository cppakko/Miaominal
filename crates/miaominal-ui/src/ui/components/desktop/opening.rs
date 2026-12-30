//! Both desktop viewers reveal the first frame through the workspace connection layer.
use crate::ui::{
    components::{
        button::Button,
        connection,
        shell_tokens::{ShellMetrics, space},
    },
    contracts::{TabId, desktop::DesktopEvent},
    i18n,
};
use gpui_kit::{prelude::*, *};

pub(in crate::ui) fn opening_error<T: EventEmitter<DesktopEvent> + 'static>(
    id: TabId,
    copy_id: &'static str,
    error: String,
    actions: Div,
    cx: &Context<T>,
) -> AnyElement {
    let owner = cx.weak_entity();
    let copy = connection::copy_error_action(copy_id.into(), error.clone().into(), move |cx| {
        let _ = owner.update(cx, |_, cx| {
            cx.emit(DesktopEvent::Feedback(i18n::string(
                "session.workspace.error_copied",
            )));
        });
    });
    connection::opening_error_details(id, &error, copy, actions)
}

pub(in crate::ui) fn opening_layer(
    id: TabId,
    progress: &connection::Progress,
    summary: impl FnOnce() -> String,
    details: Option<AnyElement>,
    cancel: impl FnOnce() -> Option<Button>,
    window: &mut Window,
    cx: &App,
) -> Option<AnyElement> {
    let content = connection::render(
        id,
        progress,
        summary,
        details,
        connection::Mask::Framed,
        window,
        cx,
    )?;
    Some(
        div()
            .id(("desktop-opening", id.raw()))
            .absolute()
            .inset_0()
            .mx(space(ShellMetrics::WORKSPACE_MARGIN))
            .occlude()
            .child(content)
            .when_some(cancel(), |layer, button| {
                layer.child(
                    div()
                        .absolute()
                        .bottom_4()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(button),
                )
            })
            .test_support()
            .into_any_element(),
    )
}

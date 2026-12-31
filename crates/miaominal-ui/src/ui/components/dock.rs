//! A page owns its commands. The shell mounts only the current set in the shared dock.
use super::{
    button::Button,
    fab_button::dock_button_base,
    md3_spinner,
    shell_tokens::{ShellColors, ShellMetrics, space},
};
use crate::ui::assets::AppIcon;
use gpui_kit::{
    AnyElement, App, Div, ElementId, IntoElement, SharedString, TestSupportExt as _, Window,
    component::{Disableable, Icon, h_flex},
    div,
    prelude::*,
};

pub(in crate::ui) struct DockAction {
    pub key: &'static str,
    pub element: AnyElement,
}

pub(in crate::ui) struct DockedPanel {
    pub content: AnyElement,
    pub action: Option<DockAction>,
}

impl DockedPanel {
    pub fn new(content: impl IntoElement) -> Self {
        Self {
            content: content.into_any_element(),
            action: None,
        }
    }

    pub fn with_action(mut self, key: &'static str, action: impl IntoElement) -> Self {
        self.action = Some(DockAction {
            key,
            element: action.into_any_element(),
        });
        self
    }

    #[cfg(test)]
    pub fn test_surface(self) -> Div {
        gpui_kit::div()
            .relative()
            .size_full()
            .child(self.content)
            .when_some(self.action, |root, action| {
                root.child(
                    h_flex()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .justify_center()
                        .h(space(ShellMetrics::NAV_BAR_HEIGHT))
                        .child(action.element),
                )
            })
    }
}

pub(in crate::ui) fn actions(items: impl IntoIterator<Item = AnyElement>) -> Div {
    h_flex().flex_none().gap(space(4.)).children(items)
}

pub(in crate::ui) enum Action {
    Primary,
    Save { busy: bool },
    Secondary,
}

pub(in crate::ui) fn compact(window: &Window, action: Action) -> bool {
    let width = f32::from(window.viewport_size().width) * 14. / f32::from(window.rem_size());
    match action {
        Action::Primary | Action::Save { .. } => width < 460.,
        Action::Secondary => width < 700.,
    }
}

/// Preserve the localized button's footprint without a clickable or focusable
/// cancel action while the save is being committed.
pub(in crate::ui) fn cancel(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    saving: bool,
    window: &Window,
    cx: &App,
    on_cancel: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let cancel = button(id, label, None, Action::Secondary, window, cx, on_cancel);
    if saving {
        div()
            .flex_none()
            .invisible()
            .child(cancel.disabled(true).tab_stop(false))
            .into_any_element()
    } else {
        cancel.into_any_element()
    }
}

pub(in crate::ui) fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<AppIcon>,
    action: Action,
    window: &Window,
    cx: &App,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Button {
    let primary = !matches!(action, Action::Secondary);
    let saving = matches!(action, Action::Save { busy: true });
    let compact = compact(window, action);
    let label = label.into();
    let button = dock_button_base(id, label.clone(), primary, cx, on_click)
        .flex_none()
        .disabled(saving);
    let (button, content) = if compact {
        (
            button
                .w(space(ShellMetrics::NAV_INDICATOR_HEIGHT))
                .p_0()
                .when(!saving, |button| button.tooltip(label)),
            h_flex().child(
                Icon::new(icon.unwrap_or(AppIcon::Close))
                    .size(space(ShellMetrics::DOCK_ACTION_ICON_SIZE)),
            ),
        )
    } else {
        (
            button.px(space(if primary { 16. } else { 12. })),
            h_flex()
                .gap(space(8.))
                .when_some(icon, |row, icon| {
                    row.child(Icon::new(icon).size(space(ShellMetrics::DOCK_ACTION_ICON_SIZE)))
                })
                .child(label),
        )
    };
    if !saving {
        return button.child(content);
    }
    // Retain the measured label width so the dock spring and adjacent hitboxes stay put.
    button
        .accessibility_label(crate::ui::i18n::string("persistence.saving"))
        .child(
            div().relative().child(content.invisible()).child(
                h_flex().absolute().inset_0().justify_center().child(
                    div()
                        .id("dock-save-spinner")
                        .test_support()
                        .child(md3_spinner(18.).color(ShellColors::current().on_primary_container)),
                ),
            ),
        )
}

use crate::ui::assets::AppIcon;
use crate::ui::components::button::{Button, ButtonCustomVariant};
use crate::ui::components::shell_tokens::{ShellColors, ShellMetrics, space};
use gpui_kit::component::{Icon, IconName, Selectable as _, Sizable as _};
use gpui_kit::{
    App, Div, ElementId, InteractiveElement, MouseButton, ParentElement, SharedString, Styled,
    Window, div, px, rgb,
};

pub(crate) fn footer_tool_button(id: impl Into<ElementId>, selected: bool, cx: &App) -> Button {
    let colors = ShellColors::current();
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(colors.footer.opacity(0.0))
                .foreground(if selected {
                    colors.primary
                } else {
                    colors.muted
                })
                .hover_foreground(colors.primary)
                .hover(colors.primary.opacity(0.08))
                .active(colors.primary.opacity(0.12)),
        )
        .rounded(px(999.0))
        .size(space(ShellMetrics::TOOL_SIZE))
        .selected(selected)
}

#[derive(Clone)]
pub(crate) enum IconButtonIcon {
    App(AppIcon),
    Component(IconName),
}

impl From<AppIcon> for IconButtonIcon {
    fn from(icon: AppIcon) -> Self {
        Self::App(icon)
    }
}

impl From<IconName> for IconButtonIcon {
    fn from(icon: IconName) -> Self {
        Self::Component(icon)
    }
}

impl IconButtonIcon {
    fn element(self) -> Icon {
        match self {
            Self::App(icon) => Icon::new(icon),
            Self::Component(icon) => Icon::new(icon),
        }
    }
}

pub(crate) fn icon_button(
    icon: AppIcon,
    size: f32,
    background: Option<u32>,
    foreground: Option<u32>,
    border: Option<u32>,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let mut button = div()
        .size(px(size))
        .flex_shrink_0()
        .rounded_full()
        .bg(rgb(
            background.unwrap_or_else(default_icon_button_background)
        ))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(rgb(
            foreground.unwrap_or_else(default_icon_button_foreground)
        ));

    if let Some(border) = border {
        button = button.border_color(rgb(border));
    }

    button
        .child(Icon::new(icon).small())
        .on_mouse_down(MouseButton::Left, move |_, window, cx| on_click(window, cx))
}

pub(crate) fn icon_button_with_tooltip(
    icon: impl Into<IconButtonIcon>,
    tooltip: impl Into<SharedString>,
    size: f32,
    background: Option<u32>,
    foreground: Option<u32>,
    border: Option<u32>,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let icon = icon.into();
    let tooltip = tooltip.into();
    let button_id = SharedString::from(format!("icon-button-tooltip-{tooltip}"));
    let background = background.unwrap_or_else(default_icon_button_background);
    let foreground = foreground.unwrap_or_else(default_icon_button_foreground);

    let background = gpui_kit::Hsla::from(rgb(background));
    let foreground = gpui_kit::Hsla::from(rgb(foreground));
    let mut button = Button::new(button_id)
        .text()
        .tab_stop(false)
        .accessibility_label(tooltip.clone())
        .tooltip(tooltip)
        .size(px(size))
        .p_0()
        .rounded_full()
        .bg(background)
        .active(|style| style.bg(background.blend(foreground.opacity(0.12))))
        .cursor_pointer()
        .text_color(foreground)
        .child(icon.element().small())
        .on_click(move |_, window, cx| on_click(window, cx));

    if let Some(border) = border {
        button = button.border_color(rgb(border));
    }

    div().size(px(size)).flex_shrink_0().child(button)
}

fn default_icon_button_background() -> u32 {
    miaominal_settings::current_theme()
        .material
        .roles
        .secondary_container
}

fn default_icon_button_foreground() -> u32 {
    miaominal_settings::current_theme()
        .material
        .roles
        .on_secondary_container
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        AppContext as _, Background, Context, IntoElement, Render, TestAppContext,
        component::{Root, h_flex},
        test::TestWindowExt as _,
    };

    struct Buttons;

    impl Render for Buttons {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            h_flex()
                .child(icon_button(
                    AppIcon::Edit,
                    30.,
                    Some(0x125678),
                    None,
                    None,
                    |_, _| {},
                ))
                .child(icon_button_with_tooltip(
                    AppIcon::Close,
                    "Close",
                    24.,
                    Some(0x547812),
                    None,
                    None,
                    |_, _| {},
                ))
        }
    }

    #[gpui_kit::test]
    fn both_icon_button_styles_paint_circles(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| Buttons);
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            let quads = window.painted_quads();
            for (color, size) in [(0x125678, 30.), (0x547812, 24.)] {
                // GPUI can split the solid interior and the rounded edges into separate quads.
                let diameter = px(size).scale(window.scale_factor());
                assert!(
                    quads.iter().any(|q| {
                        q.background == Background::from(rgb(color))
                            && q.bounds.size == gpui_kit::size(diameter, diameter)
                            && q.corner_radii == gpui_kit::Corners::all(diameter / 2.)
                    }),
                    "missing circular {size}px button"
                );
            }
        });
    }
}

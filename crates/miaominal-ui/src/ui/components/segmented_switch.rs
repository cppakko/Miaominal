use super::animation::indicator_motion;
use gpui_kit::base::motion::transition;
use gpui_kit::component::{
    Disableable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
};
use gpui_kit::{
    App, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement as _,
    RenderOnce, SharedString, Styled, Window, div, prelude::FluentBuilder as _, px, rgb,
};
use std::rc::Rc;

const DEFAULT_WIDTH: f32 = 204.0;
const DEFAULT_HEIGHT: f32 = 34.0;
const DEFAULT_PADDING: f32 = 2.0;

type SegmentedSwitchClick = dyn Fn(usize, &mut Window, &mut App);

struct SegmentedSwitchItem {
    label: SharedString,
    tooltip: Option<SharedString>,
    disabled: bool,
}

#[derive(IntoElement)]
pub(crate) struct SegmentedSwitch {
    id: ElementId,
    items: Vec<SegmentedSwitchItem>,
    selected_index: usize,
    width: f32,
    height: f32,
    padding: f32,
    on_click: Option<Rc<SegmentedSwitchClick>>,
}

impl SegmentedSwitch {
    pub(crate) fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            items: Vec::new(),
            selected_index: 0,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            padding: DEFAULT_PADDING,
            on_click: None,
        }
    }

    pub(crate) fn selected_index(mut self, selected_index: usize) -> Self {
        self.selected_index = selected_index;
        self
    }

    pub(crate) fn item(mut self, label: impl Into<SharedString>) -> Self {
        self.items.push(SegmentedSwitchItem {
            label: label.into(),
            tooltip: None,
            disabled: false,
        });
        self
    }

    pub(crate) fn item_with_tooltip(
        mut self,
        label: impl Into<SharedString>,
        tooltip: impl Into<SharedString>,
    ) -> Self {
        self.items.push(SegmentedSwitchItem {
            label: label.into(),
            tooltip: Some(tooltip.into()),
            disabled: false,
        });
        self
    }

    pub(crate) fn item_with_tooltip_disabled(
        mut self,
        label: impl Into<SharedString>,
        tooltip: impl Into<SharedString>,
        disabled: bool,
    ) -> Self {
        self.items.push(SegmentedSwitchItem {
            label: label.into(),
            tooltip: Some(tooltip.into()),
            disabled,
        });
        self
    }

    pub(crate) fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub(crate) fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub(crate) fn padding(mut self, padding: f32) -> Self {
        self.padding = padding;
        self
    }

    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for SegmentedSwitch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let text_muted = crate::ui::theme::palette_tone_rgb(
            material.palettes.neutral_variant,
            if material.dark { 65 } else { 50 },
        );
        let item_count = self.items.len();
        let selected_index = if item_count == 0 {
            0
        } else {
            self.selected_index.min(item_count - 1)
        };
        let inner_width = (self.width - self.padding * 2.0).max(0.0);
        let segment_width = if item_count == 0 {
            inner_width
        } else {
            inner_width / item_count as f32
        };
        let segment_height = (self.height - self.padding * 2.0).max(0.0);
        let position = transition(
            (self.id.clone(), "selected-index"),
            selected_index as f32,
            indicator_motion(cx),
            window,
            cx,
        )
        .clamp(0.0, item_count.saturating_sub(1) as f32);

        let mut root = h_flex()
            .id(self.id.clone())
            .relative()
            .w(px(self.width))
            .h(px(self.height))
            .flex_none()
            .items_center()
            .justify_center()
            .p(px(self.padding))
            .rounded(px(999.0))
            .overflow_hidden()
            .bg(rgb(roles.surface_container_high));

        if item_count > 0 {
            let indicator = div()
                .absolute()
                .top(px(self.padding))
                .w(px(segment_width))
                .h(px(segment_height))
                .rounded(px(999.0))
                .bg(rgb(roles.secondary_container));

            root = root.child(indicator.left(px(self.padding + segment_width * position)));
        }

        for (index, item) in self.items.into_iter().enumerate() {
            let SegmentedSwitchItem {
                label,
                tooltip,
                disabled,
            } = item;
            let selected = index == selected_index;
            let foreground = if selected {
                roles.on_secondary_container
            } else {
                text_muted
            };
            let foreground = Hsla::from(rgb(foreground));
            let item = Button::new((self.id.clone(), format!("item-{index}")))
                .ghost()
                .aria_selected(selected)
                .accessibility_label(label.clone())
                .disabled(disabled)
                .when_some(tooltip, |button, tooltip| button.tooltip(tooltip))
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(foreground.opacity(0.0))
                        .foreground(foreground)
                        .hover(foreground.opacity(0.08))
                        .active(foreground.opacity(0.12)),
                )
                .w(px(segment_width))
                .h(px(segment_height))
                .flex_shrink_0()
                .p_0()
                .min_w_0()
                .rounded_full()
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .text_center()
                        .text_ellipsis()
                        .text_size(miaominal_settings::FontSize::Body.scaled())
                        .line_height(miaominal_settings::scaled_line_height(16.0))
                        .when(selected, |this| this.font_weight(FontWeight::SEMIBOLD))
                        .child(label),
                )
                .when_some(self.on_click.clone(), |button, on_click| {
                    button.on_click(move |_, window, cx| on_click(index, window, cx))
                });
            root = root.child(item);
        }

        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        AppContext as _, Context, Render, TestAppContext, component::Root, test::TestWindowExt as _,
    };
    use std::cell::Cell;

    struct SwitchHarness(Rc<Cell<usize>>);

    impl Render for SwitchHarness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let presses = self.0.clone();
            SegmentedSwitch::new("switch-test")
                .item("First")
                .item_with_tooltip_disabled("Second", "Unavailable", true)
                .item("Third")
                .selected_index(2)
                .on_click(move |index, _, _| presses.set(presses.get() + index + 1))
        }
    }

    #[gpui_kit::test]
    fn segments_expose_selection_and_skip_disabled_actions(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let presses = Rc::new(Cell::new(0));
        let output = presses.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let view = cx.new(|_| SwitchHarness(output));
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| {
            let item = |index: usize| {
                ElementId::from((ElementId::from("switch-test"), format!("item-{index}")))
            };
            window.render_frame(cx);
            assert_eq!(window.find(item(2)).selected(), Some(true));
            assert_eq!(window.find(item(0)).selected(), Some(false));
            assert_eq!(window.find(item(1)).disabled(), Some(true));
            window.focus_next(cx);
            window.render_frame(cx);
            assert_eq!(window.find(item(0)).focused(), Some(true));
            window.press("enter", cx);
            assert_eq!(presses.get(), 1);
            window.focus_next(cx);
            window.render_frame(cx);
            assert_eq!(window.find(item(2)).focused(), Some(true));
            window.press("space", cx);
            assert_eq!(presses.get(), 4);
        });
    }
}

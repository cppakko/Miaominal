//! Catalog rows use the same material surfaces, silhouettes and action sizes as profiles.
use super::button::{Button, ButtonCustomVariant};
use super::group_accent::fnv1a_slot;
use super::shell_tokens::{ShellColors, ShellMetrics, space};
use crate::ui::{assets::AppIcon, i18n};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Div, FontWeight, Hsla, MouseButton, SharedString, Stateful,
    TestSupportExt as _, Window, div, prelude::*, rgb,
};

#[derive(Clone, Copy)]
pub(in crate::ui) struct CardSize {
    pub width: f32,
    pub height: f32,
}

pub(in crate::ui) fn algorithm(name: &str) -> String {
    match name {
        "ssh-ed25519" => "Ed25519".into(),
        "ssh-rsa" => "RSA".into(),
        "ecdsa-sha2-nistp256" => "ECDSA P-256".into(),
        _ => name.to_owned(),
    }
}

impl CardSize {
    pub fn list(self) -> bool {
        self.height < 64.
    }
    fn action_size(self) -> f32 {
        if self.list() || self.width < 328. {
            32.
        } else {
            36.
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum Mark {
    Primary,
    Green,
    Tertiary,
    Linked,
    Unlinked,
    Duplicate,
}

impl Mark {
    pub fn package(name: &str) -> Self {
        if name.trim().is_empty() {
            return Self::Unlinked;
        }
        match fnv1a_slot(name.trim()) {
            0 | 3 => Self::Primary,
            1 | 4 => Self::Green,
            _ => Self::Tertiary,
        }
    }

    fn colors(self) -> (Hsla, Hsla) {
        let theme = miaominal_settings::current_theme().material;
        let roles = theme.roles;
        let ext = theme.extended;
        let (fill, ink) = match self {
            Self::Primary => (roles.primary_container, roles.on_primary_container),
            Self::Green => (ext.success.color_container, ext.success.on_color_container),
            Self::Tertiary => (roles.tertiary_container, roles.on_tertiary_container),
            Self::Linked => (ext.info.color_container, ext.info.on_color_container),
            Self::Duplicate => (ext.warning.color_container, ext.warning.on_color_container),
            Self::Unlinked => (roles.surface_container_high, roles.on_surface_variant),
        };
        (rgb(fill).into(), rgb(ink).into())
    }

    pub fn emblem(self, glyph: Icon, size: f32) -> Div {
        let shape: &'static [u8] = match self {
            Self::Primary | Self::Linked => include_bytes!("../assets/hosts/hexagon.svg"),
            Self::Green => include_bytes!("../assets/hosts/clover.svg"),
            Self::Tertiary | Self::Duplicate => include_bytes!("../assets/hosts/diamond.svg"),
            Self::Unlinked => include_bytes!("../assets/hosts/circle.svg"),
        };
        let (fill, ink) = self.colors();
        h_flex()
            .relative()
            .size(space(size))
            .flex_shrink_0()
            .justify_center()
            .child(
                div().absolute().inset_0().child(
                    Icon::default()
                        .data(shape)
                        .size(space(size))
                        .text_color(fill),
                ),
            )
            .child(glyph.size(space(size * 0.52)).text_color(ink))
    }

    pub fn chip(self, label: impl Into<SharedString>) -> Div {
        let (fill, ink) = self.colors();
        div()
            .min_w_0()
            .max_w(space(110.))
            .truncate()
            .rounded(space(6.))
            .px(space(6.))
            .bg(fill)
            .text_color(ink)
            .text_size(space(11.5))
            .line_height(space(ShellMetrics::CARD_CHIP_HEIGHT))
            .child(label.into())
    }
}

pub(in crate::ui) fn metadata() -> Div {
    h_flex()
        .min_w_0()
        .overflow_hidden()
        .gap(space(6.))
        .text_size(space(12.))
        .line_height(space(20.))
        .text_color(ShellColors::current().muted)
}

pub(in crate::ui) fn reference(icon: AppIcon, text: impl Into<SharedString>) -> Div {
    h_flex()
        .min_w_0()
        .gap(space(4.))
        .child(Icon::new(icon).size(space(14.)).flex_shrink_0())
        .child(div().min_w_0().truncate().child(text.into()))
}

pub(in crate::ui) fn separator() -> Div {
    div()
        .flex_shrink_0()
        .w(space(1.))
        .h(space(13.))
        .bg(ShellColors::current().muted.opacity(0.32))
}

pub(in crate::ui) fn code(text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .truncate()
        .font_family(miaominal_settings::terminal_font_family())
        .text_size(space(12.5))
        .child(text.into())
}

pub(in crate::ui) fn action(
    id: impl Into<SharedString>,
    size: CardSize,
    icon: AppIcon,
    label: String,
    split: bool,
    cx: &App,
) -> Button {
    let c = ShellColors::current();
    let h = size.action_size();
    action_base(
        id.into(),
        label,
        c.primary_container,
        c.on_primary_container,
        cx,
    )
    .h(space(h))
    .w(space(if split { h + 8. } else { h + 2. }))
    .when(split, |b| b.rounded_tr(space(4.)).rounded_br(space(4.)))
    .child(Icon::new(icon).size(space(18.)))
}

pub(in crate::ui) fn more(id: &str, size: CardSize, cx: &App) -> Button {
    let c = ShellColors::current();
    action_base(
        format!("{id}:more").into(),
        i18n::string("editor_drawer.more"),
        c.chip,
        c.muted,
        cx,
    )
    .size(space(size.action_size()))
    .rounded_tl(space(4.))
    .rounded_bl(space(4.))
    .child(
        Icon::default()
            .data(include_bytes!("../assets/hosts/more.svg"))
            .size(space(19.)),
    )
}

fn action_base(id: SharedString, label: String, fill: Hsla, ink: Hsla, cx: &App) -> Button {
    let c = ShellColors::current();
    Button::new(id)
        .p_0()
        .rounded_full()
        .bg(fill)
        .text_color(ink)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(fill)
                .foreground(ink)
                .hover(c.primary)
                .hover_foreground(c.on_primary)
                .hold_hover_when_open()
                .active(c.primary.blend(c.on_primary.opacity(0.12))),
        )
        .accessibility_label(label.clone())
        .tooltip(label)
}

pub(in crate::ui) enum Tail {
    Actions(AnyElement),
    Indicator(AppIcon),
}

pub(in crate::ui) struct CatalogCard {
    pub id: SharedString,
    pub size: CardSize,
    pub selected: bool,
    pub mark: Mark,
    pub glyph: Icon,
    pub title: String,
    pub badge: Option<Div>,
    pub details: Div,
    pub tooltip: String,
}

impl CatalogCard {
    pub fn render(
        self,
        tail: Tail,
        cx: &App,
        open: impl Fn(&mut Window, &mut App) + 'static,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let c = ShellColors::current();
        let theme = miaominal_settings::current_theme().material;
        let (surface, layer) = if self.selected {
            (c.selected, c.on_selected)
        } else if theme.dark {
            (c.hover, c.foreground)
        } else {
            (rgb(theme.roles.surface_container_lowest).into(), c.primary)
        };
        let size = self.size;
        let list = size.list();
        let radius = if list { 14. } else { ShellMetrics::CARD_RADIUS };
        let compact = size.width < 284.;
        let title = h_flex()
            .min_w_0()
            .gap(space(6.))
            .overflow_hidden()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(space(if list { 14. } else { 15. }))
                    .line_height(space(if list { 20. } else { 22. }))
                    .child(self.title),
            )
            .children(self.badge);
        let content = if size.height < 50. {
            h_flex()
                .gap(space(10.))
                .child(title.flex_1())
                .when(size.width >= 340., |row| row.child(self.details.flex_1()))
        } else {
            v_flex()
                .justify_center()
                .gap(space(if size.height < 76. { 5. } else { 7. }))
                .child(title.w_full())
                .child(self.details.w_full())
        };
        let row = h_flex()
            .absolute()
            .inset_0()
            .px(space(if list || size.width < 328. { 8. } else { 10. }))
            .gap(space(if compact { 6. } else { 8. }))
            .when(size.width >= 186., |r| {
                r.child(self.mark.emblem(
                    self.glyph,
                    if list {
                        28.
                    } else if compact {
                        34.
                    } else {
                        ShellMetrics::CARD_ICON_SIZE
                    },
                ))
            })
            .child(content.flex_1().min_w_0().overflow_hidden())
            .child(match tail {
                Tail::Indicator(icon) => Icon::new(icon)
                    .size(space(17.))
                    .text_color(c.muted)
                    .flex_shrink_0()
                    .into_any_element(),
                Tail::Actions(buttons) => div()
                    .id(SharedString::from(format!("{}:tools", self.id)))
                    .flex_shrink_0()
                    .occlude()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(buttons)
                    .into_any_element(),
            });
        // Keep shortcut buttons and switches out of the full-card hit target.
        div()
            .id(self.id.clone())
            .test_support()
            .w_full()
            .h(space(size.height))
            .min_w_0()
            .relative()
            .overflow_hidden()
            .rounded(space(radius))
            .bg(surface)
            .text_color(if self.selected {
                c.on_selected
            } else {
                c.foreground
            })
            .child(
                Button::new(SharedString::from(format!("{}:open", self.id)))
                    .ghost()
                    .w_full()
                    .h_full()
                    .p_0()
                    .rounded(miaominal_settings::scaled_font_size(radius))
                    .bg(surface)
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .color(surface)
                            .foreground(c.foreground)
                            .hover(surface.blend(layer.opacity(0.08)))
                            .active(surface.blend(layer.opacity(0.12))),
                    )
                    .accessibility_label(self.tooltip.clone())
                    .tooltip(self.tooltip)
                    .capture_any_mouse_down(|event, window, _| {
                        if event.button == MouseButton::Right {
                            window.prevent_default()
                        }
                    })
                    .on_click(move |event, window, cx| {
                        if event.click_count() == 1 {
                            open(window, cx)
                        }
                    }),
            )
            .child(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Context, Render, TestAppContext, component::Root, test::TestWindowExt as _};
    use std::{cell::Cell, rc::Rc};

    struct Harness {
        opens: Rc<Cell<u32>>,
        copies: Rc<Cell<u32>>,
    }

    impl Render for Harness {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let opens = self.opens.clone();
            let copies = self.copies.clone();
            let size = CardSize {
                width: 260.,
                height: 88.,
            };
            let copy = action("card-copy", size, AppIcon::Copy, "Copy".into(), true, cx)
                .on_click(move |_, _, _| copies.set(copies.get() + 1));
            let buttons = h_flex()
                .gap(space(2.))
                .child(copy)
                .child(more("sample", size, cx));
            div().w(space(size.width)).child(
                CatalogCard {
                    id: "sample".into(),
                    size,
                    selected: false,
                    mark: Mark::Primary,
                    glyph: Icon::new(AppIcon::Key),
                    title: "Long title with multiple words".into(),
                    badge: None,
                    details: metadata().child(code("A long first line that must truncate")),
                    tooltip: "Sample".into(),
                }
                .render(
                    Tail::Actions(buttons.into_any_element()),
                    cx,
                    move |_, _| opens.set(opens.get() + 1),
                ),
            )
        }
    }

    #[gpui_kit::test]
    fn shortcut_and_card_keep_separate_pointer_and_keyboard_targets(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let opens = Rc::new(Cell::new(0));
        let copies = Rc::new(Cell::new(0));
        let state = Harness {
            opens: opens.clone(),
            copies: copies.clone(),
        };
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let view = cx.new(|_| state);
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            let bounds = window.find("sample").bounds();
            let shortcut = window.find("card-copy").bounds();
            let menu = window.find("sample:more").bounds();
            assert!(shortcut.right() <= menu.left() && menu.right() <= bounds.right());
            window.focus_next(cx);
            window.render_frame(cx);
            window.press("enter", cx);
            assert_eq!((opens.get(), copies.get()), (1, 0));
            window.focus_next(cx);
            window.render_frame(cx);
            window.press("space", cx);
            assert_eq!((opens.get(), copies.get()), (1, 1));
            window.click("card-copy", cx);
            assert_eq!((opens.get(), copies.get()), (1, 2));
            window.click("sample:open", cx);
            assert_eq!((opens.get(), copies.get()), (2, 2));
        });
    }
}

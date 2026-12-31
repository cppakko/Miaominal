//! Keep GPUI's button for focus, pointer capture, menus, and accessibility.
//! Its hover style wins over instance styles, so both must paint the same
//! interpolated colors. Pressed, selected and disabled states stay immediate.
use super::animation::{SHORT_FEEDBACK_DURATION, VisibilityMotion};
use gpui_kit::component::{
    ActiveTheme as _, Colorize as _, Disableable, IconNamed, Selectable, Sizable, Size,
    button::{
        Button as NativeButton, ButtonCustomVariant as NativeColors, ButtonRounded,
        ButtonVariants as _,
    },
    menu::DropdownMenu,
};
use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Div, Element, ElementId, GlobalElementId, HitboxBehavior,
    HitboxId, Hsla, InspectorElementId, InteractiveElement, Interactivity, IntoElement, LayoutId,
    ParentElement, Pixels, RenderOnce, SharedString, Stateful, StatefulInteractiveElement,
    StyleRefinement, Styled, TestSupportExt as _, Window,
};
use std::{cell::Cell, rc::Rc, time::Instant};

#[derive(Default)]
struct HoverState {
    hitbox: Rc<Cell<Option<HitboxId>>>,
    motion: VisibilityMotion,
}

// Managed tooltips own the button's single on_hover callback. Observe the
// same bounds without adding a layout node or replacing any event handlers.
// The native hover style already invalidates the view on pointer changes.
struct HoverTarget {
    control: AnyElement,
    hitbox: Rc<Cell<Option<HitboxId>>>,
    hovered: bool,
}

impl Element for HoverTarget {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.control.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.control.prepaint(window, cx);
        // Above the button's own occluding surface, below subsequent overlays.
        self.hitbox.set(Some(
            window.insert_hitbox(bounds, HitboxBehavior::Normal).id,
        ));
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.control.paint(window, cx);
        // A moving button may pass under a stationary pointer during layout.
        if self.hitbox.get().is_some_and(|id| id.is_hovered(window)) != self.hovered {
            window.request_animation_frame();
        }
    }
}

pub(in crate::ui) fn mix(from: Hsla, to: Hsla, progress: f32) -> Hsla {
    if progress <= 0.0 || from == to {
        from
    } else if progress >= 1.0 {
        to
    } else {
        to.mix_oklab(from, progress)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ButtonCustomVariant {
    color: Hsla,
    foreground: Hsla,
    hover: Hsla,
    hover_foreground: Option<Hsla>,
    active: Hsla,
    hold_hover_when_open: bool,
}

impl ButtonCustomVariant {
    pub(crate) fn new(cx: &App) -> Self {
        let theme = cx.theme();
        Self {
            color: theme.transparent,
            foreground: theme.foreground,
            hover: theme.transparent,
            hover_foreground: None,
            active: theme.transparent,
            hold_hover_when_open: false,
        }
    }

    pub(crate) fn color(mut self, color: Hsla) -> Self {
        self.color = color;
        self
    }
    pub(crate) fn foreground(mut self, color: Hsla) -> Self {
        self.foreground = color;
        self
    }
    pub(crate) fn hover(mut self, color: Hsla) -> Self {
        self.hover = color;
        self
    }
    pub(crate) fn hover_foreground(mut self, color: Hsla) -> Self {
        self.hover_foreground = Some(color);
        self
    }
    pub(crate) fn active(mut self, color: Hsla) -> Self {
        self.active = color;
        self
    }

    /// Keep a menu trigger highlighted while the pointer is inside its popup.
    pub(crate) fn hold_hover_when_open(mut self) -> Self {
        self.hold_hover_when_open = true;
        self
    }

    fn native(self, cx: &App) -> NativeColors {
        NativeColors::new(cx)
            .color(self.color)
            .foreground(self.foreground)
            .hover(self.hover)
            .hover_foreground(self.hover_foreground.unwrap_or(self.foreground))
            .active(self.active)
    }
}

enum Variant {
    Ghost,
    Text,
    Primary,
    Custom(ButtonCustomVariant),
}

#[derive(IntoElement)]
pub(crate) struct Button {
    id: ElementId,
    inner: NativeButton,
    variant: Variant,
    disabled: bool,
}

impl Button {
    pub(crate) fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            inner: NativeButton::new(id.clone()).ghost(),
            id,
            variant: Variant::Ghost,
            disabled: false,
        }
    }

    pub(crate) fn ghost(mut self) -> Self {
        self.variant = Variant::Ghost;
        self.inner = self.inner.ghost();
        self
    }
    pub(crate) fn text(mut self) -> Self {
        self.variant = Variant::Text;
        self.inner = self.inner.text();
        self
    }
    pub(crate) fn primary(mut self) -> Self {
        self.variant = Variant::Primary;
        self.inner = self.inner.primary();
        self
    }
    pub(crate) fn custom(mut self, colors: ButtonCustomVariant) -> Self {
        self.variant = Variant::Custom(colors);
        self
    }

    pub(crate) fn rounded(mut self, radius: impl Into<ButtonRounded>) -> Self {
        self.inner = self.inner.rounded(radius);
        self
    }
    pub(crate) fn compact(mut self) -> Self {
        self.inner = self.inner.compact();
        self
    }
    pub(crate) fn label(mut self, value: impl Into<SharedString>) -> Self {
        self.inner = self.inner.label(value);
        self
    }
    pub(crate) fn accessibility_label(mut self, value: impl Into<SharedString>) -> Self {
        self.inner = self.inner.accessibility_label(value);
        self
    }
    pub(crate) fn icon(mut self, icon: impl IconNamed + 'static) -> Self {
        self.inner = self.inner.icon(icon);
        self
    }
    pub(crate) fn tooltip(mut self, value: impl Into<SharedString>) -> Self {
        self.inner = self.inner.tooltip(value);
        self
    }
    pub(crate) fn dropdown_caret(mut self, value: bool) -> Self {
        self.inner = self.inner.dropdown_caret(value);
        self
    }
    pub(crate) fn track_focus(mut self, focus: &gpui_kit::FocusHandle) -> Self {
        self.inner = self.inner.track_focus(focus);
        self
    }
    pub(crate) fn tab_stop(mut self, value: bool) -> Self {
        self.inner = self.inner.tab_stop(value);
        self
    }
    pub(crate) fn toggled(mut self, value: bool) -> Self {
        self.inner = self.inner.toggled(value);
        self
    }
    pub(crate) fn aria_expanded(mut self, value: bool) -> Self {
        self.inner = self.inner.aria_expanded(value);
        self
    }
    pub(crate) fn aria_selected(mut self, value: bool) -> Self {
        self.inner = self.inner.aria_selected(value);
        self
    }
    pub(crate) fn active(mut self, style: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.inner = self.inner.active(style);
        self
    }
    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.inner = self.inner.on_click(handler);
        self
    }
}

impl Styled for Button {
    fn style(&mut self) -> &mut StyleRefinement {
        self.inner.style()
    }
}
impl ParentElement for Button {
    fn extend(&mut self, children: impl IntoIterator<Item = AnyElement>) {
        self.inner.extend(children);
    }
}
impl InteractiveElement for Button {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.inner.interactivity()
    }
}
impl DropdownMenu for Button {}
impl Sizable for Button {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.inner = self.inner.with_size(size);
        self
    }
}
impl Disableable for Button {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self.inner = self.inner.disabled(disabled);
        self
    }
}
impl Selectable for Button {
    fn selected(mut self, selected: bool) -> Self {
        self.inner = self.inner.selected(selected);
        self
    }
    fn is_selected(&self) -> bool {
        self.inner.is_selected()
    }
    fn open(mut self, open: bool) -> Self {
        self.inner = self.inner.open(open);
        self
    }
    fn is_open(&self) -> bool {
        self.inner.is_open()
    }
}

fn hover_target(
    id: ElementId,
    enabled: bool,
    window: &mut Window,
    cx: &App,
    build: impl FnOnce(f32) -> AnyElement,
) -> HoverTarget {
    window.with_global_id(id, |id, window| {
        window.with_element_state(id, |state: Option<HoverState>, window| {
            let mut state = state.unwrap_or_default();
            let hovered = state.hitbox.get().is_some_and(|id| id.is_hovered(window));
            let t = state.motion.sample(
                hovered && enabled,
                SHORT_FEEDBACK_DURATION,
                Instant::now(),
                !enabled || cx.reduce_motion(),
            );
            if state.motion.is_animating() {
                window.request_animation_frame();
            }
            let target = HoverTarget {
                control: build(t),
                hitbox: state.hitbox.clone(),
                hovered,
            };
            (target, state)
        })
    })
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let enabled = !self.disabled && !self.is_selected() && !self.is_open();
        let keyboard = window.last_input_was_keyboard();
        hover_target(self.id.clone(), enabled, window, cx, |t| {
            self.styled_button(t, keyboard, cx).into_any_element()
        })
    }
}

/// Interactive divs share the button timeline without adding an outer box.
/// Keep handlers, pressed styling and test observation on the actual surface.
#[derive(IntoElement)]
pub(in crate::ui) struct HoverSurface {
    inner: Stateful<Div>,
    from: Hsla,
    to: Hsla,
}

impl HoverSurface {
    pub(in crate::ui) fn resize_handle(inner: Stateful<Div>, dragging: bool) -> Self {
        let primary = miaominal_settings::current_theme().material.roles.primary;
        let tint: Hsla = gpui_kit::rgb(primary).into();
        if dragging {
            let active = tint.opacity(0.13);
            Self::new(inner, active, active)
        } else {
            Self::new(inner, tint.opacity(0.0), tint.opacity(0.08))
        }
    }

    pub(in crate::ui) fn new(inner: Stateful<Div>, from: Hsla, to: Hsla) -> Self {
        Self { inner, from, to }
    }
}

impl Styled for HoverSurface {
    fn style(&mut self) -> &mut StyleRefinement {
        self.inner.style()
    }
}

impl ParentElement for HoverSurface {
    fn extend(&mut self, children: impl IntoIterator<Item = AnyElement>) {
        self.inner.extend(children);
    }
}

impl InteractiveElement for HoverSurface {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.inner.interactivity()
    }
}

impl StatefulInteractiveElement for HoverSurface {}

impl RenderOnce for HoverSurface {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = Element::id(&self.inner).expect("a stateful div carries its element ID");
        hover_target(id, self.from != self.to, window, cx, |progress| {
            self.inner
                .bg(mix(self.from, self.to, progress))
                // Register GPUI's native invalidation on pointer entry and exit.
                .hover(|style| style)
                .test_support()
                .into_any_element()
        })
    }
}

/// A custom control may have a larger hit area than its colored surface.
#[derive(IntoElement)]
pub(in crate::ui) struct HoverFill<F: FnOnce(Hsla) -> AnyElement + 'static> {
    pub id: ElementId,
    pub from: Hsla,
    pub to: Hsla,
    pub build: F,
}

impl<F: FnOnce(Hsla) -> AnyElement + 'static> RenderOnce for HoverFill<F> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        hover_target(self.id, self.from != self.to, window, cx, |t| {
            (self.build)(mix(self.from, self.to, t))
        })
    }
}

impl Button {
    fn styled_button(self, t: f32, keyboard: bool, cx: &App) -> NativeButton {
        let mut button = self.inner;
        if !self.disabled
            && button.is_open()
            && let Variant::Custom(colors) = &self.variant
            && colors.hold_hover_when_open
        {
            return button
                .custom(colors.native(cx))
                .bg(colors.hover)
                .text_color(colors.hover_foreground.unwrap_or(colors.foreground));
        }
        // Keep the variant-specific keyboard focus ring and native state styling.
        if self.disabled
            || button.is_selected()
            || button.is_open()
            || cx.reduce_motion()
            || (keyboard && t == 0.0)
        {
            return match self.variant {
                Variant::Custom(colors) => button.custom(colors.native(cx)),
                _ => button,
            };
        }
        let theme = cx.theme();
        let base = ButtonCustomVariant::new(cx);
        let (colors, background) = match self.variant {
            Variant::Custom(colors) => (colors, colors.color.mix_oklab(theme.transparent, 0.2)),
            Variant::Ghost => {
                let accent = if theme.mode.is_dark() {
                    theme.accent.opacity(0.5)
                } else {
                    theme.accent
                };
                (
                    base.foreground(theme.secondary_foreground)
                        .hover(accent)
                        .hover_foreground(theme.accent_foreground)
                        .active(theme.button_active),
                    theme.transparent,
                )
            }
            Variant::Text => {
                button = button.cursor_pointer();
                (
                    base.foreground(theme.foreground.opacity(0.9))
                        .hover_foreground(theme.foreground),
                    theme.transparent,
                )
            }
            Variant::Primary => (
                base.color(theme.primary)
                    .foreground(theme.button_primary_foreground)
                    .hover(theme.button_primary_hover)
                    .active(theme.button_primary_active),
                theme.button_primary,
            ),
        };
        let style = button.style();
        let background = style
            .background
            .as_ref()
            .and_then(|fill| fill.color()?.as_solid())
            .unwrap_or(background);
        let foreground = style.text.color.unwrap_or(colors.foreground);
        let hover_foreground = colors.hover_foreground.unwrap_or(colors.foreground);
        if background == colors.hover && foreground == hover_foreground {
            return button.custom(colors.native(cx));
        }
        let bg = mix(background, colors.hover, t);
        let fg = mix(foreground, hover_foreground, t);
        button
            .custom(colors.native(cx).hover(bg).hover_foreground(fg))
            .bg(bg)
            .text_color(fg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        AppContext as _, Context, Render, TestAppContext, canvas, component::Root, div, green, px,
        red, test::TestWindowExt as _,
    };

    #[test]
    fn transparent_hover_keeps_the_tint_and_exact_endpoints() {
        let from = red().opacity(0.0);
        let to = green().opacity(0.08);
        assert_eq!(mix(from, to, 0.0), from);
        assert_eq!(mix(from, to, 1.0), to);
        let half = mix(from, to, 0.5);
        assert_eq!(half.a, 0.04);
        assert!((half.h - to.h).abs() < 0.001);
    }

    #[gpui_kit::test]
    fn resize_handle_keeps_drag_feedback_outside_the_hit_area(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let idle = HoverSurface::resize_handle(div().id("resize"), false);
        let drag = HoverSurface::resize_handle(div().id("resize"), true);
        assert_eq!(idle.from.a, 0.0);
        assert!(idle.to.a > idle.from.a);
        assert!(drag.from.a > idle.to.a);
        assert_eq!(drag.from, drag.to);
    }

    #[gpui_kit::test]
    fn hover_surface_preserves_painted_colors_press_and_pointer_dispatch(cx: &mut TestAppContext) {
        use gpui_kit::{Background, MouseButton, blue};
        struct SurfaceProbe(Rc<Cell<usize>>);
        impl Render for SurfaceProbe {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let clicks = self.0.clone();
                div()
                    .p_4()
                    .child(
                        HoverSurface::new(
                            div()
                                .id("surface")
                                .size(px(64.0))
                                .active(|style| style.bg(blue())),
                            red(),
                            green(),
                        )
                        .on_click(move |_, _, _| clicks.set(clicks.get() + 1))
                        .child("Card"),
                    )
                    .child(div().id("outside").test_support().size(px(30.0)))
            }
        }

        cx.update(gpui_kit::init);
        let clicks = Rc::new(Cell::new(0));
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| SurfaceProbe(clicks.clone()));
            Root::new(view, window, cx)
        });
        let painted = |window: &Window, color: Hsla| {
            window
                .painted_quads()
                .iter()
                .any(|quad| quad.background == Background::from(color))
        };
        let center = cx.update(|window, cx| {
            cx.set_reduce_motion(false);
            window.render_frame(cx);
            window.hover("outside", cx);
            window.render_frame(cx);
            assert!(painted(window, red()));
            window.hover("surface", cx);
            assert!(
                painted(window, red()),
                "entry starts at the previously painted color"
            );
            cx.set_reduce_motion(true);
            window.render_frame(cx);
            assert!(painted(window, green()));
            window.find("surface").bounds().center()
        });
        cx.simulate_mouse_down(center, MouseButton::Left, Default::default());
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(
                painted(window, blue()),
                "press must override the hover color"
            );
        });
        cx.simulate_mouse_up(center, MouseButton::Left, Default::default());
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert_eq!(clicks.get(), 1);
            assert!(painted(window, green()));
            window.hover("outside", cx);
            window.render_frame(cx);
            assert!(painted(window, red()));
        });
    }

    struct Probe {
        color: Rc<Cell<Option<Hsla>>>,
        clicks: Rc<Cell<usize>>,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let clicks = self.clicks.clone();
            let color = self.color.clone();
            div()
                .p_4()
                .child(
                    Button::new("probe")
                        .size(px(60.0))
                        .custom(
                            ButtonCustomVariant::new(cx)
                                .foreground(red())
                                .hover_foreground(green()),
                        )
                        .tooltip("Test hover")
                        .on_click(move |_, _, _| clicks.set(clicks.get() + 1))
                        .child(
                            canvas(
                                |_, _, _| {},
                                move |_, _, window, _| {
                                    color.set(Some(window.text_style().color));
                                },
                            )
                            .size_full(),
                        ),
                )
                .child(Button::new("other").label("Other").disabled(true))
        }
    }

    #[gpui_kit::test]
    fn tooltip_button_starts_at_rest_and_respects_reduced_motion(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let color = Rc::new(Cell::new(None));
        let clicks = Rc::new(Cell::new(0));
        let probe = Probe {
            color: color.clone(),
            clicks: clicks.clone(),
        };
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let view = cx.new(|_| probe);
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| {
            cx.set_reduce_motion(false);
            window.hover("other", cx);
            window.render_frame(cx);
            assert_eq!(color.get(), Some(red()));
            window.hover("probe", cx);
            assert_eq!(color.get(), Some(red()));
            cx.set_reduce_motion(true);
            window.render_frame(cx);
            assert_eq!(color.get(), Some(green()));
            window.hover("other", cx);
            window.render_frame(cx);
            assert_eq!(color.get(), Some(red()));
            assert_eq!(window.find("other").disabled(), Some(true));
            window.click("probe", cx);
            assert_eq!(clicks.get(), 1);
        });
    }
}

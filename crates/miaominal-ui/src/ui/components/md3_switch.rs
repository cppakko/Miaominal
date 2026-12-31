use super::{animation::indicator_motion, shell_tokens::space};
use gpui_kit::base::{LogicalStyledExt as _, Switch, SwitchThumb, motion::transition};
use gpui_kit::component::{ThemeStyled as _, tooltip::Tooltip};
use gpui_kit::{
    App, ElementId, Hsla, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, rgb,
};

pub(crate) const SWITCH_WIDTH: f32 = 52.;
pub(crate) const SWITCH_HEIGHT: f32 = 32.;
const OUTLINE: f32 = 2.;
const STATE_LAYER: f32 = 40.;

#[derive(IntoElement)]
pub(crate) struct Md3Switch {
    id: ElementId,
    inner: Switch,
    checked: bool,
    disabled: bool,
    borderless: bool,
}

impl Md3Switch {
    pub(crate) fn borderless(mut self) -> Self {
        self.borderless = true;
        self
    }

    pub(crate) fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.inner = self.inner.accessibility_label(label);
        self
    }

    pub(crate) fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        let text = tooltip.into();
        self.inner = self
            .inner
            .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx));
        self
    }

    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.inner = self
            .inner
            .on_change(move |next, _, window, cx| handler(&next, window, cx));
        self
    }
}

impl RenderOnce for Md3Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let roles = miaominal_settings::current_theme().material.roles;
        let focus = window
            .use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let focused = focus.is_focused(window) && window.last_input_was_keyboard();
        let progress = transition(
            (self.id, "thumb"),
            if self.checked { 1.0 } else { 0.0 },
            indicator_motion(cx),
            window,
            cx,
        )
        .clamp(0., 1.);
        let blend = |off, on| Hsla::from(rgb(off)).blend(Hsla::from(rgb(on)).opacity(progress));
        let track = blend(roles.surface_container_highest, roles.primary);
        let border = if self.borderless {
            track
        } else {
            blend(roles.outline, roles.primary)
        };
        let thumb = blend(roles.outline, roles.on_primary);
        let ink = blend(roles.on_surface, roles.primary);
        // The thumb grows around its centre as it travels between the two end caps.
        let offset = (SWITCH_HEIGHT - STATE_LAYER) / 2. - OUTLINE
            + (SWITCH_WIDTH - SWITCH_HEIGHT) * progress;
        let layer = div()
            .id("state-layer")
            .flex_none()
            .size(space(STATE_LAYER))
            .inset_s(space(offset), cx)
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .when(!self.disabled, |layer| {
                layer
                    .group_hover("md3-switch", |style| style.bg(ink.opacity(0.08)))
                    .group_active("md3-switch", |style| style.bg(ink.opacity(0.12)))
            })
            .child(
                SwitchThumb::new(self.checked)
                    .size(space(16. + 8. * progress))
                    .rounded_full()
                    .bg(thumb),
            );

        self.inner
            .checked(self.checked)
            .disabled(self.disabled)
            .track_focus(&focus)
            .group("md3-switch")
            .flex_none()
            .w(space(SWITCH_WIDTH))
            .h(space(SWITCH_HEIGHT))
            .flex_row_dir(cx)
            .items_center()
            .rounded_full()
            .bg(track)
            .border(space(OUTLINE))
            .border_color(border)
            .when(!self.disabled, |this| this.cursor_pointer())
            .when(focused, |this| this.focus_ring_style(window, cx))
            .child(layer)
    }
}

pub(crate) fn md3_switch(id: impl Into<ElementId>) -> Md3Switch {
    let id = id.into();
    Md3Switch {
        inner: Switch::new(id.clone()),
        id,
        checked: false,
        disabled: false,
        borderless: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        Background, Context, Render, TestAppContext, component::Root, px, size,
        test::TestWindowExt as _,
    };

    struct SwitchHarness(bool);

    impl Render for SwitchHarness {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            window.set_rem_size(px(14.));
            div()
                .p(px(12.))
                .child(md3_switch("probe").checked(self.0).on_click(cx.listener(
                    |this, next: &bool, _, cx| {
                        this.0 = *next;
                        cx.notify();
                    },
                )))
        }
    }

    #[gpui_kit::test]
    fn switch_paints_material_states_and_accepts_mouse_and_keyboard(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| SwitchHarness(false));
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| {
            cx.set_reduce_motion(true);
            let roles = miaominal_settings::current_theme().material.roles;
            let check = |window: &Window, checked: bool, focus_ring: Option<Hsla>| {
                let (track, edge, thumb, diameter, inset) = if checked {
                    (roles.primary, roles.primary, roles.on_primary, 24., 24.)
                } else {
                    (
                        roles.surface_container_highest,
                        roles.outline,
                        roles.outline,
                        16.,
                        8.,
                    )
                };
                let bounds = window.find("probe").bounds();
                assert_eq!(bounds.size, size(px(52.), px(32.)));
                let quads = window.painted_quads();
                let track = quads
                    .iter()
                    .find(|q| {
                        q.bounds == bounds.scale(window.scale_factor())
                            && q.background == Background::from(rgb(track))
                    })
                    .expect("switch track");
                assert!(
                    quads.iter().any(|q| {
                        q.bounds == track.bounds
                            && q.border_widths.top == px(2.).scale(window.scale_factor())
                            && q.border_color == focus_ring.unwrap_or_else(|| rgb(edge).into())
                    }),
                    "switch outline"
                );
                let thumb = quads
                    .iter()
                    .find(|q| {
                        q.bounds.size
                            == size(px(diameter), px(diameter)).scale(window.scale_factor())
                            && q.background == Background::from(rgb(thumb))
                    })
                    .expect("switch thumb");
                assert_eq!(
                    thumb.bounds.left() - track.bounds.left(),
                    px(inset).scale(window.scale_factor())
                );
                assert_eq!(thumb.bounds.center().y, track.bounds.center().y);
            };
            window.render_frame(cx);
            check(window, false, None);
            window.click("probe", cx);
            window.render_frame(cx);
            check(window, true, None);
            window.press("space", cx);
            window.render_frame(cx);
            use gpui_kit::component::ActiveTheme as _;
            check(window, false, Some(cx.theme().ring));
        });
    }
}

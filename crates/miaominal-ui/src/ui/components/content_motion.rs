//! Local motion for a change inside an already mounted page. Keep only layout
//! measurements and a selection key, never a previous input or its callbacks.
use super::animation::{CONTAINER_TRANSITION_DURATION, LIST_ENTER_DURATION, transition_progress};
use gpui_kit::base::ElementExt as _;
use gpui_kit::{
    AnyElement, App, ElementId, IntoElement, Pixels, RenderOnce, Window, div, prelude::*, px,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

const FIELD_DURATION: Duration = Duration::from_millis(240);

#[derive(IntoElement)]
pub(in crate::ui) struct ContentMotion {
    id: ElementId,
    selection: usize,
    content: AnyElement,
    duration: Duration,
    layout: Layout,
}

enum Layout {
    Panel,
    Row,
    Fields,
}

impl ContentMotion {
    pub(in crate::ui) fn panel(
        id: impl Into<ElementId>,
        selection: usize,
        content: impl IntoElement,
    ) -> Self {
        Self {
            id: id.into(),
            selection,
            content: content.into_any_element(),
            duration: CONTAINER_TRANSITION_DURATION,
            layout: Layout::Panel,
        }
    }

    pub(in crate::ui) fn row(
        id: impl Into<ElementId>,
        selection: usize,
        content: impl IntoElement,
    ) -> Self {
        Self {
            layout: Layout::Row,
            ..Self::panel(id, selection, content)
        }
    }

    pub(in crate::ui) fn fields(
        id: impl Into<ElementId>,
        selection: usize,
        content: impl IntoElement,
    ) -> Self {
        Self {
            layout: Layout::Fields,
            duration: FIELD_DURATION,
            ..Self::panel(id, selection, content)
        }
    }

    pub(in crate::ui) fn duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    pub(in crate::ui) fn badges(
        id: impl Into<ElementId>,
        count: usize,
        content: impl IntoElement,
    ) -> Self {
        Self {
            duration: LIST_ENTER_DURATION,
            ..Self::fields(id, count, content)
        }
    }
}

struct Frame {
    progress: f32,
    direction: f32,
    height: Pixels,
    measured: Rc<Cell<Pixels>>,
}

struct Change {
    selection: usize,
    start: Option<Instant>,
    direction: f32,
    from: Pixels,
    painted: Pixels,
    measured: Rc<Cell<Pixels>>,
}

impl Change {
    fn new(selection: usize) -> Self {
        Self {
            selection,
            start: None,
            direction: 1.,
            from: px(0.),
            painted: px(0.),
            measured: Rc::default(),
        }
    }

    fn sample(&mut self, selection: usize, now: Instant, duration: Duration, reduced: bool) -> f32 {
        if selection != self.selection {
            self.from = if self.start.is_none() {
                self.measured.get()
            } else {
                self.painted
            };
            self.start = Some(now);
            self.direction = if selection > self.selection { 1. } else { -1. };
            self.selection = selection;
        }
        let progress = self.start.map_or(1., |start| {
            transition_progress(start, duration, now, reduced)
        });
        if progress >= 1. {
            self.start = None;
        }
        self.painted = self.from + (self.measured.get() - self.from) * progress;
        progress
    }
}

impl ContentMotion {
    pub(in crate::ui) fn progress(
        id: impl Into<ElementId>,
        selection: usize,
        window: &mut Window,
        cx: &App,
    ) -> f32 {
        Self::frame(
            id.into(),
            selection,
            CONTAINER_TRANSITION_DURATION,
            window,
            cx,
        )
        .progress
    }

    fn frame(
        id: ElementId,
        selection: usize,
        duration: Duration,
        window: &mut Window,
        cx: &App,
    ) -> Frame {
        let now = cx.background_executor().now();
        let reduced = cx.reduce_motion();
        window.with_global_id(id, |id, window| {
            window.with_element_state(id, |previous: Option<Change>, window| {
                let mut change = previous.unwrap_or_else(|| Change::new(selection));
                let p = change.sample(selection, now, duration, reduced);
                if p < 1. {
                    window.request_animation_frame();
                }
                (
                    Frame {
                        progress: p,
                        direction: change.direction,
                        height: change.painted,
                        measured: change.measured.clone(),
                    },
                    change,
                )
            })
        })
    }
}

impl RenderOnce for ContentMotion {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Frame {
            progress,
            direction,
            height,
            measured,
        } = Self::frame(self.id, self.selection, self.duration, window, cx);
        let offset = 1. - progress;
        let body = div()
            .w_full()
            .min_w_0()
            .relative()
            .opacity(1. - 0.76 * offset)
            .child(self.content);
        match self.layout {
            Layout::Panel => body.h_full().min_h_0().left(px(direction * 14. * offset)),
            Layout::Row => body.flex_shrink_0(),
            Layout::Fields => {
                // Measure the unconstrained child while clipping its parent.
                // The first frame, resizes and ordinary typing use natural height.
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .when(progress < 1., |el| el.h(height).overflow_hidden())
                    .child(body.flex_shrink_0().top(px(6. * offset)).on_prepaint(
                        move |bounds, _, _| {
                            measured.set(bounds.size.height);
                        },
                    ))
            }
        }
    }
}

/// Read-only detail rows can remain mounted while the reveal reverses.
#[derive(IntoElement)]
pub(in crate::ui) struct Disclosure {
    id: &'static str,
    expanded: bool,
    content: AnyElement,
}

impl Disclosure {
    pub(in crate::ui) fn new(id: &'static str, expanded: bool, content: impl IntoElement) -> Self {
        Self {
            id,
            expanded,
            content: content.into_any_element(),
        }
    }
}

impl RenderOnce for Disclosure {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_kit::base::{
            MotionReveal,
            motion::{Transition, transition},
        };
        let progress = transition(
            self.id,
            if self.expanded { 1f32 } else { 0. },
            Transition::new(FIELD_DURATION).ease(gpui_kit::ease_in_out),
            window,
            cx,
        );
        if !self.expanded && progress <= 0. {
            return div();
        }
        // MotionReveal measures in prepaint. A direct reveal must already
        // contribute its natural height to the very first layout pass.
        if cx.reduce_motion() {
            return div().w_full().child(self.content);
        }
        div()
            .w_full()
            .opacity(progress)
            .child(MotionReveal::new(self.id, progress, self.content))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        Context, Render, TestAppContext, TestSupportExt as _, component::Root,
        test::TestWindowExt as _,
    };

    #[gpui_kit::test]
    fn disclosure_keeps_its_content_while_closing(cx: &mut TestAppContext) {
        struct Details(Rc<Cell<bool>>);
        impl Render for Details {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .flex()
                    .flex_col()
                    .child(Disclosure::new("details", self.0.get(), div().h(px(80.))))
                    .child(div().id("after").test_support().h(px(10.)))
            }
        }
        let clock = cx.background_executor.clone();
        cx.update(gpui_kit::init);
        let expanded = Rc::new(Cell::new(false));
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| Details(expanded.clone()));
            Root::new(view, window, cx)
        });
        let after = |window: &mut Window, cx: &mut App| {
            window.render_frame(cx);
            window.find("after").bounds().top()
        };
        let collapsed = cx.update(after);
        expanded.set(true);
        assert_eq!(cx.update(after), collapsed);
        clock.advance_clock(FIELD_DURATION);
        let full = cx.update(after);
        assert_eq!(full, collapsed + px(80.));
        expanded.set(false);
        assert_eq!(cx.update(after), full);
        clock.advance_clock(FIELD_DURATION / 2);
        let closing = cx.update(after);
        assert!(closing > collapsed && closing < full);
        clock.advance_clock(FIELD_DURATION / 2);
        assert_eq!(cx.update(after), collapsed);
        cx.update(|window, cx| {
            cx.set_reduce_motion(true);
            expanded.set(true);
            assert_eq!(after(window, cx), full);
            expanded.set(false);
            assert_eq!(after(window, cx), collapsed);
        });
    }

    #[gpui_kit::test]
    fn form_resizes_from_last_paint_and_settles_with_reduced_motion(cx: &mut TestAppContext) {
        struct Form(Rc<Cell<bool>>);
        impl Render for Form {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let expanded = self.0.get();
                div()
                    .flex()
                    .flex_col()
                    .child(ContentMotion::fields(
                        "fields",
                        usize::from(expanded),
                        div().h(px(if expanded { 120. } else { 40. })),
                    ))
                    .child(div().id("next").test_support().h(px(10.)))
            }
        }
        let clock = cx.background_executor.clone();
        cx.update(gpui_kit::init);
        let expanded = Rc::new(Cell::new(false));
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| Form(expanded.clone()));
            Root::new(view, window, cx)
        });
        let next = |window: &mut Window, cx: &mut App| {
            window.render_frame(cx);
            window.find("next").bounds().top()
        };
        let collapsed = cx.update(next);
        expanded.set(true);
        assert_eq!(cx.update(next), collapsed);
        clock.advance_clock(FIELD_DURATION / 2);
        assert_eq!(cx.update(next), collapsed + px(40.));
        expanded.set(false);
        assert_eq!(cx.update(next), collapsed + px(40.));
        clock.advance_clock(FIELD_DURATION / 2);
        assert_eq!(cx.update(next), collapsed + px(20.));
        cx.update(|window, cx| {
            cx.set_reduce_motion(true);
            assert_eq!(next(window, cx), collapsed);
            expanded.set(true);
            assert_eq!(next(window, cx), collapsed + px(80.));
        });
    }
}

use crate::ui::contracts::navigation::ProfileViewMode;
use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, InteractiveElement as _, IntoElement, ParentElement,
    Pixels, RenderOnce, SharedString, Styled, TestSupportExt as _, Window, canvas, div, point, px,
    size,
};

/// Shared motion policy for the selector and the collection. The framework keeps
/// interrupted transitions continuous and honors the platform motion preference.
pub(super) fn view_mode_progress(
    id: &'static str,
    mode: ProfileViewMode,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let motion = cx.theme().motion_tokens();
    let policy = Transition::new(motion.duration_slow).easing(motion.easing_move.clone());
    transition(
        (id, "view-mode"),
        if mode == ProfileViewMode::List {
            1.0
        } else {
            0.0
        },
        policy,
        window,
        cx,
    )
}

#[path = "view_mode_motion/layout.rs"]
mod layout;
pub(in crate::ui) use layout::CardColumns;
use layout::CardLayout;

/// Delay building menus, icons and text until the scroll viewport is known.
/// The collection's full height still drives scrolling and the mode transition.
pub(in crate::ui) fn lazy_card_collection<T: 'static>(
    id: &'static str,
    mode: ProfileViewMode,
    columns: impl Into<CardColumns>,
    list_gap: f32,
    items: Vec<(SharedString, T)>,
    render_item: impl Fn(T, f32, f32, &App) -> AnyElement + 'static,
) -> impl IntoElement {
    AnimatedCardCollection {
        id,
        mode,
        columns: columns.into(),
        list_gap,
        items,
        render_item,
    }
}

#[derive(IntoElement)]
struct AnimatedCardCollection<T: 'static, F: Fn(T, f32, f32, &App) -> AnyElement + 'static> {
    id: &'static str,
    mode: ProfileViewMode,
    columns: CardColumns,
    list_gap: f32,
    items: Vec<(SharedString, T)>,
    render_item: F,
}

#[derive(Clone, Copy)]
struct CardPosition {
    left: f32,
    top: f32,
    alpha: f32,
}

#[derive(Default)]
struct CardState {
    focused: Option<SharedString>,
    order: Vec<SharedString>,
    // Only retain coordinates of mounted cards. A deleted record must never
    // be resolved by its former index or remain clickable under a new filter.
    painted: std::collections::HashMap<SharedString, CardPosition>,
    from: std::collections::HashMap<SharedString, CardPosition>,
    start: Option<std::time::Instant>,
}

impl CardState {
    fn advance<T>(
        &mut self,
        items: &[(SharedString, T)],
        now: std::time::Instant,
        reduced: bool,
    ) -> f32 {
        if self.order.iter().ne(items.iter().map(|(id, _)| id)) {
            self.start = (!self.order.is_empty() && !items.is_empty() && !reduced).then_some(now);
            std::mem::swap(&mut self.from, &mut self.painted);
            self.order.clear();
            self.order.extend(items.iter().map(|(id, _)| id.clone()));
        }
        self.painted.clear();
        let Some(start) = self.start else {
            self.from.clear();
            return 1.;
        };
        let t = super::animation::transition_progress(
            start,
            super::animation::CONTAINER_TRANSITION_DURATION,
            now,
            reduced,
        );
        if t >= 1. {
            self.start = None;
            self.from.clear();
        }
        t
    }

    fn position(&self, id: &SharedString, left: f32, top: f32, progress: f32) -> CardPosition {
        let target = CardPosition {
            left,
            top,
            alpha: 1.,
        };
        if progress >= 1. {
            return target;
        }
        let old = self.from.get(id).copied().unwrap_or(CardPosition {
            left,
            top: top + 8.,
            alpha: 0.24,
        });
        let remaining = 1. - progress;
        CardPosition {
            left: left + (old.left - left) * remaining,
            top: top + (old.top - top) * remaining,
            alpha: 1. - (1. - old.alpha) * remaining,
        }
    }
}

impl<T: 'static, F: Fn(T, f32, f32, &App) -> AnyElement + 'static> AnimatedCardCollection<T, F> {
    fn prepaint_cards(
        self,
        layout: CardLayout,
        bounds: Bounds<Pixels>,
        state: &mut CardState,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let clip = window.content_mask().bounds;
        let overscan = layout.overscan();
        let top = f32::from(clip.top() - bounds.top()) - overscan;
        let bottom = f32::from(clip.bottom() - bounds.top()) + overscan;
        let progress = state.advance(
            &self.items,
            cx.background_executor().now(),
            cx.reduce_motion(),
        );
        if progress < 1. {
            window.request_animation_frame();
        }
        let focused = state
            .focused
            .take()
            .and_then(|id| self.items.iter().position(|(key, _)| *key == id));
        let count = self.items.len();
        let mut visible = Vec::new();
        for (index, (id, data)) in self.items.into_iter().enumerate() {
            let target_y = layout.top(index);
            // Keep small groups intact. Preserve both Tab entry points and
            // the focused card's neighbours even after a long wheel scroll.
            if count > 8
                && index != 0
                && index + 1 != count
                && (target_y + layout.card_height <= top || target_y >= bottom)
                && focused.is_none_or(|i| i.abs_diff(index) > 1)
                // A card moving out of the viewport still needs painting.
                && (progress >= 1. || !state.from.contains_key(&id))
            {
                continue;
            }
            let (left, right) = layout.horizontal_bounds(index, bounds.size.width.into());
            let position = state.position(&id, left, target_y, progress);
            let width = px((right - left).max(1.0));
            state.painted.insert(id.clone(), position);
            let opacity = layout.opacity(index) * position.alpha;
            let height = px(layout.card_height);
            let scale = f32::from(window.rem_size()) / 14.0;
            let mut item = div()
                .id(id.clone())
                .test_support()
                .opacity(opacity)
                .w(width)
                .h(height)
                .min_w_0()
                .child((self.render_item)(
                    data,
                    f32::from(width) / scale,
                    layout.card_height / scale,
                    cx,
                ))
                .into_any_element();
            // A wrapping card still owns its keyboard focus at zero opacity.
            // An empty clip removes its hitboxes while the pointer can see through it.
            let mask = (opacity == 0.0).then(Default::default);
            let focused_child = window.with_content_mask(mask, |window| {
                item.prepaint_as_root(
                    bounds.origin + point(px(position.left), px(position.top)),
                    size(
                        AvailableSpace::Definite(width),
                        AvailableSpace::Definite(height),
                    ),
                    window,
                    cx,
                )
            });
            if focused_child.is_some() {
                state.focused = Some(id);
            }
            visible.push(item);
        }
        visible
    }
}

impl<T: 'static, F: Fn(T, f32, f32, &App) -> AnyElement + 'static> RenderOnce
    for AnimatedCardCollection<T, F>
{
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let progress = view_mode_progress(self.id, self.mode, window, cx);
        let layout = CardLayout::new(
            self.columns,
            self.items.len(),
            progress,
            self.list_gap,
            f32::from(window.rem_size()) / 14.0,
            window.scale_factor(),
        );
        div()
            .id(self.id)
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .h(px(layout.height()))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let id = window.with_global_id("card-focus".into(), |id, _| id.clone());
                        window.with_element_state(&id, |state: Option<CardState>, window| {
                            let mut state = state.unwrap_or_default();
                            let visible =
                                self.prepaint_cards(layout, bounds, &mut state, window, cx);
                            (visible, state)
                        })
                    },
                    |_, mut items, window, cx| {
                        for item in &mut items {
                            item.paint(window, cx);
                        }
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::components::{button::Button, shell_tokens::ShellMetrics};
    use gpui_kit::{
        AppContext as _, Context, Render, ScrollDelta, TestAppContext,
        component::{Root, scroll::ScrollableElement as _},
        test::TestWindowExt as _,
    };
    use std::{cell::Cell, rc::Rc};

    #[test]
    fn filtering_retargets_visible_cards_and_skips_motion_when_reduced() {
        let mut state = CardState::default();
        let now = std::time::Instant::now();
        let half = super::super::animation::CONTAINER_TRANSITION_DURATION / 2;
        let first = SharedString::from("first");
        let second = SharedString::from("second");
        let all = [(first.clone(), ()), (second.clone(), ())];
        let filtered = &all[1..];
        assert_eq!(state.advance(&all, now, false), 1.);
        state
            .painted
            .insert(second.clone(), state.position(&second, 100., 0., 1.));
        let p = state.advance(filtered, now, false);
        assert_eq!(state.position(&second, 0., 0., p).left, 100.);
        let p = state.advance(filtered, now + half, false);
        let mid = state.position(&second, 0., 0., p);
        assert_eq!(mid.left, 50.);
        state.painted.insert(second.clone(), mid);
        let p = state.advance(&all, now + half, false);
        assert_eq!(state.position(&second, 100., 0., p).left, mid.left);
        let alpha = state.position(&first, 0., 0., p).alpha;
        assert!(alpha > 0. && alpha < 1.);
        assert_eq!(state.advance(&all, now + half, true), 1.);
        assert!(state.from.is_empty());
    }

    #[gpui_kit::test]
    fn wrapping_card_keeps_focus_and_does_not_capture_clicks_while_hidden(cx: &mut TestAppContext) {
        struct WrapHarness {
            progress: Rc<Cell<f32>>,
            clicked: Rc<Cell<Option<usize>>>,
        }

        impl Render for WrapHarness {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let p = self.progress.get();
                let clicked = self.clicked.clone();
                div().w(px(1020.0 - p * 468.0)).child(lazy_card_collection(
                    "wrapping",
                    ProfileViewMode::Grid,
                    CardColumns::between(3, 2, 1020.0, 552.0, p),
                    12.0,
                    (0..6).map(|i| (format!("card-{i}").into(), i)).collect(),
                    move |i, _, _, _| {
                        let clicked = clicked.clone();
                        Button::new(SharedString::from(format!("button-{i}")))
                            .w_full()
                            .h_full()
                            .on_click(move |_, _, _| clicked.set(Some(i)))
                            .into_any_element()
                    },
                ))
            }
        }

        cx.update(gpui_kit::init);
        let progress = Rc::new(Cell::new(0.0));
        let clicked = Rc::new(Cell::new(None));
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| WrapHarness {
                progress: progress.clone(),
                clicked: clicked.clone(),
            });
            Root::new(view, window, cx)
        });
        let center = cx.update(|window, cx| {
            window.activate_window();
            window.render_frame(cx);
            for _ in 0..3 {
                window.focus_next(cx);
                window.render_frame(cx);
            }
            for p in [0.25, 0.48, 0.68, 1.0, 0.48] {
                progress.set(p);
                window.render_frame(cx);
                assert_eq!(
                    window.find("button-2").focused(),
                    Some(true),
                    "progress {p}"
                );
            }
            window.find("button-2").bounds().center()
        });
        cx.simulate_click(center, Default::default());
        cx.run_until_parked();
        assert_ne!(clicked.get(), Some(2));
        cx.update(|window, cx| {
            progress.set(1.0);
            window.render_frame(cx);
            window.click("button-2", cx);
        });
        assert_eq!(clicked.get(), Some(2));
    }

    struct ScrollHarness {
        built: Rc<Cell<usize>>,
        mode: ProfileViewMode,
    }

    impl Render for ScrollHarness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let built = self.built.clone();
            built.set(0);
            div()
                .id("card-scroll")
                .test_support()
                .w(px(600.0))
                .h(px(260.0))
                .child(
                    div()
                        .size_full()
                        .overflow_y_scrollbar()
                        .child(lazy_card_collection(
                            "cards",
                            self.mode,
                            2,
                            ShellMetrics::CARD_GAP,
                            (0..60)
                                .map(|index| (format!("card-{index}").into(), index))
                                .collect(),
                            move |index, _, _, _| {
                                built.set(built.get() + 1);
                                Button::new(SharedString::from(format!("target-{index}")))
                                    .w_full()
                                    .h_full()
                                    .on_click(|_, _, _| {})
                                    .into_any_element()
                            },
                        )),
                )
        }
    }

    #[gpui_kit::test]
    fn long_catalog_builds_nearby_cards_without_losing_scroll_or_tab_order(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        for mode in [ProfileViewMode::Grid, ProfileViewMode::List] {
            let built = Rc::new(Cell::new(0));
            let counter = built.clone();
            let (_, cx) = cx.add_window_view(move |window, cx| {
                let view = cx.new(|_| ScrollHarness {
                    built: counter,
                    mode,
                });
                Root::new(view, window, cx)
            });
            cx.update(|window, cx| {
                window.activate_window();
                window.render_frame(cx);
                let viewport = window.find("card-scroll").bounds();
                let height = window.find("cards").bounds().size.height;
                assert!(height > viewport.size.height * 8.0);
                assert!(built.get() < 16, "created {} cards", built.get());
                assert!(window.try_find("card-30").is_none());
                assert!(window.find("target-0").visible());
                for _ in 0..3 {
                    window.focus_next(cx);
                    window.render_frame(cx);
                }
                assert_eq!(window.find("target-2").focused(), Some(true));
                window.scroll(
                    "card-scroll",
                    ScrollDelta::Pixels(point(px(0.0), px(-10000.0))),
                    cx,
                );
                window.render_frame(cx);
                assert_eq!(window.find("cards").bounds().size.height, height);
                assert!(window.find("target-58").visible());
                assert_eq!(window.find("target-2").focused(), Some(true));
                assert!(window.try_find("card-30").is_none());
                assert!(
                    built.get() < 16,
                    "created {} cards after scrolling",
                    built.get()
                );
                window.focus_next(cx);
                window.render_frame(cx);
                assert_eq!(window.find("target-3").focused(), Some(true));
                window.focus_prev(cx);
                window.render_frame(cx);
                assert_eq!(window.find("target-2").focused(), Some(true));
                window.scroll(
                    "card-scroll",
                    ScrollDelta::Pixels(point(px(0.0), px(10000.0))),
                    cx,
                );
                window.render_frame(cx);
                assert_eq!(window.find("card-0").bounds().top(), viewport.top());
                assert!(window.try_find("card-58").is_none());
            });
        }
    }

    #[gpui_kit::test]
    fn tab_reveals_rows_that_started_outside_the_viewport(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| ScrollHarness {
                built: Rc::new(Cell::new(0)),
                mode: ProfileViewMode::List,
            });
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.render_frame(cx);
            assert!(window.try_find("target-12").is_none());
        });
        for index in 0..=12 {
            cx.update(|window, cx| window.press("tab", cx));
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.render_frame(cx);
                let target = window.find(SharedString::from(format!("target-{index}")));
                assert_eq!(target.focused(), Some(true));
                assert!(target.bounds().bottom() <= window.find("card-scroll").bounds().bottom());
            });
        }
    }
}

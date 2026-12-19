use super::shell_tokens::ShellMetrics;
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

/// Interpolate the two complete grids on the drawer's timeline. Recomputing
/// the column count at each intermediate width would move a card a full row
/// in a single frame, sometimes more than once during the same reveal.
#[derive(Clone, Copy)]
pub(in crate::ui) struct CardColumns {
    from: usize,
    to: usize,
    progress: f32,
    horizontal: f32,
    collapsing_prefix: usize,
}

impl From<u16> for CardColumns {
    fn from(count: u16) -> Self {
        Self::between(count, count, 0.0, 0.0, 0.0)
    }
}

impl CardColumns {
    pub(in crate::ui) fn between(
        from: u16,
        to: u16,
        full_width: f32,
        narrow_width: f32,
        progress: f32,
    ) -> Self {
        // Edges are fractions of an already shrinking span. Weight them by
        // their endpoint spans so a widening card never overshoots and recoils.
        let full = full_width + ShellMetrics::CARD_GAP;
        let narrow = narrow_width + ShellMetrics::CARD_GAP;
        let horizontal = progress * narrow / ((1.0 - progress) * full + progress * narrow);
        Self {
            from: from.max(1) as usize,
            to: to.max(1) as usize,
            progress,
            horizontal,
            collapsing_prefix: 0,
        }
    }

    /// The compact grid can omit leading shortcuts. Keep the original keys
    /// for the remaining cards while they move into their new slots.
    pub(in crate::ui) fn with_collapsing_prefix(mut self, count: usize) -> Self {
        self.collapsing_prefix = count;
        self
    }

    fn opacity(self, index: usize) -> f32 {
        if index < self.collapsing_prefix {
            // Fade the departing cards early, before their neighbours pass over them.
            (1.0 - self.progress * 5.0).max(0.0)
        } else {
            1.0
        }
    }

    fn interpolate(self, index: usize, t: f32, value: impl Fn(usize, usize) -> f32) -> f32 {
        let target = index.saturating_sub(self.collapsing_prefix);
        if t >= 1.0 {
            return value(self.to, target);
        }
        let start = value(self.from, index);
        if t <= 0.0 || (self.from == self.to && target == index) {
            return start;
        }
        start + (value(self.to, target) - start) * t
    }
}

pub(in crate::ui) fn animated_card_collection(
    id: &'static str,
    mode: ProfileViewMode,
    columns: impl Into<CardColumns>,
    list_gap: f32,
    items: Vec<(SharedString, AnyElement)>,
) -> impl IntoElement {
    lazy_card_collection(id, mode, columns, list_gap, items, |item, _| item)
}

/// Delay building menus, icons and text until the scroll viewport is known.
/// The collection's full height still drives scrolling and the mode transition.
pub(in crate::ui) fn lazy_card_collection<T: 'static>(
    id: &'static str,
    mode: ProfileViewMode,
    columns: impl Into<CardColumns>,
    list_gap: f32,
    items: Vec<(SharedString, T)>,
    render_item: impl Fn(T, &App) -> AnyElement + 'static,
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
struct AnimatedCardCollection<T: 'static, F: Fn(T, &App) -> AnyElement + 'static> {
    id: &'static str,
    mode: ProfileViewMode,
    columns: CardColumns,
    list_gap: f32,
    items: Vec<(SharedString, T)>,
    render_item: F,
}

struct CardLayout {
    columns: CardColumns,
    progress: f32,
    device_scale: f32,
    card_height: f32,
    grid_gap: f32,
    list_gap: f32,
}

impl CardLayout {
    fn new(columns: CardColumns, progress: f32, list_gap: f32, window: &Window) -> Self {
        let scale = f32::from(window.rem_size()) / 14.0;
        let device_scale = window.scale_factor();
        let snap = |value: f32| (value * scale * device_scale - 0.5).ceil() / device_scale;
        Self {
            columns,
            progress,
            device_scale,
            card_height: snap(ShellMetrics::CARD_HEIGHT),
            grid_gap: snap(ShellMetrics::CARD_GAP),
            list_gap: snap(list_gap),
        }
    }

    fn height(&self, count: usize) -> f32 {
        let height = |rows: usize, gap: f32| {
            rows as f32 * self.card_height + rows.saturating_sub(1) as f32 * gap
        };
        let grid = self
            .columns
            .interpolate(count, self.columns.progress, |n, count| {
                height(count.div_ceil(n), self.grid_gap)
            });
        grid + (height(count, self.list_gap) - grid) * self.progress
    }

    fn top(&self, index: usize) -> f32 {
        let grid = self
            .columns
            .interpolate(index, self.columns.progress, |n, i| (i / n) as f32)
            * (self.card_height + self.grid_gap);
        let list = index as f32 * (self.card_height + self.list_gap);
        grid + (list - grid) * self.progress
    }

    fn horizontal_bounds(&self, index: usize, width: f32) -> (f32, f32) {
        // Snap shared grid edges before subtracting a gap, just like GPUI.
        let edge = |n: usize, col: usize| {
            let x = col as f32 * (width + self.grid_gap) / n as f32;
            (x * self.device_scale - 0.5).ceil() / self.device_scale
        };
        let left = self
            .columns
            .interpolate(index, self.columns.horizontal, |n, i| edge(n, i % n));
        let right = self
            .columns
            .interpolate(index, self.columns.horizontal, |n, i| edge(n, i % n + 1))
            - self.grid_gap;
        (
            left * (1.0 - self.progress),
            right + (width - right) * self.progress,
        )
    }
}

#[derive(Default)]
struct FocusedCard(Option<SharedString>);

impl<T: 'static, F: Fn(T, &App) -> AnyElement + 'static> AnimatedCardCollection<T, F> {
    fn prepaint_cards(
        self,
        layout: CardLayout,
        bounds: Bounds<Pixels>,
        focus: &mut FocusedCard,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let clip = window.content_mask().bounds;
        let overscan = layout.card_height + layout.grid_gap.max(layout.list_gap);
        let top = f32::from(clip.top() - bounds.top()) - overscan;
        let bottom = f32::from(clip.bottom() - bounds.top()) + overscan;
        let focused = focus
            .0
            .take()
            .and_then(|id| self.items.iter().position(|(key, _)| *key == id));
        let count = self.items.len();
        let mut visible = Vec::new();
        for (index, (id, data)) in self.items.into_iter().enumerate() {
            let opacity = layout.columns.opacity(index);
            if opacity == 0.0 {
                continue;
            }
            let y = layout.top(index);
            // Keep small groups intact. Preserve both Tab entry points and
            // the focused card's neighbours even after a long wheel scroll.
            if count > 8
                && index != 0
                && index + 1 != count
                && (y + layout.card_height <= top || y >= bottom)
                && focused.is_none_or(|i| i.abs_diff(index) > 1)
            {
                continue;
            }
            let (left, right) = layout.horizontal_bounds(index, bounds.size.width.into());
            let width = px(right - left);
            let height = px(layout.card_height);
            let mut item = div()
                .id(id.clone())
                .test_support()
                .opacity(opacity)
                .w(width)
                .h(height)
                .min_w_0()
                .child((self.render_item)(data, cx))
                .into_any_element();
            if item
                .prepaint_as_root(
                    bounds.origin + point(px(left), px(y)),
                    size(
                        AvailableSpace::Definite(width),
                        AvailableSpace::Definite(height),
                    ),
                    window,
                    cx,
                )
                .is_some()
            {
                focus.0 = Some(id);
            }
            visible.push(item);
        }
        visible
    }
}

impl<T: 'static, F: Fn(T, &App) -> AnyElement + 'static> RenderOnce
    for AnimatedCardCollection<T, F>
{
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let progress = view_mode_progress(self.id, self.mode, window, cx);
        let layout = CardLayout::new(self.columns, progress, self.list_gap, window);
        div()
            .id(self.id)
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .h(px(layout.height(self.items.len())))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let id = window.with_global_id("card-focus".into(), |id, _| id.clone());
                        window.with_element_state(&id, |focus: Option<FocusedCard>, window| {
                            let mut focus = focus.unwrap_or_default();
                            let visible =
                                self.prepaint_cards(layout, bounds, &mut focus, window, cx);
                            (visible, focus)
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
    use crate::ui::components::button::Button;
    use gpui_kit::{
        AppContext as _, Context, Render, ScrollDelta, TestAppContext,
        component::{Root, scroll::ScrollableElement as _},
        test::TestWindowExt as _,
    };
    use std::{cell::Cell, rc::Rc};

    #[test]
    fn drawer_moves_cards_and_collection_height_together() {
        for progress in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let columns = CardColumns::between(4, 2, 1188.0, 720.0, progress);
            let span = 1200.0 - 468.0 * progress;
            let first_edge = columns.interpolate(0, columns.horizontal, |n, _| span / n as f32);
            assert!((first_edge - (300.0 + 66.0 * progress)).abs() < 0.001);
            assert_eq!(
                columns.interpolate(3, columns.progress, |n, i| (i / n) as f32),
                progress
            );
            assert_eq!(
                columns.interpolate(7, columns.progress, |n, count| count.div_ceil(n) as f32),
                2.0 + 2.0 * progress
            );
        }
    }

    #[test]
    fn retiring_shortcuts_move_local_cards_and_collapse_empty_rows_on_the_same_timeline() {
        let layout = |progress: f32, prefix| CardLayout {
            columns: CardColumns::between(2, 1, 800.0, 332.0, progress)
                .with_collapsing_prefix(prefix),
            progress: 0.0,
            device_scale: 2.0,
            card_height: 88.0,
            grid_gap: 12.0,
            list_gap: 12.0,
        };
        for p in [0.0, 0.1, 0.5, 0.9, 1.0, 0.5, 0.0] {
            let grid = layout(p, 3);
            let width = 800.0 - p * 468.0;
            let (left, right) = grid.horizontal_bounds(3, width);
            assert!((left - 406.0 * (1.0 - p)).abs() < 0.5);
            assert!((right - width).abs() < 0.5);
            assert!((grid.top(3) - (100.0 - 100.0 * p)).abs() < 0.001);
            assert_eq!(grid.columns.opacity(3), 1.0);
            assert!((grid.height(4) - (188.0 - 100.0 * p)).abs() < 0.001);
            assert!((grid.height(3) - (188.0 - 188.0 * p)).abs() < 0.001);
        }
        assert_eq!(layout(0.0, 2).columns.opacity(1), 1.0);
        assert_eq!(layout(0.1, 2).columns.opacity(1), 0.5);
        assert_eq!(layout(0.2, 2).columns.opacity(1), 0.0);
        // Moving items within a single row must work even at equal column counts.
        let columns = CardColumns::between(4, 4, 1260.0, 1000.0, 0.5).with_collapsing_prefix(2);
        assert_eq!(columns.interpolate(2, 0.5, |_, i| i as f32), 1.0);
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
                            move |index, _| {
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

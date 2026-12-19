use super::shell_tokens::ShellMetrics;
use crate::ui::contracts::navigation::ProfileViewMode;
use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyElement, App, AvailableSpace, InteractiveElement as _, IntoElement, ParentElement,
    RenderOnce, SharedString, Styled, TestSupportExt as _, Window, canvas, div, point, px, size,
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
        }
    }

    fn interpolate(self, t: f32, value: impl Fn(usize) -> f32) -> f32 {
        if t >= 1.0 {
            return value(self.to);
        }
        let start = value(self.from);
        if t <= 0.0 || self.from == self.to {
            return start;
        }
        start + (value(self.to) - start) * t
    }
}

pub(in crate::ui) fn animated_card_collection(
    id: &'static str,
    mode: ProfileViewMode,
    columns: impl Into<CardColumns>,
    list_gap: f32,
    items: Vec<(SharedString, AnyElement)>,
) -> impl IntoElement {
    AnimatedCardCollection {
        id,
        mode,
        columns: columns.into(),
        list_gap,
        items,
    }
}

#[derive(IntoElement)]
struct AnimatedCardCollection {
    id: &'static str,
    mode: ProfileViewMode,
    columns: CardColumns,
    list_gap: f32,
    items: Vec<(SharedString, AnyElement)>,
}

impl RenderOnce for AnimatedCardCollection {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let progress = view_mode_progress(self.id, self.mode, window, cx);
        let columns = self.columns;
        let count = self.items.len();
        let scale = f32::from(window.rem_size()) / 14.0;
        let device_scale = window.scale_factor();
        // Match GPUI grid gap snapping before distributing equal-width tracks.
        let snap = move |value: f32| (value * device_scale - 0.5).ceil() / device_scale;
        let grid_gap = snap(ShellMetrics::CARD_GAP * scale);
        let list_gap = snap(self.list_gap * scale);
        let card_height = snap(ShellMetrics::CARD_HEIGHT * scale);
        let height =
            |rows: usize, gap: f32| rows as f32 * card_height + rows.saturating_sub(1) as f32 * gap;
        let grid_height =
            columns.interpolate(columns.progress, |n| height(count.div_ceil(n), grid_gap));
        let list_height = height(count, list_gap);

        div()
            .id(self.id)
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .h(px(grid_height + (list_height - grid_height) * progress))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let width = f32::from(bounds.size.width);
                        let edge =
                            |n: usize, col: usize| snap(col as f32 * (width + grid_gap) / n as f32);
                        self.items
                            .into_iter()
                            .enumerate()
                            .map(|(index, (id, child))| {
                                let grid_left =
                                    columns.interpolate(columns.horizontal, |n| edge(n, index % n));
                                let grid_right = columns
                                    .interpolate(columns.horizontal, |n| edge(n, index % n + 1))
                                    - grid_gap;
                                let left = grid_left * (1.0 - progress);
                                let right = grid_right + (width - grid_right) * progress;
                                let grid_top = columns
                                    .interpolate(columns.progress, |n| (index / n) as f32)
                                    * (card_height + grid_gap);
                                let list_top = index as f32 * (card_height + list_gap);
                                let top = grid_top + (list_top - grid_top) * progress;
                                let mut item = div()
                                    .id(id)
                                    .test_support()
                                    .w(px(right - left))
                                    .h(px(card_height))
                                    .min_w_0()
                                    .child(child)
                                    .into_any_element();
                                item.prepaint_as_root(
                                    bounds.origin + point(px(left), px(top)),
                                    size(
                                        AvailableSpace::Definite(px(right - left)),
                                        AvailableSpace::Definite(px(card_height)),
                                    ),
                                    window,
                                    cx,
                                );
                                item
                            })
                            .collect::<Vec<_>>()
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

    #[test]
    fn drawer_moves_cards_and_collection_height_together() {
        let row = |n: usize| (3 / n) as f32;
        let height = |n: usize| 7usize.div_ceil(n) as f32;
        for progress in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let columns = CardColumns::between(4, 2, 1188.0, 720.0, progress);
            let span = 1200.0 - 468.0 * progress;
            let first_edge = columns.interpolate(columns.horizontal, |n| span / n as f32);
            assert!((first_edge - (300.0 + 66.0 * progress)).abs() < 0.001);
            assert_eq!(columns.interpolate(columns.progress, row), progress);
            assert_eq!(
                columns.interpolate(columns.progress, height),
                2.0 + 2.0 * progress
            );
        }
    }
}

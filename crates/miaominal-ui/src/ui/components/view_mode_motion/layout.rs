use crate::ui::components::shell_tokens::ShellMetrics;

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
        // Edges are fractions of an already shrinking span. Weight them
        // by their endpoint widths to keep the horizontal motion linear.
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

/// Give cards room on the vertical axis before they move across columns.
/// Both axes are functions of one reversible timeline so changing direction
/// partway through a row change retraces exactly the same path.
#[derive(Clone, Copy)]
struct Reflow {
    rows: f32,
    tracks: f32,
}

impl Reflow {
    const SLIDE_START: f32 = 0.42;

    fn staged(progress: f32) -> Self {
        // By 42% the next row has cleared a card even at the smaller list
        // gap. Use a few pixels of that gap to start widening immediately.
        let remaining = (1.0 - progress / 0.55).max(0.0);
        let slide = ((progress - Self::SLIDE_START) / (1.0 - Self::SLIDE_START)).max(0.0);
        Self {
            rows: 1.0 - remaining * remaining,
            tracks: slide + (progress - slide) * 0.008,
        }
    }
}

pub(super) struct CardLayout {
    columns: CardColumns,
    count: usize,
    grid: Reflow,
    list: Reflow,
    device_scale: f32,
    pub(super) card_height: f32,
    grid_gap: f32,
    list_gap: f32,
}

impl CardLayout {
    pub(super) fn new(
        columns: CardColumns,
        count: usize,
        progress: f32,
        list_gap: f32,
        scale: f32,
        device_scale: f32,
    ) -> Self {
        let snap = |value: f32| (value * scale * device_scale - 0.5).ceil() / device_scale;
        Self {
            columns,
            count,
            grid: Self::grid_motion(columns, count),
            list: if count <= 1 {
                Reflow {
                    rows: progress,
                    tracks: progress,
                }
            } else {
                Reflow::staged(progress)
            },
            device_scale,
            card_height: snap(ShellMetrics::CARD_HEIGHT),
            grid_gap: snap(ShellMetrics::CARD_GAP),
            list_gap: snap(list_gap),
        }
    }

    pub(super) fn overscan(&self) -> f32 {
        self.card_height + self.grid_gap.max(self.list_gap)
    }

    pub(super) fn retires(&self, index: usize) -> bool {
        index < self.columns.collapsing_prefix
    }

    fn grid_motion(columns: CardColumns, count: usize) -> Reflow {
        // A short final group has no row change to wait for. Keep its
        // width monotonic even when the full library needs to wrap.
        if columns.from > columns.to
            && count > columns.to
            && columns.collapsing_prefix == 0
            && columns.progress > 0.0
            && columns.progress < 1.0
        {
            let mut motion = Reflow::staged(columns.progress);
            motion.tracks *= columns.horizontal / columns.progress;
            motion
        } else {
            Reflow {
                rows: columns.progress,
                tracks: columns.horizontal,
            }
        }
    }

    // When three columns become two, cards 3 and 4 swap their horizontal
    // order. Card 3 fades out, then takes the space vacated by card 4.
    // A simultaneous switch to list mode can make this unnecessary once
    // each card has a separate row.
    fn wrap_fraction(&self, index: usize) -> f32 {
        let c = self.columns;
        if c.from <= c.to || c.collapsing_prefix != 0 || c.progress <= 0.0 || c.progress >= 1.0 {
            return 0.0;
        }
        let last = ((index / c.to + 1) * c.to).min(self.count) - 1;
        if index / c.from == last / c.from {
            return 0.0;
        }
        ((1.0 - self.list.rows) / 0.05).min(1.0)
    }

    pub(super) fn opacity(&self, index: usize) -> f32 {
        let wrap = self.wrap_fraction(index);
        if wrap == 0.0 {
            return self.columns.opacity(index);
        }
        let leaving = (1.0 - self.columns.progress / Reflow::SLIDE_START).max(0.0);
        let entering = ((self.grid.tracks - 0.4) / 0.6).clamp(0.0, 1.0);
        1.0 - (1.0 - leaving - entering) * wrap
    }

    pub(super) fn height(&self) -> f32 {
        let count = self.count;
        let height = |rows: usize, gap: f32| {
            rows as f32 * self.card_height + rows.saturating_sub(1) as f32 * gap
        };
        let grid = self.columns.interpolate(count, self.grid.rows, |n, count| {
            height(count.div_ceil(n), self.grid_gap)
        });
        grid + (height(count, self.list_gap) - grid) * self.list.rows
    }

    // Retiring shortcuts move as one strip with the first local terminal.
    // Otherwise they would all converge on its destination as they fade.
    fn anchor(&self, index: usize) -> usize {
        if self.columns.progress == 0.0 {
            index
        } else {
            index.max(self.columns.collapsing_prefix)
        }
    }

    pub(super) fn top(&self, index: usize) -> f32 {
        let anchor = self.anchor(index);
        let row = self
            .columns
            .interpolate(anchor, self.grid.rows, |n, i| (i / n) as f32);
        let offset = (index / self.columns.from) as f32 - (anchor / self.columns.from) as f32;
        let grid = (row + offset) * (self.card_height + self.grid_gap);
        let list = index as f32 * (self.card_height + self.list_gap);
        grid + (list - grid) * self.list.rows
    }

    pub(super) fn horizontal_bounds(&self, index: usize, width: f32) -> (f32, f32) {
        // Snap shared grid edges before subtracting a gap, just like GPUI.
        let edge = |n: usize, col: usize| {
            let x = col as f32 * (width + self.grid_gap) / n as f32;
            (x * self.device_scale - 0.5).ceil() / self.device_scale
        };
        let wrap = self.wrap_fraction(index);
        let fold = wrap * ((self.columns.progress - Reflow::SLIDE_START) / 0.15).clamp(0.0, 1.0);
        let anchor = self.anchor(index);
        let boundary = |offset| {
            self.columns.interpolate(anchor, self.grid.tracks, |n, i| {
                if fold != 0.0 && n == self.columns.from {
                    edge(n, i % n + offset) * (1.0 - fold)
                } else {
                    edge(n, i % n + offset)
                }
            })
        };
        let left = boundary(0);
        let right = boundary(1) - self.grid_gap;
        let offset = (index % self.columns.from) as f32 - (anchor % self.columns.from) as f32;
        let shift = offset * (right - left + self.grid_gap);
        let (left, right) = (left + shift, right + shift);
        (
            left * (1.0 - self.list.tracks),
            right + (width - right) * self.list.tracks,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn groups_that_fit_in_one_row_never_shrink_then_widen() {
        for step in 0..=100 {
            let p = step as f32 / 100.0;
            let columns = CardColumns::between(3, 2, 844.0, 640.0, p);
            let row = CardLayout::new(columns, 2, 0.0, 12.0, 1.0, 2.0);
            let width = 844.0 - 204.0 * p;
            let (_, right) = row.horizontal_bounds(0, width);
            let expected = (856.0 / 3.0) * (1.0 - p) + (652.0 / 2.0) * p - 12.0;
            assert!((right - expected).abs() <= 0.5);
        }
    }

    #[test]
    fn retiring_shortcuts_move_local_cards_and_collapse_empty_rows_on_the_same_timeline() {
        let layout = |progress: f32, prefix, count| {
            CardLayout::new(
                CardColumns::between(2, 1, 800.0, 332.0, progress).with_collapsing_prefix(prefix),
                count,
                0.0,
                12.0,
                1.0,
                2.0,
            )
        };
        for p in [0.0, 0.1, 0.5, 0.9, 1.0, 0.5, 0.0] {
            let grid = layout(p, 3, 4);
            let width = 800.0 - p * 468.0;
            let (left, right) = grid.horizontal_bounds(3, width);
            assert!((left - 406.0 * (1.0 - p)).abs() < 0.5);
            assert!((right - width).abs() < 0.5);
            assert!((grid.top(3) - (100.0 - 100.0 * p)).abs() < 0.001);
            assert_eq!(grid.columns.opacity(3), 1.0);
            assert!((grid.height() - (188.0 - 100.0 * p)).abs() < 0.001);
            assert!((layout(p, 3, 3).height() - (188.0 - 188.0 * p)).abs() < 0.001);
        }
        assert_eq!(layout(0.0, 2, 3).columns.opacity(1), 1.0);
        assert_eq!(layout(0.1, 2, 3).columns.opacity(1), 0.5);
        assert_eq!(layout(0.2, 2, 3).columns.opacity(1), 0.0);
        // Moving items within a single row must work even at equal column counts.
        let columns = CardColumns::between(4, 4, 1260.0, 1000.0, 0.5).with_collapsing_prefix(2);
        assert_eq!(columns.interpolate(2, 0.5, |_, i| i as f32), 1.0);
    }

    #[test]
    fn visible_cards_never_cross_during_drawer_and_list_reflow() {
        for (from, to, width) in [
            (4, 3, 1276.0),
            (4, 2, 1110.0),
            (3, 2, 1020.0),
            (3, 1, 920.0),
            (2, 1, 760.0),
            (1, 1, 670.0),
        ] {
            for (scale, device_scale) in [(1.0, 1.0), (1.0, 2.0), (16.0 / 14.0, 2.0)] {
                for step in 0..=100 {
                    let progress = step as f32 / 100.0;
                    let columns = CardColumns::between(from, to, width, width - 468.0, progress);
                    let span = (width - 468.0 * progress) * scale;
                    for mode in [0.0, 0.05, 0.25, 0.4, 0.45, 0.48, 0.5, 0.7, 0.9, 1.0] {
                        let layout = CardLayout::new(columns, 13, mode, 8.0, scale, device_scale);
                        let mut previous = Vec::new();
                        for i in 0..layout.count {
                            let y = layout.top(i);
                            assert!(y + layout.card_height <= layout.height() + 0.01);
                            if layout.opacity(i) == 0.0 {
                                continue;
                            }
                            let (left, right) = layout.horizontal_bounds(i, span);
                            assert!(left >= -0.5 && right <= span + 0.5 && left < right);
                            for &(j, x1, x2, top) in &previous {
                                assert!(
                                    top + layout.card_height <= y || x2 <= left || right <= x1,
                                    "cards {j} and {i} overlap at {from} -> {to}, drawer {progress}, list {mode}"
                                );
                            }
                            previous.push((i, left, right, y));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn fading_recent_shortcuts_stay_clear_of_the_local_terminal() {
        for p in [0.0, 0.05, 0.1, 0.15, 0.2] {
            let columns = CardColumns::between(4, 2, 1068.0, 600.0, p).with_collapsing_prefix(2);
            let layout = CardLayout::new(columns, 3, 0.0, 12.0, 1.0, 2.0);
            let width = 1068.0 - p * 468.0;
            for i in 0..2 {
                let (_, right) = layout.horizontal_bounds(i, width);
                let (next, _) = layout.horizontal_bounds(i + 1, width);
                assert!((next - right - 12.0).abs() < 0.001);
            }
        }
    }
}

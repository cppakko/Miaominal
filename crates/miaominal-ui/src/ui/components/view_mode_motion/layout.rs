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
    grid_max_width: f32,
    grid_height: f32,
    grid_row_gap: f32,
    list_height: f32,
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
            grid_max_width: f32::INFINITY,
            grid_height: ShellMetrics::CARD_HEIGHT,
            grid_row_gap: ShellMetrics::CARD_GAP,
            list_height: ShellMetrics::CARD_HEIGHT,
        }
    }

    /// Limit each grid card without constraining full-width list rows.
    pub(in crate::ui) fn with_grid_max_width(mut self, width: f32) -> Self {
        self.grid_max_width = width;
        self
    }

    /// The scroll extent, culling and hitboxes must use the same animated row height.
    pub(in crate::ui) fn with_row_metrics(mut self, grid: f32, row_gap: f32, list: f32) -> Self {
        self.grid_height = grid;
        self.grid_row_gap = row_gap;
        self.list_height = list;
        self
    }

    fn interpolate(self, index: usize, t: f32, value: impl Fn(usize, usize) -> f32) -> f32 {
        if t >= 1.0 {
            return value(self.to, index);
        }
        let start = value(self.from, index);
        if t <= 0.0 || self.from == self.to {
            return start;
        }
        start + (value(self.to, index) - start) * t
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
    grid_max_width: f32,
    grid_gap: f32,
    grid_pitch: f32,
    list_pitch: f32,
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
        let mut list = Reflow::staged(progress);
        if count <= 1 {
            list = Reflow {
                rows: progress,
                tracks: progress,
            };
        } else if list_gap < 8.0 {
            // Compact rows have only a pixel of clearance. Finish splitting
            // the rows before widening the cards into adjacent columns.
            let remaining = (1.0 - progress / Reflow::SLIDE_START).max(0.0);
            list.rows = 1.0 - remaining * remaining;
        }
        let grid_height = snap(columns.grid_height);
        let list_height = snap(columns.list_height);
        let grid_gap = snap(ShellMetrics::CARD_GAP);
        Self {
            columns,
            count,
            grid: Self::grid_motion(columns, count),
            list,
            device_scale,
            card_height: grid_height + (list_height - grid_height) * list.rows,
            grid_max_width: snap(columns.grid_max_width),
            grid_gap,
            grid_pitch: grid_height + snap(columns.grid_row_gap),
            list_pitch: list_height + snap(list_gap),
        }
    }

    pub(super) fn overscan(&self) -> f32 {
        self.grid_pitch.max(self.list_pitch)
    }

    fn grid_motion(columns: CardColumns, count: usize) -> Reflow {
        // A short final group has no row change to wait for. Keep its
        // width monotonic even when the full library needs to wrap.
        if columns.from > columns.to
            && count > columns.to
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
        if c.from <= c.to || c.progress <= 0.0 || c.progress >= 1.0 {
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
            return 1.0;
        }
        let leaving = (1.0 - self.columns.progress / Reflow::SLIDE_START).max(0.0);
        let entering = ((self.grid.tracks - 0.4) / 0.6).clamp(0.0, 1.0);
        1.0 - (1.0 - leaving - entering) * wrap
    }

    pub(super) fn height(&self) -> f32 {
        if self.count == 0 {
            0.0
        } else {
            self.top(self.count - 1) + self.card_height
        }
    }

    pub(super) fn top(&self, index: usize) -> f32 {
        let row = self
            .columns
            .interpolate(index, self.grid.rows, |n, i| (i / n) as f32);
        let grid = row * self.grid_pitch;
        let list = index as f32 * self.list_pitch;
        grid + (list - grid) * self.list.rows
    }

    pub(super) fn horizontal_bounds(&self, index: usize, width: f32) -> (f32, f32) {
        // Snap shared grid edges before subtracting a gap, just like GPUI.
        let edge = |n: usize, col: usize| {
            let span = width + self.grid_gap;
            let grid = span.min(n as f32 * (self.grid_max_width + self.grid_gap));
            let x = (span - grid) * 0.5 + col as f32 * grid / n as f32;
            (x * self.device_scale - 0.5).ceil() / self.device_scale
        };
        let wrap = self.wrap_fraction(index);
        let fold = wrap * ((self.columns.progress - Reflow::SLIDE_START) / 0.15).clamp(0.0, 1.0);
        let boundary = |offset| {
            self.columns.interpolate(index, self.grid.tracks, |n, i| {
                if fold != 0.0 && n == self.columns.from {
                    edge(n, i % n + offset) * (1.0 - fold)
                } else {
                    edge(n, i % n + offset)
                }
            })
        };
        let left = boundary(0);
        let right = boundary(1) - self.grid_gap;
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
    fn capped_grid_centers_single_cards_and_leaves_list_rows_full_width() {
        let columns = CardColumns::from(1).with_grid_max_width(ShellMetrics::HOST_CARD_MAX_WIDTH);
        let grid = CardLayout::new(columns, 1, 0.0, 1.0, 1.0, 1.0);
        assert_eq!(grid.horizontal_bounds(0, 380.0), (0.0, 380.0));
        assert_eq!(grid.horizontal_bounds(0, 500.0), (50.0, 450.0));
        let list = CardLayout::new(columns, 1, 1.0, 1.0, 1.0, 1.0);
        assert_eq!(list.horizontal_bounds(0, 500.0), (0.0, 500.0));
    }

    #[test]
    fn host_grid_preserves_card_heights_and_fits_above_the_dock() {
        for (height, expected, count) in [
            (480.0, 70.0, 6),
            (512.0, 80.0, 6),
            (600.0, 80.0, 8),
            (640.0, 88.0, 8),
        ] {
            let (card_height, gap) = ShellMetrics::host_grid_metrics(height);
            let columns = CardColumns::from(2).with_row_metrics(
                card_height,
                gap,
                ShellMetrics::HOST_ROW_HEIGHT,
            );
            let layout = CardLayout::new(columns, count, 0.0, 1.0, 1.0, 1.0);
            assert_eq!(layout.card_height, expected);
            assert_eq!(layout.top(count - 1) + expected, layout.height());
            // The search, filters, dock and window chrome occupy 258px.
            assert!(layout.height() <= height - 258.0);
        }
    }

    #[test]
    fn compact_rows_have_matching_hitboxes_and_scroll_extents() {
        let columns = CardColumns::from(3).with_row_metrics(
            ShellMetrics::HOST_CARD_HEIGHT,
            ShellMetrics::HOST_CARD_ROW_GAP,
            ShellMetrics::HOST_ROW_HEIGHT,
        );
        for p in [0.0, 0.25, 0.5, 0.75, 1.0, 0.75, 0.25, 0.0] {
            let layout = CardLayout::new(columns, 6, p, 1.0, 1.0, 1.0);
            assert!((layout.height() - layout.top(5) - layout.card_height).abs() < 0.01);
            if p == 1.0 {
                assert_eq!(layout.top(1), 37.0);
                assert_eq!(layout.height(), 221.0);
            }
        }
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
                    let hosts = |height| {
                        let (card_height, gap) = ShellMetrics::host_grid_metrics(height);
                        columns
                            .with_grid_max_width(ShellMetrics::HOST_CARD_MAX_WIDTH)
                            .with_row_metrics(card_height, gap, ShellMetrics::HOST_ROW_HEIGHT)
                    };
                    for mode in [0.0, 0.05, 0.25, 0.4, 0.43, 0.45, 0.48, 0.5, 0.7, 0.9, 1.0] {
                        for (columns, gap) in [
                            (columns, 8.0),
                            (hosts(480.0), 1.0),
                            (hosts(512.0), 1.0),
                            (hosts(640.0), 1.0),
                        ] {
                            let layout =
                                CardLayout::new(columns, 13, mode, gap, scale, device_scale);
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
    }
}

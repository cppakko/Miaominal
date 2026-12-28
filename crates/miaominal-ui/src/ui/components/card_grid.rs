use super::{
    CardColumns, empty_state::EmptyStateSize, lazy_card_collection, shell_tokens::ShellMetrics,
};
use crate::ui::contracts::navigation::ProfileViewMode;
use gpui_kit::{AnyElement, App, IntoElement, SharedString};

/// Widths in the shell's 14px reference scale. The shell supplies both ends
/// of the drawer transition, even while its visible width is changing.
#[derive(Clone, Copy)]
pub(in crate::ui) struct CatalogLayout {
    wide: f32,
    narrow: f32,
    pub(in crate::ui) width: f32,
    pub(in crate::ui) viewport_height: f32,
    pub(in crate::ui) visibility: f32,
    /// Reserve this at the end of scrollable content so rows can pass behind the dock.
    pub(in crate::ui) nav_clearance: f32,
    pub(in crate::ui) empty_state_size: EmptyStateSize,
}

impl CatalogLayout {
    pub(in crate::ui) fn new(full_width: f32, drawer_width: f32, visibility: f32) -> Self {
        let bounded = |width: f32| width.clamp(1.0, ShellMetrics::CONTENT_MAX_WIDTH);
        Self {
            wide: bounded(full_width),
            narrow: bounded(full_width - drawer_width),
            width: bounded(full_width - drawer_width * visibility),
            viewport_height: f32::INFINITY,
            visibility,
            nav_clearance: 0.0,
            empty_state_size: EmptyStateSize::Page,
        }
    }

    pub(in crate::ui) fn with_bottom_navigation(mut self) -> Self {
        self.nav_clearance = ShellMetrics::NAV_BAR_HEIGHT * (1.0 - self.visibility);
        self
    }

    /// Logical viewport height after subtracting page-specific controls.
    pub(in crate::ui) fn with_viewport_height(mut self, height: f32) -> Self {
        self.viewport_height = height;
        self.empty_state_size = if height < 360.0 {
            EmptyStateSize::Inline
        } else if height < 460.0 {
            EmptyStateSize::Compact
        } else if height < 560.0 {
            EmptyStateSize::Panel
        } else {
            EmptyStateSize::Page
        };
        self
    }

    pub(in crate::ui) fn columns_for(self, count: impl Fn(f32) -> u16) -> CardColumns {
        CardColumns::between(
            count(self.wide),
            count(self.narrow),
            self.wide,
            self.narrow,
            self.visibility,
        )
    }

    pub(in crate::ui) fn columns(self) -> CardColumns {
        let (height, gap) = ShellMetrics::host_grid_metrics(self.viewport_height);
        self.columns_for(Self::column_count)
            .with_grid_max_width(ShellMetrics::HOST_CARD_MAX_WIDTH)
            .with_row_metrics(height, gap, ShellMetrics::HOST_ROW_HEIGHT)
    }

    pub(in crate::ui) fn column_count(width: f32) -> u16 {
        let gap = ShellMetrics::CARD_GAP;
        if width < 2.0 * ShellMetrics::CARD_MIN_WIDTH + gap {
            return 1;
        }
        ((width + gap) / (ShellMetrics::HOST_CARD_MAX_WIDTH + gap)).ceil() as u16
    }

    pub(in crate::ui) fn cards<T: 'static>(
        self,
        id: &'static str,
        mode: ProfileViewMode,
        items: Vec<(SharedString, T)>,
        render: impl Fn(T, super::catalog_card::CardSize, &App) -> AnyElement + 'static,
    ) -> impl IntoElement {
        lazy_card_collection(
            id,
            mode,
            if self.width < 440. {
                let (height, gap) = ShellMetrics::host_grid_metrics(self.viewport_height);
                self.columns().with_row_metrics(height, gap, 60.)
            } else {
                self.columns()
            },
            3.0,
            items,
            move |item, width, height, cx| {
                render(item, super::catalog_card::CardSize { width, height }, cx)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_respects_the_minimum_card_width() {
        assert_eq!(CatalogLayout::column_count(1066.0), 3);
        assert_eq!(CatalogLayout::column_count(720.0), 2);
        assert_eq!(CatalogLayout::column_count(250.0), 1);
    }

    #[test]
    fn drawer_width_is_subtracted_before_the_catalog_width_cap() {
        let layout = CatalogLayout::new(1410.0, 468.0, 0.25);
        assert_eq!(layout.wide, 1280.0);
        assert_eq!(layout.width, 1280.0);
        assert_eq!(layout.narrow, 942.0);
        assert_eq!(CatalogLayout::column_count(layout.narrow), 3);
        let tiny = CatalogLayout::new(334.0, 468.0, 1.0);
        assert_eq!(tiny.width, 1.0);
        assert_eq!(CatalogLayout::column_count(tiny.narrow), 1);
    }
}

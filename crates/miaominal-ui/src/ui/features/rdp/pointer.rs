//! RDP pointer adapter backed by the shared desktop pointer renderer.
use super::*;
use crate::ui::components::desktop::{CustomPointer, RemotePointer as SharedPointer};
use miaominal_services::embedded_rdp::PointerUpdate;

#[derive(Default)]
pub(super) struct RemotePointer(SharedPointer);

impl RemotePointer {
    pub(super) fn cursor_style(&self, captured: bool) -> CursorStyle {
        self.0.cursor_style(captured)
    }

    pub(super) fn custom_overlay(&self) -> Option<(CustomPointer, (u16, u16))> {
        self.0.custom_overlay()
    }

    pub(super) fn set_local_position(&mut self, pos: (u16, u16)) -> bool {
        self.0.set_local_position(pos)
    }

    pub(super) fn set_hovered(&mut self, hovered: bool) -> bool {
        self.0.set_hovered(hovered)
    }

    pub(super) fn sync_host_cursor(&mut self, captured: bool, window: &Window) {
        self.0.sync_host_cursor(captured, window);
    }

    pub(super) fn release(&mut self) {
        self.0.release();
    }

    pub(super) fn apply(&mut self, update: PointerUpdate, window: &mut Window) -> bool {
        match update {
            PointerUpdate::Default => self.0.set_default(window),
            PointerUpdate::Hidden => self.0.set_hidden(window),
            PointerUpdate::Position { x, y } => self.0.set_local_position((x, y)),
            PointerUpdate::Bitmap(bitmap) => {
                let (width, height) = bitmap.size();
                let (hotspot_x, hotspot_y) = bitmap.hotspot();
                self.0.set_bitmap(
                    width,
                    height,
                    hotspot_x,
                    hotspot_y,
                    bitmap.into_bgra(),
                    window,
                )
            }
        }
    }

    pub(super) fn clear_window(&mut self, window: &mut Window) {
        self.0.clear_window(window);
    }

    pub(super) fn drop_app(&mut self, cx: &mut App) {
        self.0.drop_app(cx);
    }
}

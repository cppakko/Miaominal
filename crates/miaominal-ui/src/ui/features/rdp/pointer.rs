//! Native remote pointer synchronization and GPU cursor overlay management.
use super::*;
use miaominal_services::embedded_rdp::{PointerBitmap, PointerUpdate};

#[derive(Clone)]
pub(super) struct CustomPointer {
    pub(super) image: Arc<RenderImage>,
    pub(super) width: u16,
    pub(super) height: u16,
    pub(super) hotspot_x: u16,
    pub(super) hotspot_y: u16,
}

#[derive(Clone, Default)]
pub(super) enum PointerAppearance {
    #[default]
    Default,
    Hidden,
    Native(CursorStyle),
    Custom(CustomPointer),
}

#[derive(Default)]
pub(super) struct RemotePointer {
    appearance: PointerAppearance,
    position: Option<(u16, u16)>,
}

impl RemotePointer {
    pub(super) fn cursor_style(&self, captured: bool) -> CursorStyle {
        if !captured {
            return CursorStyle::Arrow;
        }
        match &self.appearance {
            PointerAppearance::Default => CursorStyle::Arrow,
            PointerAppearance::Native(style) => *style,
            PointerAppearance::Hidden | PointerAppearance::Custom(_) => CursorStyle::Arrow,
        }
    }

    pub(super) fn custom_overlay(&self) -> Option<(CustomPointer, (u16, u16))> {
        let PointerAppearance::Custom(pointer) = &self.appearance else {
            return None;
        };
        Some((pointer.clone(), self.position?))
    }

    pub(super) fn set_local_position(&mut self, pos: (u16, u16)) -> bool {
        let changed = self.position != Some(pos);
        self.position = Some(pos);
        changed && matches!(self.appearance, PointerAppearance::Custom(_))
    }

    pub(super) fn apply(&mut self, update: PointerUpdate, window: &mut Window) -> bool {
        match update {
            PointerUpdate::Default => {
                self.drop_window(window);
                let changed = !matches!(self.appearance, PointerAppearance::Default);
                self.appearance = PointerAppearance::Default;
                changed
            }
            PointerUpdate::Hidden => {
                self.drop_window(window);
                let changed = !matches!(self.appearance, PointerAppearance::Hidden);
                self.appearance = PointerAppearance::Hidden;
                changed
            }
            PointerUpdate::Position { x, y } => {
                let changed = self.position != Some((x, y));
                self.position = Some((x, y));
                changed && matches!(self.appearance, PointerAppearance::Custom(_))
            }
            PointerUpdate::Bitmap(bitmap) => {
                self.drop_window(window);
                self.appearance = Self::from_bitmap(bitmap);
                true
            }
        }
    }

    fn from_bitmap(bitmap: PointerBitmap) -> PointerAppearance {
        let (width, height) = bitmap.size();
        let (hotspot_x, hotspot_y) = bitmap.hotspot();
        if let Some(native) = classify_native_cursor(width, height, hotspot_x, hotspot_y, bitmap.bgra())
        {
            return PointerAppearance::Native(native);
        }
        let Some(rgba) = image::RgbaImage::from_raw(width.into(), height.into(), bitmap.into_bgra())
        else {
            return PointerAppearance::Default;
        };
        PointerAppearance::Custom(CustomPointer {
            image: Arc::new(RenderImage::new([image::Frame::new(rgba)])),
            width,
            height,
            hotspot_x,
            hotspot_y,
        })
    }

    pub(super) fn clear_window(&mut self, window: &mut Window) {
        self.drop_window(window);
        self.appearance = PointerAppearance::Default;
        self.position = None;
    }

    pub(super) fn drop_window(&mut self, window: &mut Window) {
        if let PointerAppearance::Custom(pointer) =
            std::mem::replace(&mut self.appearance, PointerAppearance::Default)
        {
            let _ = window.drop_image(pointer.image);
        }
    }

    pub(super) fn drop_app(&mut self, cx: &mut App) {
        if let PointerAppearance::Custom(pointer) =
            std::mem::replace(&mut self.appearance, PointerAppearance::Default)
        {
            cx.drop_image(pointer.image, None);
        }
    }
}

/// Conservatively matches standard monochrome Windows system cursors to native
/// GPUI `CursorStyle` variants so standard desktop interaction uses the OS hardware
/// cursor with zero double-cursor overlap. Unrecognized or colorful custom cursors
/// return `None` and are rendered faithfully as a GPU overlay.
fn classify_native_cursor(
    width: u16,
    height: u16,
    hotspot_x: u16,
    hotspot_y: u16,
    bgra: &[u8],
) -> Option<CursorStyle> {
    if width == 0 || height == 0 || bgra.len() != usize::from(width) * usize::from(height) * 4 {
        return None;
    }
    let mut min_x = width;
    let mut max_x = 0u16;
    let mut min_y = height;
    let mut max_y = 0u16;
    let mut visible = 0usize;
    let mut colorful = 0usize;
    let stride = usize::from(width);
    for y in 0..height {
        let row = usize::from(y) * stride;
        for x in 0..width {
            let offset = (row + usize::from(x)) * 4;
            let [b, g, r, a] = [
                bgra[offset],
                bgra[offset + 1],
                bgra[offset + 2],
                bgra[offset + 3],
            ];
            if a < 128 {
                continue;
            }
            visible += 1;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
            let spread = r.max(g).max(b) - r.min(g).min(b);
            if spread > 36 {
                colorful += 1;
            }
        }
    }
    if visible == 0 {
        return None;
    }
    // Colorful cursors (e.g. busy rings, colored app icons) always render as exact bitmaps.
    if colorful * 10 > visible {
        return None;
    }
    let bw = max_x - min_x + 1;
    let bh = max_y - min_y + 1;

    // Standard top-left arrow pointer: hotspot near top-left tip of the bounding box.
    if hotspot_x <= min_x.saturating_add(2)
        && hotspot_y <= min_y.saturating_add(2)
        && bw >= 8
        && bh >= 12
        && bw <= 24
        && bh <= 32
        && bh > bw
    {
        return Some(CursorStyle::Arrow);
    }

    // Centered hotspot checks for I-Beam and horizontal resize arrows.
    let center_x = (min_x + max_x) / 2;
    let center_y = (min_y + max_y) / 2;
    let centered = hotspot_x.abs_diff(center_x) <= 2 && hotspot_y.abs_diff(center_y) <= 2;
    if !centered {
        return None;
    }

    // Standard I-Beam: tall narrow monochrome bar with centered hotspot and thin middle waist.
    if bw <= 11 && bh >= 14 && bh >= bw.saturating_mul(2) {
        let mid_row = usize::from(center_y) * stride;
        let mid_width = (min_x..=max_x)
            .filter(|&x| bgra[(mid_row + usize::from(x)) * 4 + 3] >= 128)
            .count();
        if mid_width <= 4 {
            return Some(CursorStyle::IBeam);
        }
    }

    // Standard horizontal double-headed resize cursor: wide and short with centered hotspot.
    if bw >= 15 && bh <= 13 && bw >= bh.saturating_mul(2) {
        return Some(CursorStyle::ResizeLeftRight);
    }

    None
}

#[cfg(test)]
mod tests {
    use super::{CursorStyle, classify_native_cursor};

    fn blank(w: u16, h: u16) -> Vec<u8> {
        vec![0; usize::from(w) * usize::from(h) * 4]
    }

    fn set_px(buf: &mut [u8], w: u16, x: u16, y: u16, b: u8, g: u8, r: u8, a: u8) {
        let i = (usize::from(y) * usize::from(w) + usize::from(x)) * 4;
        buf[i..i + 4].copy_from_slice(&[b, g, r, a]);
    }

    #[test]
    fn classifies_standard_ibeam_and_horizontal_resize_while_preserving_custom_cursors() {
        // I-Beam: 7x19 centered bar with thin 1px stem.
        let mut ibeam = blank(32, 32);
        for x in 13..=19 {
            set_px(&mut ibeam, 32, x, 6, 0, 0, 0, 255);
            set_px(&mut ibeam, 32, x, 24, 0, 0, 0, 255);
        }
        for y in 6..=24 {
            set_px(&mut ibeam, 32, 16, y, 0, 0, 0, 255);
        }
        assert_eq!(
            classify_native_cursor(32, 32, 16, 15, &ibeam),
            Some(CursorStyle::IBeam)
        );

        // Horizontal resize: 21x9 centered bar.
        let mut hresize = blank(32, 32);
        for x in 6..=26 {
            set_px(&mut hresize, 32, x, 16, 255, 255, 255, 255);
        }
        for y in 12..=20 {
            set_px(&mut hresize, 32, 10, y, 0, 0, 0, 255);
            set_px(&mut hresize, 32, 22, y, 0, 0, 0, 255);
        }
        assert_eq!(
            classify_native_cursor(32, 32, 16, 16, &hresize),
            Some(CursorStyle::ResizeLeftRight)
        );

        // Colorful custom cursor must fall back to GPU bitmap overlay.
        let mut custom = blank(32, 32);
        for y in 0..16 {
            for x in 0..10 {
                set_px(&mut custom, 32, x, y, 255, 40, 20, 255);
            }
        }
        assert_eq!(classify_native_cursor(32, 32, 0, 0, &custom), None);
    }
}

//! Shared remote pointer state, native cursor classification and GPU overlay.
use super::DesktopImage;
use gpui_kit::{App, CursorStyle, Window};

#[derive(Clone)]
pub(in crate::ui) struct CustomPointer {
    pub(in crate::ui) image: DesktopImage,
    pub(in crate::ui) width: u16,
    pub(in crate::ui) height: u16,
    pub(in crate::ui) hotspot_x: u16,
    pub(in crate::ui) hotspot_y: u16,
}

#[derive(Clone, Default)]
pub(in crate::ui) enum PointerAppearance {
    #[default]
    Default,
    Hidden,
    Native(CursorStyle),
    Custom(CustomPointer),
}

#[derive(Default)]
pub(in crate::ui) struct RemotePointer {
    appearance: PointerAppearance,
    position: Option<(u16, u16)>,
}

impl RemotePointer {
    pub(in crate::ui) fn cursor_style(&self, captured: bool) -> CursorStyle {
        if !captured {
            return CursorStyle::Arrow;
        }
        match &self.appearance {
            PointerAppearance::Default => CursorStyle::Arrow,
            PointerAppearance::Native(style) => *style,
            PointerAppearance::Hidden | PointerAppearance::Custom(_) => CursorStyle::Arrow,
        }
    }

    pub(in crate::ui) fn custom_overlay(&self) -> Option<(CustomPointer, (u16, u16))> {
        let PointerAppearance::Custom(pointer) = &self.appearance else {
            return None;
        };
        Some((pointer.clone(), self.position?))
    }

    pub(in crate::ui) fn set_local_position(&mut self, pos: (u16, u16)) -> bool {
        let changed = self.position != Some(pos);
        self.position = Some(pos);
        changed && matches!(self.appearance, PointerAppearance::Custom(_))
    }

    #[cfg(feature = "embedded-rdp")]
    pub(in crate::ui) fn set_default(&mut self, window: &mut Window) -> bool {
        self.drop_window(window);
        let changed = !matches!(self.appearance, PointerAppearance::Default);
        self.appearance = PointerAppearance::Default;
        changed
    }

    #[cfg(feature = "embedded-rdp")]
    pub(in crate::ui) fn set_hidden(&mut self, window: &mut Window) -> bool {
        self.drop_window(window);
        let changed = !matches!(self.appearance, PointerAppearance::Hidden);
        self.appearance = PointerAppearance::Hidden;
        changed
    }

    pub(in crate::ui) fn set_bitmap(
        &mut self,
        width: u16,
        height: u16,
        hotspot_x: u16,
        hotspot_y: u16,
        bgra: Vec<u8>,
        window: &mut Window,
    ) -> bool {
        self.drop_window(window);
        if width == 0 || height == 0 {
            let changed = !matches!(self.appearance, PointerAppearance::Hidden);
            self.appearance = PointerAppearance::Hidden;
            return changed;
        }
        if let Some(native) = classify_native_cursor(width, height, hotspot_x, hotspot_y, &bgra) {
            self.appearance = PointerAppearance::Native(native);
            return true;
        }
        let Some(image) = DesktopImage::new(width, height, bgra) else {
            self.appearance = PointerAppearance::Default;
            return true;
        };
        self.appearance = PointerAppearance::Custom(CustomPointer {
            image,
            width,
            height,
            hotspot_x,
            hotspot_y,
        });
        true
    }

    pub(in crate::ui) fn clear_window(&mut self, window: &mut Window) {
        self.drop_window(window);
        self.appearance = PointerAppearance::Default;
        self.position = None;
    }

    pub(in crate::ui) fn drop_window(&mut self, window: &mut Window) {
        if let PointerAppearance::Custom(pointer) =
            std::mem::replace(&mut self.appearance, PointerAppearance::Default)
        {
            pointer.image.drop_window(window);
        }
    }

    pub(in crate::ui) fn drop_app(&mut self, cx: &mut App) {
        if let PointerAppearance::Custom(pointer) =
            std::mem::replace(&mut self.appearance, PointerAppearance::Default)
        {
            pointer.image.drop_app(cx);
        }
    }
}

/// Conservatively matches standard monochrome system cursors to native GPUI
/// `CursorStyle` variants so standard desktop interaction uses the OS hardware
/// cursor with zero double-cursor overlap. Unrecognized or colorful custom
/// cursors return `None` and are rendered faithfully as a GPU overlay.
pub(in crate::ui) fn classify_native_cursor(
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

    // Centered hotspot checks for I-Beam and horizontal/vertical resize arrows.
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

        let mut custom = blank(32, 32);
        for y in 0..16 {
            for x in 0..10 {
                set_px(&mut custom, 32, x, y, 255, 40, 20, 255);
            }
        }
        assert_eq!(classify_native_cursor(32, 32, 0, 0, &custom), None);
    }
}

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

/// Balances platform-level cursor hiding so the host arrow never overlaps a
/// custom GPU pointer overlay or a remote hidden cursor, and always restores
/// visibility on hover exit, release, deactivation, or drop.
#[derive(Default)]
struct HostCursorSuppression {
    hidden: bool,
}

impl HostCursorSuppression {
    fn set_hidden(&mut self, hide: bool) {
        if self.hidden == hide {
            return;
        }
        self.hidden = hide;
        apply_host_cursor_hidden(hide);
    }
}

impl Drop for HostCursorSuppression {
    fn drop(&mut self) {
        self.set_hidden(false);
    }
}

fn apply_host_cursor_hidden(hide: bool) {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        if objc2::MainThreadMarker::new().is_some() {
            if hide {
                objc2_app_kit::NSCursor::hide();
            } else {
                objc2_app_kit::NSCursor::unhide();
            }
        }
    }
    #[cfg(all(windows, not(test)))]
    {
        // SAFETY: `ShowCursor` adjusts the calling thread's cursor display counter.
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::ShowCursor(!hide);
        }
    }
    #[cfg(not(all(any(target_os = "macos", windows), not(test))))]
    let _ = hide;
}

#[derive(Default)]
pub(in crate::ui) struct RemotePointer {
    appearance: PointerAppearance,
    position: Option<(u16, u16)>,
    hovered: bool,
    host_cursor: HostCursorSuppression,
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
        if !self.hovered {
            return None;
        }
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

    pub(in crate::ui) fn set_hovered(&mut self, hovered: bool) -> bool {
        let changed = self.hovered != hovered;
        self.hovered = hovered;
        if !hovered {
            self.host_cursor.set_hidden(false);
        }
        changed && matches!(self.appearance, PointerAppearance::Custom(_))
    }

    fn needs_host_cursor_hidden(&self) -> bool {
        match self.appearance {
            PointerAppearance::Hidden => true,
            PointerAppearance::Custom(_) => self.position.is_some(),
            PointerAppearance::Default | PointerAppearance::Native(_) => false,
        }
    }

    pub(in crate::ui) fn sync_host_cursor(&mut self, captured: bool, window: &Window) {
        let hide = captured
            && self.hovered
            && window.is_window_active()
            && self.needs_host_cursor_hidden();
        self.host_cursor.set_hidden(hide);
    }

    pub(in crate::ui) fn release(&mut self) {
        self.hovered = false;
        self.host_cursor.set_hidden(false);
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
        self.hovered = false;
        self.host_cursor.set_hidden(false);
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
        self.hovered = false;
        self.host_cursor.set_hidden(false);
        if let PointerAppearance::Custom(pointer) =
            std::mem::replace(&mut self.appearance, PointerAppearance::Default)
        {
            pointer.image.drop_app(cx);
        }
    }
}

struct AlphaMask<'a> {
    bgra: &'a [u8],
    stride: usize,
    min_x: u16,
    max_x: u16,
    min_y: u16,
    max_y: u16,
}

impl AlphaMask<'_> {
    fn is_opaque(&self, x: u16, y: u16) -> bool {
        let offset = (usize::from(y) * self.stride + usize::from(x)) * 4;
        self.bgra[offset + 3] >= 128
    }

    fn row_span(&self, y: u16) -> u16 {
        let mut first = None;
        let mut last = 0u16;
        for x in self.min_x..=self.max_x {
            if self.is_opaque(x, y) {
                first.get_or_insert(x);
                last = x;
            }
        }
        first.map_or(0, |start| last - start + 1)
    }

    fn col_span(&self, x: u16) -> u16 {
        let mut first = None;
        let mut last = 0u16;
        for y in self.min_y..=self.max_y {
            if self.is_opaque(x, y) {
                first.get_or_insert(y);
                last = y;
            }
        }
        first.map_or(0, |start| last - start + 1)
    }

    fn count_rect(&self, x0: u16, x1: u16, y0: u16, y1: u16) -> usize {
        if x0 > x1 || y0 > y1 {
            return 0;
        }
        let mut count = 0;
        for y in y0..=y1 {
            for x in x0..=x1 {
                if self.is_opaque(x, y) {
                    count += 1;
                }
            }
        }
        count
    }
}

/// Conservatively matches standard monochrome system cursors across DPI scales
/// to native GPUI `CursorStyle` variants so standard desktop interaction uses
/// the OS hardware cursor. Unrecognized or colorful custom cursors return
/// `None` and are rendered as a GPU overlay while suppressing the host arrow.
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
    if visible == 0 || colorful * 10 > visible {
        return None;
    }
    let bw = max_x - min_x + 1;
    let bh = max_y - min_y + 1;
    if bw < 5 || bh < 5 {
        return None;
    }
    let mask = AlphaMask {
        bgra,
        stride,
        min_x,
        max_x,
        min_y,
        max_y,
    };

    // 1. Standard top-left arrow pointer: tip hotspot at top-left, narrow tip,
    // wider lower body, and empty top-right quadrant (scale-invariant across DPIs).
    let arrow_hx_tol = (bw / 6).max(2);
    let arrow_hy_tol = (bh / 8).max(2);
    if hotspot_x >= min_x
        && hotspot_x <= min_x.saturating_add(arrow_hx_tol)
        && hotspot_y >= min_y
        && hotspot_y <= min_y.saturating_add(arrow_hy_tol)
        && bw >= 8
        && bh >= 12
        && bh > bw
        && u32::from(bh) * 10 <= u32::from(bw) * 23
    {
        let tip_span = mask.row_span(min_y);
        let body_y = min_y + (bh * 55 / 100);
        let body_span = mask.row_span(body_y);
        let tr_x0 = min_x + (bw * 2 / 3);
        let tr_y1 = min_y + (bh / 3);
        let tr_pixels = mask.count_rect(tr_x0, max_x, min_y, tr_y1);
        if tip_span <= (bw / 3).saturating_add(2)
            && body_span >= (bw * 55 / 100).max(4)
            && tr_pixels * 20 <= visible
        {
            return Some(CursorStyle::Arrow);
        }
    }

    // 2. Pointing hand (`IDC_HAND`): index-finger hotspot near the top edge,
    // inset horizontally from the thumb on the left, narrow upper finger slice,
    // empty upper-left/upper-right corners, and wide lower palm.
    let hand_hy_tol = (bh / 6).max(2);
    if hotspot_y >= min_y
        && hotspot_y <= min_y.saturating_add(hand_hy_tol)
        && hotspot_x >= min_x.saturating_add((bw / 5).max(3))
        && hotspot_x <= min_x + (bw * 65 / 100)
        && bw >= 10
        && bh >= 12
        && bh >= bw
        && u32::from(bh) * 10 <= u32::from(bw) * 18
    {
        let finger_y = min_y + (bh / 5);
        let palm_y = min_y + (bh * 60 / 100);
        let finger_span = mask.row_span(finger_y);
        let palm_span = mask.row_span(palm_y);
        let tl_x1 = (min_x + (bw / 6)).min(hotspot_x.saturating_sub(3));
        let tr_x0 = max_x.saturating_sub((bw / 5).max(2) - 1);
        let tl_empty = tl_x1 >= min_x
            && mask.count_rect(min_x, tl_x1, min_y, min_y + (bh / 4)) == 0;
        let tr_empty = mask.count_rect(tr_x0, max_x, min_y, min_y + (bh / 4)) == 0;
        if tl_empty
            && tr_empty
            && finger_span > 0
            && finger_span <= (bw * 45 / 100).max(4)
            && palm_span >= (bw * 65 / 100).max(6)
        {
            return Some(CursorStyle::PointingHand);
        }
    }

    // Centered-hotspot checks for I-Beam, resize arrows (vertical, horizontal,
    // diagonal), and crosshair.
    let center_x = (min_x + max_x) / 2;
    let center_y = (min_y + max_y) / 2;
    let cx_tol = (bw / 5).max(2);
    let cy_tol = (bh / 5).max(2);
    let centered = hotspot_x.abs_diff(center_x) <= cx_tol && hotspot_y.abs_diff(center_y) <= cy_tol;
    if !centered {
        return None;
    }

    // 3. Tall narrow centered cursors: distinguish vertical resize (`↕`) from
    // I-Beam (`I`) by tip vs serif width at `min_y` / `max_y`.
    if bh >= 13 && u32::from(bh) * 10 >= u32::from(bw) * 16 {
        let top_span = mask.row_span(min_y);
        let bottom_span = mask.row_span(max_y);
        let mid_span = mask.row_span(center_y);
        let max_shaft = (bw * 55 / 100).max(3);
        if mid_span > 0 && mid_span <= max_shaft {
            let head_depth = (bh * 35 / 100).max(2);
            let top_head = (min_y + 1..=(min_y + head_depth).min(max_y))
                .map(|y| mask.row_span(y))
                .max()
                .unwrap_or(0);
            let bottom_head = (max_y.saturating_sub(head_depth).max(min_y)..max_y)
                .map(|y| mask.row_span(y))
                .max()
                .unwrap_or(0);

            // Vertical double-headed resize (`↕`): pointed tips at both ends,
            // wide arrowhead flares inside top/bottom third, thin center shaft.
            let tip_limit = (bw * 45 / 100).max(2);
            let flare_min = (bw * 80 / 100).max(5);
            if top_span <= tip_limit
                && bottom_span <= tip_limit
                && top_head >= flare_min
                && bottom_head >= flare_min
                && top_head > top_span
                && bottom_head > bottom_span
            {
                return Some(CursorStyle::ResizeUpDown);
            }

            // Standard I-Beam (`I`): wide serif bars right at the top and bottom
            // edges with a thin vertical stem in the middle.
            let serif_min = (bw * 55 / 100).max(3);
            if top_span >= serif_min
                && bottom_span >= serif_min
                && (mid_span < top_span || bw <= 4)
            {
                return Some(CursorStyle::IBeam);
            }
        }
    }

    // 4. Horizontal double-headed resize (`↔`): wide and short with pointed
    // left/right tips, tall arrowhead flares, and thin horizontal shaft.
    if bw >= 13 && u32::from(bw) * 10 >= u32::from(bh) * 16 {
        let left_span = mask.col_span(min_x);
        let right_span = mask.col_span(max_x);
        let mid_span = mask.col_span(center_x);
        let max_shaft = (bh * 55 / 100).max(3);
        let head_depth = (bw * 35 / 100).max(2);
        let left_head = (min_x + 1..=(min_x + head_depth).min(max_x))
            .map(|x| mask.col_span(x))
            .max()
            .unwrap_or(0);
        let right_head = (max_x.saturating_sub(head_depth).max(min_x)..max_x)
            .map(|x| mask.col_span(x))
            .max()
            .unwrap_or(0);
        let tip_limit = (bh * 45 / 100).max(2);
        let flare_min = (bh * 80 / 100).max(5);
        if mid_span > 0
            && mid_span <= max_shaft
            && left_span <= tip_limit
            && right_span <= tip_limit
            && left_head >= flare_min
            && right_head >= flare_min
            && left_head > left_span
            && right_head > right_span
        {
            return Some(CursorStyle::ResizeLeftRight);
        }
    }

    // 5. Roughly square centered cursors: diagonal resize (`↖↘`, `↗↙`) and
    // precision crosshair (`+`), while leaving 4-way move (`SizeAll`) as Custom.
    if bw >= 10
        && bh >= 10
        && u32::from(bw) * 10 <= u32::from(bh) * 14
        && u32::from(bh) * 10 <= u32::from(bw) * 14
    {
        let dx = (bw * 35 / 100).max(2);
        let dy = (bh * 35 / 100).max(2);
        let outer_tl = mask.count_rect(min_x, min_x + dx - 1, min_y, min_y + dy - 1);
        let outer_tr = mask.count_rect(max_x - dx + 1, max_x, min_y, min_y + dy - 1);
        let outer_bl = mask.count_rect(min_x, min_x + dx - 1, max_y - dy + 1, max_y);
        let outer_br = mask.count_rect(max_x - dx + 1, max_x, max_y - dy + 1, max_y);

        let tl = mask.count_rect(min_x, center_x, min_y, center_y);
        let tr = mask.count_rect(center_x, max_x, min_y, center_y);
        let bl = mask.count_rect(min_x, center_x, center_y, max_y);
        let br = mask.count_rect(center_x, max_x, center_y, max_y);

        if outer_tl > 0
            && outer_br > 0
            && outer_tr == 0
            && outer_bl == 0
            && (tl + br) * 100 >= visible * 75
        {
            return Some(CursorStyle::ResizeUpLeftDownRight);
        }
        if outer_tr > 0
            && outer_bl > 0
            && outer_tl == 0
            && outer_br == 0
            && (tr + bl) * 100 >= visible * 75
        {
            return Some(CursorStyle::ResizeUpRightDownLeft);
        }

        // Crosshair (`+`): all four outer corners empty, thin outer arms (no
        // SizeAll arrowheads), and full-width/height central bars.
        let cdx = (bw * 30 / 100).max(2);
        let cdy = (bh * 30 / 100).max(2);
        let corners_empty = mask.count_rect(min_x, min_x + cdx - 1, min_y, min_y + cdy - 1) == 0
            && mask.count_rect(max_x - cdx + 1, max_x, min_y, min_y + cdy - 1) == 0
            && mask.count_rect(min_x, min_x + cdx - 1, max_y - cdy + 1, max_y) == 0
            && mask.count_rect(max_x - cdx + 1, max_x, max_y - cdy + 1, max_y) == 0;
        if corners_empty {
            let max_arm_w = (bw * 25 / 100).max(4);
            let max_arm_h = (bh * 25 / 100).max(4);
            let thin_v_arms = (min_y..min_y + cdy)
                .chain(max_y - cdy + 1..=max_y)
                .all(|y| mask.row_span(y) <= max_arm_w);
            let thin_h_arms = (min_x..min_x + cdx)
                .chain(max_x - cdx + 1..=max_x)
                .all(|x| mask.col_span(x) <= max_arm_h);
            let full_h = (center_y.saturating_sub(2).max(min_y)..=(center_y + 2).min(max_y))
                .map(|y| mask.row_span(y))
                .max()
                .unwrap_or(0)
                >= bw * 85 / 100;
            let full_v = (center_x.saturating_sub(2).max(min_x)..=(center_x + 2).min(max_x))
                .map(|x| mask.col_span(x))
                .max()
                .unwrap_or(0)
                >= bh * 85 / 100;
            if thin_v_arms && thin_h_arms && full_h && full_v {
                return Some(CursorStyle::Crosshair);
            }
        }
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

    fn draw_arrow(scale: u16) -> (u16, u16, Vec<u8>) {
        let size = 32 * scale;
        let mut buf = blank(size, size);
        // Standard left-pointing arrow (~12x19 at 1x)
        for y in 0..19 * scale {
            let max_x = if y < 12 * scale {
                y
            } else if y < 15 * scale {
                11 * scale
            } else {
                6 * scale
            };
            for x in 0..=max_x {
                set_px(&mut buf, size, x, y, 255, 255, 255, 255);
            }
        }
        (size, size, buf)
    }

    fn draw_pointing_hand(scale: u16) -> (u16, u16, u16, u16, Vec<u8>) {
        let size = 32 * scale;
        let mut buf = blank(size, size);
        // Index finger pointing up at x = 5..8, y = 0..10
        for y in 0..10 * scale {
            for x in 5 * scale..9 * scale {
                set_px(&mut buf, size, x, y, 255, 255, 255, 255);
            }
        }
        // Thumb on left at x = 0..5, y = 9..16
        for y in 9 * scale..16 * scale {
            for x in 0..5 * scale {
                set_px(&mut buf, size, x, y, 255, 255, 255, 255);
            }
        }
        // Curled fingers + palm at x = 4..17, y = 7..22
        for y in 7 * scale..22 * scale {
            for x in 4 * scale..17 * scale {
                set_px(&mut buf, size, x, y, 255, 255, 255, 255);
            }
        }
        (size, size, 6 * scale, 0, buf)
    }

    fn draw_vertical_resize(scale: u16) -> (u16, u16, u16, u16, Vec<u8>) {
        let size = 32 * scale;
        let mut buf = blank(size, size);
        let cx = 16 * scale;
        // Top arrowhead: y = 5..10 (1x), flaring from width 1 to width 9
        for i in 0..5 * scale {
            let y = 5 * scale + i;
            for x in cx - i..=cx + i {
                set_px(&mut buf, size, x, y, 255, 255, 255, 255);
            }
        }
        // Center shaft: width 3 at 1x
        for y in 10 * scale..=22 * scale {
            for x in cx - scale..=cx + scale {
                set_px(&mut buf, size, x, y, 255, 255, 255, 255);
            }
        }
        // Bottom arrowhead: y = 23..27 (1x), tapering back to 1
        for i in 0..5 * scale {
            let y = 27 * scale - i;
            for x in cx - i..=cx + i {
                set_px(&mut buf, size, x, y, 255, 255, 255, 255);
            }
        }
        (size, size, cx, 16 * scale, buf)
    }

    #[test]
    fn classifies_arrow_pointing_hand_and_scaled_variants() {
        for scale in [1u16, 2] {
            let (w, h, arrow) = draw_arrow(scale);
            assert_eq!(
                classify_native_cursor(w, h, 0, 0, &arrow),
                Some(CursorStyle::Arrow)
            );
            let (w, h, hx, hy, hand) = draw_pointing_hand(scale);
            assert_eq!(
                classify_native_cursor(w, h, hx, hy, &hand),
                Some(CursorStyle::PointingHand)
            );
        }

        // Classic left-shifted hand where index finger outline reaches x = min_x + 3.
        let mut classic_hand = blank(32, 32);
        for y in 0..10 {
            for x in 3..8 {
                set_px(&mut classic_hand, 32, x, y, 255, 255, 255, 255);
            }
        }
        for y in 9..16 {
            for x in 0..5 {
                set_px(&mut classic_hand, 32, x, y, 255, 255, 255, 255);
            }
        }
        for y in 7..22 {
            for x in 3..17 {
                set_px(&mut classic_hand, 32, x, y, 255, 255, 255, 255);
            }
        }
        assert_eq!(
            classify_native_cursor(32, 32, 5, 0, &classic_hand),
            Some(CursorStyle::PointingHand)
        );
    }

    #[test]
    fn distinguishes_vertical_resize_from_ibeam_and_classifies_horizontal_resize() {
        // Classic I-Beam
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

        // Vertical double-headed resize at 100% and 200% DPI must NOT be misclassified as IBeam.
        for scale in [1u16, 2] {
            let (w, h, hx, hy, vresize) = draw_vertical_resize(scale);
            assert_eq!(
                classify_native_cursor(w, h, hx, hy, &vresize),
                Some(CursorStyle::ResizeUpDown)
            );
        }

        // Horizontal double-headed resize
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
    }

    #[test]
    fn classifies_diagonal_resize_and_crosshair_while_preserving_sizeall_and_custom() {
        // NW-SE diagonal resize (`↖↘`)
        let mut nwse = blank(32, 32);
        for i in 8..=24 {
            set_px(&mut nwse, 32, i, i, 255, 255, 255, 255);
            set_px(&mut nwse, 32, i + 1, i, 0, 0, 0, 255);
            set_px(&mut nwse, 32, i, i + 1, 0, 0, 0, 255);
        }
        for d in 0..=4 {
            set_px(&mut nwse, 32, 8 + d, 8, 255, 255, 255, 255);
            set_px(&mut nwse, 32, 8, 8 + d, 255, 255, 255, 255);
            set_px(&mut nwse, 32, 24 - d, 24, 255, 255, 255, 255);
            set_px(&mut nwse, 32, 24, 24 - d, 255, 255, 255, 255);
        }
        assert_eq!(
            classify_native_cursor(32, 32, 16, 16, &nwse),
            Some(CursorStyle::ResizeUpLeftDownRight)
        );

        // NE-SW diagonal resize (`↗↙`)
        let mut nesw = blank(32, 32);
        for i in 8..=24 {
            let x = 32 - i;
            set_px(&mut nesw, 32, x, i, 255, 255, 255, 255);
            set_px(&mut nesw, 32, x - 1, i, 0, 0, 0, 255);
            set_px(&mut nesw, 32, x, i + 1, 0, 0, 0, 255);
        }
        for d in 0..=4 {
            set_px(&mut nesw, 32, 24 - d, 8, 255, 255, 255, 255);
            set_px(&mut nesw, 32, 24, 8 + d, 255, 255, 255, 255);
            set_px(&mut nesw, 32, 8 + d, 24, 255, 255, 255, 255);
            set_px(&mut nesw, 32, 8, 24 - d, 255, 255, 255, 255);
        }
        assert_eq!(
            classify_native_cursor(32, 32, 16, 16, &nesw),
            Some(CursorStyle::ResizeUpRightDownLeft)
        );

        // Precision crosshair (`+`)
        let mut crosshair = blank(32, 32);
        for i in 6..=26 {
            set_px(&mut crosshair, 32, i, 16, 0, 0, 0, 255);
            set_px(&mut crosshair, 32, 16, i, 0, 0, 0, 255);
        }
        assert_eq!(
            classify_native_cursor(32, 32, 16, 16, &crosshair),
            Some(CursorStyle::Crosshair)
        );

        // 4-way SizeAll move cursor (`✛`) has wide cardinal arrowheads -> Custom
        let mut size_all = crosshair.clone();
        for d in 0..=4 {
            set_px(&mut size_all, 32, 16 - d, 6 + d, 0, 0, 0, 255);
            set_px(&mut size_all, 32, 16 + d, 6 + d, 0, 0, 0, 255);
            set_px(&mut size_all, 32, 16 - d, 26 - d, 0, 0, 0, 255);
            set_px(&mut size_all, 32, 16 + d, 26 - d, 0, 0, 0, 255);
            set_px(&mut size_all, 32, 6 + d, 16 - d, 0, 0, 0, 255);
            set_px(&mut size_all, 32, 6 + d, 16 + d, 0, 0, 0, 255);
            set_px(&mut size_all, 32, 26 - d, 16 - d, 0, 0, 0, 255);
            set_px(&mut size_all, 32, 26 - d, 16 + d, 0, 0, 0, 255);
        }
        assert_eq!(classify_native_cursor(32, 32, 16, 16, &size_all), None);

        // Colorful custom cursor -> Custom
        let mut custom = blank(32, 32);
        for y in 0..16 {
            for x in 0..10 {
                set_px(&mut custom, 32, x, y, 255, 40, 20, 255);
            }
        }
        assert_eq!(classify_native_cursor(32, 32, 0, 0, &custom), None);
    }
}

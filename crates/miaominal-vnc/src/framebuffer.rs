use crate::Failure;
use image::{ColorType, ImageDecoder, Limits, codecs::jpeg::JpegDecoder};
use std::time::{Duration, Instant};
use vnc::{Rect, Screen};

pub(crate) const MAX_PIXELS: usize = 8_294_400;
pub(crate) const MAX_SIDE: u16 = 8192;
const MAX_JPEG: usize = 4 * 1024 * 1024;
const MAX_CURSOR_SIDE: u16 = 256;

/// Decoded remote cursor shape in BGRA pixel order (alpha derived from RFB bitmask).
/// Zero dimensions indicate an empty/hidden remote cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub width: u16,
    pub height: u16,
    pub hotspot_x: u16,
    pub hotspot_y: u16,
    pub bgra: Vec<u8>,
}

impl Cursor {
    pub(crate) fn from_rfb(rect: Rect, bgra: Vec<u8>) -> Option<Self> {
        if rect.width == 0 || rect.height == 0 {
            return Some(Self {
                width: 0,
                height: 0,
                hotspot_x: 0,
                hotspot_y: 0,
                bgra: Vec::new(),
            });
        }
        if rect.width > MAX_CURSOR_SIDE || rect.height > MAX_CURSOR_SIDE {
            return None;
        }
        let expected = usize::from(rect.width)
            .checked_mul(usize::from(rect.height))?
            .checked_mul(4)?;
        if bgra.len() != expected {
            return None;
        }
        Some(Self {
            width: rect.width,
            height: rect.height,
            hotspot_x: rect.x.min(rect.width - 1),
            hotspot_y: rect.y.min(rect.height - 1),
            bgra,
        })
    }
}

/// Fixed tile edge length (in pixels) used for partial dirty-region uploads.
pub const TILE_SIZE: u16 = 256;

/// One updated BGRA tile slice of the remote desktop surface.
#[derive(Clone)]
pub struct TilePatch {
    col: u16,
    row: u16,
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    bgra: Vec<u8>,
}

impl TilePatch {
    pub fn col(&self) -> u16 {
        self.col
    }

    pub fn row(&self) -> u16 {
        self.row
    }

    pub fn origin(&self) -> (u16, u16) {
        (self.x, self.y)
    }

    pub fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }

    pub fn bgra(&self) -> &[u8] {
        &self.bgra
    }

    pub fn into_bgra(self) -> Vec<u8> {
        self.bgra
    }
}

/// An incremental (or full-reset) batch of dirty BGRA tiles for the current desktop surface.
#[derive(Clone)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    tile_size: u16,
    full_reset: bool,
    tiles: Vec<TilePatch>,
    copy_time: Duration,
}

impl Frame {
    pub fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }

    pub fn tile_size(&self) -> u16 {
        self.tile_size
    }

    pub fn is_full_reset(&self) -> bool {
        self.full_reset
    }

    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    pub fn copy_time(&self) -> Duration {
        self.copy_time
    }

    pub fn tiles(&self) -> &[TilePatch] {
        &self.tiles
    }

    pub fn into_tiles(self) -> Vec<TilePatch> {
        self.tiles
    }

    /// Preserve dirty tiles from an unread older frame of the same dimensions
    /// when coalescing frames for a slower consumer. Newer tiles win per cell.
    pub(crate) fn merge_older(&mut self, older: Frame) {
        if self.full_reset
            || older.width != self.width
            || older.height != self.height
            || older.tile_size != self.tile_size
            || self.tile_size == 0
        {
            return;
        }
        if older.full_reset {
            self.full_reset = true;
        }
        let cols = usize::from(self.width.div_ceil(self.tile_size));
        let rows = usize::from(self.height.div_ceil(self.tile_size));
        let mut present = vec![false; cols * rows];
        for tile in &self.tiles {
            let idx = usize::from(tile.row) * cols + usize::from(tile.col);
            if let Some(slot) = present.get_mut(idx) {
                *slot = true;
            }
        }
        for tile in older.tiles {
            let idx = usize::from(tile.row) * cols + usize::from(tile.col);
            if present.get(idx).copied() == Some(false) {
                present[idx] = true;
                self.tiles.push(tile);
            }
        }
    }

    /// Apply this frame's tile patches onto a contiguous BGRA image buffer.
    pub fn apply_to(&self, width: &mut u16, height: &mut u16, bgra: &mut Vec<u8>) {
        let len = usize::from(self.width) * usize::from(self.height) * 4;
        if self.full_reset || *width != self.width || *height != self.height || bgra.len() != len {
            *width = self.width;
            *height = self.height;
            bgra.clear();
            bgra.resize(len, 0);
            opaque(bgra);
        }
        let stride = usize::from(self.width) * 4;
        for tile in &self.tiles {
            let row_bytes = usize::from(tile.width) * 4;
            for line in 0..usize::from(tile.height) {
                let dst_start =
                    (usize::from(tile.y) + line) * stride + usize::from(tile.x) * 4;
                let src_start = line * row_bytes;
                bgra[dst_start..dst_start + row_bytes]
                    .copy_from_slice(&tile.bgra[src_start..src_start + row_bytes]);
            }
        }
    }

    /// Materialize this frame into a standalone BGRA buffer (useful for tests
    /// and single-frame consumers when `is_full_reset()` is true).
    pub fn to_bgra(&self) -> Vec<u8> {
        let mut width = 0;
        let mut height = 0;
        let mut bgra = Vec::new();
        self.apply_to(&mut width, &mut height, &mut bgra);
        bgra
    }
}

#[derive(Default)]
pub(crate) struct Framebuffer {
    pub(crate) width: u16,
    pub(crate) height: u16,
    bgra: Vec<u8>,
    cols: u16,
    rows: u16,
    dirty: Vec<bool>,
    dirty_count: usize,
    full_reset: bool,
    jpeg_scratch: Vec<u8>,
}

impl Framebuffer {
    pub(crate) fn resize(&mut self, screen: Screen) -> Result<bool, Failure> {
        let Screen { width, height } = screen;
        let pixels = usize::from(width) * usize::from(height);
        if pixels == 0 || width > MAX_SIDE || height > MAX_SIDE || pixels > MAX_PIXELS {
            return Err(Failure::Display);
        }
        if (width, height) == (self.width, self.height) {
            return Ok(false);
        }
        self.width = width;
        self.height = height;
        self.bgra = vec![0; pixels * 4];
        opaque(&mut self.bgra);
        self.cols = width.div_ceil(TILE_SIZE);
        self.rows = height.div_ceil(TILE_SIZE);
        self.dirty = vec![false; usize::from(self.cols) * usize::from(self.rows)];
        self.dirty_count = 0;
        self.full_reset = true;
        Ok(true)
    }

    pub(crate) fn has_dirty(&self) -> bool {
        self.dirty_count > 0
    }

    pub(crate) fn mark_all_dirty(&mut self, full_reset: bool) {
        if self.width == 0 || self.height == 0 {
            return;
        }
        self.dirty.fill(true);
        self.dirty_count = self.dirty.len();
        if full_reset {
            self.full_reset = true;
        }
    }

    fn mark_dirty(&mut self, rect: Rect) {
        let start_col = rect.x / TILE_SIZE;
        let end_col = (rect.x + rect.width - 1) / TILE_SIZE;
        let start_row = rect.y / TILE_SIZE;
        let end_row = (rect.y + rect.height - 1) / TILE_SIZE;
        let cols = usize::from(self.cols);
        for row in start_row..=end_row {
            let row_offset = usize::from(row) * cols;
            for col in start_col..=end_col {
                let idx = row_offset + usize::from(col);
                if !self.dirty[idx] {
                    self.dirty[idx] = true;
                    self.dirty_count += 1;
                }
            }
        }
    }

    fn check(&self, rect: Rect) -> Result<(), Failure> {
        if rect.width == 0
            || rect.height == 0
            || rect
                .x
                .checked_add(rect.width)
                .is_none_or(|end| end > self.width)
            || rect
                .y
                .checked_add(rect.height)
                .is_none_or(|end| end > self.height)
        {
            return Err(Failure::Display);
        }
        Ok(())
    }

    fn offset(&self, rect: Rect, row: usize) -> usize {
        ((usize::from(rect.y) + row) * usize::from(self.width) + usize::from(rect.x)) * 4
    }

    pub(crate) fn raw(&mut self, rect: Rect, bytes: &[u8]) -> Result<(), Failure> {
        self.check(rect)?;
        let row = usize::from(rect.width) * 4;
        if bytes.len() != row * usize::from(rect.height) {
            return Err(Failure::Display);
        }
        for (line, src) in bytes.chunks_exact(row).enumerate() {
            let start = self.offset(rect, line);
            let dst = &mut self.bgra[start..start + row];
            dst.copy_from_slice(src);
            opaque(dst);
        }
        self.mark_dirty(rect);
        Ok(())
    }

    pub(crate) fn copy(&mut self, dst: Rect, src: Rect) -> Result<(), Failure> {
        self.check(dst)?;
        self.check(src)?;
        if (src.width, src.height) != (dst.width, dst.height) {
            return Err(Failure::Display);
        }
        let count = usize::from(src.height);
        let row_size = usize::from(src.width) * 4;
        // Copy bottom-up when moving downwards. copy_within handles horizontal overlap.
        for i in 0..count {
            let line = if dst.y > src.y { count - 1 - i } else { i };
            let from = self.offset(src, line);
            let to = self.offset(dst, line);
            self.bgra.copy_within(from..from + row_size, to);
        }
        self.mark_dirty(dst);
        Ok(())
    }

    pub(crate) fn jpeg(&mut self, rect: Rect, bytes: &[u8]) -> Result<(), Failure> {
        self.check(rect)?;
        if bytes.len() > MAX_JPEG {
            return Err(Failure::Display);
        }
        let mut decoder =
            JpegDecoder::new(std::io::Cursor::new(bytes)).map_err(|_| Failure::Display)?;
        let dimensions = (u32::from(rect.width), u32::from(rect.height));
        if decoder.dimensions() != dimensions {
            return Err(Failure::Display);
        }
        let mut limits = Limits::default();
        limits.max_image_width = Some(dimensions.0);
        limits.max_image_height = Some(dimensions.1);
        limits.max_alloc = Some((MAX_PIXELS * 4) as u64);
        decoder.set_limits(limits).map_err(|_| Failure::Display)?;

        let color_type = decoder.color_type();
        if color_type == ColorType::Rgb8 {
            let total = usize::try_from(decoder.total_bytes()).map_err(|_| Failure::Display)?;
            let expected = usize::from(rect.width) * usize::from(rect.height) * 3;
            if total != expected {
                return Err(Failure::Display);
            }
            self.jpeg_scratch.resize(total, 0);
            decoder
                .read_image(&mut self.jpeg_scratch)
                .map_err(|_| Failure::Display)?;
            let src_row_bytes = usize::from(rect.width) * 3;
            let dst_row_bytes = usize::from(rect.width) * 4;
            for (line, src_row) in self.jpeg_scratch.chunks_exact(src_row_bytes).enumerate() {
                let start =
                    ((usize::from(rect.y) + line) * usize::from(self.width) + usize::from(rect.x))
                        * 4;
                let dst = &mut self.bgra[start..start + dst_row_bytes];
                for (pixel, rgb) in dst
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(src_row.as_chunks::<3>().0)
                {
                    pixel.copy_from_slice(&[rgb[2], rgb[1], rgb[0], 255]);
                }
            }
        } else {
            let data = image::DynamicImage::from_decoder(decoder)
                .map_err(|_| Failure::Display)?
                .into_rgb8();
            for (line, src) in data.rows().enumerate() {
                let start = self.offset(rect, line);
                let dst = &mut self.bgra[start..start + usize::from(rect.width) * 4];
                for (pixel, color) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src) {
                    pixel.copy_from_slice(&[color[2], color[1], color[0], 255]);
                }
            }
        }
        self.mark_dirty(rect);
        Ok(())
    }

    pub(crate) fn take_frame(&mut self) -> Option<Frame> {
        if self.width == 0 || self.height == 0 || self.dirty_count == 0 {
            return None;
        }
        let start = Instant::now();
        let full_reset = std::mem::replace(&mut self.full_reset, false);
        let cols = usize::from(self.cols);
        let stride = usize::from(self.width) * 4;
        let mut tiles = Vec::with_capacity(self.dirty_count);
        for row in 0..self.rows {
            let row_offset = usize::from(row) * cols;
            let y = row * TILE_SIZE;
            let tile_h = TILE_SIZE.min(self.height - y);
            for col in 0..self.cols {
                let idx = row_offset + usize::from(col);
                if !self.dirty[idx] {
                    continue;
                }
                self.dirty[idx] = false;
                let x = col * TILE_SIZE;
                let tile_w = TILE_SIZE.min(self.width - x);
                let tile_row_bytes = usize::from(tile_w) * 4;
                let mut bgra = Vec::with_capacity(tile_row_bytes * usize::from(tile_h));
                for line in 0..usize::from(tile_h) {
                    let src = (usize::from(y) + line) * stride + usize::from(x) * 4;
                    bgra.extend_from_slice(&self.bgra[src..src + tile_row_bytes]);
                }
                tiles.push(TilePatch {
                    col,
                    row,
                    x,
                    y,
                    width: tile_w,
                    height: tile_h,
                    bgra,
                });
            }
        }
        self.dirty_count = 0;
        Some(Frame {
            width: self.width,
            height: self.height,
            tile_size: TILE_SIZE,
            full_reset,
            tiles,
            copy_time: start.elapsed(),
        })
    }
}

fn opaque(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: u16, y: u16, width: u16, height: u16) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn ordered_copy_is_safe_in_every_direction() {
        let mut f = Framebuffer::default();
        f.resize((4, 4).into()).unwrap();
        let colors: Vec<_> = (0..16).flat_map(|n| [n, 0, 0, 0]).collect();
        for (x, y, dx, dy) in [
            (0, 0, 1, 1),
            (1, 1, 0, 0),
            (0, 0, 1, 0),
            (1, 1, 0, 1),
            (1, 0, 0, 1),
        ] {
            f.raw(rect(0, 0, 4, 4), &colors).unwrap();
            let before = f.bgra.clone();
            f.copy(rect(dx, dy, 3, 3), rect(x, y, 3, 3)).unwrap();
            for i in 0..3 {
                let source = f.offset(rect(x, y, 3, 3), i);
                let dest = f.offset(rect(dx, dy, 3, 3), i);
                assert_eq!(&f.bgra[dest..dest + 12], &before[source..source + 12]);
            }
            assert!(f.bgra.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        }
    }

    #[test]
    fn invalid_rectangles_are_rejected_before_writing() {
        let mut f = Framebuffer::default();
        for dimensions in [(0, 1), (1, 0), (8193, 1), (3840, 2161)] {
            assert_eq!(f.resize(dimensions.into()), Err(Failure::Display));
        }
        f.resize((2, 2).into()).unwrap();
        f.raw(rect(1, 1, 1, 1), &[3, 2, 1, 0]).unwrap();
        let before = f.bgra.clone();
        for r in [
            rect(0, 0, 0, 0),
            rect(u16::MAX, 0, 1, 1),
            rect(1, 1, 2, 1),
            rect(0, 2, 1, 1),
        ] {
            assert_eq!(f.raw(r, &[0; 4]), Err(Failure::Display));
            assert_eq!(f.copy(r, rect(0, 0, 1, 1)), Err(Failure::Display));
        }
        assert!(f.raw(rect(0, 0, 1, 1), &[0; 3]).is_err());
        assert!(f.copy(rect(0, 0, 2, 2), rect(0, 0, 1, 1)).is_err());
        assert!(!f.resize((2, 2).into()).unwrap());
        assert_eq!(f.bgra, before);
        assert!(f.resize((1, 1).into()).unwrap());
        assert_eq!(f.bgra, [0, 0, 0, 255]);
    }

    #[test]
    fn jpeg_dimensions_and_length_are_limited_and_rgb_becomes_bgra() {
        let mut f = Framebuffer::default();
        f.resize((2, 1).into()).unwrap();
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 100)
            .encode(&[255, 0, 0], 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        assert!(f.jpeg(rect(0, 0, 2, 1), &bytes).is_err());
        assert!(f.jpeg(rect(1, 0, 1, 1), &[1, 2]).is_err());
        assert!(f.jpeg(rect(1, 0, 1, 1), &vec![0; MAX_JPEG + 1]).is_err());
        f.jpeg(rect(1, 0, 1, 1), &bytes).unwrap();
        assert_eq!(&f.bgra[..4], &[0, 0, 0, 255]);
        assert!(f.bgra[4] < 4 && f.bgra[5] < 4 && f.bgra[6] > 250 && f.bgra[7] == 255);
    }

    #[test]
    fn dirty_tiles_extract_only_touched_regions_and_merge_without_losing_updates() {
        let mut fb = Framebuffer::default();
        fb.resize((520, 300).into()).unwrap();
        fb.raw(rect(0, 0, 1, 1), &[1, 2, 3, 0]).unwrap();
        let first = fb.take_frame().unwrap();
        assert!(first.is_full_reset());
        assert_eq!(first.tile_count(), 1);
        assert_eq!(first.tiles()[0].origin(), (0, 0));
        assert_eq!(first.tiles()[0].size(), (256, 256));

        fb.raw(rect(300, 260, 1, 1), &[9, 8, 7, 0]).unwrap();
        let mut second = fb.take_frame().unwrap();
        assert!(!second.is_full_reset());
        assert_eq!(second.tile_count(), 1);
        assert_eq!(second.tiles()[0].origin(), (256, 256));
        assert_eq!(second.tiles()[0].size(), (256, 44));

        // Coalescing preserves both the older tile (0,0) and the newer tile (1,1).
        second.merge_older(first);
        assert!(second.is_full_reset());
        assert_eq!(second.tile_count(), 2);
        let merged = second.to_bgra();
        assert_eq!(&merged[..4], &[1, 2, 3, 255]);
        let idx = (260 * 520 + 300) * 4;
        assert_eq!(&merged[idx..idx + 4], &[9, 8, 7, 255]);
    }
}

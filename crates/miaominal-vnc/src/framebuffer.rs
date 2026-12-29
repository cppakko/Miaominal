use crate::Failure;
use image::{ImageDecoder, Limits, codecs::jpeg::JpegDecoder};
use std::io::Cursor;
use vnc::{Rect, Screen};

const MAX_PIXELS: usize = 8_294_400;
const MAX_SIDE: u16 = 8192;
const MAX_JPEG: usize = 4 * 1024 * 1024;

#[derive(Clone, Default)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub bgra: Vec<u8>,
}

impl Frame {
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
        Ok(true)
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
        Ok(())
    }

    pub(crate) fn jpeg(&mut self, rect: Rect, bytes: &[u8]) -> Result<(), Failure> {
        self.check(rect)?;
        if bytes.len() > MAX_JPEG {
            return Err(Failure::Display);
        }
        let mut decoder = JpegDecoder::new(Cursor::new(bytes)).map_err(|_| Failure::Display)?;
        let dimensions = (u32::from(rect.width), u32::from(rect.height));
        if decoder.dimensions() != dimensions {
            return Err(Failure::Display);
        }
        let mut limits = Limits::default();
        limits.max_image_width = Some(dimensions.0);
        limits.max_image_height = Some(dimensions.1);
        limits.max_alloc = Some((MAX_PIXELS * 4) as u64);
        decoder.set_limits(limits).map_err(|_| Failure::Display)?;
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
        Ok(())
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
        let mut f = Frame::default();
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
        let mut f = Frame::default();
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
        let mut f = Frame::default();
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
}

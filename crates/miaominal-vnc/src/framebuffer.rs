use crate::Failure;
use vnc::{Rect, Screen};

#[derive(Clone, Default)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub bgra: Vec<u8>,
}

impl Frame {
    pub(crate) fn resize(&mut self, screen: Screen) -> Result<(), Failure> {
        let Screen { width, height } = screen;
        let pixels = usize::from(width) * usize::from(height);
        if pixels == 0 || width > 8192 || height > 8192 || pixels > 8_294_400 {
            return Err(Failure::Display);
        }
        if (width, height) != (self.width, self.height) {
            self.width = width;
            self.height = height;
            self.bgra = vec![0; pixels * 4];
            self.bgra[3..].iter_mut().step_by(4).for_each(|a| *a = 255);
        }
        Ok(())
    }

    pub(crate) fn raw(&mut self, rect: Rect, bytes: &[u8]) -> Result<(), Failure> {
        let Rect {
            x,
            y,
            width,
            height,
        } = rect;
        let row = usize::from(width) * 4;
        if width == 0
            || height == 0
            || x.checked_add(width).is_none_or(|end| end > self.width)
            || y.checked_add(height).is_none_or(|end| end > self.height)
            || bytes.len() != row * usize::from(height)
        {
            return Err(Failure::Display);
        }
        for (line, src) in bytes.chunks_exact(row).enumerate() {
            let start = ((usize::from(y) + line) * usize::from(self.width) + usize::from(x)) * 4;
            let dst = &mut self.bgra[start..start + row];
            dst.copy_from_slice(src);
            dst[3..].iter_mut().step_by(4).for_each(|a| *a = 255);
        }
        Ok(())
    }
}

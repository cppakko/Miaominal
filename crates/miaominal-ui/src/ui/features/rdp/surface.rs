use super::*;
use miaominal_services::embedded_rdp::Frame;
use std::time::{Duration, Instant};

/// Optional, local prototype counters. Count only the first paint of each image,
/// not redraws of the same texture on mouse movement or window exposure.
pub(super) struct Metrics {
    start: Instant,
    first: bool,
    count: u32,
    copy: Duration,
    paint: Duration,
}
impl Metrics {
    pub(super) fn new() -> Self {
        Self {
            start: Instant::now(),
            first: true,
            count: 0,
            copy: Duration::ZERO,
            paint: Duration::ZERO,
        }
    }
    fn painted(&mut self, copy: Duration, paint: Duration) {
        let elapsed = self.start.elapsed();
        if self.first {
            eprintln!("RDP first frame: {elapsed:?}");
            self.first = false;
            self.start = Instant::now();
            return;
        }
        self.count += 1;
        self.copy += copy;
        self.paint += paint;
        if elapsed >= Duration::from_secs(5) {
            eprintln!(
                "RDP {:.1} fps, mean copy {:?}, mean paint submission {:?}",
                f64::from(self.count) / elapsed.as_secs_f64(),
                self.copy / self.count,
                self.paint / self.count
            );
            *self = Self {
                first: false,
                ..Self::new()
            };
        }
    }
}

pub(super) struct Screen {
    pub(super) image: Arc<RenderImage>,
    pub(super) width: u16,
    pub(super) height: u16,
    first_paint: Rc<Cell<Option<Duration>>>,
}
impl Screen {
    pub(super) fn new(frame: Frame) -> Option<Self> {
        let (width, height) = frame.size();
        let first_paint = Rc::new(Cell::new(Some(frame.copy_time())));
        // RenderImage uploads its backing buffer as BGRA, despite the image crate's type name.
        let data = image::RgbaImage::from_raw(width.into(), height.into(), frame.into_bgra())?;
        let image = Arc::new(RenderImage::new([image::Frame::new(data)]));
        Some(Self {
            image,
            first_paint,
            width,
            height,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Viewport {
    bounds: Bounds<Pixels>,
    width: u16,
    height: u16,
}
impl Viewport {
    fn fit(area: Bounds<Pixels>, width: u16, height: u16) -> Option<Self> {
        let scale = (f32::from(area.size.width) / f32::from(width))
            .min(f32::from(area.size.height) / f32::from(height));
        if scale <= 0. {
            return None;
        }
        let size = size(px(f32::from(width) * scale), px(f32::from(height) * scale));
        let origin = point(
            area.left() + (area.size.width - size.width) / 2.,
            area.top() + (area.size.height - size.height) / 2.,
        );
        Some(Self {
            bounds: Bounds::new(origin, size),
            width,
            height,
        })
    }
    pub(super) fn remote(self, position: Point<Pixels>, clamp: bool) -> Option<(u16, u16)> {
        if !clamp && !self.bounds.contains(&position) {
            return None;
        }
        let offset = position - self.bounds.origin;
        let x = (offset.x / self.bounds.size.width * f32::from(self.width)) as u16;
        let y = (offset.y / self.bounds.size.height * f32::from(self.height)) as u16;
        Some((x.min(self.width - 1), y.min(self.height - 1)))
    }
}

impl Desktop {
    pub(super) fn remote_surface(
        &self,
        screen: &Screen,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (width, height, image) = (screen.width, screen.height, screen.image.clone());
        let viewport = self.viewport.clone();
        let owner = cx.weak_entity();
        let generation = self.generation;
        let focus = self.focus.clone();
        let captured = self.captured;
        let metrics = self.metrics.clone();
        let first_paint = screen.first_paint.clone();
        let bitmap = canvas(
            move |area, _, _| {
                let view = Viewport::fit(area, width, height);
                viewport.set(view);
                view
            },
            move |area, view, window, cx| {
                let Some(view) = view else {
                    return;
                };
                if captured {
                    window.handle_input(
                        &focus,
                        ime::Ime {
                            owner: owner.clone(),
                            generation,
                            bounds: Bounds::new(view.bounds.origin, size(px(1.), px(1.))),
                        },
                        cx,
                    );
                }
                let start = Instant::now();
                if window
                    .paint_image(area, view.bounds, Default::default(), image, 0, false)
                    .is_err()
                {
                    window.defer(cx, move |window, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if this.generation == generation {
                                this.end(Status::Failed(Failure::UnsupportedDisplay), window, cx);
                            }
                        });
                    });
                } else if let (Some(metrics), Some(copy)) = (metrics, first_paint.take()) {
                    metrics.borrow_mut().painted(copy, start.elapsed());
                }
            },
        )
        .size_full();
        let surface = div()
            .id("rdp-display")
            .size_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(cx.theme().muted)
            .track_focus(&self.focus)
            .child(bitmap);
        self.bind_input(surface, cx)
    }
}

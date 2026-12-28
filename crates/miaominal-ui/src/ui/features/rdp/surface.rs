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

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum DisplayMode {
    #[default]
    Fit,
    Actual,
    Dynamic,
}

#[derive(Clone, Copy)]
pub(super) struct Viewport {
    bounds: Bounds<Pixels>,
    visible: Bounds<Pixels>,
    width: u16,
    height: u16,
    target: Option<(u16, u16)>,
}
impl Viewport {
    fn new(
        area: Bounds<Pixels>,
        width: u16,
        height: u16,
        mode: DisplayMode,
        window: &Window,
    ) -> Option<Self> {
        // Match paint_image's device-pixel snapping. In actual size the area
        // already includes the scroll offset; never add it again on hit-test.
        let dpi = window.scale_factor();
        let device = |v: Pixels| (f32::from(v) * dpi).round();
        let logical = |v: f32| px(v / dpi);
        let w = device(area.size.width);
        let h = device(area.size.height);
        if w <= 0. || h <= 0. {
            return None;
        }
        let scale = if mode == DisplayMode::Actual {
            1.
        } else {
            (w / f32::from(width)).min(h / f32::from(height))
        };
        let image_w = (f32::from(width) * scale).round().max(1.);
        let image_h = (f32::from(height) * scale).round().max(1.);
        let origin = point(
            logical(device(area.left()) + ((w - image_w) / 2.).floor()),
            logical(device(area.top()) + ((h - image_h) / 2.).floor()),
        );
        let bounds = Bounds::new(origin, size(logical(image_w), logical(image_h)));
        let visible = bounds.intersect(&window.content_mask().bounds);
        if visible.size.width <= Pixels::ZERO || visible.size.height <= Pixels::ZERO {
            return None;
        }
        Some(Self {
            bounds,
            visible,
            width,
            height,
            target: (mode == DisplayMode::Dynamic).then_some((w as u16, h as u16)),
        })
    }
    pub(super) fn remote(self, position: Point<Pixels>, clamp: bool) -> Option<(u16, u16)> {
        if !clamp && !self.visible.contains(&position) {
            return None;
        }
        let offset =
            position.clamp(&self.visible.origin, &self.visible.bottom_right()) - self.bounds.origin;
        let x = (offset.x / self.bounds.size.width * f32::from(self.width)) as u16;
        let y = (offset.y / self.bounds.size.height * f32::from(self.height)) as u16;
        Some((x.min(self.width - 1), y.min(self.height - 1)))
    }
}

impl Desktop {
    pub(super) fn remote_surface(
        &self,
        screen: &Screen,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (width, height, image) = (screen.width, screen.height, screen.image.clone());
        let dpi = window.scale_factor();
        let mode = self.display;
        let viewport = self.viewport.clone();
        let owner = cx.weak_entity();
        let resize_owner = owner.clone();
        let generation = self.generation;
        let focus = self.focus.clone();
        let captured = self.captured;
        let metrics = self.metrics.clone();
        let first_paint = screen.first_paint.clone();
        let bitmap = canvas(
            move |area, window, cx| {
                let view = Viewport::new(area, width, height, mode, window);
                let previous = viewport.replace(view);
                let target = view.and_then(|v| v.target);
                if target != previous.and_then(|v| v.target) {
                    window.defer(cx, move |_, cx| {
                        let _ = resize_owner.update(cx, |this, _| {
                            if this.generation == generation
                                && this.display == mode
                                && let Some(session) = &this.session
                            {
                                session.set_resolution(target);
                            }
                        });
                    });
                }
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
                            bounds: Bounds::new(view.visible.origin, size(px(1.), px(1.))),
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
        let actual = mode == DisplayMode::Actual;
        let surface = div()
            .id(("rdp-display", cx.entity_id()))
            .size_full()
            .when(actual, |el| {
                // External raster dimensions: one remote pixel per device pixel.
                el.flex_none()
                    .w(px(f32::from(width) / dpi))
                    .h(px(f32::from(height) / dpi))
                    .min_size_full()
            })
            .track_focus(&self.focus)
            .child(bitmap);
        let area = div()
            .id(("rdp-viewport", cx.entity_id()))
            .size_full()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(cx.theme().muted)
            .overflow_hidden()
            .child(self.bind_input(surface, cx));
        if !actual {
            return area.into_any_element();
        }
        // The inner input handler can consume remote wheels before the parent
        // scroll owner sees them. Scrollbars are siblings, not remote hit targets.
        div()
            .size_full()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .relative()
            .child(
                area.flex()
                    .items_start()
                    .overflow_scroll()
                    .track_scroll(&self.pan),
            )
            .scrollbar(&self.pan, component::scroll::ScrollbarAxis::Both)
            .into_any_element()
    }
}

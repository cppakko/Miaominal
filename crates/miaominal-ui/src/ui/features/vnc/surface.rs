use super::*;
use desktop::{DesktopImage, Scale};
use miaominal_services::embedded_vnc::Frame;
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

/// Wall clock to first submission after the UI receives Connected. Count
/// each image once, including when the window repaints a stationary image.
pub(super) struct Metrics {
    start: Instant,
    first: bool,
    frames: u32,
    submission: Duration,
}

impl Metrics {
    pub(super) fn configured() -> Option<Rc<RefCell<Self>>> {
        (std::env::var_os("MIAOMINAL_VNC_METRICS").as_deref() == Some("1".as_ref())).then(|| {
            Rc::new(RefCell::new(Self {
                start: Instant::now(),
                first: true,
                frames: 0,
                submission: Duration::ZERO,
            }))
        })
    }

    fn submitted(&mut self, time: Duration) {
        let elapsed = self.start.elapsed();
        self.frames += 1;
        self.submission += time;
        if self.first {
            eprintln!(
                "VNC first GPUI frame after Connected {elapsed:?}, paint submission {time:?}"
            );
            self.first = false;
        } else if elapsed >= Duration::from_secs(5) {
            eprintln!(
                "VNC {:.1} new images/s, mean paint submission {:?}",
                f64::from(self.frames) / elapsed.as_secs_f64(),
                self.submission / self.frames
            );
        } else {
            return;
        }
        self.frames = 0;
        self.submission = Duration::ZERO;
        self.start = Instant::now();
    }
}

pub(super) struct Screen {
    pub(super) width: u16,
    pub(super) height: u16,
    pub(super) image: DesktopImage,
    first_paint: Option<Rc<Cell<bool>>>,
}

impl Desktop {
    pub(super) fn update_screen(
        &mut self,
        frame: Frame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Frame {
            width,
            height,
            bgra,
        } = frame;
        let Some(image) = DesktopImage::new(width, height, bgra) else {
            return false;
        };
        if let Some(old) = self.screen.replace(Screen {
            width,
            height,
            image,
            first_paint: self.metrics.as_ref().map(|_| Rc::new(Cell::new(true))),
        }) {
            old.image.drop_window(window);
            if (old.width, old.height) != (width, height) {
                self.release(window, cx);
                self.pan.set_offset(Point::default());
                self.viewport.set(None);
                cx.emit(DesktopEvent::ChromeChanged);
            }
        } else {
            // In the workspace the overlay manager owns focus restoration.
            if self.profile.is_none() && self.active {
                window.focus(&self.pan_focus, cx);
            }
            self.update_status(cx);
            cx.emit(DesktopEvent::ChromeChanged);
        }
        true
    }

    pub(super) fn surface(
        &self,
        screen: &Screen,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let viewport = self.viewport.clone();
        let (width, height) = (screen.width, screen.height);
        let image = screen.image.clone();
        let timing = self.metrics.clone().zip(screen.first_paint.clone());
        let dpi = window.scale_factor();
        let mode = if self.actual {
            Scale::Actual
        } else {
            Scale::Fit
        };
        let captured = self.captured;
        let focus = self.focus.clone();
        let last_pointer = self.last_pointer;
        let owner = cx.weak_entity();
        let generation = self.generation;
        let bitmap = canvas(
            move |area, window, _| {
                let view = Viewport::new(area, width, height, mode, window);
                viewport.set(view);
                view
            },
            move |_, view, window, cx| {
                let Some(view) = view else {
                    return;
                };
                if captured {
                    let origin = last_pointer
                        .filter(|p| view.visible.contains(p))
                        .unwrap_or(view.visible.origin);
                    window.handle_input(
                        &focus,
                        desktop::Ime {
                            owner: owner.clone(),
                            generation,
                            bounds: Bounds::new(origin, size(px(1.), px(1.))),
                        },
                        cx,
                    );
                }
                let bounds = view.rect_bounds(0., 0., f32::from(width), f32::from(height));
                let measurement = timing.and_then(|(metrics, first)| {
                    first.replace(false).then(|| (metrics, Instant::now()))
                });
                if !image.paint(view.visible, bounds, window) {
                    window.defer(cx, move |window, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if this.generation == generation {
                                this.end(Status::Failed(Failure::Display), window, cx);
                            }
                        });
                    });
                } else if let Some((metrics, start)) = measurement {
                    metrics.borrow_mut().submitted(start.elapsed());
                }
            },
        )
        .size_full();
        let surface = div()
            .id(("vnc-display", cx.entity_id()))
            .size_full()
            .when(self.actual, |el| {
                el.flex_none()
                    .w(px(f32::from(width) / dpi))
                    .h(px(f32::from(height) / dpi))
                    .min_size_full()
            })
            .track_focus(&self.focus)
            .child(bitmap);
        let area = div()
            .id(("vnc-viewport", cx.entity_id()))
            .size_full()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(if self.fullscreen.is_some() {
                rgb(0).into()
            } else {
                cx.theme().muted
            })
            .overflow_hidden()
            .child(self.bind_input(surface, cx).test_support());
        desktop::scroll_surface(area, self.actual, &self.pan)
    }
}

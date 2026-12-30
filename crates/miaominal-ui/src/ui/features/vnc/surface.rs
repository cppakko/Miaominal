use super::*;
use desktop::{DesktopImage, Scale};
use miaominal_services::embedded_vnc::{Frame, TilePatch};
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
    tiles: usize,
    submission: Duration,
}

impl Metrics {
    pub(super) fn configured() -> Option<Rc<RefCell<Self>>> {
        (std::env::var_os("MIAOMINAL_VNC_METRICS").as_deref() == Some("1".as_ref())).then(|| {
            Rc::new(RefCell::new(Self {
                start: Instant::now(),
                first: true,
                frames: 0,
                tiles: 0,
                submission: Duration::ZERO,
            }))
        })
    }

    fn submitted(&mut self, tiles: usize, time: Duration) {
        let elapsed = self.start.elapsed();
        self.frames += 1;
        self.tiles += tiles;
        self.submission += time;
        if self.first {
            eprintln!(
                "VNC first GPUI frame after Connected {elapsed:?} ({tiles} tiles), paint submission {time:?}"
            );
            self.first = false;
        } else if elapsed >= Duration::from_secs(5) {
            eprintln!(
                "VNC {:.1} new images/s, mean {:.1} tiles/frame, mean paint submission {:?}",
                f64::from(self.frames) / elapsed.as_secs_f64(),
                self.tiles as f64 / f64::from(self.frames),
                self.submission / self.frames
            );
        } else {
            return;
        }
        self.frames = 0;
        self.tiles = 0;
        self.submission = Duration::ZERO;
        self.start = Instant::now();
    }
}

#[derive(Clone)]
struct TileSlot {
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    image: DesktopImage,
}

pub(super) struct Screen {
    tiles: Vec<Option<TileSlot>>,
    tile_size: u16,
    cols: u16,
    rows: u16,
    pub(super) width: u16,
    pub(super) height: u16,
    first_paint: Rc<Cell<Option<usize>>>,
}

impl Screen {
    fn build_tile(patch: TilePatch) -> Option<(u16, u16, TileSlot)> {
        let (col, row) = (patch.col(), patch.row());
        let (x, y) = patch.origin();
        let (width, height) = patch.size();
        let image = DesktopImage::new(width, height, patch.into_bgra())?;
        Some((
            col,
            row,
            TileSlot {
                x,
                y,
                width,
                height,
                image,
            },
        ))
    }

    pub(super) fn new(frame: Frame) -> Option<Self> {
        let (width, height) = frame.size();
        let tile_size = frame.tile_size();
        if width == 0 || height == 0 || tile_size == 0 {
            return None;
        }
        let cols = width.div_ceil(tile_size);
        let rows = height.div_ceil(tile_size);
        let tile_count = frame.tile_count();
        let mut tiles = vec![None; usize::from(cols) * usize::from(rows)];
        for patch in frame.into_tiles() {
            let (col, row, slot) = Self::build_tile(patch)?;
            let index = usize::from(row) * usize::from(cols) + usize::from(col);
            let target = tiles.get_mut(index)?;
            *target = Some(slot);
        }
        Some(Self {
            tiles,
            tile_size,
            cols,
            rows,
            width,
            height,
            first_paint: Rc::new(Cell::new(Some(tile_count))),
        })
    }

    pub(super) fn apply(&mut self, frame: Frame, window: &mut Window) -> bool {
        let (width, height) = frame.size();
        let tile_size = frame.tile_size();
        if width == 0 || height == 0 || tile_size == 0 {
            return false;
        }
        let tile_count = frame.tile_count();
        if frame.is_full_reset()
            || (width, height) != (self.width, self.height)
            || tile_size != self.tile_size
        {
            self.drop_all_window(window);
            self.width = width;
            self.height = height;
            self.tile_size = tile_size;
            self.cols = width.div_ceil(tile_size);
            self.rows = height.div_ceil(tile_size);
            self.tiles = vec![None; usize::from(self.cols) * usize::from(self.rows)];
        }
        for patch in frame.into_tiles() {
            let Some((col, row, slot)) = Self::build_tile(patch) else {
                return false;
            };
            let index = usize::from(row) * usize::from(self.cols) + usize::from(col);
            let Some(cell) = self.tiles.get_mut(index) else {
                return false;
            };
            if let Some(previous) = cell.replace(slot) {
                previous.image.drop_window(window);
            }
        }
        self.first_paint.set(Some(tile_count));
        true
    }

    pub(super) fn drop_all_window(&mut self, window: &mut Window) {
        for slot in self.tiles.drain(..).flatten() {
            slot.image.drop_window(window);
        }
    }

    pub(super) fn drop_all_app(&mut self, cx: &mut App) {
        for slot in self.tiles.drain(..).flatten() {
            slot.image.drop_app(cx);
        }
    }
}

impl Desktop {
    pub(super) fn update_screen(
        &mut self,
        frame: Frame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (width, height) = frame.size();
        if let Some(screen) = self.screen.as_mut() {
            let resized = (screen.width, screen.height) != (width, height);
            if !screen.apply(frame, window) {
                return false;
            }
            if resized {
                self.release(window, cx);
                self.pan.set_offset(Point::default());
                self.viewport.set(None);
                cx.emit(DesktopEvent::ChromeChanged);
            }
            return true;
        }
        let Some(screen) = Screen::new(frame) else {
            return false;
        };
        self.screen = Some(screen);
        self.opening.finished = Some(std::time::Instant::now());
        // In the workspace the overlay manager owns focus restoration.
        if self.profile.is_none() && self.active {
            window.focus(&self.pan_focus, cx);
        }
        self.update_status(cx);
        cx.emit(DesktopEvent::ChromeChanged);
        true
    }

    pub(super) fn set_resolution(
        &mut self,
        size: Option<(u16, u16)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(session) = &mut self.session
            && let Err(error) = session.set_resolution(size)
        {
            self.end(Status::Failed(error), window, cx);
        }
    }

    pub(super) fn surface(
        &self,
        screen: &Screen,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let viewport = self.viewport.clone();
        let (width, height) = (screen.width, screen.height);
        let tiles = screen.tiles.clone();
        let timing = self.metrics.clone();
        let first_paint = screen.first_paint.clone();
        let dpi = window.scale_factor();
        let mode = self.display;
        let actual = mode == Scale::Actual;
        let captured = self.captured;
        let focus = self.focus.clone();
        let last_pointer = self.last_pointer;
        let cursor_style = self.pointer.cursor_style(captured);
        let custom_pointer = captured.then(|| self.pointer.custom_overlay()).flatten();
        let owner = cx.weak_entity();
        let resize_owner = owner.clone();
        let generation = self.generation;
        let bitmap = canvas(
            move |area, window, cx| {
                let view = Viewport::new(area, width, height, mode, window);
                let previous = viewport.replace(view);
                let target = view.and_then(|v| v.target);
                if target != previous.and_then(|v| v.target) {
                    window.defer(cx, move |window, cx| {
                        let _ = resize_owner.update(cx, |this, cx| {
                            if this.generation == generation && this.display == mode {
                                this.set_resolution(target, window, cx);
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
                let start = Instant::now();
                let mut failed = false;
                for tile in tiles.iter().flatten() {
                    let tile_bounds = view.rect_bounds(
                        f32::from(tile.x),
                        f32::from(tile.y),
                        f32::from(tile.width),
                        f32::from(tile.height),
                    );
                    if !tile_bounds.intersects(&view.visible) {
                        continue;
                    }
                    if !tile
                        .image
                        .paint(tile_bounds.intersect(&area), tile_bounds, window)
                    {
                        failed = true;
                        break;
                    }
                }
                if !failed && let Some((pointer, (px_x, px_y))) = custom_pointer {
                    let pointer_bounds = view.rect_bounds(
                        f32::from(px_x) - f32::from(pointer.hotspot_x),
                        f32::from(px_y) - f32::from(pointer.hotspot_y),
                        f32::from(pointer.width),
                        f32::from(pointer.height),
                    );
                    let clipped = pointer_bounds.intersect(&view.visible);
                    if clipped.size.width > Pixels::ZERO && clipped.size.height > Pixels::ZERO {
                        pointer.image.paint(clipped, pointer_bounds, window);
                    }
                }
                if failed {
                    window.defer(cx, move |window, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if this.generation == generation {
                                this.end(Status::Failed(Failure::Display), window, cx);
                            }
                        });
                    });
                } else if let (Some(metrics), Some(count)) = (timing, first_paint.take()) {
                    metrics.borrow_mut().submitted(count, start.elapsed());
                }
            },
        )
        .size_full();
        let surface = div()
            .id(("vnc-display", cx.entity_id()))
            .size_full()
            .cursor(cursor_style)
            .when(actual, |el| {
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
        desktop::scroll_surface(area, actual, &self.pan)
    }
}

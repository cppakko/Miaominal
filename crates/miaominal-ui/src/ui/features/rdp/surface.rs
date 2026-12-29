use super::*;
use miaominal_services::embedded_rdp::{Frame, TilePatch};
use std::time::{Duration, Instant};

/// Optional, local prototype counters. Count only the first paint of each update,
/// not redraws of the same textures on mouse movement or window exposure.
pub(super) struct Metrics {
    start: Instant,
    first: bool,
    count: u32,
    tiles: usize,
    copy: Duration,
    paint: Duration,
}
impl Metrics {
    pub(super) fn new() -> Self {
        Self {
            start: Instant::now(),
            first: true,
            count: 0,
            tiles: 0,
            copy: Duration::ZERO,
            paint: Duration::ZERO,
        }
    }
    fn painted(&mut self, copy: Duration, tiles: usize, paint: Duration) {
        let elapsed = self.start.elapsed();
        if self.first {
            eprintln!("RDP first frame: {elapsed:?} ({tiles} tiles)");
            self.first = false;
            self.start = Instant::now();
            return;
        }
        self.count += 1;
        self.tiles += tiles;
        self.copy += copy;
        self.paint += paint;
        if elapsed >= Duration::from_secs(5) {
            eprintln!(
                "RDP {:.1} fps, mean {:.1} tiles/frame, mean copy {:?}, mean paint submission {:?}",
                f64::from(self.count) / elapsed.as_secs_f64(),
                self.tiles as f64 / f64::from(self.count),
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

#[derive(Clone)]
struct TileSlot {
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    image: Arc<RenderImage>,
}

pub(super) struct Screen {
    tiles: Vec<Option<TileSlot>>,
    tile_size: u16,
    cols: u16,
    rows: u16,
    pub(super) width: u16,
    pub(super) height: u16,
    first_paint: Rc<Cell<Option<(Duration, usize)>>>,
}

impl Screen {
    fn build_tile(patch: TilePatch) -> Option<(u16, u16, TileSlot)> {
        let (col, row) = (patch.col(), patch.row());
        let (x, y) = patch.origin();
        let (width, height) = patch.size();
        // RenderImage uploads its backing buffer as BGRA, despite the image crate's type name.
        let data = image::RgbaImage::from_raw(width.into(), height.into(), patch.into_bgra())?;
        let image = Arc::new(RenderImage::new([image::Frame::new(data)]));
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
        let copy_time = frame.copy_time();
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
            first_paint: Rc::new(Cell::new(Some((copy_time, tile_count)))),
        })
    }

    pub(super) fn apply(&mut self, frame: Frame, window: &mut Window) -> bool {
        let (width, height) = frame.size();
        let tile_size = frame.tile_size();
        if width == 0 || height == 0 || tile_size == 0 {
            return false;
        }
        let copy_time = frame.copy_time();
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
                let _ = window.drop_image(previous.image);
            }
        }
        self.first_paint.set(Some((copy_time, tile_count)));
        true
    }

    pub(super) fn drop_all_window(&mut self, window: &mut Window) {
        for slot in self.tiles.drain(..) {
            if let Some(slot) = slot {
                let _ = window.drop_image(slot.image);
            }
        }
    }

    pub(super) fn drop_all_app(&mut self, cx: &mut App) {
        for slot in self.tiles.drain(..) {
            if let Some(slot) = slot {
                cx.drop_image(slot.image, None);
            }
        }
    }
}

pub(super) use miaominal_core::rdp::RdpDisplayMode as DisplayMode;

#[derive(Clone, Copy)]
pub(super) struct Viewport {
    bounds: Bounds<Pixels>,
    visible: Bounds<Pixels>,
    origin_device_x: f32,
    origin_device_y: f32,
    image_device_w: f32,
    image_device_h: f32,
    dpi: f32,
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
        let origin_device_x = device(area.left()) + ((w - image_w) / 2.).floor();
        let origin_device_y = device(area.top()) + ((h - image_h) / 2.).floor();
        let origin = point(logical(origin_device_x), logical(origin_device_y));
        let bounds = Bounds::new(origin, size(logical(image_w), logical(image_h)));
        let visible = bounds.intersect(&window.content_mask().bounds);
        if visible.size.width <= Pixels::ZERO || visible.size.height <= Pixels::ZERO {
            return None;
        }
        Some(Self {
            bounds,
            visible,
            origin_device_x,
            origin_device_y,
            image_device_w: image_w,
            image_device_h: image_h,
            dpi,
            width,
            height,
            target: (mode == DisplayMode::Dynamic).then_some((w as u16, h as u16)),
        })
    }

    /// Maps a desktop rectangle to device-pixel-snapped logical bounds so adjacent
    /// tiles share the exact same boundary coordinates without 1px seams.
    fn rect_bounds(self, x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        let sx = self.image_device_w / f32::from(self.width);
        let sy = self.image_device_h / f32::from(self.height);
        let left = self.origin_device_x + (x * sx).round();
        let top = self.origin_device_y + (y * sy).round();
        let right = self.origin_device_x + ((x + w) * sx).round();
        let bottom = self.origin_device_y + ((y + h) * sy).round();
        Bounds::new(
            point(px(left / self.dpi), px(top / self.dpi)),
            size(
                px((right - left).max(1.) / self.dpi),
                px((bottom - top).max(1.) / self.dpi),
            ),
        )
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
    pub(in crate::ui) fn resolution(&self) -> Option<(u16, u16)> {
        self.screen.as_ref().map(|s| (s.width, s.height))
    }

    pub(super) fn initial_desktop_size(&self, window: &Window) -> Option<(u16, u16)> {
        use crate::ui::components::shell_tokens::{ShellMetrics, space};
        let chrome = ShellMetrics::FOOTER_HEIGHT
            + if self.workspace.is_some() {
                ShellMetrics::TOPBAR_HEIGHT
            } else {
                0.
            };
        let dpi = window.scale_factor();
        let viewport = window.viewport_size();
        let gutters = if self.workspace.is_some() {
            space(ShellMetrics::WORKSPACE_MARGIN)
                .to_pixels(window.rem_size())
                .round()
                * 2.
        } else {
            Pixels::ZERO
        };
        let width = (f32::from(viewport.width - gutters) * dpi).round();
        let height =
            (f32::from(viewport.height - space(chrome).to_pixels(window.rem_size())) * dpi).round();
        if width < 200. || height < 200. {
            return None;
        }
        Some((
            width.min(f32::from(u16::MAX)) as u16,
            height.min(f32::from(u16::MAX)) as u16,
        ))
    }

    pub(super) fn remote_surface(
        &self,
        screen: &Screen,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (width, height) = (screen.width, screen.height);
        let tiles = screen.tiles.clone();
        let dpi = window.scale_factor();
        let mode = self.effective_display();
        let viewport = self.viewport.clone();
        let owner = cx.weak_entity();
        let resize_owner = owner.clone();
        let generation = self.generation;
        let focus = self.focus.clone();
        let captured = self.captured;
        let last_pointer = self.last_pointer;
        let cursor_style = self.pointer.cursor_style(captured);
        let custom_pointer = captured.then(|| self.pointer.custom_overlay()).flatten();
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
                                && this.effective_display() == mode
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
                    let ime_origin = last_pointer
                        .filter(|point| view.visible.contains(point))
                        .unwrap_or(view.visible.origin);
                    window.handle_input(
                        &focus,
                        ime::Ime {
                            owner: owner.clone(),
                            generation,
                            bounds: Bounds::new(ime_origin, size(px(1.), px(1.))),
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
                    if window
                        .paint_image(
                            tile_bounds.intersect(&area),
                            tile_bounds,
                            Default::default(),
                            tile.image.clone(),
                            0,
                            false,
                        )
                        .is_err()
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
                        let _ = window.paint_image(
                            clipped,
                            pointer_bounds,
                            Default::default(),
                            pointer.image,
                            0,
                            false,
                        );
                    }
                }
                if failed {
                    window.defer(cx, move |window, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if this.generation == generation {
                                this.end(Status::Failed(Failure::UnsupportedDisplay), window, cx);
                            }
                        });
                    });
                } else if let (Some(metrics), Some((copy, count))) = (metrics, first_paint.take()) {
                    metrics.borrow_mut().painted(copy, count, start.elapsed());
                }
            },
        )
        .size_full();
        let actual = mode == DisplayMode::Actual;
        let surface = div()
            .id(("rdp-display", cx.entity_id()))
            .size_full()
            .cursor(cursor_style)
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
            .test_support()
            .size_full()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(if self.is_immersive() {
                rgb(0).into()
            } else {
                cx.theme().muted
            })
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

#[cfg(test)]
mod tests {
    use super::{Desktop, DisplayMode, Duration, Screen, Stage, Status};
    use gpui_kit::{
        AppContext as _, Keystroke, TestAppContext, WindowOptions, test::TestWindowExt as _,
    };

    #[gpui_kit::test]
    fn rdp_workspace_insets_match_footer_and_disappear_in_fullscreen(cx: &mut TestAppContext) {
        use crate::ui::components::shell_tokens::{ShellMetrics, space};
        use miaominal_core::{
            profile::SessionProfile,
            rdp::{RdpPreferences, RdpResolution, RdpShortcuts},
        };
        use miaominal_services::embedded_rdp::DesktopSource;
        cx.update(gpui_kit::init);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let service = miaominal_services::RdpService::new(
            runtime.handle().clone(),
            miaominal_secrets::SecretStore::new_locked_vault(),
            miaominal_storage::KnownHostsStore::with_path(directory.path().join("known_hosts")),
        );
        let (handle, desktop) =
            crate::ui::windowing::open_test_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Desktop::new(runtime.handle().clone(), window, cx))
            });
        cx.update_window(handle, |_, window, cx| {
            window.activate_window();
            desktop.update(cx, |view, cx| {
                view.bind_workspace(
                    crate::ui::contracts::TabId::new(1),
                    service,
                    |_, _| false,
                    |_, _| {},
                    cx,
                );
                let mut host = SessionProfile::blank_rdp("desktop", 1);
                host.rdp.as_mut().unwrap().desktop = Some(RdpPreferences {
                    resolution: RdpResolution::Hd,
                    shortcuts: RdpShortcuts::Fullscreen,
                    ..Default::default()
                });
                view.profile = DesktopSource::saved(host.id.clone()).resolve(&host);
                view.status = Status::Active(Stage::Connected);
                view.opening.started -= Duration::from_secs(3);
                view.opening.finished = Some(view.opening.started + Duration::from_secs(1));
                view.screen = Some(Screen {
                    width: 1280,
                    height: 720,
                    tile_size: 256,
                    cols: 5,
                    rows: 3,
                    tiles: vec![None; 15],
                    first_paint: Default::default(),
                });
                cx.notify();
            });
            window.render_frame(cx);
            let id = ("rdp-viewport", desktop.entity_id());
            let bounds = window.find(id).bounds();
            let inset = space(ShellMetrics::WORKSPACE_MARGIN)
                .to_pixels(window.rem_size())
                .round();
            assert_eq!(bounds.left(), inset);
            assert_eq!(bounds.right(), window.viewport_size().width - inset);
            desktop.update(cx, |view, cx| {
                let shortcut = Keystroke::parse("ctrl-t").unwrap();
                view.capture(window, cx);
                assert!(!view.intercept(&shortcut, window, cx));
                view.enter_fullscreen(window, cx);
                assert!(view.intercept(&shortcut, window, cx));
                assert_eq!(view.effective_display(), DisplayMode::Fit);
            });
            window.render_frame(cx);
            assert_eq!(window.find(id).bounds().size, window.viewport_size());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn fullscreen_hides_tools_and_restores_window_and_display_mode(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let (handle, desktop) =
            crate::ui::windowing::open_test_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Desktop::new(runtime.handle().clone(), window, cx))
            });
        cx.update_window(handle, |_, window, cx| {
            window.activate_window();
            desktop.update(cx, |view, cx| {
                view.status = Status::Active(Stage::Connected);
                view.opening.started -= Duration::from_secs(3);
                view.opening.finished = Some(view.opening.started + Duration::from_secs(1));
                view.display = DisplayMode::Actual;
                view.screen = Some(Screen {
                    width: 1024,
                    height: 768,
                    tile_size: 256,
                    cols: 4,
                    rows: 3,
                    tiles: vec![None; 12],
                    first_paint: Default::default(),
                });
                cx.notify();
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let button = ("rdp-fullscreen", desktop.entity_id());
            assert_eq!(desktop.read(cx).resolution(), Some((1024, 768)));
            assert!(window.find(button).bounds().center().y > window.viewport_size().height / 2.);
            let quality = ("rdp-quality", desktop.entity_id());
            desktop.update(cx, |view, cx| view.capture(window, cx));
            window.click(quality, cx);
            assert!(!desktop.read(cx).focus.is_focused(window));
            let panel = window.find("rdp-quality-panel").bounds();
            assert!(panel.bottom() <= window.find(quality).bounds().top());
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("rdp-quality-panel").is_none());
            assert!(desktop.read(cx).focus.is_focused(window));
            assert!(desktop.read(cx).captured);
            window.click(button, cx);
            assert!(window.is_fullscreen());
            assert!(desktop.read(cx).is_immersive());
            assert!(desktop.read(cx).effective_display() == DisplayMode::Dynamic);
            window.render_frame(cx);
            assert!(window.try_find(button).is_none());
            let surface = window.find(("rdp-viewport", desktop.entity_id())).bounds();
            assert_eq!(surface.size, window.viewport_size());
            assert!(window.try_find("rdp-fullscreen-toolbar").is_none());
            window.hover("rdp-fullscreen-edge", cx);
            let bar = window.find("rdp-fullscreen-toolbar").bounds();
            assert!(bar.size.height < window.rem_size() * 3.);
            #[cfg(target_os = "macos")]
            assert!(bar.top() >= gpui_kit::px(72.));
            window.click(quality, cx);
            window.hover("rdp-quality-panel", cx);
            assert!(window.find("rdp-quality-panel").bounds().top() >= bar.bottom());
            assert!(window.find("rdp-fullscreen-toolbar").visible());
            window.press("escape", cx);
            window.render_frame(cx);
            window.hover("rdp-fullscreen-edge", cx);
            window.click(("rdp-actions", desktop.entity_id()), cx);
            window.hover("popup-menu", cx);
            assert!(window.find("rdp-fullscreen-toolbar").visible());
            assert!(window.find("popup-menu").bounds().top() >= bar.bottom());
            window.press("escape", cx);
        })
        .unwrap();
        // PopupMenu closes through a deferred DismissEvent.
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("popup-menu").is_none());
            window.hover(("rdp-viewport", desktop.entity_id()), cx);
            assert!(window.try_find("rdp-fullscreen-toolbar").is_none());
            window.hover("rdp-fullscreen-edge", cx);
            window.click("rdp-exit-fullscreen", cx);
            assert!(!window.is_fullscreen());
            assert!(!desktop.read(cx).is_immersive());
            assert!(desktop.read(cx).effective_display() == DisplayMode::Actual);

            window.toggle_fullscreen();
            desktop.update(cx, |view, cx| {
                view.enter_fullscreen(window, cx);
                let key = Keystroke::parse("ctrl-alt-escape").unwrap();
                assert!(view.intercept(&key, window, cx));
                assert!(!view.captured);
                assert!(!view.is_immersive());
                assert!(window.is_fullscreen());
                view.enter_fullscreen(window, cx);
                window.toggle_fullscreen();
                view.sync_fullscreen(window, cx);
                assert!(!view.is_immersive());
                assert!(!window.is_fullscreen());
                view.enter_fullscreen(window, cx);
                view.set_active(false, window, cx);
                assert!(!view.is_immersive());
                assert!(!window.is_fullscreen());
            });
        })
        .unwrap();
    }
}

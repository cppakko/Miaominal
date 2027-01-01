//! Device-pixel aligned desktop surfaces shared by the embedded viewers.
mod ime;
mod opening;
mod pointer;
use gpui_kit::{component::scroll::ScrollableElement, prelude::*, *};
pub(in crate::ui) use ime::{Ime, ImeTarget};
pub(in crate::ui) use opening::{opening_error, opening_layer};
#[cfg(feature = "embedded-rdp")]
pub(in crate::ui) use pointer::CustomPointer;
pub(in crate::ui) use pointer::RemotePointer;
use std::sync::Arc;

/// Fullscreen toolbars slide below the native menu and title bars. AppKit
/// can report a zero safe area while both bars are still overlaid.
pub(in crate::ui) struct ToolbarMotion {
    pub top: Pixels,
    pub hit_height: Pixels,
    pub opacity: f32,
    pub mounted: bool,
}

pub(in crate::ui) fn toolbar_motion(
    id: &'static str,
    shown: bool,
    height: Pixels,
    window: &mut Window,
    cx: &App,
) -> ToolbarMotion {
    use super::{
        animation::{OVERLAY_ENTER_DURATION, transient_layer},
        shell_tokens::space,
    };
    let progress = transient_layer(id, shown.then_some(()), OVERLAY_ENTER_DURATION, window, cx)
        .map_or(0., |(_, p)| p);
    let inset = window
        .insets()
        .safe_area
        .top
        .max(px(if cfg!(target_os = "macos") { 72. } else { 6. }));
    let top = inset + space(8.).to_pixels(window.rem_size()) * progress;
    ToolbarMotion {
        top,
        hit_height: if shown { top + height } else { inset + px(6.) },
        opacity: if shown {
            0.16 + 0.84 * progress
        } else {
            progress
        },
        mounted: shown || progress > 0.,
    }
}

#[derive(Clone)]
pub(in crate::ui) struct DesktopImage(Arc<RenderImage>);

impl DesktopImage {
    pub(in crate::ui) fn new(width: u16, height: u16, bgra: Vec<u8>) -> Option<Self> {
        if width == 0
            || height == 0
            || usize::from(width)
                .checked_mul(usize::from(height))?
                .checked_mul(4)?
                != bgra.len()
        {
            return None;
        }
        // GPUI uploads this buffer as BGRA despite the image crate's type name.
        let data = image::RgbaImage::from_raw(width.into(), height.into(), bgra)?;
        Some(Self(Arc::new(RenderImage::new([image::Frame::new(data)]))))
    }
    pub(in crate::ui) fn paint(
        &self,
        clip: Bounds<Pixels>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
    ) -> bool {
        window
            .paint_image(clip, bounds, Default::default(), self.0.clone(), 0, false)
            .is_ok()
    }
    pub(in crate::ui) fn drop_window(self, window: &mut Window) {
        let _ = window.drop_image(self.0);
    }
    pub(in crate::ui) fn drop_app(self, cx: &mut App) {
        cx.drop_image(self.0, None);
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(in crate::ui) enum Scale {
    #[default]
    Fit,
    Actual,
    #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
    Dynamic,
}

#[derive(Clone, Copy)]
pub(in crate::ui) struct Viewport {
    pub(in crate::ui) bounds: Bounds<Pixels>,
    pub(in crate::ui) visible: Bounds<Pixels>,
    origin_device_x: f32,
    origin_device_y: f32,
    image_device_w: f32,
    image_device_h: f32,
    dpi: f32,
    width: u16,
    height: u16,
    #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
    pub(in crate::ui) target: Option<(u16, u16)>,
}
impl Viewport {
    pub(in crate::ui) fn new(
        area: Bounds<Pixels>,
        width: u16,
        height: u16,
        mode: Scale,
        window: &Window,
    ) -> Option<Self> {
        Self::layout(
            area,
            width,
            height,
            mode,
            window.scale_factor(),
            window.content_mask().bounds,
        )
    }

    fn layout(
        area: Bounds<Pixels>,
        width: u16,
        height: u16,
        mode: Scale,
        dpi: f32,
        clip: Bounds<Pixels>,
    ) -> Option<Self> {
        if width == 0 || height == 0 || !dpi.is_finite() || dpi <= 0. {
            return None;
        }
        // Match paint_image's device-pixel snapping. In actual size the area
        // already includes the scroll offset; never add it again on hit-test.
        let device = |v: Pixels| (f32::from(v) * dpi).round();
        let logical = |v: f32| px(v / dpi);
        let w = device(area.size.width);
        let h = device(area.size.height);
        if w <= 0. || h <= 0. {
            return None;
        }
        let scale = if mode == Scale::Actual {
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
        let visible = bounds.intersect(&clip);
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
            #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
            target: (mode == Scale::Dynamic).then_some((w as u16, h as u16)),
        })
    }

    /// Maps a desktop rectangle to device-pixel-snapped logical bounds so adjacent
    /// tiles share the exact same boundary coordinates without 1px seams.
    pub(in crate::ui) fn rect_bounds(self, x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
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

    pub(in crate::ui) fn scale_percent(self) -> u32 {
        (self.dpi * 100.).round().max(100.) as u32
    }

    pub(in crate::ui) fn remote(self, position: Point<Pixels>, clamp: bool) -> Option<(u16, u16)> {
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

pub(in crate::ui) fn scroll_surface(
    area: Stateful<Div>,
    actual: bool,
    pan: &ScrollHandle,
) -> AnyElement {
    let area = area.test_support();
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
                .track_scroll(pan),
        )
        .scrollbar(pan, component::scroll::ScrollbarAxis::Both)
        .into_any_element()
}

pub(in crate::ui) fn pan_key<T: 'static>(
    pan: &ScrollHandle,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    let step = window.line_height() * 3.;
    let zero = Pixels::ZERO;
    let delta = match event.keystroke.key.as_str() {
        "up" => point(zero, step),
        "down" => point(zero, -step),
        "left" => point(step, zero),
        "right" => point(-step, zero),
        _ => return,
    };
    pan.set_offset(pan.offset() + delta);
    window.prevent_default();
    cx.stop_propagation();
    cx.notify();
}

pub(in crate::ui) fn release_key(key: &Keystroke) -> bool {
    key.modifiers.control && key.modifiers.alt && key.key == "escape"
}

/// Release input when focus or visibility changes. Reactivation alone never captures.
pub(in crate::ui) fn observe_capture<T: 'static>(
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<T>,
    release: fn(&mut T, &mut Window, &mut Context<T>),
    deactivate: fn(&mut T, &mut Window, &mut Context<T>),
    visibility: fn(&mut T, bool, &mut Window, &mut Context<T>),
) -> Vec<Subscription> {
    vec![
        cx.on_blur(focus, window, release),
        cx.observe_window_activation(window, move |this, window, cx| {
            if !window.is_window_active() {
                deactivate(this, window, cx);
            }
        }),
        cx.observe_window_visibility(window, move |this, state, window, cx| {
            let visible = state != WindowVisibility::Hidden;
            visibility(this, visible, window, cx);
            if !visible {
                release(this, window, cx);
            }
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::{Bounds, DesktopImage, Scale, Viewport, point, px, size};
    #[test]
    fn fit_excludes_bars_and_clamps_drags() {
        let area = Bounds::new(point(px(4.), px(8.)), size(px(800.), px(600.)));
        for dpi in [1., 1.25, 1.5, 2.] {
            let v = Viewport::layout(area, 1920, 1080, Scale::Fit, dpi, area).unwrap();
            assert_eq!(v.remote(v.bounds.origin, false), Some((0, 0)));
            assert_eq!(v.remote(v.bounds.center(), false), Some((960, 540)));
            assert_eq!(v.remote(area.origin, false), None);
            assert_eq!(
                v.remote(point(px(820.), px(700.)), true),
                Some((1919, 1079))
            );
            let first = v.rect_bounds(0., 0., 1023., 1080.);
            let second = v.rect_bounds(1023., 0., 897., 1080.);
            assert_eq!(first.right(), second.left());
        }
    }

    #[test]
    fn actual_size_uses_device_pixels_and_one_scroll_offset() {
        for dpi in [1., 1.25, 1.5, 2.] {
            let clip = Bounds::new(point(px(0.), px(0.)), size(px(300.), px(250.)));
            let scrolled = Bounds::new(
                point(px(-80.), px(-40.)),
                size(px(1920. / dpi), px(1080. / dpi)),
            );
            let v = Viewport::layout(scrolled, 1920, 1080, Scale::Actual, dpi, clip).unwrap();
            assert_eq!(
                v.remote(point(px(0.), px(0.)), false),
                Some(((80. * dpi) as u16, (40. * dpi) as u16))
            );
            assert_eq!(v.remote(point(px(-20.), px(1.)), false), None);
            assert_eq!(
                v.remote(point(px(-100.), px(-100.)), true),
                v.remote(clip.origin, false)
            );
            assert!(Viewport::layout(clip, 0, 1080, Scale::Fit, dpi, clip).is_none());
        }
        assert!(DesktopImage::new(1, 1, vec![0; 5]).is_none());
    }
}

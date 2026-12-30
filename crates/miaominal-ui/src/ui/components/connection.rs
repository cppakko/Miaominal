//! Connection animation shared by workspace and panel openings. The caller owns progress.
use super::shell_tokens::{ShellColors, ShellMetrics, space};
use crate::ui::{assets::AppIcon, contracts::TabId};
use gpui_kit::component::{IconNamed, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, FontWeight, Hsla, IntoElement,
    PathBuilder, Pixels, Point, SharedString, Styled, Task, TestSupportExt as _,
    TransformationMatrix, Window, canvas, div, fill, point, prelude::*, px, rgb, size,
};
use std::time::{Duration, Instant};

mod error;
#[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
pub(in crate::ui) use error::copy_error_action;
pub(in crate::ui) use error::{copy_error_button, opening_error_details, opening_error_lines};

pub(in crate::ui) const WORKSPACE_SPREAD: Duration = Duration::from_millis(540);
const FAILURE_SETTLED: f32 = 0.64;
const BADGE_START: Duration = Duration::from_millis(185);
const PANE_RADIUS: f32 = 16.0;

#[derive(Clone, Copy)]
struct Timing {
    spread: Duration,
    hold: f32,
    reveal: f32,
}

impl Timing {
    // The first visible frame must precede completion. Even the fastest
    // handshake can no longer have an overlay after this upper bound.
    fn settled(self, finished: Option<Instant>) -> bool {
        finished.is_some_and(|at| {
            at.elapsed()
                >= self.spread + BADGE_START + Duration::from_secs_f32(self.hold + self.reveal)
        })
    }
}

const WORKSPACE: Timing = Timing {
    spread: WORKSPACE_SPREAD,
    hold: 0.58,
    reveal: 0.38,
};

// A panel has no workspace transition to wait for. Keep the logo spring intact.
const PANEL: Timing = Timing {
    spread: Duration::from_millis(160),
    hold: 0.46,
    reveal: 0.26,
};

pub(in crate::ui) struct Progress {
    started: Instant,
    finished: Option<Instant>,
    label: SharedString,
    failed: bool,
    retry: bool,
    timing: Timing,
    surface: Hsla,
    key: &'static str,
}

impl Progress {
    pub(in crate::ui) fn workspace(
        started: Instant,
        finished: Option<Instant>,
        label: impl FnOnce() -> String,
        failed: bool,
        retry: bool,
    ) -> Option<Self> {
        if !failed && WORKSPACE.settled(finished) {
            return None;
        }
        Some(Self {
            started,
            finished,
            label: label().into(),
            failed,
            retry,
            timing: WORKSPACE,
            surface: surface_color(),
            key: "workspace-connecting",
        })
    }

    pub(in crate::ui) fn panel(
        started: Instant,
        finished: Option<Instant>,
        label: impl FnOnce() -> String,
        failed: bool,
        retry: bool,
    ) -> Option<Self> {
        if !failed && PANEL.settled(finished) {
            return None;
        }
        Some(Self {
            started,
            finished,
            label: label().into(),
            failed,
            retry,
            timing: PANEL,
            surface: ShellColors::current().canvas,
            key: "sftp-connecting",
        })
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

struct Visible {
    attempt: Instant,
    first_frame: Instant,
    summary: SharedString,
    label: SharedString,
    previous: Option<SharedString>,
    changed_at: Instant,
    ticker: Option<Task<()>>,
}

struct Frame {
    timing: Timing,
    surface: Hsla,
    summary: SharedString,
    label: SharedString,
    previous: Option<SharedString>,
    elapsed: Duration,
    age: f32,
    change: f32,
    outcome_age: Option<f32>,
    failed: bool,
    reduced: bool,
}

impl Visible {
    fn sample(
        previous: Option<Self>,
        progress: &Progress,
        summary: impl FnOnce() -> String,
        now: Instant,
        reduced: bool,
    ) -> (Option<Frame>, Option<Self>) {
        let previous = previous.filter(|s| s.attempt == progress.started);
        let failed = progress.failed;
        let timing = progress.timing;
        // A failed opening is a persistent page, including in background tabs
        // and with reduced motion. Only success reveals the content below.
        if !failed && progress.finished.is_some() && (previous.is_none() || reduced) {
            return (None, None);
        }
        let label = progress.label.clone();
        let mut state = previous.unwrap_or_else(|| Self {
            attempt: progress.started,
            first_frame: if failed { progress.started } else { now },
            summary: summary().into(),
            label: label.clone(),
            previous: None,
            changed_at: now,
            ticker: None,
        });
        let mut age = now
            .saturating_duration_since(state.first_frame)
            .as_secs_f32();
        if progress.retry {
            // Retry in place. The logo is already visible above the error.
            age += 2.;
        }
        let outcome_age = progress.finished.map(|at| {
            if reduced {
                return FAILURE_SETTLED;
            }
            let start = if progress.retry {
                at
            } else {
                at.max(state.first_frame + timing.spread + BADGE_START)
            };
            now.saturating_duration_since(start).as_secs_f32()
        });
        if !failed && outcome_age.is_some_and(|t| t >= timing.hold + timing.reveal) {
            return (None, None);
        }
        if label != state.label {
            state.previous = Some(std::mem::replace(&mut state.label, label));
            // A stalled renderer may first see the result well after the handshake.
            state.changed_at = progress.finished.unwrap_or(now);
        }
        let change = if reduced
            || state.changed_at < state.first_frame + timing.spread + Duration::from_millis(420)
        {
            1.
        } else {
            smooth(
                now.saturating_duration_since(state.changed_at)
                    .as_secs_f32()
                    / 0.22,
            )
        };
        if change >= 1. {
            state.previous = None;
        }
        let frame = Frame {
            timing,
            surface: progress.surface,
            summary: state.summary.clone(),
            label: state.label.clone(),
            previous: state.previous.clone(),
            age,
            change,
            outcome_age,
            failed,
            reduced,
            elapsed: progress
                .finished
                .unwrap_or(now)
                .saturating_duration_since(progress.started),
        };
        (Some(frame), Some(state))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Mask {
    Square,
    Rounded,
    /// The SFTP page owns the outer canvas that the terminal shell normally supplies.
    Framed,
}

impl Mask {
    fn content_bounds(self, mut bounds: Bounds<Pixels>, window: &Window) -> Bounds<Pixels> {
        if self == Self::Framed {
            // Match the terminal shell's px_2 and the space above the terminal.
            let side = (window.rem_size() * 0.5).min(bounds.size.width * 0.5);
            let top = space(ShellMetrics::WORKSPACE_TOP_INSET)
                .to_pixels(window.rem_size())
                .min(bounds.size.height);
            bounds.origin += point(side, top);
            bounds.size.width -= side * 2.;
            bounds.size.height -= top;
        }
        bounds
    }
}

pub(in crate::ui) fn render(
    id: TabId,
    progress: &Progress,
    summary: impl FnOnce() -> String,
    failure_details: Option<AnyElement>,
    mask: Mask,
    window: &mut Window,
    cx: &App,
) -> Option<AnyElement> {
    let reduced = cx.reduce_motion();
    let frame = window.with_global_id((progress.key, id.raw()).into(), |key, window| {
        window.with_element_state::<Option<Visible>, _>(key, |prior, window| {
            let (frame, mut visible) =
                Visible::sample(prior.flatten(), progress, summary, Instant::now(), reduced);
            if let (Some(frame), Some(state)) = (&frame, &mut visible) {
                if !reduced
                    && (frame.age < frame.timing.spread.as_secs_f32() + 0.82
                        || frame.change < 1.
                        || frame
                            .outcome_age
                            .is_some_and(|age| !frame.failed || age < FAILURE_SETTLED))
                {
                    state.ticker = None;
                    window.request_animation_frame();
                } else if frame.failed {
                    state.ticker = None;
                } else if state.ticker.is_none() {
                    // Do not repaint a whole workspace at display frequency while
                    // waiting for a password, host key, or a slow network.
                    let view = window.current_view();
                    state.ticker = Some(window.spawn(cx, async move |cx| {
                        loop {
                            cx.background_executor()
                                .timer(Duration::from_millis(100))
                                .await;
                            if cx.update(|_, cx| cx.notify(view)).is_err() {
                                break;
                            }
                        }
                    }));
                }
            }
            (frame, visible)
        })
    })?;
    let failed = frame.failed;
    let canvas = canvas(
        move |bounds, window, cx| {
            let bounds = mask.content_bounds(bounds, window);
            let layout = Layout::new(bounds, window, frame.failure_lift());
            let mut text = frame.text(layout, failure_details);
            text.prepaint_as_root(
                bounds.origin,
                bounds.size.map(AvailableSpace::Definite),
                window,
                cx,
            );
            (frame, layout, text)
        },
        move |bounds, (frame, layout, mut text), window, cx| {
            let badge = layout.center + point(layout.mark * 0.378, layout.mark * 0.344);
            let reveal = frame.reveal_radius(bounds, badge);
            if mask == Mask::Framed {
                // Both layers must open from the same point at the same speed.
                let color = ShellColors::current().canvas;
                let radius = space(ShellMetrics::WORKSPACE_RADIUS).to_pixels(window.rem_size());
                if let Some(hole) = reveal {
                    paint_exit(bounds, badge, hole, radius, color, window);
                } else {
                    window.paint_quad(fill(bounds, color).corner_radii(radius));
                }
            }
            let clip = (mask == Mask::Framed).then_some(ContentMask {
                bounds: layout.bounds,
            });
            window.with_content_mask(clip, |window| {
                let radius = if mask == Mask::Square {
                    px(0.)
                } else {
                    px(PANE_RADIUS)
                };
                if let Some(hole) = reveal {
                    paint_exit(layout.bounds, badge, hole, radius, frame.surface, window);
                } else {
                    frame.paint(layout, badge, radius, window, cx);
                    text.paint(window, cx);
                }
            });
        },
    )
    .size_full();
    if failed {
        return Some(
            div()
                .id(("connection-opening-failure", id.raw()))
                .size_full()
                .overflow_y_scroll()
                .occlude()
                .when(mask != Mask::Framed, |layer| layer.bg(progress.surface))
                .child(canvas.min_h(window.rem_size() * 21.).flex_shrink_0())
                .test_support()
                .into_any_element(),
        );
    }
    Some(
        div()
            .id(("connection-opening", id.raw()))
            .size_full()
            .overflow_hidden()
            .child(canvas)
            .test_support()
            .into_any_element(),
    )
}

fn surface_color() -> Hsla {
    let roles = miaominal_settings::current_theme().material.roles;
    rgb(roles.background).into()
}

pub(in crate::ui) fn entry_mask(progress: f32, framed: bool) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mask = if framed { Mask::Framed } else { Mask::Rounded };
            let bounds = mask.content_bounds(bounds, window);
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                paint_entry(bounds, progress, px(PANE_RADIUS), surface_color(), window);
            });
        },
    )
    .size_full()
}

fn disc(window: &mut Window, center: Point<Pixels>, r: Pixels, color: Hsla) {
    if r > px(0.) {
        window.paint_quad(
            fill(Bounds::centered_at(center, size(r * 2., r * 2.)), color).corner_radii(r),
        );
    }
}

fn paint_entry(
    bounds: Bounds<Pixels>,
    progress: f32,
    corner_radius: Pixels,
    surface: Hsla,
    window: &mut Window,
) {
    let center = point(bounds.center().x, bounds.bottom());
    let half_width = bounds.size.width * 0.5;
    let radius = px(f32::from(half_width).hypot(bounds.size.height.into()) * progress);
    disc(window, center, radius, surface);

    // GPUI scissors are rectangular. Restore the canvas outside each arc
    // as soon as the spreading disc reaches that corner.
    let r = corner_radius.min(half_width).min(bounds.size.height * 0.5);
    if r <= px(0.) || radius <= half_width - r {
        return;
    }
    let mut path = PathBuilder::fill();
    for (corner, from, to) in corners(bounds, r) {
        if corner.y == bounds.top()
            && radius < px(f32::from(half_width - r).hypot((bounds.size.height - r).into()))
        {
            continue;
        }
        path.move_to(from);
        path.line_to(corner);
        path.line_to(to);
        path.arc_to(point(r, r), px(0.), false, false, from);
        path.close();
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, ShellColors::current().canvas);
    }
}

fn corners(
    bounds: Bounds<Pixels>,
    r: Pixels,
) -> [(Point<Pixels>, Point<Pixels>, Point<Pixels>); 4] {
    let x = point(r, px(0.));
    let y = point(px(0.), r);
    [
        (
            bounds.top_right(),
            bounds.top_right() - x,
            bounds.top_right() + y,
        ),
        (
            bounds.bottom_right(),
            bounds.bottom_right() - y,
            bounds.bottom_right() - x,
        ),
        (
            bounds.bottom_left(),
            bounds.bottom_left() + x,
            bounds.bottom_left() - y,
        ),
        (bounds.origin, bounds.origin + y, bounds.origin + x),
    ]
}

// Even-odd fill reveals the live workspace underneath the overlay.
fn paint_exit(
    bounds: Bounds<Pixels>,
    center: Point<Pixels>,
    radius: Pixels,
    corner_radius: Pixels,
    surface: Hsla,
    window: &mut Window,
) {
    let mut path = PathBuilder::fill();
    let r = corner_radius
        .min(bounds.size.width * 0.5)
        .min(bounds.size.height * 0.5);
    path.move_to(bounds.origin + point(r, px(0.)));
    for (_, from, to) in corners(bounds, r) {
        path.line_to(from);
        if r > px(0.) {
            path.arc_to(point(r, r), px(0.), false, true, to);
        }
    }
    path.close();
    let left = point(center.x - radius, center.y);
    path.move_to(left);
    path.arc_to(
        point(radius, radius),
        px(0.),
        false,
        true,
        point(center.x + radius, center.y),
    );
    path.arc_to(point(radius, radius), px(0.), false, true, left);
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, surface);
    }
}

#[derive(Clone, Copy)]
struct Layout {
    bounds: Bounds<Pixels>,
    mark: Pixels,
    body: Pixels,
    title: Pixels,
    center: Point<Pixels>,
}

impl Layout {
    fn new(bounds: Bounds<Pixels>, window: &Window, lift: f32) -> Self {
        let rem = window.rem_size();
        let h = bounds.size.height;
        let mark = (h * 0.29).min(bounds.size.width * 0.26).min(rem * 12.);
        let body = (h * 0.032).clamp(rem * 0.88, rem * 1.16);
        let title = (h * 0.044).clamp(rem * 1.08, rem * 1.54);
        let mark = mark * (1. - 0.18 * lift);
        let center = bounds.center()
            - point(
                px(0.),
                (body * 1.9 + title * 1.35) * 0.5 + rem * (5.75 * lift),
            );
        Self {
            bounds,
            mark,
            body,
            title,
            center,
        }
    }
}

impl Frame {
    fn logo_age(&self) -> f32 {
        if self.reduced {
            2.
        } else {
            self.age - self.timing.spread.as_secs_f32()
        }
    }
    fn info_age(&self) -> f32 {
        let normal = self.logo_age() - 0.36;
        // A handshake completing halfway through the lift must not move the logo
        // forward by a frame. Fast connections can start lifting with the badge.
        self.outcome_age.map_or(normal, |age| {
            normal.max(age.min(self.logo_age() - BADGE_START.as_secs_f32()))
        })
    }
    fn opacity(&self) -> f32 {
        if self.failed {
            return 1.;
        }
        1. - smooth((self.outcome_age.unwrap_or(0.) - self.timing.hold + 0.12) / 0.12)
    }

    fn failure_lift(&self) -> f32 {
        if !self.failed {
            return 0.;
        }
        smooth((self.outcome_age.unwrap_or_default() - 0.08) / 0.38)
    }

    fn elapsed_label(&self) -> String {
        format!(
            "{}.{:01}s",
            self.elapsed.as_secs(),
            self.elapsed.subsec_millis() / 100
        )
    }

    fn failure_text(&self, layout: Layout, top: Pixels, details: AnyElement) -> AnyElement {
        let roles = miaominal_settings::current_theme().material.roles;
        let age = self.outcome_age.unwrap_or_default();
        let heading = smooth((age - 0.11) / 0.24);
        let reveal = smooth((age - 0.25) / (FAILURE_SETTLED - 0.25));
        let body = layout.body;
        div()
            .size_full()
            .relative()
            .child(
                v_flex()
                    .absolute()
                    .top(top + body * (1. - heading))
                    .bottom(body)
                    .w_full()
                    .px_4()
                    .items_center()
                    .child(
                        div()
                            .max_w_full()
                            .flex_shrink_0()
                            .truncate()
                            .opacity(heading)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(layout.title)
                            .line_height(layout.title * 1.3)
                            .text_color(rgb(roles.error))
                            .child(self.label.clone()),
                    )
                    .child(
                        h_flex()
                            .max_w_full()
                            .flex_shrink_0()
                            .mt(body * 0.28)
                            .gap(body * 0.5)
                            .opacity(heading)
                            .text_size(body * 0.94)
                            .line_height(body * 1.35)
                            .text_color(rgb(roles.on_surface_variant))
                            .child(div().min_w_0().truncate().child(self.summary.clone()))
                            .child(div().flex_shrink_0().child("·"))
                            .child(div().flex_shrink_0().child(self.elapsed_label())),
                    )
                    .when(reveal > 0., |this| {
                        this.child(
                            v_flex()
                                .w_full()
                                .min_h_0()
                                .mt(body * (1.2 + 0.55 * (1. - reveal)))
                                .items_center()
                                .opacity(reveal)
                                .child(details),
                        )
                    }),
            )
            .into_any_element()
    }

    fn text(&self, layout: Layout, failure_details: Option<AnyElement>) -> AnyElement {
        let t = self.info_age();
        let opacity = self.opacity();
        if t <= 0. || opacity == 0. {
            return div().into_any_element();
        }
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let top = layout.center.y - layout.bounds.top() + layout.mark * 0.5 + layout.body * 0.94;
        // Let a visible progress line fade out before replacing it with the
        // failure heading. A fast refusal can go directly to the new layout.
        if let Some(details) = failure_details
            && (self.previous.is_none() || self.change >= 0.5)
        {
            return self.failure_text(layout, top, details);
        }
        let opacity = if self.failed {
            1. - smooth(self.change * 2.)
        } else {
            opacity
        };
        let supporting = rgb(roles.on_surface_variant);
        let outcome_color = if material.dark { 0x83e8be } else { 0x147555 };
        let row = |label: SharedString, fraction: f32, offset: f32, finished: bool| {
            let y = top + layout.body * 1.86 + layout.title * offset;
            div()
                .absolute()
                .top(y)
                .w_full()
                .px_3()
                .flex()
                .justify_center()
                .items_center()
                .gap(layout.title * 0.56)
                .opacity(opacity * fraction)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(layout.title)
                        .line_height(layout.title * 1.3)
                        .text_color(rgb(if finished {
                            outcome_color
                        } else {
                            roles.on_surface
                        }))
                        .child(label),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(layout.body)
                        .text_color(if finished {
                            rgb(outcome_color)
                        } else {
                            supporting
                        })
                        .child(self.elapsed_label()),
                )
        };
        let tag = smooth(t / 0.29);
        let show = smooth((t - 0.07) / 0.31);
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .absolute()
                    .w_full()
                    .top(top + layout.body * (1. - tag) * 1.5)
                    .px_3()
                    .text_center()
                    .truncate()
                    .text_size(layout.body)
                    .line_height(layout.body * 1.35)
                    .opacity(tag * opacity)
                    .text_color(supporting)
                    .child(self.summary.clone()),
            )
            .when_some(self.previous.clone(), |this, prev| {
                this.child(row(
                    prev,
                    show * (1. - smooth(self.change / 0.7)),
                    -self.change * 1.14,
                    false,
                ))
            })
            .when(!self.failed, |this| {
                this.child(row(
                    self.label.clone(),
                    show * smooth((self.change - 0.3) / 0.7),
                    (1. - show) * 1.28 + (1. - self.change) * 1.14,
                    self.outcome_age.is_some(),
                ))
            })
            .into_any_element()
    }

    fn reveal_radius(&self, bounds: Bounds<Pixels>, center: Point<Pixels>) -> Option<Pixels> {
        let elapsed = self.outcome_age?;
        if self.failed || elapsed <= self.timing.hold {
            return None;
        }
        let dx = (center.x - bounds.left()).max(bounds.right() - center.x);
        let dy = (center.y - bounds.top()).max(bounds.bottom() - center.y);
        let progress = smooth((elapsed - self.timing.hold) / self.timing.reveal);
        Some(px(f32::from(dx).hypot(dy.into()) * progress))
    }

    fn paint(
        &self,
        layout: Layout,
        badge: Point<Pixels>,
        radius: Pixels,
        window: &mut Window,
        cx: &App,
    ) {
        let bounds = layout.bounds;
        let age = self.logo_age();
        if age < 0. && !self.failed {
            paint_entry(
                bounds,
                smooth(self.age / self.timing.spread.as_secs_f32()),
                radius,
                self.surface,
                window,
            );
            return;
        }
        let elapsed = self.outcome_age.unwrap_or(0.);
        window.paint_quad(fill(bounds, self.surface).corner_radii(radius));
        let lift = smooth(self.info_age() / 0.35);
        let enter = 1. - (1. - age / 0.245).clamp(0., 1.).powi(3);
        let decay = (-6.8 * (age - 0.074).max(0.)).exp();
        let spring = ((age - 0.074) * 19.1).sin() * decay;
        let (nod, shake) = if self.failed {
            // Two short lateral oscillations, settling as the details appear.
            let t = (elapsed / 0.38).min(1.);
            (
                0.,
                -0.08 * (t * std::f32::consts::TAU * 2.).sin() * (1. - t).powi(2),
            )
        } else {
            ((elapsed * 18.).sin() * (-elapsed * 6.).exp(), 0.)
        };
        let stretch = 1. + 0.207 * ((age - 0.081) * 20.7).sin() * decay - 0.102 * nod;
        let w = layout.mark * enter * (0.9 + 0.1 * lift) * (1. + 0.146 * spring - 0.042 * nod);
        let center = point(
            layout.center.x + layout.mark * shake,
            bounds.center().y + (layout.center.y - bounds.center().y) * lift
                - layout.mark * (0.075 * spring - 0.038 * nod),
        );
        let alpha = self.opacity();
        if w > px(1.) && alpha > 0. {
            paint_logo(
                window,
                cx,
                center,
                layout.mark,
                w,
                stretch,
                (self.surface, alpha),
            );
        }
        if elapsed > 0.05 {
            let badge = badge + point(layout.mark * shake, px(0.));
            paint_badge(
                window,
                badge,
                layout.mark * 0.164,
                elapsed - 0.05,
                self.failed,
                self.surface,
            );
        }
    }
}

fn paint_logo(
    window: &mut Window,
    cx: &App,
    center: Point<Pixels>,
    mark: Pixels,
    w: Pixels,
    stretch: f32,
    (surface, alpha): (Hsla, f32),
) {
    // Pre-blend both colors against the same backdrop. Lowering each
    // layer's alpha separately leaks the glyph backing through the SVG.
    let fade = |color| gpui_kit::Rgba::from(surface).blend(rgb(color).opacity(alpha));
    // Keep a single atlas tile per layout. The original SVG silhouette
    // spans 65.8% of its viewBox, with transparent terminal glyphs.
    let side = mark / 0.658;
    let base = Bounds::centered_at(center, size(side, side));
    let zoom = w / mark;
    let factor = window.scale_factor();
    let transform = TransformationMatrix::unit()
        .translate(center.scale(factor))
        .scale(size(zoom / stretch, zoom * stretch))
        .translate(center.scale(-factor));
    let glyph = center + point(w * (-0.107 / stretch), w * (0.14 * stretch));
    window.paint_quad(fill(
        Bounds::centered_at(glyph, size(w * (0.46 / stretch), w * (0.30 * stretch))),
        fade(0xe9f7fe),
    ));
    if let Err(error) = window.paint_svg(
        base,
        AppIcon::Miaominal.path(),
        None,
        transform,
        fade(0x52668b).into(),
        cx,
    ) {
        log::debug!("Miaominal logo: {error}");
    }
}

pub(in crate::ui) fn reconnect_failure_mark() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, cx| {
            let mark = bounds.size.width * 0.93;
            let center = bounds.center() - point(mark * 0.04, mark * 0.02);
            paint_logo(window, cx, center, mark, mark, 1., (surface_color(), 1.));
            let roles = miaominal_settings::current_theme().material.roles;
            paint_badge(
                window,
                center + point(mark * 0.367, mark * 0.344),
                mark * 0.214,
                FAILURE_SETTLED,
                true,
                rgb(roles.surface_container_high).into(),
            );
        },
    )
    .size_full()
}

fn paint_badge(
    window: &mut Window,
    center: Point<Pixels>,
    radius: Pixels,
    age: f32,
    failed: bool,
    surface: Hsla,
) {
    let scale = smooth(age / 0.16)
        * (1. + 0.18 * ((age - 0.09) * 20.).sin() * (-8. * (age - 0.09).max(0.)).exp());
    let r = radius * scale;
    disc(window, center, r * 1.12, surface);
    let (background, ink) = if failed {
        let roles = miaominal_settings::current_theme().material.roles;
        (roles.error, roles.on_error)
    } else {
        (0x82ebbe, 0x0b4235)
    };
    disc(window, center, r, rgb(background).into());
    let trace = smooth((age - 0.045) / 0.235);
    if trace == 0. {
        return;
    }
    let mut path = PathBuilder::stroke(r * 0.176);
    let at = |x: f32, y: f32| center + point(r * x, r * y);
    if failed {
        for (direction, start) in [(1., 0.), (-1., 0.45)] {
            if trace > start {
                let end = 0.74 * ((trace - start) / 0.55).min(1.) - 0.37;
                path.move_to(at(-0.37 * direction, -0.37));
                path.line_to(at(end * direction, end));
            }
        }
    } else {
        let a = (trace / 0.36).min(1.);
        let b = ((trace - 0.36) / 0.64).max(0.);
        path.move_to(at(-0.426, 0.015));
        path.line_to(at(-0.426 + 0.284 * a, 0.015 + 0.29 * a));
        if b > 0. {
            path.line_to(at(-0.142 + 0.602 * b, 0.305 - 0.653 * b));
        }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, rgb(ink));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connecting() -> Progress {
        Progress::workspace(Instant::now(), None, || "Connecting".into(), false, false).unwrap()
    }

    #[test]
    fn fast_success_skips_unseen_stages_and_freezes_elapsed_time() {
        let mut progress = connecting();
        let start = progress.started;
        let (_, visible) = Visible::sample(None, &progress, || "host".into(), start, false);
        progress.label = "Connected".into();
        progress.finished = Some(start + Duration::from_millis(35));
        let (frame, visible) = Visible::sample(
            visible,
            &progress,
            || unreachable!(),
            start + Duration::from_secs(1),
            false,
        );
        let frame = frame.unwrap();
        assert_eq!(frame.elapsed, Duration::from_millis(35));
        assert_eq!(frame.label.as_ref(), progress.label.as_ref());
        assert!(frame.previous.is_none());
        assert!(frame.outcome_age.unwrap() > 0.);
        assert!(!frame.failed);
        let (frame, state) = Visible::sample(
            visible,
            &progress,
            || unreachable!(),
            start + Duration::from_secs(2),
            false,
        );
        assert!(frame.is_none() && state.is_none());
    }

    #[test]
    fn failure_stays_on_the_opening_page_with_frozen_elapsed_time() {
        for delay in [35, 4000] {
            let mut progress = connecting();
            let start = progress.started;
            let (_, visible) = Visible::sample(None, &progress, || "host".into(), start, false);
            let elapsed = Duration::from_millis(delay);
            progress.finished = Some(start + elapsed);
            progress.failed = true;
            progress.label = "Failed".into();
            let now = start + Duration::from_millis(delay.max(725) + 340);
            let (frame, visible) =
                Visible::sample(visible, &progress, || unreachable!(), now, false);
            let frame = frame.unwrap();
            assert!(frame.failed);
            assert_eq!(frame.elapsed, elapsed);
            assert_eq!(frame.label.as_ref(), "Failed");
            assert!(frame.previous.is_none());
            assert_eq!(frame.opacity(), 1.);
            let end = now + Duration::from_secs(10);
            let (frame, _) = Visible::sample(visible, &progress, || unreachable!(), end, false);
            let frame = frame.unwrap();
            assert_eq!(frame.opacity(), 1.);
            assert_eq!(frame.failure_lift(), 1.);
            assert_eq!(frame.elapsed, elapsed);
            // The state may be gone when returning to a background tab.
            let (frame, _) = Visible::sample(None, &progress, || "host".into(), end, false);
            assert_eq!(frame.unwrap().failure_lift(), 1.);
        }
    }

    #[test]
    fn immediate_failure_without_a_previous_frame_still_shows_the_error_page() {
        let mut progress = connecting();
        progress.failed = true;
        progress.label = "Failed".into();
        progress.finished = Some(progress.started);
        let (frame, _) =
            Visible::sample(None, &progress, || "host".into(), progress.started, false);
        assert!(frame.unwrap().failed);
    }

    #[test]
    fn long_wait_does_not_advance_without_an_event_and_retry_starts_clean() {
        let mut progress = connecting();
        let start = progress.started;
        let now = start + Duration::from_secs(30);
        let (_, visible) = Visible::sample(None, &progress, || "host".into(), start, false);
        let (frame, visible) = Visible::sample(visible, &progress, || unreachable!(), now, false);
        let frame = frame.unwrap();
        assert_eq!(frame.elapsed.as_secs(), 30);
        assert!(frame.outcome_age.is_none());
        progress.label = "Authenticating".into();
        let (next, visible) = Visible::sample(visible, &progress, || unreachable!(), now, false);
        let next = next.unwrap();
        assert_eq!(next.previous, Some(frame.label));
        assert_eq!(next.label.as_ref(), progress.label.as_ref());
        assert_eq!(next.change, 0.);
        progress.started = now;
        let (retry, _) = Visible::sample(visible, &progress, || "retry".into(), now, false);
        let retry = retry.unwrap();
        assert_eq!(retry.summary.as_ref(), "retry");
        assert_eq!(retry.elapsed, Duration::ZERO);
        assert!(retry.previous.is_none());
    }

    #[test]
    fn reduced_motion_opens_the_shell_or_shows_the_static_error_page() {
        for failed in [false, true] {
            let mut progress = connecting();
            let now = progress.started;
            let (frame, visible) = Visible::sample(None, &progress, || "host".into(), now, true);
            assert!(frame.unwrap().info_age() > 1.);
            progress.failed = failed;
            progress.finished = Some(now);
            let (frame, state) = Visible::sample(visible, &progress, || unreachable!(), now, true);
            if failed {
                let frame = frame.unwrap();
                assert_eq!(frame.failure_lift(), 1.);
                assert!(frame.failed);
            } else {
                assert!(frame.is_none() && state.is_none());
            }
        }
    }

    #[test]
    fn panel_waits_for_the_first_listing_and_skips_unseen_success() {
        let start = Instant::now();
        let mut progress =
            Progress::panel(start, None, || "Connecting SFTP".into(), false, false).unwrap();
        let (_, visible) = Visible::sample(None, &progress, || "host".into(), start, false);
        let now = start + Duration::from_secs(2);
        let (frame, visible) = Visible::sample(visible, &progress, || unreachable!(), now, false);
        assert!(frame.unwrap().outcome_age.is_none());
        progress.finished = Some(now);
        progress.label = "Connected".into();
        let (frame, visible) = Visible::sample(visible, &progress, || unreachable!(), now, false);
        assert_eq!(frame.unwrap().outcome_age, Some(0.));
        let end = now + Duration::from_millis(750);
        let (frame, _) = Visible::sample(visible, &progress, || unreachable!(), end, false);
        assert!(frame.is_none());
        let (frame, _) = Visible::sample(None, &progress, || unreachable!(), now, false);
        assert!(frame.is_none());
    }

    #[gpui_kit::test]
    fn ssh_exit_is_scoped_to_visible_tabs_and_does_not_replay(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{Context, Render, test::TestWindowExt as _};
        struct Probe {
            step: usize,
            progress: Progress,
        }
        impl Render for Probe {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                if self.step != 0 && self.step != 3 {
                    let overlay = super::render(
                        TabId::new(1),
                        &self.progress,
                        || "host".into(),
                        None,
                        Mask::Square,
                        window,
                        cx,
                    );
                    assert_eq!(overlay.is_some(), matches!(self.step, 1 | 2));
                }
                // The second tab was already connected when it was first shown.
                let mut other = connecting();
                other.label = "Connected".into();
                other.finished = Some(other.started);
                assert!(
                    super::render(
                        TabId::new(2),
                        &other,
                        || unreachable!(),
                        None,
                        Mask::Square,
                        window,
                        cx
                    )
                    .is_none()
                );
                div()
            }
        }
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|_, _| Probe {
            step: 0,
            progress: connecting(),
        });
        for step in 1..=4 {
            cx.update(|window, cx| {
                view.update(cx, |probe, cx| {
                    probe.step = step;
                    if step == 2 {
                        probe.progress.label = "Connected".into();
                        probe.progress.finished = Some(Instant::now());
                    }
                    cx.notify();
                });
                window.render_frame(cx);
            });
        }
    }
}

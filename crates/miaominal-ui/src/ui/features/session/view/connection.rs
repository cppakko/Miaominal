//! The SSH worker owns progress. The pane only animates stages it actually saw.
use super::super::controller::SshProgress;
use crate::ui::{assets::AppIcon, contracts::TabId};
use gpui_kit::component::IconNamed;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, FontWeight, Hsla, IntoElement, PathBuilder, Pixels,
    Point, SharedString, Styled, Task, TransformationMatrix, Window, canvas, div, fill, point,
    prelude::*, px, rgb, size,
};
use std::time::{Duration, Instant};

pub(in crate::ui) const SSH_SPREAD: Duration = Duration::from_millis(540);
const CHECK_HOLD: f32 = 0.58;
const REVEAL: f32 = 0.38;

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
    summary: SharedString,
    label: SharedString,
    previous: Option<SharedString>,
    elapsed: Duration,
    age: f32,
    change: f32,
    success: Option<f32>,
    reduced: bool,
}

impl Visible {
    fn sample(
        previous: Option<Self>,
        progress: &SshProgress,
        summary: impl FnOnce() -> String,
        now: Instant,
        reduced: bool,
    ) -> (Option<Frame>, Option<Self>) {
        let previous = previous.filter(|s| s.attempt == progress.started);
        // A tab first visited after connecting must go straight to the terminal.
        if progress.connected.is_some() && (previous.is_none() || reduced) {
            return (None, None);
        }
        let label = SharedString::from(progress.label());
        let mut state = previous.unwrap_or_else(|| Self {
            attempt: progress.started,
            first_frame: now,
            summary: summary().into(),
            label: label.clone(),
            previous: None,
            changed_at: now,
            ticker: None,
        });
        let age = now
            .saturating_duration_since(state.first_frame)
            .as_secs_f32();
        let success = progress.connected.map(|at| {
            // Fast handshakes may finish during the reveal. Never replay skipped
            // phases, and never delay the actual shell or its input handling.
            let start = at.max(state.first_frame + SSH_SPREAD + Duration::from_millis(185));
            now.saturating_duration_since(start).as_secs_f32()
        });
        if success.is_some_and(|t| t >= CHECK_HOLD + REVEAL) {
            return (None, None);
        }
        if label != state.label {
            state.previous = Some(std::mem::replace(&mut state.label, label));
            // A stalled renderer may first see success well after the handshake.
            state.changed_at = progress.connected.unwrap_or(now);
        }
        let change = if reduced
            || state.changed_at < state.first_frame + SSH_SPREAD + Duration::from_millis(420)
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
            summary: state.summary.clone(),
            label: state.label.clone(),
            previous: state.previous.clone(),
            age,
            change,
            success,
            reduced,
            elapsed: progress
                .connected
                .unwrap_or(now)
                .saturating_duration_since(progress.started),
        };
        (Some(frame), Some(state))
    }
}

pub(super) fn render(
    id: TabId,
    progress: &SshProgress,
    summary: impl FnOnce() -> String,
    rounded: bool,
    window: &mut Window,
    cx: &App,
) -> Option<AnyElement> {
    let reduced = cx.reduce_motion();
    let frame = window.with_global_id(("ssh-connecting", id.raw()).into(), |key, window| {
        window.with_element_state::<Option<Visible>, _>(key, |prior, window| {
            let (frame, mut visible) =
                Visible::sample(prior.flatten(), progress, summary, Instant::now(), reduced);
            if let (Some(frame), Some(state)) = (&frame, &mut visible) {
                if !reduced
                    && (frame.age < SSH_SPREAD.as_secs_f32() + 0.82
                        || frame.change < 1.
                        || frame.success.is_some())
                {
                    state.ticker = None;
                    window.request_animation_frame();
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
    Some(
        div()
            .size_full()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let layout = Layout::new(bounds, window);
                        let mut text = frame.text(layout);
                        text.prepaint_as_root(
                            bounds.origin,
                            bounds.size.map(AvailableSpace::Definite),
                            window,
                            cx,
                        );
                        (frame, layout, text)
                    },
                    move |bounds, (frame, layout, mut text), window, cx| {
                        frame.paint(bounds, layout, rounded, window, cx);
                        text.paint(window, cx);
                    },
                )
                .size_full(),
            )
            .into_any_element(),
    )
}

fn surface_color() -> Hsla {
    let roles = miaominal_settings::current_theme().material.roles;
    rgb(roles.background).into()
}

pub(in crate::ui) fn ssh_entry_mask(progress: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            paint_entry(bounds, progress, window);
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

fn paint_entry(bounds: Bounds<Pixels>, progress: f32, window: &mut Window) {
    let center = point(bounds.center().x, bounds.bottom());
    let radius = f32::from(bounds.size.width * 0.5).hypot(bounds.size.height.into());
    disc(window, center, px(radius * progress), surface_color());
}

// Even-odd fill cuts a real hole in the overlay: the live terminal is already
// painted underneath. The pane's content mask clips the outer arcs.
fn paint_exit(
    bounds: Bounds<Pixels>,
    center: Point<Pixels>,
    progress: f32,
    rounded: bool,
    window: &mut Window,
) {
    let dx = (center.x - bounds.left()).max(bounds.right() - center.x);
    let dy = (center.y - bounds.top()).max(bounds.bottom() - center.y);
    let radius = px(f32::from(dx).hypot(dy.into()) * progress);
    let mut path = PathBuilder::fill();
    let r = if rounded {
        px(16.).min(dx * 0.5).min(dy * 0.5)
    } else {
        px(0.)
    };
    let x = point(r, px(0.));
    let y = point(px(0.), r);
    path.move_to(bounds.origin + x);
    for (corner, from, to) in [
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
    ] {
        path.line_to(from);
        if rounded {
            path.curve_to(to, corner);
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
        window.paint_path(path, surface_color());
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
    fn new(bounds: Bounds<Pixels>, window: &Window) -> Self {
        let rem = window.rem_size();
        let h = bounds.size.height;
        let mark = (h * 0.29).min(bounds.size.width * 0.26).min(rem * 12.);
        let body = (h * 0.032).clamp(rem * 0.88, rem * 1.16);
        let title = (h * 0.044).clamp(rem * 1.08, rem * 1.54);
        let center = bounds.center() - point(px(0.), (body * 1.9 + title * 1.35) * 0.5);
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
            self.age - SSH_SPREAD.as_secs_f32()
        }
    }
    fn info_age(&self) -> f32 {
        let normal = self.logo_age() - 0.36;
        // A handshake completing halfway through the lift must not move the logo
        // forward by a frame. Fast connections can start lifting with the check.
        self.success.map_or(normal, |success| {
            normal.max(success.min(self.logo_age() - 0.185))
        })
    }
    fn opacity(&self) -> f32 {
        1. - smooth((self.success.unwrap_or(0.) - CHECK_HOLD + 0.12) / 0.12)
    }

    fn text(&self, layout: Layout) -> AnyElement {
        let t = self.info_age();
        let opacity = self.opacity();
        if t <= 0. || opacity == 0. {
            return div().into_any_element();
        }
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let top = layout.center.y - layout.bounds.top() + layout.mark * 0.5 + layout.body * 0.94;
        let supporting = rgb(roles.on_surface_variant);
        let success = if material.dark { 0x83e8be } else { 0x147555 };
        let row = |label: SharedString, fraction: f32, offset: f32, ready: bool| {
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
                        .text_color(rgb(if ready { success } else { roles.on_surface }))
                        .child(label),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(layout.body)
                        .text_color(if ready { rgb(success) } else { supporting })
                        .child(format!(
                            "{}.{:01}s",
                            self.elapsed.as_secs(),
                            self.elapsed.subsec_millis() / 100
                        )),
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
            .child(row(
                self.label.clone(),
                show * smooth((self.change - 0.3) / 0.7),
                (1. - show) * 1.28 + (1. - self.change) * 1.14,
                self.success.is_some(),
            ))
            .into_any_element()
    }

    fn paint(
        &self,
        bounds: Bounds<Pixels>,
        layout: Layout,
        rounded: bool,
        window: &mut Window,
        cx: &App,
    ) {
        let age = self.logo_age();
        if age < 0. {
            paint_entry(bounds, smooth(self.age / SSH_SPREAD.as_secs_f32()), window);
            return;
        }
        let badge = layout.center + point(layout.mark * 0.378, layout.mark * 0.344);
        let success = self.success.unwrap_or(0.);
        if success > CHECK_HOLD {
            paint_exit(
                bounds,
                badge,
                smooth((success - CHECK_HOLD) / REVEAL),
                rounded,
                window,
            );
            return;
        }
        window.paint_quad(fill(bounds, surface_color()).corner_radii(px(if rounded {
            16.
        } else {
            0.
        })));
        let lift = smooth(self.info_age() / 0.35);
        let enter = 1. - (1. - age / 0.245).clamp(0., 1.).powi(3);
        let decay = (-6.8 * (age - 0.074).max(0.)).exp();
        let spring = ((age - 0.074) * 19.1).sin() * decay;
        let nod = (success * 18.).sin() * (-success * 6.).exp();
        let stretch = 1. + 0.207 * ((age - 0.081) * 20.7).sin() * decay - 0.102 * nod;
        let w = layout.mark * enter * (0.9 + 0.1 * lift) * (1. + 0.146 * spring - 0.042 * nod);
        let center = point(
            layout.center.x,
            bounds.center().y + (layout.center.y - bounds.center().y) * lift
                - layout.mark * (0.075 * spring - 0.038 * nod),
        );
        let alpha = self.opacity();
        if w > px(1.) && alpha > 0. {
            // Pre-blend both colors against the same backdrop. Lowering each
            // layer's alpha separately leaks the glyph backing through the SVG.
            let fade =
                |color| gpui_kit::Rgba::from(surface_color()).blend(rgb(color).opacity(alpha));
            // Keep a single atlas tile per layout. The original SVG silhouette
            // spans 65.8% of its viewBox, with transparent terminal glyphs.
            let side = layout.mark / 0.658;
            let base = Bounds::centered_at(center, size(side, side));
            let zoom = w / layout.mark;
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
        if success > 0.05 {
            paint_check(window, badge, layout.mark * 0.164, success - 0.05);
        }
    }
}

fn paint_check(window: &mut Window, center: Point<Pixels>, radius: Pixels, age: f32) {
    let scale = smooth(age / 0.16)
        * (1. + 0.18 * ((age - 0.09) * 20.).sin() * (-8. * (age - 0.09).max(0.)).exp());
    let r = radius * scale;
    disc(window, center, r * 1.12, surface_color());
    disc(window, center, r, rgb(0x82ebbe).into());
    let trace = smooth((age - 0.045) / 0.235);
    if trace == 0. {
        return;
    }
    let mut path = PathBuilder::stroke(r * 0.176);
    let at = |x: f32, y: f32| center + point(r * x, r * y);
    let a = (trace / 0.36).min(1.);
    let b = ((trace - 0.36) / 0.64).max(0.);
    path.move_to(at(-0.426, 0.015));
    path.line_to(at(-0.426 + 0.284 * a, 0.015 + 0.29 * a));
    if b > 0. {
        path.line_to(at(-0.142 + 0.602 * b, 0.305 - 0.653 * b));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, rgb(0x0b4235));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use miaominal_ssh::SessionPhase;

    #[test]
    fn fast_success_skips_unseen_stages_and_freezes_elapsed_time() {
        let mut progress = SshProgress::new();
        let start = progress.started;
        let (_, visible) = Visible::sample(None, &progress, || "host".into(), start, false);
        progress.connected = Some(start + Duration::from_millis(35));
        let (frame, visible) = Visible::sample(
            visible,
            &progress,
            || unreachable!(),
            start + Duration::from_secs(1),
            false,
        );
        let frame = frame.unwrap();
        assert_eq!(frame.elapsed, Duration::from_millis(35));
        assert_eq!(frame.label.as_ref(), progress.label());
        assert!(frame.previous.is_none());
        assert!(frame.success.unwrap() > 0.);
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
    fn long_wait_does_not_advance_without_an_event_and_retry_starts_clean() {
        let mut progress = SshProgress::new();
        let start = progress.started;
        let now = start + Duration::from_secs(30);
        let (_, visible) = Visible::sample(None, &progress, || "host".into(), start, false);
        let (frame, visible) = Visible::sample(visible, &progress, || unreachable!(), now, false);
        let frame = frame.unwrap();
        assert_eq!(frame.elapsed.as_secs(), 30);
        assert!(frame.success.is_none());
        progress.stage.phase = SessionPhase::WaitingForAuthentication;
        let (next, visible) = Visible::sample(visible, &progress, || unreachable!(), now, false);
        let next = next.unwrap();
        assert_eq!(next.previous, Some(frame.label));
        assert_eq!(next.label.as_ref(), progress.label());
        assert_eq!(next.change, 0.);
        progress.started = now;
        let (retry, _) = Visible::sample(visible, &progress, || "retry".into(), now, false);
        let retry = retry.unwrap();
        assert_eq!(retry.summary.as_ref(), "retry");
        assert_eq!(retry.elapsed, Duration::ZERO);
        assert!(retry.previous.is_none());
    }

    #[test]
    fn reduced_motion_shows_progress_and_releases_the_terminal_immediately() {
        let mut progress = SshProgress::new();
        let now = progress.started;
        let (frame, visible) = Visible::sample(None, &progress, || "host".into(), now, true);
        assert!(frame.unwrap().info_age() > 1.);
        progress.connected = Some(now);
        let (frame, state) = Visible::sample(visible, &progress, || unreachable!(), now, true);
        assert!(frame.is_none() && state.is_none());
    }

    #[gpui_kit::test]
    fn ssh_exit_is_scoped_to_visible_tabs_and_does_not_replay(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{Context, Render, test::TestWindowExt as _};
        struct Probe {
            step: usize,
            progress: SshProgress,
        }
        impl Render for Probe {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                if self.step != 0 && self.step != 3 {
                    let overlay = super::render(
                        TabId::new(1),
                        &self.progress,
                        || "host".into(),
                        false,
                        window,
                        cx,
                    );
                    assert_eq!(overlay.is_some(), matches!(self.step, 1 | 2));
                }
                // The second tab was already connected when it was first shown.
                let mut other = SshProgress::new();
                other.connected = Some(other.started);
                assert!(
                    super::render(TabId::new(2), &other, || unreachable!(), false, window, cx)
                        .is_none()
                );
                div()
            }
        }
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|_, _| Probe {
            step: 0,
            progress: SshProgress::new(),
        });
        for step in 1..=4 {
            cx.update(|window, cx| {
                view.update(cx, |probe, cx| {
                    probe.step = step;
                    if step == 2 {
                        probe.progress.connected = Some(Instant::now());
                    }
                    cx.notify();
                });
                window.render_frame(cx);
            });
        }
    }
}

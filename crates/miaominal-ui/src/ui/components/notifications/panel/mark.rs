//! The card clips both the status disc and its glyph. Draw only the visible arc so
//! the rectangular GPUI scissor does not square off the card's bottom-right corner.
use super::*;
use gpui_kit::{LineCap, PathBuilder, PathStyle, canvas, point};

pub(super) fn corner(
    sync: bool,
    sent: bool,
    busy: bool,
    color: Hsla,
    error: u32,
) -> impl IntoElement {
    let tint = if sent || sync || busy {
        color
    } else {
        rgb(error).into()
    };
    let kind = if busy {
        0
    } else if sent {
        1
    } else if sync {
        2
    } else {
        3
    };
    div()
        .absolute()
        .right_0()
        .bottom_0()
        .overflow_hidden()
        .with_animation(
            ("notification-mark", kind as usize),
            Animation::new(Duration::from_millis(340)).with_easing(ease_out_quint()),
            move |el, t| {
                el.opacity(t)
                    .w(space(114. * (0.78 + 0.22 * t)))
                    .h(space(79.8 * (0.78 + 0.22 * t)))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                let unit = bounds.size.width / 120.;
                                let p = |x: f32, y: f32| bounds.origin + point(unit * x, unit * y);
                                let mut disc = PathBuilder::fill();
                                let big = point(unit * 74., unit * 74.);
                                let small = point(unit * 17., unit * 17.);
                                disc.move_to(p(0.68, 84.));
                                disc.arc_to(big, px(0.), false, true, p(120., 16.03));
                                disc.line_to(p(120., 67.));
                                disc.arc_to(small, px(0.), false, true, p(103., 84.));
                                disc.close();
                                if let Ok(shape) = disc.build() {
                                    window.paint_path(shape, tint.opacity(0.17));
                                }
                                let mut glyph = PathBuilder::stroke(unit * 10.5);
                                if let PathStyle::Stroke(stroke) = &mut glyph.style {
                                    stroke.line_cap = LineCap::Round;
                                }
                                let mut line = |x: f32, y: f32, u: f32, v: f32, progress: f32| {
                                    if progress > 0. {
                                        glyph.move_to(p(x, y));
                                        glyph.line_to(p(
                                            x + (u - x) * progress,
                                            y + (v - y) * progress,
                                        ));
                                    }
                                };
                                let a = (t * 1.75).min(1.);
                                let b = ((t - 0.4) / 0.6).max(0.);
                                if busy {
                                    glyph.move_to(p(40., 68.));
                                    glyph.arc_to(
                                        point(unit * 26., unit * 26.),
                                        px(0.),
                                        true,
                                        true,
                                        p(85., 86.),
                                    );
                                } else if sent {
                                    line(35., 60., 62., 84., a);
                                    line(62., 84., 105., 39., b);
                                } else if sync {
                                    line(50., 43., 50., 96., a);
                                    line(82., 43., 82., 96., b);
                                } else {
                                    line(39., 40., 94., 95., a);
                                    line(94., 40., 39., 95., b);
                                }
                                if let Ok(shape) = glyph.build() {
                                    window.paint_path(shape, tint);
                                }
                            },
                        )
                        .size_full(),
                    )
            },
        )
}

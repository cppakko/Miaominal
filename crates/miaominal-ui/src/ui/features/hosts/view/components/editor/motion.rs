use super::EditorSection;
use crate::ui::components::shell_tokens::space;
use gpui_kit::{
    AnyElement, App, Div, ScrollHandle, Window, base::MotionReveal, component::v_flex, div,
    prelude::*,
};
use std::time::{Duration, Instant};

const DURATION: Duration = Duration::from_millis(240);
const FIELD_DELAY: f32 = 0.17;
const RISE: f32 = 12.;

#[derive(Default)]
pub(super) struct SectionFields(Vec<AnyElement>);

impl FluentBuilder for SectionFields {}

impl ParentElement for SectionFields {
    fn extend(&mut self, children: impl IntoIterator<Item = AnyElement>) {
        self.0.extend(children);
    }
}

fn smooth(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}

#[derive(Default, Clone, Copy)]
pub(super) struct SectionFrame {
    height: f32,
    pub(super) rotation: f32,
    progress: f32,
}

impl SectionFrame {
    fn field(self, index: usize, count: usize) -> f32 {
        let delay = FIELD_DELAY.min(0.5 / count.saturating_sub(1).max(1) as f32);
        let span = 1. - delay * (count - 1) as f32;
        smooth(((self.progress - delay * index as f32) / span).clamp(0., 1.))
    }

    pub(super) fn panel(
        self,
        id: &'static str,
        expanded: bool,
        fields: impl FnOnce() -> SectionFields,
        cx: &App,
    ) -> Option<Div> {
        if !expanded && self.height == 0. {
            return None;
        }
        let fields = fields().0;
        let count = fields.len();
        let content =
            v_flex()
                .w_full()
                .gap_3()
                .pb_3()
                .children(fields.into_iter().enumerate().map(|(index, field)| {
                    let alpha = self.field(index, count);
                    div()
                        .w_full()
                        .relative()
                        .top(space(RISE * (1. - alpha)))
                        .opacity(alpha)
                        .child(field)
                }));
        // MotionReveal measures at zero on entry, then clips to the actual
        // height, including wrapped tags, jump hosts and environment rows.
        if cx.reduce_motion() {
            return Some(content);
        }
        Some(
            div()
                .relative()
                .w_full()
                .child(MotionReveal::new(
                    (gpui_kit::ElementId::from(id), "reveal"),
                    self.height,
                    content.into_any_element(),
                ))
                .when(!expanded, |panel| {
                    panel.child(div().absolute().inset_0().block_mouse_except_scroll())
                }),
        )
    }
}

// Retarget the whole accordion from the last painted frame. Both sections
// share a clock so their heights trade places without a dip between them.
#[derive(Default)]
struct SectionMotion {
    target: Option<EditorSection>,
    from: [SectionFrame; EditorSection::COUNT],
    current: [SectionFrame; EditorSection::COUNT],
    started: Option<Instant>,
    duration: Duration,
}

impl SectionMotion {
    fn advance(&mut self, target: Option<EditorSection>, now: Instant, reduced: bool) {
        let open = target.map(|kind| kind as usize);
        if self.target != target {
            self.target = target;
            self.from = self.current;
            // A reversal only travels the remaining distance. Keep enough
            // time for the last field to fade even when height is nearly full.
            let distance = self
                .from
                .iter()
                .enumerate()
                .map(|(i, frame)| {
                    if Some(i) == open {
                        1. - frame.height.min(frame.progress)
                    } else {
                        frame.height.max(frame.progress)
                    }
                })
                .fold(0., f32::max);
            self.duration = DURATION.mul_f32(distance.sqrt());
            self.started = Some(now);
        }
        let Some(started) = self.started else { return };
        let t = if reduced || self.duration.is_zero() {
            1.
        } else {
            (now.saturating_duration_since(started).as_secs_f32() / self.duration.as_secs_f32())
                .min(1.)
        };
        let switching = open.is_some()
            && self
                .from
                .iter()
                .enumerate()
                .any(|(i, f)| Some(i) != open && f.height > 0.);
        let ease_out = 1. - (1. - t).powi(3);
        let height = if switching {
            smooth(t)
        } else if open.is_some() {
            ease_out
        } else {
            smooth(t * t)
        };
        for (i, frame) in self.current.iter_mut().enumerate() {
            let end = if Some(i) == open { 1. } else { 0. };
            let from = self.from[i];
            let lerp = |value: f32, fraction: f32| value * (1. - fraction) + end * fraction;
            frame.height = lerp(from.height, height);
            frame.rotation = lerp(from.rotation, ease_out);
            frame.progress = lerp(from.progress, t);
        }
        if t >= 1. {
            self.started = None;
        }
    }
}

pub(super) fn section_frames(
    revision: u64,
    protocol: usize,
    expanded: Option<EditorSection>,
    scroll: &ScrollHandle,
    window: &mut Window,
    cx: &App,
) -> [SectionFrame; EditorSection::COUNT] {
    window.with_id(("host-editor-sections", revision), |window| {
        window.with_global_id(("protocol", protocol).into(), |id, window| {
            window.with_element_state(id, |motion: Option<SectionMotion>, window| {
                let mut motion = motion.unwrap_or_default();
                let moving = motion.started.is_some() || motion.target != expanded;
                motion.advance(expanded, cx.background_executor().now(), cx.reduce_motion());
                if moving && expanded.is_some() {
                    // The scroll range grows with the reveal. Follow it through the final frame.
                    scroll.scroll_to_top_of_item(1);
                }
                if motion.started.is_some() {
                    window.request_animation_frame();
                }
                (motion.current, motion)
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_rise_in_order_and_leave_in_reverse() {
        let mut motion = SectionMotion::default();
        let now = Instant::now();
        let kind = EditorSection::Terminal;
        motion.advance(Some(kind), now, false);
        motion.advance(Some(kind), now + DURATION / 4, false);
        let opening = motion.current[kind as usize];
        assert!(opening.field(0, 3) > opening.field(1, 3));
        assert!(opening.field(1, 3) > 0.);
        assert_eq!(opening.field(2, 3), 0.);
        motion.advance(Some(kind), now + DURATION, false);
        motion.advance(None, now + DURATION, false);
        motion.advance(None, now + DURATION + DURATION / 4, false);
        let closing = motion.current[kind as usize];
        assert_eq!(closing.field(0, 3), 1.);
        assert!(closing.field(1, 3) > closing.field(2, 3));
        assert!(closing.height > closing.progress);
        motion.advance(None, now + DURATION * 2, false);
        assert!(motion.started.is_none());
        assert_eq!(motion.current[kind as usize].height, 0.);
    }

    #[test]
    fn switching_and_reversing_start_at_painted_positions_and_reduced_motion_settles() {
        let mut motion = SectionMotion::default();
        let now = Instant::now();
        let a = EditorSection::Organization;
        let b = EditorSection::Route;
        motion.advance(Some(a), now, true);
        motion.advance(Some(b), now, false);
        motion.advance(Some(b), now + DURATION / 2, false);
        let before = motion.current[a as usize];
        assert_eq!(before.height, 0.5);
        assert_eq!(motion.current[b as usize].height, 0.5);
        motion.advance(Some(a), now + DURATION, false);
        let after = motion.current[a as usize];
        assert_eq!(after.height, before.height);
        assert_eq!(after.rotation, before.rotation);
        assert_eq!(after.field(1, 2), before.field(1, 2));
        assert!(motion.duration < DURATION);
        motion.advance(Some(a), now + DURATION, true);
        assert_eq!(motion.current[a as usize].height, 1.);
        assert_eq!(motion.current[b as usize].height, 0.);
        assert!(motion.started.is_none());
    }
}

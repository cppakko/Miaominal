//! Shared progress-panel geometry and transitions; each feature retains its own state.
use crate::ui::components::animation::{
    CONTAINER_TRANSITION_DURATION, reversed_start, transition_progress,
};
use gpui_kit::{Pixels, Window};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProgressPanelTransitionPhase {
    Entering,
    Exiting,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ProgressPanelTransition {
    pub(crate) phase: ProgressPanelTransitionPhase,
    pub(crate) started_at: Instant,
    pub(crate) duration: Duration,
}

#[derive(Debug, Clone)]
pub(crate) struct ProgressPanelDrag {
    pub(crate) initial_pointer: f32,
    pub(crate) initial_flex: f32,
    pub(crate) container_height: Pixels,
}

pub(crate) fn update_progress_center_state(
    current_visible: &mut bool,
    transition: &mut Option<ProgressPanelTransition>,
    visible: bool,
    started_at: Instant,
) -> bool {
    let phase = if visible {
        ProgressPanelTransitionPhase::Entering
    } else {
        ProgressPanelTransitionPhase::Exiting
    };
    if *current_visible == visible
        && transition
            .as_ref()
            .is_none_or(|transition| transition.phase == phase)
    {
        return false;
    }

    let started_at = match *transition {
        Some(current) if current.phase != phase => {
            reversed_start(current.started_at, current.duration, started_at)
        }
        _ => started_at,
    };
    *current_visible = visible;
    *transition = Some(ProgressPanelTransition {
        phase,
        started_at,
        duration: CONTAINER_TRANSITION_DURATION,
    });
    true
}

pub(crate) fn progress_center_render_visibility(
    visible: bool,
    transition: &mut Option<ProgressPanelTransition>,
    window: &mut Window,
    reduce_motion: bool,
) -> Option<f32> {
    let Some(current_transition) = *transition else {
        return visible.then_some(1.0);
    };

    let eased = transition_progress(
        current_transition.started_at,
        current_transition.duration,
        Instant::now(),
        reduce_motion,
    );
    if eased >= 1.0 {
        *transition = None;
        return visible.then_some(1.0);
    }

    window.request_animation_frame();

    Some(match current_transition.phase {
        ProgressPanelTransitionPhase::Entering => eased,
        ProgressPanelTransitionPhase::Exiting => 1.0 - eased,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_center_reverses_without_replaying_or_resetting() {
        let start = Instant::now();
        let mut visible = false;
        let mut motion = None;
        let elapsed = CONTAINER_TRANSITION_DURATION / 4;
        assert!(update_progress_center_state(
            &mut visible,
            &mut motion,
            true,
            start
        ));
        assert!(!update_progress_center_state(
            &mut visible,
            &mut motion,
            true,
            start + elapsed
        ));
        assert_eq!(motion.unwrap().started_at, start);
        assert!(update_progress_center_state(
            &mut visible,
            &mut motion,
            false,
            start + elapsed
        ));
        let closing = motion.unwrap();
        assert_eq!(closing.phase, ProgressPanelTransitionPhase::Exiting);
        assert_eq!(closing.started_at + closing.duration, start + elapsed * 2);
    }
}

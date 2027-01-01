use crate::ui::components::animation::{
    CONTAINER_TRANSITION_DURATION as TAB_DURATION, reversed_start, transition_progress,
};
use crate::ui::contracts::navigation::SidebarSection;
use crate::ui::contracts::workspace::TabId;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrimaryViewKind {
    Agent(TabId),
    Sidebar(SidebarSection),
    Terminal(TabId),
    Sftp(TabId),
    #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
    Desktop(TabId),
}

#[derive(Clone, Copy)]
pub(crate) struct PrimaryViewTransition {
    pub(crate) from: PrimaryViewKind,
    pub(crate) to: PrimaryViewKind,
    pub(crate) started_at: Instant,
    pub(crate) duration: Duration,
    pub(crate) connection_open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TopbarTabVisualKind {
    Agent,
    Hosts,
    Session,
    Sftp,
    LocalTerminal,
    Telnet,
    #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
    Desktop,
}

#[derive(Clone, Debug)]
pub(crate) struct TopbarTabSnapshot {
    pub(crate) tab_id: TabId,
    pub(crate) tab_index: usize,
    pub(crate) title: String,
    pub(crate) kind: TopbarTabVisualKind,
    pub(crate) status_color: Option<u32>,
}

#[derive(Default)]
struct TabVisibility {
    live: bool,
    value: f32,
    // A dropped tab can already occupy part of its final width.
    running: Option<(Instant, f32)>,
}

impl TabVisibility {
    fn retarget(&mut self, live: bool, now: Instant, frame_gap: Duration) {
        if self.live == live {
            return;
        }
        let end = if live { 1.0 } else { 0.0 };
        self.running = match self.running {
            // Full-range smoothstep is symmetric. Run the same path backwards.
            Some((start, from)) if from == end => Some((
                reversed_start(start + frame_gap, TAB_DURATION, now),
                1.0 - end,
            )),
            _ => Some((now, self.value)),
        };
        self.live = live;
    }

    fn sample(&mut self, now: Instant, reduce_motion: bool) {
        let Some((start, from)) = self.running else {
            return;
        };
        let end = if self.live { 1.0 } else { 0.0 };
        let duration = TAB_DURATION.mul_f32((end - from).abs());
        let t = transition_progress(start, duration, now, reduce_motion);
        if t >= 1.0 {
            self.running = None;
            self.value = end;
        } else {
            self.value = from + (end - from) * t;
        }
    }
}

pub(crate) struct TopbarTab {
    pub(crate) snapshot: TopbarTabSnapshot,
    width: TabVisibility,
    highlight_from: f32,
    pub(crate) strength: f32,
}

impl TopbarTab {
    pub(crate) fn live(&self) -> bool {
        self.width.live
    }

    pub(crate) fn visibility(&self) -> f32 {
        self.width.value
    }

    fn target_strength(&self, active: Option<TabId>) -> f32 {
        if Some(self.snapshot.tab_id) == active {
            1.0
        } else {
            0.0
        }
    }
}

#[derive(Default)]
pub(crate) struct TopbarMotion {
    pub(crate) tabs: Vec<TopbarTab>,
    pub(crate) active: Option<TabId>,
    last_frame: Option<Instant>,
    highlight_started: Option<Instant>,
    handoffs: HashMap<TabId, f32>,
}

impl TopbarMotion {
    pub(crate) fn seed(&mut self, id: TabId, visibility: f32) {
        self.handoffs.insert(id, visibility.clamp(0.0, 1.0));
    }

    pub(crate) fn layout_animating(&self) -> bool {
        self.tabs.iter().any(|tab| tab.width.running.is_some())
    }

    pub(crate) fn animating(&self) -> bool {
        self.highlight_started.is_some() || self.layout_animating()
    }

    pub(crate) fn sync(
        &mut self,
        snapshots: Vec<TopbarTabSnapshot>,
        active: Option<TabId>,
        now: Instant,
        reduce_motion: bool,
    ) {
        // On reversal, exclude the time since the last painted frame. Otherwise
        // a slow frame can advance a tab in the old direction after a click.
        let frame_gap = now.saturating_duration_since(self.last_frame.replace(now).unwrap_or(now));
        self.reconcile(snapshots, now, frame_gap);
        self.tabs.retain_mut(|tab| {
            tab.width.sample(now, reduce_motion);
            tab.live() || tab.visibility() > 0.0
        });
        self.update_highlight(active, now, frame_gap, reduce_motion);
    }

    fn reconcile(&mut self, snapshots: Vec<TopbarTabSnapshot>, now: Instant, frame_gap: Duration) {
        // The common frame only replaces content. No lookup table or title clones.
        if self
            .tabs
            .iter()
            .filter(|tab| tab.live())
            .map(|tab| tab.snapshot.tab_id)
            .eq(snapshots.iter().map(|snapshot| snapshot.tab_id))
        {
            for (tab, snapshot) in self.tabs.iter_mut().filter(|tab| tab.live()).zip(snapshots) {
                tab.snapshot = snapshot;
            }
            self.handoffs.clear();
            return;
        }

        // Keep closing tabs in their actual visual slots, including earlier
        // exits. A returning ID takes back its motion, never a second slot.
        let positions: HashMap<_, _> = snapshots
            .iter()
            .enumerate()
            .map(|(index, tab)| (tab.tab_id, index))
            .collect();
        let mut next: Vec<_> = snapshots
            .into_iter()
            .map(|snapshot| TopbarTab {
                width: TabVisibility {
                    value: self.handoffs.remove(&snapshot.tab_id).unwrap_or(0.0),
                    ..Default::default()
                },
                highlight_from: 0.0,
                strength: 0.0,
                snapshot,
            })
            .collect();
        self.handoffs.clear();
        let mut exits = Vec::new();
        for (index, mut tab) in self.tabs.drain(..).enumerate() {
            if let Some(&position) = positions.get(&tab.snapshot.tab_id) {
                next[position].width = tab.width;
                next[position].highlight_from = tab.highlight_from;
                next[position].strength = tab.strength;
            } else {
                tab.width.retarget(false, now, frame_gap);
                exits.push((index, tab));
            }
        }
        for tab in &mut next {
            tab.width.retarget(true, now, frame_gap);
        }
        for (index, tab) in exits {
            next.insert(index.min(next.len()), tab);
        }
        self.tabs = next;
    }

    fn update_highlight(
        &mut self,
        active: Option<TabId>,
        now: Instant,
        frame_gap: Duration,
        reduce_motion: bool,
    ) {
        if reduce_motion {
            self.highlight_started = None;
        } else if self.active != active {
            // A -> B -> A retraces the curve. For A -> B -> C, fade both
            // previous contributions together so the total highlight stays steady.
            let reverse = self.highlight_started.filter(|_| {
                self.tabs
                    .iter()
                    .any(|tab| Some(tab.snapshot.tab_id) == active && tab.highlight_from == 1.0)
            });
            for tab in &mut self.tabs {
                tab.highlight_from = if reverse.is_some() {
                    tab.target_strength(self.active)
                } else {
                    tab.strength
                };
            }
            self.highlight_started = Some(reverse.map_or(now, |start| {
                reversed_start(start + frame_gap, TAB_DURATION, now)
            }));
        }
        self.active = active;
        let t = self.highlight_progress(now);
        for tab in &mut self.tabs {
            let target = tab.target_strength(active);
            tab.strength = tab.highlight_from + (target - tab.highlight_from) * t;
        }
        if t >= 1.0 {
            self.highlight_started = None;
        }
    }

    fn highlight_progress(&self, now: Instant) -> f32 {
        self.highlight_started.map_or(1.0, |start| {
            transition_progress(start, TAB_DURATION, now, false)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(ids: &[usize]) -> Vec<TopbarTabSnapshot> {
        ids.iter()
            .enumerate()
            .map(|(tab_index, &id)| TopbarTabSnapshot {
                tab_id: TabId::new(id),
                tab_index,
                title: id.to_string(),
                kind: TopbarTabVisualKind::Hosts,
                status_color: None,
            })
            .collect()
    }

    #[test]
    fn interrupted_tab_retraces_width_without_duplicating_its_slot() {
        let mut motion = TopbarMotion::default();
        let start = Instant::now();
        let tick = TAB_DURATION / 8;
        motion.sync(tabs(&[1]), None, start, true);
        motion.sync(tabs(&[1, 2]), None, start, false);
        motion.sync(tabs(&[1, 2]), None, start + tick * 2, false);
        // The gap between the pointer event and the next frame must not
        // expand the closing tab or shrink the returning tab.
        motion.sync(tabs(&[1]), None, start + tick * 3, false);
        assert_eq!(motion.tabs[1].visibility(), 0.15625);
        assert!(!motion.tabs[1].live());
        motion.sync(tabs(&[1]), None, start + tick * 4, false);
        motion.sync(tabs(&[1, 2]), None, start + tick * 5, false);
        assert_eq!(motion.tabs.len(), 2);
        assert_eq!(motion.tabs[1].visibility(), 0.04296875);
        assert!(motion.tabs[1].live());
        motion.sync(tabs(&[1, 2]), None, start + tick * 12, false);
        assert_eq!(motion.tabs[1].visibility(), 1.0);
        assert!(!motion.animating());
    }

    #[test]
    fn consecutive_closes_preserve_visual_order_and_live_indices() {
        let mut motion = TopbarMotion::default();
        let start = Instant::now();
        motion.sync(tabs(&[1, 2, 3, 4]), None, start, true);
        motion.sync(tabs(&[1, 3, 4]), None, start, false);
        motion.sync(tabs(&[1, 4]), None, start + TAB_DURATION / 2, false);
        let order = |motion: &TopbarMotion| {
            motion
                .tabs
                .iter()
                .map(|tab| tab.snapshot.tab_id.raw())
                .collect::<Vec<_>>()
        };
        assert_eq!(order(&motion), [1, 2, 3, 4]);
        assert_eq!(motion.tabs[1].visibility(), 0.5);
        assert_eq!(motion.tabs[2].visibility(), 1.0);
        assert_eq!(motion.tabs[3].snapshot.tab_index, 1);
        motion.sync(tabs(&[1, 4]), None, start + TAB_DURATION, false);
        assert_eq!(order(&motion), [1, 3, 4]);
        motion.sync(tabs(&[4, 1]), None, start + TAB_DURATION * 2, false);
        assert_eq!(order(&motion), [4, 1]);
        assert!(!motion.animating());
    }

    #[test]
    fn rapid_selection_preserves_all_highlight_weights_and_reverses() {
        let mut motion = TopbarMotion::default();
        let start = Instant::now();
        let tick = TAB_DURATION / 4;
        let mut select = |id, elapsed, reduce| {
            motion.sync(
                tabs(&[1, 2, 3]),
                Some(TabId::new(id)),
                start + tick * elapsed,
                reduce,
            );
            motion
                .tabs
                .iter()
                .map(|tab| tab.strength)
                .collect::<Vec<_>>()
        };
        select(1, 0, true);
        select(2, 0, false);
        assert_eq!(select(2, 1, false), [0.84375, 0.15625, 0.0]);
        assert_eq!(select(1, 2, false), [0.84375, 0.15625, 0.0]);
        assert_eq!(select(1, 3, false), [1.0, 0.0, 0.0]);
        select(2, 3, false);
        select(2, 5, false);
        assert_eq!(select(3, 6, false), [0.5, 0.5, 0.0]);
        assert_eq!(select(3, 8, false), [0.25, 0.25, 0.5]);
        assert_eq!(select(1, 9, false), [0.25, 0.25, 0.5]);
        assert_eq!(select(1, 13, false), [1.0, 0.0, 0.0]);
        assert!(!motion.animating());
    }

    #[test]
    fn drop_handoff_reverses_from_partial_width_and_reduced_motion_settles() {
        let mut motion = TopbarMotion::default();
        let start = Instant::now();
        let first = Some(TabId::new(1));
        let second = TabId::new(2);
        motion.sync(tabs(&[1]), first, start, true);
        motion.seed(second, 0.5);
        motion.sync(tabs(&[1, 2]), Some(second), start, false);
        assert_eq!(motion.tabs[1].visibility(), 0.5);
        motion.sync(tabs(&[1, 2]), Some(second), start + TAB_DURATION / 4, false);
        let now = start + TAB_DURATION / 3;
        motion.sync(tabs(&[1]), first, now, false);
        assert_eq!(motion.tabs[1].visibility(), 0.75);
        motion.sync(tabs(&[1, 3]), Some(TabId::new(3)), now, true);
        assert_eq!(motion.tabs.len(), 2);
        assert_eq!(motion.tabs[1].snapshot.tab_id, TabId::new(3));
        assert_eq!(motion.tabs[1].visibility(), 1.0);
        assert_eq!(motion.tabs[1].strength, 1.0);
        assert!(!motion.animating());
    }
}

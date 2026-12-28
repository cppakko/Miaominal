//! Only committed IME text crosses the session boundary. The OS owns preedit.
use super::*;
use std::ops::Range;

pub(super) struct Ime {
    pub(super) owner: WeakEntity<Desktop>,
    pub(super) generation: u64,
    pub(super) bounds: Bounds<Pixels>,
}
impl InputHandler for Ime {
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut App,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }
    fn marked_text_range(&mut self, _: &mut Window, _: &mut App) -> Option<Range<usize>> {
        None
    }
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<String> {
        None
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        let _ = self.owner.update(cx, |this, cx| {
            if self.generation == this.generation
                && this.active
                && this.captured
                && this.focus.is_focused(window)
                && window.is_window_active()
            {
                for ch in text.chars().filter(|c| !c.is_control()) {
                    this.send(
                        miaominal_services::embedded_rdp::Input::Unicode(ch),
                        window,
                        cx,
                    );
                    if !this.captured {
                        break;
                    }
                }
            }
        });
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut App,
    ) {
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut App) {}
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<Bounds<Pixels>> {
        Some(self.bounds)
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<usize> {
        None
    }
}

//! Only committed IME text crosses the session boundary. Preedit state is tracked
//! locally so the OS IME stays active during composition without leaking raw keys.
use super::*;
use std::ops::Range;

pub(super) struct Ime {
    pub(super) owner: WeakEntity<Desktop>,
    pub(super) generation: u64,
    pub(super) bounds: Bounds<Pixels>,
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn utf16_to_byte_offset(text: &str, utf16_offset: usize) -> usize {
    let mut units = 0;
    for (byte_index, ch) in text.char_indices() {
        if units >= utf16_offset {
            return byte_index;
        }
        units += ch.len_utf16();
    }
    text.len()
}

fn replace_utf16_range(text: &mut String, range: Option<Range<usize>>, replacement: &str) {
    match range {
        Some(range) => {
            let start = utf16_to_byte_offset(text, range.start);
            let end = utf16_to_byte_offset(text, range.end.max(range.start));
            text.replace_range(start..end, replacement);
        }
        None => {
            text.clear();
            text.push_str(replacement);
        }
    }
}

impl InputHandler for Ime {
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        let len = self
            .owner
            .read_with(cx, |this, _| {
                if self.generation == this.generation && this.captured {
                    utf16_len(&this.ime_marked)
                } else {
                    0
                }
            })
            .unwrap_or(0);
        Some(UTF16Selection {
            range: len..len,
            reversed: false,
        })
    }
    fn marked_text_range(&mut self, _: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        self.owner
            .read_with(cx, |this, _| {
                if self.generation == this.generation
                    && this.captured
                    && !this.ime_marked.is_empty()
                {
                    Some(0..utf16_len(&this.ime_marked))
                } else {
                    None
                }
            })
            .ok()
            .flatten()
    }
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        self.owner
            .read_with(cx, |this, _| {
                if self.generation != this.generation
                    || !this.captured
                    || this.ime_marked.is_empty()
                {
                    return None;
                }
                let total = utf16_len(&this.ime_marked);
                let start = range_utf16.start.min(total);
                let end = range_utf16.end.clamp(start, total);
                *adjusted_range = Some(start..end);
                let start_byte = utf16_to_byte_offset(&this.ime_marked, start);
                let end_byte = utf16_to_byte_offset(&this.ime_marked, end);
                Some(this.ime_marked[start_byte..end_byte].to_owned())
            })
            .ok()
            .flatten()
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        let _ = self.owner.update(cx, |this, cx| {
            this.ime_marked.clear();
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
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let _ = self.owner.update(cx, |this, _| {
            if self.generation == this.generation
                && this.active
                && this.captured
                && this.focus.is_focused(window)
                && window.is_window_active()
            {
                replace_utf16_range(&mut this.ime_marked, range_utf16, new_text);
            } else {
                this.ime_marked.clear();
            }
        });
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut App) {
        let _ = self.owner.update(cx, |this, _| {
            this.ime_marked.clear();
        });
    }
    fn prefers_ime_for_printable_keys(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.owner
            .read_with(cx, |this, _| {
                self.generation == this.generation
                    && this.active
                    && this.captured
                    && this.focus.is_focused(window)
                    && window.is_window_active()
            })
            .unwrap_or(false)
    }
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

#[cfg(test)]
mod tests {
    use super::{replace_utf16_range, utf16_len};

    #[test]
    fn utf16_range_replacement_handles_multibyte_and_surrogate_pairs() {
        let mut buf = String::new();
        replace_utf16_range(&mut buf, None, "你好");
        assert_eq!(buf, "你好");
        assert_eq!(utf16_len(&buf), 2);
        replace_utf16_range(&mut buf, Some(1..2), "😀");
        assert_eq!(buf, "你😀");
        assert_eq!(utf16_len(&buf), 3);
        replace_utf16_range(&mut buf, Some(1..3), "好");
        assert_eq!(buf, "你好");
        replace_utf16_range(&mut buf, None, "");
        assert!(buf.is_empty());
    }
}

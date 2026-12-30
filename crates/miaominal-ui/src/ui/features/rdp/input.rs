use super::desktop::release_key;
use super::*;
use miaominal_core::rdp::RdpShortcuts;
use miaominal_services::embedded_rdp::{Button as RemoteButton, Input as RemoteInput};

fn redirect_shortcuts(mode: RdpShortcuts, fullscreen: bool) -> bool {
    match mode {
        RdpShortcuts::Remote => true,
        RdpShortcuts::Local => false,
        RdpShortcuts::Fullscreen => fullscreen,
    }
}

impl Desktop {
    fn redirects_shortcuts(&self) -> bool {
        redirect_shortcuts(self.preferences().shortcuts, self.is_immersive())
    }
    fn local_shortcut(&self, key: &Keystroke) -> bool {
        let m = key.modifiers;
        !self.redirects_shortcuts() && (m.control || m.alt || m.platform) && !release_key(key)
    }

    pub(super) fn bind_input(
        &self,
        mut area: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        for button in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
            area = area
                .on_mouse_down(button, cx.listener(Self::mouse_down))
                .on_mouse_up(button, cx.listener(Self::mouse_up))
                .on_mouse_up_out(button, cx.listener(Self::mouse_up));
        }
        area.on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
            // A fast Option drag can cross the threshold before GPUI has
            // painted the modifier-specific drag handler.
            #[cfg(target_os = "macos")]
            if let Some(origin) = this.clipboard.drag_origin
                && event.pressed_button == Some(MouseButton::Left)
                && this
                    .last_pointer
                    .is_some_and(|p| (event.position - p).magnitude() > 4.0)
            {
                this.clipboard.drag_origin = None;
                this.download_selection(Some(origin), window, cx);
                cx.stop_propagation();
                return;
            }
            if this.clipboard.drag_origin.is_some()
                || (event.pressed_button == Some(MouseButton::Left)
                    && matches!(this.transfer, Some(clipboard::Transfer::Download(Some(_)))))
            {
                return;
            }
            if this.captured
                && let Some((x, y)) = this
                    .viewport
                    .get()
                    .and_then(|v| v.remote(event.position, this.buttons != 0))
            {
                this.last_pointer = Some(event.position);
                if this.pointer.set_local_position((x, y)) {
                    cx.notify();
                }
                this.send(RemoteInput::Move(x, y), window, cx);
            }
        }))
        .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
            // Actual size has a local two-axis scroll owner. A captured wheel
            // still belongs to Windows unless the user explicitly pans.
            if this.effective_display() == surface::DisplayMode::Actual
                && (!this.captured || event.modifiers.alt)
            {
                let delta = event.delta.pixel_delta(window.line_height());
                if event.modifiers.shift && delta.x == Pixels::ZERO {
                    this.pan
                        .set_offset(this.pan.offset() + point(delta.y, Pixels::ZERO));
                    cx.stop_propagation();
                    cx.notify();
                }
                return;
            }
            if !this.captured {
                return;
            }
            let Some((x, y)) = this
                .viewport
                .get()
                .and_then(|v| v.remote(event.position, false))
            else {
                return;
            };
            let delta = match event.delta {
                ScrollDelta::Pixels(p) => point(f32::from(p.x) * 3., f32::from(p.y) * 3.),
                ScrollDelta::Lines(p) => point(p.x * 120., p.y * 120.),
            };
            for (amount, vertical) in [(delta.y, true), (-delta.x, false)] {
                if amount.abs() >= 0.5 {
                    for step in split_wheel_units(amount.round() as i32) {
                        this.send(RemoteInput::Wheel(step, vertical, x, y), window, cx);
                    }
                }
            }
            cx.stop_propagation();
        }))
        .on_modifiers_changed(cx.listener(|this, e: &ModifiersChangedEvent, window, cx| {
            cx.notify();
            this.sync_modifiers(e.modifiers, window, cx)
        }))
        .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
            // In workspace mode, key-down events for captured desktops are routed
            // exclusively through AppView's keystroke interceptor to prevent duplicate delivery.
            if this.workspace.is_some() {
                return;
            }
            this.key(&e.keystroke, true, window, cx)
        }))
        .on_key_up(
            cx.listener(|this, e: &KeyUpEvent, window, cx| {
                this.key(&e.keystroke, false, window, cx)
            }),
        )
    }

    pub(super) fn capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active && self.screen.is_some() {
            self.captured = true;
            window.focus(&self.focus, cx);
            self.sync_clipboard(window, cx);
            cx.notify();
        }
    }
    pub(in crate::ui) fn intercept(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Focus can return to the tab bar after an authentication overlay closes.
        if self.active
            && self.is_running()
            && self.screen.is_none()
            && self.prompt.is_none()
            && key.key == "escape"
            && key.modifiers == Modifiers::default()
        {
            self.disconnect(window, cx);
            cx.stop_propagation();
            return true;
        }
        if self.active && self.is_immersive() && release_key(key) {
            self.leave_control(window, cx);
            return true;
        }
        if !self.active || !self.captured || !self.focus.is_focused(window) {
            return false;
        }
        // Standalone modifier transitions are handled by on_modifiers_changed.
        if key.is_modifier_key() || self.local_shortcut(key) {
            return false;
        }
        // Let the OS IME own keystrokes while composing preedit text.
        if !self.ime_marked.is_empty() {
            return false;
        }
        self.key(key, true, window, cx);
        true
    }

    pub(in crate::ui) fn release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pause_clipboard(cx);
        self.ime_marked.clear();
        if !self.captured {
            return;
        }
        self.send(RemoteInput::Release, window, cx);
        self.captured = false;
        self.buttons = 0;
        self.modifiers = Modifiers::default();
        self.pressed_keys.clear();
        if self.focus.is_focused(window) {
            window.blur(cx);
        }
        cx.notify();
    }
    pub(super) fn send(&mut self, event: RemoteInput, window: &mut Window, cx: &mut Context<Self>) {
        if self.captured
            && let Some(session) = &self.session
            && let Err(e) = session.send(event)
        {
            // A key-up must never be silently lost on backpressure.
            self.end(Status::Failed(e), window, cx);
        }
    }
    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((x, y)) = self
            .viewport
            .get()
            .and_then(|v| v.remote(event.position, false))
        else {
            return;
        };
        let Some((button, bit)) = button(event.button) else {
            return;
        };
        self.capture(window, cx);
        self.last_pointer = Some(event.position);
        if self.pointer.set_local_position((x, y)) {
            cx.notify();
        }
        if event.button == MouseButton::Left && event.modifiers.alt && self.preferences().clipboard
        {
            self.clipboard.press((x, y), window);
            cx.notify();
            return;
        }
        self.buttons |= bit;
        self.sync_modifiers(event.modifiers, window, cx);
        self.send(RemoteInput::Button(button, true, x, y), window, cx);
        cx.stop_propagation();
    }
    fn mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((button, bit)) = button(event.button) else {
            return;
        };
        if event.button == MouseButton::Left {
            self.clipboard.mouse_up();
            #[cfg(not(target_os = "macos"))]
            self.release_file_drag(window, cx);
        }
        if self.buttons & bit == 0 {
            return;
        }
        self.buttons &= !bit;
        if let Some((x, y)) = self
            .viewport
            .get()
            .and_then(|v| v.remote(event.position, true))
        {
            self.send(RemoteInput::Button(button, false, x, y), window, cx);
        } else {
            self.release(window, cx);
        }
    }
    fn sync_modifiers(&mut self, next: Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        if !self.captured {
            return;
        }
        let next = if self.redirects_shortcuts() {
            next
        } else {
            Modifiers {
                shift: next.shift,
                ..Default::default()
            }
        };
        let old = std::mem::replace(&mut self.modifiers, next);
        for (code, before, now) in [
            (0x1d, old.control, next.control),
            (0x38, old.alt, next.alt),
            (0x2a, old.shift, next.shift),
            (0xe05b, old.platform, next.platform),
        ] {
            if before != now {
                self.send(RemoteInput::Key(code, now), window, cx);
            }
        }
    }
    fn leave_control(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        cx.stop_propagation();
        self.exit_fullscreen(window, cx);
        self.release(window, cx);
        if self.screen.is_some() {
            window.focus(&self.pan_focus, cx);
        }
    }

    fn key(&mut self, key: &Keystroke, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.captured || !self.ime_marked.is_empty() {
            return;
        }
        if down && release_key(key) {
            self.leave_control(window, cx);
            return;
        }
        // Pair releases with the original destination even if a modifier
        // was released first or full screen changed while a key was held.
        let code = scancode(&key.key);
        if down {
            if self.local_shortcut(key) {
                return;
            }
            if let Some(code) = code {
                self.pressed_keys.insert(code);
            }
        } else if !code.is_some_and(|code| self.pressed_keys.remove(&code)) {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        self.sync_modifiers(key.modifiers, window, cx);
        if let Some(code) = code {
            self.send(RemoteInput::Key(code, down), window, cx);
        } else if down
            && !key.modifiers.control
            && !key.modifiers.platform
            && let Some(text) = &key.key_char
        {
            for ch in text.chars().filter(|ch| !ch.is_control()) {
                self.send(RemoteInput::Unicode(ch), window, cx);
            }
        }
    }
}
fn button(button: MouseButton) -> Option<(RemoteButton, u8)> {
    Some(match button {
        MouseButton::Left => (RemoteButton::Left, 1),
        MouseButton::Middle => (RemoteButton::Middle, 2),
        MouseButton::Right => (RemoteButton::Right, 4),
        _ => return None,
    })
}

// GPUI 0.3 exposes logical keys. Normalize the shifted forms of US keys so both
// the press and the release map to the same set-1 code, even after Shift lifts.
fn scancode(key: &str) -> Option<u16> {
    if key.len() == 1 {
        let c = key.as_bytes()[0].to_ascii_lowercase();
        for (row, start) in [
            (b"1234567890-=".as_slice(), 2),
            (b"!@#$%^&*()_+", 2),
            (b"qwertyuiop[]", 16),
            (b"asdfghjkl;'`", 30),
            (b"zxcvbnm,./", 44),
        ] {
            if let Some(index) = row.iter().position(|&b| b == c) {
                return Some(start + index as u16);
            }
        }
    }
    Some(match key {
        "escape" => 1,
        "backspace" => 14,
        "tab" => 15,
        "enter" | "return" => 28,
        "space" | " " => 57,
        "capslock" => 58,
        "{" => 26,
        "}" => 27,
        ":" => 39,
        "\"" => 40,
        "~" => 41,
        "\\" | "|" => 43,
        "<" => 51,
        ">" => 52,
        "?" => 53,
        "home" => 0xe047,
        "end" => 0xe04f,
        "insert" => 0xe052,
        "delete" => 0xe053,
        "pageup" => 0xe049,
        "pagedown" => 0xe051,
        "left" => 0xe04b,
        "right" => 0xe04d,
        "up" => 0xe048,
        "down" => 0xe050,
        "f11" => 87,
        "f12" => 88,
        "numlock" => 69,
        "scrolllock" => 70,
        "printscreen" => 0xe037,
        "contextmenu" | "apps" => 0xe05d,
        "numpad0" => 82,
        "numpad1" => 79,
        "numpad2" => 80,
        "numpad3" => 81,
        "numpad4" => 75,
        "numpad5" => 76,
        "numpad6" => 77,
        "numpad7" => 71,
        "numpad8" => 72,
        "numpad9" => 73,
        "numpaddecimal" => 83,
        "numpadadd" => 78,
        "numpadsubtract" => 74,
        "numpadmultiply" => 55,
        "numpaddivide" => 0xe035,
        "numpadenter" => 0xe01c,
        _ => {
            let n = key.strip_prefix('f')?.parse::<u16>().ok()?;
            if !(1..=10).contains(&n) {
                return None;
            }
            58 + n
        }
    })
}

/// Fast-Path wheel rotation units fit in 9-bit signed integers (-256..=255).
/// Split larger deltas (e.g. standard 3-line = 360) into full 240-unit chunks
/// instead of silently truncating them, while bounding per-event bursts.
const MAX_WHEEL_STEP: i32 = 240;
const MAX_WHEEL_CHUNKS: usize = 8;

fn split_wheel_units(total: i32) -> Vec<i16> {
    let mut remaining = total.clamp(
        -MAX_WHEEL_STEP * MAX_WHEEL_CHUNKS as i32,
        MAX_WHEEL_STEP * MAX_WHEEL_CHUNKS as i32,
    );
    let mut chunks = Vec::new();
    while remaining != 0 && chunks.len() < MAX_WHEEL_CHUNKS {
        let step = remaining.clamp(-MAX_WHEEL_STEP, MAX_WHEEL_STEP);
        chunks.push(step as i16);
        remaining -= step;
    }
    chunks
}

impl desktop::ImeTarget for Desktop {
    fn composing(&self, generation: u64, window: Option<&Window>) -> Option<&str> {
        (self.generation == generation
            && self.captured
            && self.active
            && window.is_none_or(|w| self.focus.is_focused(w) && w.is_window_active()))
        .then_some(&self.ime_marked)
    }
    fn set_preedit(&mut self, text: String) {
        self.ime_marked = text;
    }
    fn type_char(&mut self, ch: char, window: &mut Window, cx: &mut Context<Self>) {
        self.send(RemoteInput::Unicode(ch), window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_WHEEL_CHUNKS, scancode, split_wheel_units};

    #[test]
    fn shortcut_routing_obeys_window_state() {
        use super::{RdpShortcuts::*, redirect_shortcuts};
        for fullscreen in [true, false] {
            assert!(redirect_shortcuts(Remote, fullscreen));
            assert!(!redirect_shortcuts(Local, fullscreen));
            assert_eq!(redirect_shortcuts(Fullscreen, fullscreen), fullscreen);
        }
    }

    #[test]
    fn split_wheel_units_preserves_standard_scroll_without_truncation() {
        assert_eq!(split_wheel_units(120), vec![120]);
        assert_eq!(split_wheel_units(-120), vec![-120]);
        assert_eq!(split_wheel_units(360), vec![240, 120]);
        assert_eq!(split_wheel_units(-360), vec![-240, -120]);
        assert!(split_wheel_units(0).is_empty());
        let extreme = split_wheel_units(10_000);
        assert_eq!(extreme.len(), MAX_WHEEL_CHUNKS);
        assert!(extreme.iter().all(|&step| (-256..=255).contains(&step)));
    }

    #[test]
    fn scancode_maps_common_and_extended_keys() {
        assert_eq!(scancode("a"), Some(30));
        assert_eq!(scancode("A"), Some(30));
        assert_eq!(scancode("escape"), Some(1));
        assert_eq!(scancode("delete"), Some(0xe053));
        assert_eq!(scancode("printscreen"), Some(0xe037));
        assert_eq!(scancode("apps"), Some(0xe05d));
        assert_eq!(scancode("numpadenter"), Some(0xe01c));
        assert_eq!(scancode("f1"), Some(59));
        assert_eq!(scancode("f12"), Some(88));
        assert_eq!(scancode("f13"), None);
    }
}

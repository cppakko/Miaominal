use super::*;
use miaominal_services::embedded_rdp::{Button as RemoteButton, Input as RemoteInput};

impl Desktop {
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
            if this.captured
                && let Some((x, y)) = this
                    .viewport
                    .get()
                    .and_then(|v| v.remote(event.position, this.buttons != 0))
            {
                this.send(RemoteInput::Move(x, y), window, cx);
            }
        }))
        .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
            // Actual size has a local two-axis scroll owner. A captured wheel
            // still belongs to Windows unless the user explicitly pans.
            if this.display == surface::DisplayMode::Actual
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
                    this.send(
                        RemoteInput::Wheel(amount.round() as i16, vertical, x, y),
                        window,
                        cx,
                    );
                }
            }
            cx.stop_propagation();
        }))
        .on_modifiers_changed(cx.listener(|this, e: &ModifiersChangedEvent, window, cx| {
            this.sync_modifiers(e.modifiers, window, cx)
        }))
        .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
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
            cx.notify();
        }
    }
    pub(in crate::ui) fn intercept(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.active || !self.captured || !self.focus.is_focused(window) {
            return false;
        }
        self.key(key, true, window, cx);
        true
    }

    pub(in crate::ui) fn release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_clipboard();
        if !self.captured {
            return;
        }
        self.send(RemoteInput::Release, window, cx);
        self.captured = false;
        self.buttons = 0;
        self.modifiers = Modifiers::default();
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
        self.buttons |= bit;
        self.sync_modifiers(event.modifiers, window, cx);
        self.send(RemoteInput::Button(button, true, x, y), window, cx);
        cx.stop_propagation();
    }
    fn mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((button, bit)) = button(event.button) else {
            return;
        };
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
    fn key(&mut self, key: &Keystroke, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.captured {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        if key.modifiers.control && key.modifiers.alt && key.key == "escape" {
            self.release(window, cx);
            if self.screen.is_some() {
                window.focus(&self.toolbar_focus, cx);
            }
            return;
        }
        self.sync_modifiers(key.modifiers, window, cx);
        if let Some(code) = scancode(&key.key) {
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
        _ => {
            let n = key.strip_prefix('f')?.parse::<u16>().ok()?;
            if !(1..=10).contains(&n) {
                return None;
            }
            58 + n
        }
    })
}

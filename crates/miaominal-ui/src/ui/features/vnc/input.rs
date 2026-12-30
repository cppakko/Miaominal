use super::*;
use xkeysym::{Keysym, key};

impl Desktop {
    pub(super) fn bind_input(
        &self,
        mut area: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        for btn in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
            area = area
                .on_mouse_down(btn, cx.listener(Self::mouse_down))
                .on_mouse_up(btn, cx.listener(Self::mouse_up))
                .on_mouse_up_out(btn, cx.listener(Self::mouse_up));
        }
        area.on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
            this.pointer(e.position, this.buttons != 0, window, cx);
        }))
        .on_scroll(cx.listener(Self::scroll))
        .on_modifiers_changed(cx.listener(|this, e: &ModifiersChangedEvent, window, cx| {
            this.modifiers(e.modifiers, window, cx)
        }))
        .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
            // Captured workspace input has already passed the window interceptor.
            if this.profile.is_none() {
                this.key(&e.keystroke, true, window, cx)
            }
        }))
        .on_key_up(
            cx.listener(|this, e: &KeyUpEvent, window, cx| {
                this.key(&e.keystroke, false, window, cx)
            }),
        )
    }

    pub(in crate::ui) fn intercept(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.active || self.prompt.is_some() {
            return false;
        }
        if self.is_immersive() && desktop::release_key(key) {
            self.leave_control(window, cx);
            return true;
        }
        if self.is_opening() && key.key == "escape" && key.modifiers == Modifiers::default() {
            self.disconnect(window, cx);
            cx.stop_propagation();
            return true;
        }
        if !self.captured
            || !self.focus.is_focused(window)
            || key.is_modifier_key()
            || !self.ime_marked.is_empty()
        {
            return false;
        }
        self.key(key, true, window, cx);
        true
    }

    pub(in crate::ui) fn release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ime_marked.clear();
        if !self.captured {
            return;
        }
        self.captured = false;
        cx.emit(DesktopEvent::ChromeChanged);
        self.buttons = 0;
        self.modifiers = Modifiers::default();
        self.keys.clear();
        self.last_pointer = None;
        self.wheel = point(0., 0.);
        self.send(RemoteInput::Release, window, cx);
        if self.focus.is_focused(window) {
            window.blur(cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_read_only(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release(window, cx);
        self.view_only = !self.view_only;
        cx.emit(DesktopEvent::ChromeChanged);
        if let Some(session) = &mut self.session
            && let Err(error) = session.set_view_only(self.view_only)
        {
            self.end(Status::Failed(error), window, cx);
            return;
        }
        window.focus(&self.pan_focus, cx);
        cx.notify();
    }

    pub(super) fn ctrl_alt_del(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active || self.view_only || self.screen.is_none() {
            return;
        }
        self.release(window, cx);
        for (keysym, down) in [
            (key::Control_L, true),
            (key::Alt_L, true),
            (key::Delete, true),
            (key::Delete, false),
            (key::Alt_L, false),
            (key::Control_L, false),
        ] {
            self.send(RemoteInput::Key { keysym, down }, window, cx);
        }
    }

    fn modifiers(&mut self, m: Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        if !self.captured {
            return;
        }
        let old = std::mem::replace(&mut self.modifiers, m);
        for (keysym, was, down) in [
            (key::Shift_L, old.shift, m.shift),
            (key::Control_L, old.control, m.control),
            (key::Alt_L, old.alt, m.alt),
            (key::Super_L, old.platform, m.platform),
        ] {
            if down != was {
                self.send(RemoteInput::Key { keysym, down }, window, cx);
            }
        }
    }

    pub(super) fn leave_control(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        cx.stop_propagation();
        self.exit_fullscreen(window, cx);
        self.release(window, cx);
        if self.screen.is_some() {
            window.focus(&self.pan_focus, cx);
        }
    }

    pub(super) fn key(
        &mut self,
        k: &Keystroke,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.captured || !self.active || !self.focus.is_focused(window) {
            return;
        }
        if down && desktop::release_key(k) {
            self.leave_control(window, cx);
            return;
        }
        if k.is_modifier_key() || (down && !self.ime_marked.is_empty()) {
            return;
        }
        let id = key_identity(&k.key);
        let code = if down {
            keysym(k).map(|sym| *self.keys.entry(id).or_insert(sym))
        } else {
            self.keys.remove(&id)
        };
        if let Some(keysym) = code {
            window.prevent_default();
            cx.stop_propagation();
            self.modifiers(k.modifiers, window, cx);
            self.send(RemoteInput::Key { keysym, down }, window, cx);
        }
    }

    pub(super) fn pan_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.fullscreen.is_some() && desktop::release_key(&e.keystroke) {
            self.leave_control(window, cx);
            return;
        }
        if self.captured || !self.actual || !self.pan_focus.is_focused(window) {
            return;
        }
        desktop::pan_key(&self.pan, e, window, cx);
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active
            || self.screen.is_none()
            || self
                .viewport
                .get()
                .and_then(|v| v.remote(e.position, false))
                .is_none()
        {
            return;
        }
        if self.view_only {
            window.focus(&self.pan_focus, cx);
            return;
        }
        window.focus(&self.focus, cx);
        self.captured = true;
        cx.emit(DesktopEvent::ChromeChanged);
        self.buttons |= button(e.button);
        self.modifiers(e.modifiers, window, cx);
        self.pointer(e.position, false, window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.captured && self.buttons & button(e.button) != 0 {
            self.buttons &= !button(e.button);
            if self.viewport.get().is_none() {
                self.release(window, cx);
                return;
            }
            self.pointer(e.position, true, window, cx);
        }
    }

    fn pointer(
        &mut self,
        p: Point<Pixels>,
        clamp: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.captured
            && let Some((x, y)) = self.viewport.get().and_then(|v| v.remote(p, clamp))
        {
            self.last_pointer = Some(p);
            self.send(
                RemoteInput::Pointer {
                    x,
                    y,
                    buttons: self.buttons,
                },
                window,
                cx,
            );
        }
    }

    fn scroll(&mut self, e: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.actual && (!self.captured || e.modifiers.alt) {
            let delta = e.delta.pixel_delta(window.line_height());
            if e.modifiers.shift && delta.x == Pixels::ZERO {
                self.pan
                    .set_offset(self.pan.offset() + point(delta.y, Pixels::ZERO));
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if !self.captured {
            return;
        }
        let Some((x, y)) = self
            .viewport
            .get()
            .and_then(|v| v.remote(e.position, false))
        else {
            return;
        };
        self.modifiers(e.modifiers, window, cx);
        let (vertical, horizontal) = wheel_steps(&mut self.wheel, e.delta);
        // Each RFB wheel tick is a press/release pair. Preserve held drag buttons.
        for (steps, positive, negative) in [(vertical, 8, 16), (horizontal, 32, 64)] {
            let bit = if steps > 0 { positive } else { negative };
            for _ in 0..steps.unsigned_abs() {
                for buttons in [self.buttons | bit, self.buttons] {
                    self.send(RemoteInput::Pointer { x, y, buttons }, window, cx);
                }
            }
        }
        cx.stop_propagation();
    }
}

impl desktop::ImeTarget for Desktop {
    fn composing(&self, generation: u64, window: Option<&Window>) -> Option<&str> {
        (self.generation == generation
            && self.captured
            && self.active
            && !self.view_only
            && window.is_none_or(|w| self.focus.is_focused(w) && w.is_window_active()))
        .then_some(&self.ime_marked)
    }
    fn set_preedit(&mut self, text: String) {
        self.ime_marked = text;
    }
    fn type_char(&mut self, ch: char, window: &mut Window, cx: &mut Context<Self>) {
        let keysym = Keysym::from_char(ch).raw();
        for down in [true, false] {
            self.send(RemoteInput::Key { keysym, down }, window, cx);
        }
    }
}

fn wheel_steps(remainder: &mut Point<f32>, delta: ScrollDelta) -> (i8, i8) {
    let lines = match delta {
        ScrollDelta::Pixels(p) => point(f32::from(p.x) / 40., f32::from(p.y) / 40.),
        ScrollDelta::Lines(p) => p,
    };
    let axis = |rest: &mut f32, n: f32| {
        let total = *rest + n;
        *rest = total.fract();
        total.trunc().clamp(-12., 12.) as i8
    };
    (
        axis(&mut remainder.y, lines.y),
        axis(&mut remainder.x, lines.x),
    )
}

// GPUI may report a shifted symbol on press, then the base key on release.
// Always release the original keysym, including on repeat or a layout change.
fn key_identity(name: &str) -> String {
    if name.len() == 1
        && let Some(i) = r#"~!@#$%^&*()_+{}|:"<>?"#
            .bytes()
            .position(|b| b == name.as_bytes()[0])
    {
        return (br#"`1234567890-=[]\;',./"#[i] as char).to_string();
    }
    name.to_lowercase()
}
fn button(btn: MouseButton) -> u8 {
    match btn {
        MouseButton::Left => 1,
        MouseButton::Middle => 2,
        MouseButton::Right => 4,
        _ => 0,
    }
}

fn keysym(k: &Keystroke) -> Option<u32> {
    Some(match k.key.as_str() {
        "enter" | "return" => key::Return,
        "escape" => key::Escape,
        "tab" => key::Tab,
        "space" | " " => key::space,
        "backspace" => key::BackSpace,
        "delete" => key::Delete,
        "capslock" => key::Caps_Lock,
        "numlock" => key::Num_Lock,
        "scrolllock" => key::Scroll_Lock,
        "printscreen" => key::Print,
        "pause" => key::Pause,
        "menu" => key::Menu,
        "insert" => key::Insert,
        "left" => key::Left,
        "right" => key::Right,
        "up" => key::Up,
        "down" => key::Down,
        "home" => key::Home,
        "end" => key::End,
        "pageup" => key::Page_Up,
        "pagedown" => key::Page_Down,
        name => {
            if let Some(n) = name
                .strip_prefix('f')
                .and_then(|n| n.parse::<u32>().ok())
                .filter(|n| (1..=24).contains(n))
            {
                return Some(key::F1 + n - 1);
            }
            let single_char = |s: &str| {
                let mut chars = s.chars();
                let ch = chars.next()?;
                (chars.next().is_none() && !ch.is_control()).then_some(ch)
            };
            let ch = k
                .key_char
                .as_deref()
                .and_then(single_char)
                .or_else(|| single_char(name))?;
            Keysym::from_char(ch).raw()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{Keystroke, ScrollDelta, key, key_identity, keysym, point, px, wheel_steps};
    #[test]
    fn shifted_releases_and_high_resolution_wheels() {
        for (press, release) in [("!", "1"), ("A", "a"), ("?", "/"), (":", ";"), ("~", "`")] {
            assert_eq!(key_identity(press), key_identity(release));
        }
        let mut rest = point(0., 0.);
        for expected in [(0, 0), (0, 0), (0, 0), (1, -1)] {
            assert_eq!(
                wheel_steps(&mut rest, ScrollDelta::Pixels(point(px(-10.), px(10.)))),
                expected
            );
        }
        assert_eq!(
            wheel_steps(&mut rest, ScrollDelta::Lines(point(2., -3.))),
            (-3, 2)
        );
    }
    #[test]
    fn special_and_printable_keys() {
        for (name, expected) in [
            ("a", key::a),
            ("left", key::Left),
            ("f12", key::F12),
            ("enter", key::Return),
        ] {
            assert_eq!(keysym(&Keystroke::parse(name).unwrap()), Some(expected));
        }
        let mut k = Keystroke::parse("a").unwrap();
        k.key_char = Some("ä".into());
        assert_eq!(keysym(&k), Some(key::adiaeresis));
    }
}

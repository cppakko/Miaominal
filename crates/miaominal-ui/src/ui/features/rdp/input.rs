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
                && let Some(view) = this.viewport.get()
                && let Some((x, y)) = view.remote(event.position, this.buttons != 0)
            {
                let inside = view.visible.contains(&event.position);
                this.last_pointer = Some(event.position);
                let hover_changed = this.pointer.set_hovered(inside);
                let pos_changed = this.pointer.set_local_position((x, y));
                this.pointer.sync_host_cursor(this.captured, window);
                if hover_changed || pos_changed {
                    cx.notify();
                }
                this.send(RemoteInput::Move(x, y), window, cx);
            } else {
                let hover_changed = this.pointer.set_hovered(false);
                this.pointer.sync_host_cursor(false, window);
                if hover_changed {
                    cx.notify();
                }
            }
        }))
        .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
            if !*hovered {
                let hover_changed = this.pointer.set_hovered(false);
                this.pointer.sync_host_cursor(false, window);
                if hover_changed {
                    cx.notify();
                }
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
            this.physical_modifiers = e.modifiers;
            cx.notify();
            #[cfg(target_os = "macos")]
            this.sync_capslock(e.capslock.on, window, cx);
            this.sync_modifiers_from_flags(e.modifiers, window, cx)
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
            #[cfg(target_os = "macos")]
            self.sync_capslock(window.capslock().on, window, cx);
            self.pointer.sync_host_cursor(true, window);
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
        self.key(key, true, window, cx);
        true
    }

    pub(in crate::ui) fn release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pause_clipboard(cx);
        self.pointer.release();
        if !self.captured {
            return;
        }
        self.send(RemoteInput::Release, window, cx);
        self.captured = false;
        self.buttons = 0;
        self.physical_modifiers = Modifiers::default();
        self.modifiers = Modifiers::default();
        self.capslock = None;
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
        let hover_changed = self.pointer.set_hovered(true);
        let pos_changed = self.pointer.set_local_position((x, y));
        self.pointer.sync_host_cursor(self.captured, window);
        if hover_changed || pos_changed {
            cx.notify();
        }
        if event.button == MouseButton::Left && event.modifiers.alt && self.preferences().clipboard
        {
            self.clipboard.press((x, y), window);
            cx.notify();
            return;
        }
        self.buttons |= bit;
        self.physical_modifiers = event.modifiers;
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
    #[cfg(target_os = "macos")]
    fn sync_capslock(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.captured || self.capslock == Some(on) {
            return;
        }
        self.capslock = Some(on);
        self.send(
            RemoteInput::SyncLocks {
                caps_lock: on,
                num_lock: true,
            },
            window,
            cx,
        );
    }

    fn sync_modifiers_from_flags(
        &mut self,
        next: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = flags_modifiers(next, self.modifiers, cfg!(target_os = "macos"));
        self.sync_modifiers(next, window, cx);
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
        if !self.captured {
            return;
        }
        if down && release_key(key) {
            self.leave_control(window, cx);
            return;
        }
        // Pair releases with the original destination even if a modifier
        // was released first or full screen changed while a key was held.
        let mapped = scancode(&key.key);
        let code = mapped.map(|(code, _)| code);
        let shifted = mapped.is_some_and(|(_, shifted)| shifted);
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
        if down {
            self.sync_modifiers(key_down_modifiers(key.modifiers, shifted), window, cx);
            if let Some(code) = code {
                self.send(RemoteInput::Key(code, true), window, cx);
            } else if !key.modifiers.control
                && !key.modifiers.platform
                && let Some(text) = &key.key_char
            {
                for ch in text.chars().filter(|ch| !ch.is_control()) {
                    self.send(RemoteInput::Unicode(ch), window, cx);
                }
            }
        } else if let Some(code) = code {
            self.send(RemoteInput::Key(code, false), window, cx);
            self.sync_modifiers(
                key_up_modifiers(key.modifiers, self.physical_modifiers),
                window,
                cx,
            );
        }
    }
}

/// On macOS, defer pressing remote Left Win (`platform`) on standalone modifier
/// transitions until an actual key or mouse event arrives with `Cmd` held.
/// Otherwise `Cmd+Tab` / `Cmd+Space` (intercepted by macOS before reaching GPUI)
/// would leave a bare Left Win press+release on Windows and pop open the Start Menu.
fn flags_modifiers(next: Modifiers, current: Modifiers, defer_platform_press: bool) -> Modifiers {
    if defer_platform_press && next.platform && !current.platform {
        Modifiers {
            platform: false,
            ..next
        }
    } else {
        next
    }
}

/// GPUI folds `Shift` into non-letter keys (e.g. `Shift + 8` -> `key: "*"`,
/// `modifiers.shift: false`). Restore `shift` before sending the underlying
/// set-1 scancode so the remote host does not receive a premature Shift release.
fn key_down_modifiers(modifiers: Modifiers, requires_shift: bool) -> Modifiers {
    Modifiers {
        shift: modifiers.shift || requires_shift,
        ..modifiers
    }
}

/// After releasing a key, restore Shift to the true physical modifier state so
/// holding Shift across multiple shifted symbols stays held, while a synthetic
/// shifted key (without physical Shift) cleanly releases Shift.
fn key_up_modifiers(modifiers: Modifiers, physical: Modifiers) -> Modifiers {
    Modifiers {
        shift: modifiers.shift || physical.shift,
        ..modifiers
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

// GPUI 0.3 exposes logical keys and clears `modifiers.shift` for shifted
// non-letter symbols. Return `(set1_scancode, requires_shift)` so both press
// and release map to the same physical key while keeping Shift synchronized.
fn scancode(key: &str) -> Option<(u16, bool)> {
    if key.len() == 1 {
        let raw = key.as_bytes()[0];
        if let Some(index) = b"!@#$%^&*()_+".iter().position(|&b| b == raw) {
            return Some((2 + index as u16, true));
        }
        let shifted = raw.is_ascii_uppercase();
        let c = raw.to_ascii_lowercase();
        for (row, start) in [
            (b"1234567890-=".as_slice(), 2),
            (b"qwertyuiop[]", 16),
            (b"asdfghjkl;'`", 30),
            (b"zxcvbnm,./", 44),
        ] {
            if let Some(index) = row.iter().position(|&b| b == c) {
                return Some((start + index as u16, shifted));
            }
        }
    }
    Some(match key {
        "escape" => (1, false),
        "backspace" => (14, false),
        "tab" => (15, false),
        "enter" | "return" => (28, false),
        "space" | " " => (57, false),
        "capslock" => (58, false),
        "{" => (26, true),
        "}" => (27, true),
        ":" => (39, true),
        "\"" => (40, true),
        "~" => (41, true),
        "\\" => (43, false),
        "|" => (43, true),
        "<" => (51, true),
        ">" => (52, true),
        "?" => (53, true),
        "home" => (0xe047, false),
        "end" => (0xe04f, false),
        "insert" => (0xe052, false),
        "delete" => (0xe053, false),
        "pageup" => (0xe049, false),
        "pagedown" => (0xe051, false),
        "left" => (0xe04b, false),
        "right" => (0xe04d, false),
        "up" => (0xe048, false),
        "down" => (0xe050, false),
        "f11" => (87, false),
        "f12" => (88, false),
        "numlock" => (69, false),
        "scrolllock" => (70, false),
        "printscreen" => (0xe037, false),
        "contextmenu" | "apps" => (0xe05d, false),
        "numpad0" => (82, false),
        "numpad1" => (79, false),
        "numpad2" => (80, false),
        "numpad3" => (81, false),
        "numpad4" => (75, false),
        "numpad5" => (76, false),
        "numpad6" => (77, false),
        "numpad7" => (71, false),
        "numpad8" => (72, false),
        "numpad9" => (73, false),
        "numpaddecimal" => (83, false),
        "numpadadd" => (78, false),
        "numpadsubtract" => (74, false),
        "numpadmultiply" => (55, false),
        "numpaddivide" => (0xe035, false),
        "numpadenter" => (0xe01c, false),
        _ => {
            let n = key.strip_prefix('f')?.parse::<u16>().ok()?;
            if !(1..=10).contains(&n) {
                return None;
            }
            (58 + n, false)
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

#[cfg(test)]
mod tests {
    use super::{
        MAX_WHEEL_CHUNKS, Modifiers, flags_modifiers, key_down_modifiers, key_up_modifiers,
        scancode, split_wheel_units,
    };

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
    fn scancode_maps_common_shifted_and_extended_keys() {
        assert_eq!(scancode("a"), Some((30, false)));
        assert_eq!(scancode("A"), Some((30, true)));
        assert_eq!(scancode("8"), Some((9, false)));
        assert_eq!(scancode("*"), Some((9, true)));
        assert_eq!(scancode("\\"), Some((43, false)));
        assert_eq!(scancode("|"), Some((43, true)));
        for (shifted, unshifted) in [
            ("!", "1"),
            ("@", "2"),
            ("#", "3"),
            ("$", "4"),
            ("%", "5"),
            ("^", "6"),
            ("&", "7"),
            ("*", "8"),
            ("(", "9"),
            (")", "0"),
            ("_", "-"),
            ("+", "="),
            ("{", "["),
            ("}", "]"),
            (":", ";"),
            ("\"", "'"),
            ("~", "`"),
            ("|", "\\"),
            ("<", ","),
            (">", "."),
            ("?", "/"),
        ] {
            let (s_code, s_shift) = scancode(shifted).expect(shifted);
            let (u_code, u_shift) = scancode(unshifted).expect(unshifted);
            assert_eq!(s_code, u_code, "{shifted} vs {unshifted}");
            assert!(s_shift, "{shifted} must require shift");
            assert!(!u_shift, "{unshifted} must not require shift");
        }
        assert_eq!(scancode("escape"), Some((1, false)));
        assert_eq!(scancode("delete"), Some((0xe053, false)));
        assert_eq!(scancode("printscreen"), Some((0xe037, false)));
        assert_eq!(scancode("apps"), Some((0xe05d, false)));
        assert_eq!(scancode("numpadenter"), Some((0xe01c, false)));
        assert_eq!(scancode("f1"), Some((59, false)));
        assert_eq!(scancode("f12"), Some((88, false)));
        assert_eq!(scancode("f13"), None);
    }

    #[test]
    fn shift_folded_symbols_preserve_remote_shift_state() {
        let shift_held = Modifiers {
            shift: true,
            ..Default::default()
        };
        let gpui_folded_asterisk = Modifiers::default();
        // GPUI clears `shift` when reporting `key: "*"` for Shift+8.
        let (_, requires_shift) = scancode("*").unwrap();
        assert!(key_down_modifiers(gpui_folded_asterisk, requires_shift).shift);
        // Releasing `8` while Shift is still physically held keeps Shift down.
        assert!(key_up_modifiers(gpui_folded_asterisk, shift_held).shift);
        // Releasing `8` after Shift was released (or without physical Shift) leaves Shift up.
        assert!(!key_up_modifiers(gpui_folded_asterisk, Modifiers::default()).shift);
    }

    #[test]
    fn macos_defers_standalone_platform_press_until_chord_arrives() {
        let cmd = Modifiers {
            platform: true,
            ..Default::default()
        };
        // Pressing Cmd alone on macOS defers Left Win so Cmd+Tab/Space won't open Start Menu.
        assert!(!flags_modifiers(cmd, Modifiers::default(), true).platform);
        // Once a chord (e.g. Cmd+R) has pressed remote Left Win, releasing Cmd still releases it.
        assert!(!flags_modifiers(Modifiers::default(), cmd, true).platform);
        // While remote Left Win is already held, keeping Cmd held keeps it pressed.
        assert!(flags_modifiers(cmd, cmd, true).platform);
        // Non-macOS platforms forward standalone Super/Win transitions immediately.
        assert!(flags_modifiers(cmd, Modifiers::default(), false).platform);
    }
}

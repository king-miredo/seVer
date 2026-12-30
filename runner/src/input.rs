//! Feed SDL3 keyboard and mouse state into the VM input registers.

use sdl3::keyboard::{Keycode, Mod};
use sdl3::mouse::{MouseButton, MouseState};
use sver_vm::Machine;
use sver_vm::input::{key_code, key_event, key_flag, mouse_button};

/// Input events and pointer state collected from SDL.
pub struct Input {
    pending: Vec<u32>,
    x: u32,
    y: u32,
    buttons: u32,
    /// Button transitions since the last feed: position and button bits
    /// after the change.
    mouse_samples: Vec<(u32, u32, u32)>,
    /// Wheel amount (positive is up) since the last feed, in wheel units.
    wheel_delta: f64,
}

impl Input {
    pub fn new() -> Self {
        Self {
            pending: Vec::new(),
            x: 0,
            y: 0,
            buttons: 0,
            mouse_samples: Vec::new(),
            wheel_delta: 0.0,
        }
    }

    /// Record one SDL mouse button change before the next feed, so a fast
    /// click is not lost when the button is released before the next poll.
    #[allow(clippy::too_many_arguments)]
    pub fn push_mouse_button(
        &mut self,
        x: f32,
        y: f32,
        button: MouseButton,
        pressed: bool,
        density: f32,
        pixel_scale: u32,
        width: u32,
        height: u32,
        origin: (f32, f32),
    ) {
        let bit = match button {
            MouseButton::Left => mouse_button::LEFT,
            MouseButton::Right => mouse_button::RIGHT,
            MouseButton::Middle => mouse_button::MIDDLE,
            _ => return,
        };
        if pressed {
            self.buttons |= bit;
        } else {
            self.buttons &= !bit;
        }
        let (mx, my) = framebuffer_position(x, y, density, pixel_scale, width, height, origin);
        self.mouse_samples.push((mx, my, self.buttons));
    }

    /// Record a mouse wheel amount (positive is up) for the host UI service.
    /// SDL gives a float `y`; small touchpad steps add up before they become
    /// whole wheel steps.
    pub fn push_wheel(&mut self, delta: f32) {
        if delta.is_finite() && delta != 0.0 {
            self.wheel_delta += f64::from(delta);
        }
    }

    /// Take the whole wheel steps since the last call and keep the fraction.
    fn take_wheel_steps(&mut self) -> i32 {
        let steps = self.wheel_delta.trunc();
        self.wheel_delta -= steps;
        steps.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
    }

    pub fn push_key(&mut self, key: Option<Keycode>, mods: Mod, released: bool) {
        let Some(key) = key else {
            return;
        };
        if let Some(event) = key_to_event(key, mods, released) {
            self.pending.push(event);
        }
    }

    /// Store the mouse position in framebuffer pixels. SDL reports the mouse
    /// in window points; `density` converts points to host pixels, `origin`
    /// removes the fullscreen black bar offset in host pixels, and
    /// `pixel_scale` converts host pixels to framebuffer pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn update_mouse(
        &mut self,
        x: f32,
        y: f32,
        density: f32,
        pixel_scale: u32,
        width: u32,
        height: u32,
        origin: (f32, f32),
        buttons: u32,
    ) {
        let (mx, my) = framebuffer_position(x, y, density, pixel_scale, width, height, origin);
        self.x = mx;
        self.y = my;
        self.buttons = buttons;
    }

    /// Push new key events, queued button changes and the current mouse state
    /// into the machine.
    pub fn feed(&mut self, machine: &mut Machine) {
        for event in self.pending.drain(..) {
            machine.bus.push_key_event(event);
        }
        for (x, y, buttons) in self.mouse_samples.drain(..) {
            machine.bus.push_mouse_sample(x, y, buttons);
        }
        let steps = self.take_wheel_steps();
        if steps != 0 {
            machine.bus.push_wheel(steps);
        }
        machine.bus.set_mouse(self.x, self.y, self.buttons);
    }
}

/// Convert window points to framebuffer pixels, including the fullscreen
/// picture offset and the runner pixel scale, and clamp to the framebuffer.
/// A point on a black bar clamps to the nearest framebuffer edge.
fn framebuffer_position(
    x: f32,
    y: f32,
    density: f32,
    pixel_scale: u32,
    width: u32,
    height: u32,
    origin: (f32, f32),
) -> (u32, u32) {
    let density = if density.is_finite() && density > 0.0 {
        density
    } else {
        1.0
    };
    let pixel_scale = pixel_scale.max(1) as f32;
    let clamp = |value: f32, offset: f32, limit: u32| -> u32 {
        if !value.is_finite() {
            return 0;
        }
        let limit = limit.saturating_sub(1) as f32;
        ((value * density - offset) / pixel_scale)
            .max(0.0)
            .round()
            .min(limit) as u32
    };
    (clamp(x, origin.0, width), clamp(y, origin.1, height))
}

/// Map SDL mouse buttons to the VM mouse button bits.
pub fn mouse_buttons(mouse: &MouseState) -> u32 {
    let mut buttons = 0;
    if mouse.left() {
        buttons |= mouse_button::LEFT;
    }
    if mouse.right() {
        buttons |= mouse_button::RIGHT;
    }
    if mouse.middle() {
        buttons |= mouse_button::MIDDLE;
    }
    buttons
}

fn key_flags(mods: Mod, released: bool) -> u32 {
    let mut flags = 0;
    if mods.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD) {
        flags |= key_flag::SHIFT;
    }
    if mods.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD) {
        flags |= key_flag::CTRL;
    }
    if mods.intersects(Mod::LALTMOD | Mod::RALTMOD) {
        flags |= key_flag::ALT;
    }
    if released {
        flags |= key_flag::RELEASED;
    }
    flags
}

fn key_to_event(key: Keycode, mods: Mod, released: bool) -> Option<u32> {
    let flags = key_flags(mods, released);
    if let Some(character) = printable(key, flags & key_flag::SHIFT != 0) {
        return Some(key_event(u32::from(character), 0, flags));
    }
    let code = special_code(key)?;
    Some(key_event(0, code, flags))
}

/// Map a key to a typed character using a US layout. Returns None for special
/// keys and modifier keys.
fn printable(key: Keycode, shifted: bool) -> Option<char> {
    let raw = key as u32;
    if (u32::from(b'a')..=u32::from(b'z')).contains(&raw) {
        let base = raw as u8;
        let character = if shifted {
            base.to_ascii_uppercase()
        } else {
            base
        };
        return Some(character as char);
    }
    if (u32::from(b'0')..=u32::from(b'9')).contains(&raw) {
        let digit = (raw - u32::from(b'0')) as usize;
        let character = if shifted {
            b")!@#$%^&*("[digit]
        } else {
            raw as u8
        };
        return Some(character as char);
    }
    let character = match key {
        Keycode::Apostrophe => {
            if shifted {
                '"'
            } else {
                '\''
            }
        }
        Keycode::Grave => {
            if shifted {
                '~'
            } else {
                '`'
            }
        }
        Keycode::Backslash => {
            if shifted {
                '|'
            } else {
                '\\'
            }
        }
        Keycode::Comma => {
            if shifted {
                '<'
            } else {
                ','
            }
        }
        Keycode::Equals => {
            if shifted {
                '+'
            } else {
                '='
            }
        }
        Keycode::LeftBracket => {
            if shifted {
                '{'
            } else {
                '['
            }
        }
        Keycode::Minus => {
            if shifted {
                '_'
            } else {
                '-'
            }
        }
        Keycode::Period => {
            if shifted {
                '>'
            } else {
                '.'
            }
        }
        Keycode::RightBracket => {
            if shifted {
                '}'
            } else {
                ']'
            }
        }
        Keycode::Semicolon => {
            if shifted {
                ':'
            } else {
                ';'
            }
        }
        Keycode::Slash => {
            if shifted {
                '?'
            } else {
                '/'
            }
        }
        Keycode::Space => ' ',
        Keycode::Kp0 => '0',
        Keycode::Kp1 => '1',
        Keycode::Kp2 => '2',
        Keycode::Kp3 => '3',
        Keycode::Kp4 => '4',
        Keycode::Kp5 => '5',
        Keycode::Kp6 => '6',
        Keycode::Kp7 => '7',
        Keycode::Kp8 => '8',
        Keycode::Kp9 => '9',
        Keycode::KpPeriod => '.',
        Keycode::KpDivide => '/',
        Keycode::KpMultiply => '*',
        Keycode::KpMinus => '-',
        Keycode::KpPlus => '+',
        _ => return None,
    };
    Some(character)
}

fn special_code(key: Keycode) -> Option<u32> {
    let code = match key {
        Keycode::Up => key_code::UP,
        Keycode::Down => key_code::DOWN,
        Keycode::Left => key_code::LEFT,
        Keycode::Right => key_code::RIGHT,
        Keycode::Escape => key_code::ESCAPE,
        Keycode::Return | Keycode::KpEnter => key_code::ENTER,
        Keycode::Backspace => key_code::BACKSPACE,
        Keycode::Tab => key_code::TAB,
        Keycode::Delete => key_code::DELETE,
        Keycode::Home => key_code::HOME,
        Keycode::End => key_code::END,
        Keycode::PageUp => key_code::PAGE_UP,
        Keycode::PageDown => key_code::PAGE_DOWN,
        Keycode::Insert => key_code::INSERT,
        Keycode::F1 => key_code::F1,
        Keycode::F2 => key_code::F2,
        Keycode::F3 => key_code::F3,
        Keycode::F4 => key_code::F4,
        Keycode::F5 => key_code::F5,
        Keycode::F6 => key_code::F6,
        Keycode::F7 => key_code::F7,
        Keycode::F8 => key_code::F8,
        Keycode::F9 => key_code::F9,
        Keycode::F10 => key_code::F10,
        Keycode::F11 => key_code::F11,
        Keycode::F12 => key_code::F12,
        _ => return None,
    };
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_respect_shift() {
        assert_eq!(printable(Keycode::A, false), Some('a'));
        assert_eq!(printable(Keycode::A, true), Some('A'));
        assert_eq!(printable(Keycode::Z, false), Some('z'));
    }

    #[test]
    fn digits_and_punctuation_use_us_shifted_symbols() {
        assert_eq!(printable(Keycode::_0, false), Some('0'));
        assert_eq!(printable(Keycode::_0, true), Some(')'));
        assert_eq!(printable(Keycode::_1, true), Some('!'));
        assert_eq!(printable(Keycode::Slash, false), Some('/'));
        assert_eq!(printable(Keycode::Slash, true), Some('?'));
        assert_eq!(printable(Keycode::Space, false), Some(' '));
    }

    #[test]
    fn mouse_scales_back_to_framebuffer_pixels() {
        let mut input = Input::new();
        input.update_mouse(160.0, 80.0, 1.25, 2, 640, 360, (0.0, 0.0), 1);
        assert_eq!(input.x, 100);
        assert_eq!(input.y, 50);
        assert_eq!(input.buttons, 1);
    }

    #[test]
    fn mouse_maps_through_fullscreen_bars() {
        let mut input = Input::new();
        // 640x360 at scale 2 is 1280x720 inside a 1920x1080 window: 320x180 bars.
        input.update_mouse(520.0, 280.0, 1.0, 2, 640, 360, (320.0, 180.0), 0);
        assert_eq!((input.x, input.y), (100, 50));
        // A click on a black bar clamps to the screen edge.
        input.update_mouse(10.0, 1070.0, 1.0, 2, 640, 360, (320.0, 180.0), 0);
        assert_eq!((input.x, input.y), (0, 359));
    }

    #[test]
    fn mouse_button_changes_are_queued_in_order() {
        let mut input = Input::new();
        input.update_mouse(0.0, 0.0, 1.0, 1, 640, 360, (0.0, 0.0), 0);
        input.push_mouse_button(
            160.0,
            80.0,
            MouseButton::Left,
            true,
            1.25,
            2,
            640,
            360,
            (0.0, 0.0),
        );
        input.push_mouse_button(
            160.0,
            80.0,
            MouseButton::Left,
            false,
            1.25,
            2,
            640,
            360,
            (0.0, 0.0),
        );
        assert_eq!(input.mouse_samples, vec![(100, 50, 1), (100, 50, 0)]);
        assert_eq!(input.buttons, 0);
    }

    #[test]
    fn fractional_wheel_values_add_up_to_whole_steps() {
        let mut input = Input::new();
        input.push_wheel(0.25);
        input.push_wheel(0.25);
        input.push_wheel(0.25);
        assert_eq!(input.take_wheel_steps(), 0);
        input.push_wheel(0.25);
        assert_eq!(input.take_wheel_steps(), 1);
        assert_eq!(input.take_wheel_steps(), 0);
        // Negative steps keep the same fraction rule.
        input.push_wheel(-0.5);
        input.push_wheel(-0.5);
        assert_eq!(input.take_wheel_steps(), -1);
        assert_eq!(input.wheel_delta, 0.0);
        // A whole notch passes at once; bad values are ignored.
        input.push_wheel(2.0);
        input.push_wheel(f32::NAN);
        assert_eq!(input.take_wheel_steps(), 2);
    }

    #[test]
    fn special_keys_and_modifiers_are_separate() {
        assert_eq!(printable(Keycode::Left, false), None);
        let event = key_to_event(Keycode::Left, Mod::LSHIFTMOD, false).unwrap();
        assert_eq!(sver_vm::input::event_code(event), key_code::LEFT);
        assert_eq!(sver_vm::input::event_flags(event), key_flag::SHIFT);
        let event = key_to_event(Keycode::A, Mod::NOMOD, true).unwrap();
        assert_eq!(sver_vm::input::event_character(event), 'a' as u32);
        assert_eq!(sver_vm::input::event_flags(event), key_flag::RELEASED);
        assert_eq!(key_to_event(Keycode::LShift, Mod::LSHIFTMOD, false), None);
    }
}

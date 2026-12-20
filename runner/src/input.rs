//! Feed minifb keyboard and mouse state into the VM input registers.

use minifb::{Key, KeyRepeat, MouseButton, MouseMode, Window};
use sver_vm::Machine;
use sver_vm::input::{key_code, key_event, key_flag};

/// Poll the window and push new key events and the current mouse state.
pub fn feed(machine: &mut Machine, window: &Window) {
    let shift = window.is_key_down(Key::LeftShift) || window.is_key_down(Key::RightShift);
    let ctrl = window.is_key_down(Key::LeftCtrl) || window.is_key_down(Key::RightCtrl);
    let alt = window.is_key_down(Key::LeftAlt) || window.is_key_down(Key::RightAlt);
    let mut flags = 0;
    if shift {
        flags |= key_flag::SHIFT;
    }
    if ctrl {
        flags |= key_flag::CTRL;
    }
    if alt {
        flags |= key_flag::ALT;
    }

    for key in window.get_keys_pressed(KeyRepeat::No) {
        if let Some(event) = key_to_event(key, flags, false) {
            machine.bus.push_key_event(event);
        }
    }
    for key in window.get_keys_released() {
        if let Some(event) = key_to_event(key, flags | key_flag::RELEASED, true) {
            machine.bus.push_key_event(event);
        }
    }

    let mut buttons = 0;
    if window.get_mouse_down(MouseButton::Left) {
        buttons |= sver_vm::input::mouse_button::LEFT;
    }
    if window.get_mouse_down(MouseButton::Right) {
        buttons |= sver_vm::input::mouse_button::RIGHT;
    }
    if window.get_mouse_down(MouseButton::Middle) {
        buttons |= sver_vm::input::mouse_button::MIDDLE;
    }
    let (x, y) = window
        .get_mouse_pos(MouseMode::Clamp)
        .unwrap_or((0.0, 0.0));
    machine.bus.set_mouse(
        x.max(0.0).round() as u32,
        y.max(0.0).round() as u32,
        buttons,
    );
}

fn key_to_event(key: Key, flags: u32, released: bool) -> Option<u32> {
    let flags = if released {
        flags | key_flag::RELEASED
    } else {
        flags
    };
    if let Some(character) = printable(key, flags & key_flag::SHIFT != 0) {
        return Some(key_event(u32::from(character), 0, flags));
    }
    let code = special_code(key)?;
    Some(key_event(0, code, flags))
}

/// Map a key to a typed character using a US layout. Returns None for special
/// keys and modifier keys.
fn printable(key: Key, shifted: bool) -> Option<char> {
    let letter = (key as u8).wrapping_sub(Key::A as u8);
    if (key as u8) >= Key::A as u8 && (key as u8) <= Key::Z as u8 {
        let base = b'a' + letter;
        let character = if shifted { base.to_ascii_uppercase() } else { base };
        return Some(character as char);
    }
    let digit = (key as u8).wrapping_sub(Key::Key0 as u8);
    if (key as u8) >= Key::Key0 as u8 && (key as u8) <= Key::Key9 as u8 {
        let character = if shifted {
            b")!@#$%^&*("[usize::from(digit)]
        } else {
            b'0' + digit
        };
        return Some(character as char);
    }
    let character = match key {
        Key::Apostrophe => {
            if shifted {
                '"'
            } else {
                '\''
            }
        }
        Key::Backquote => {
            if shifted {
                '~'
            } else {
                '`'
            }
        }
        Key::Backslash => {
            if shifted {
                '|'
            } else {
                '\\'
            }
        }
        Key::Comma => {
            if shifted {
                '<'
            } else {
                ','
            }
        }
        Key::Equal => {
            if shifted {
                '+'
            } else {
                '='
            }
        }
        Key::LeftBracket => {
            if shifted {
                '{'
            } else {
                '['
            }
        }
        Key::Minus => {
            if shifted {
                '_'
            } else {
                '-'
            }
        }
        Key::Period => {
            if shifted {
                '>'
            } else {
                '.'
            }
        }
        Key::RightBracket => {
            if shifted {
                '}'
            } else {
                ']'
            }
        }
        Key::Semicolon => {
            if shifted {
                ':'
            } else {
                ';'
            }
        }
        Key::Slash => {
            if shifted {
                '?'
            } else {
                '/'
            }
        }
        Key::Space => ' ',
        Key::NumPad0 => '0',
        Key::NumPad1 => '1',
        Key::NumPad2 => '2',
        Key::NumPad3 => '3',
        Key::NumPad4 => '4',
        Key::NumPad5 => '5',
        Key::NumPad6 => '6',
        Key::NumPad7 => '7',
        Key::NumPad8 => '8',
        Key::NumPad9 => '9',
        Key::NumPadDot => '.',
        Key::NumPadSlash => '/',
        Key::NumPadAsterisk => '*',
        Key::NumPadMinus => '-',
        Key::NumPadPlus => '+',
        _ => return None,
    };
    Some(character)
}

fn special_code(key: Key) -> Option<u32> {
    let code = match key {
        Key::Up => key_code::UP,
        Key::Down => key_code::DOWN,
        Key::Left => key_code::LEFT,
        Key::Right => key_code::RIGHT,
        Key::Escape => key_code::ESCAPE,
        Key::Enter | Key::NumPadEnter => key_code::ENTER,
        Key::Backspace => key_code::BACKSPACE,
        Key::Tab => key_code::TAB,
        Key::Delete => key_code::DELETE,
        Key::Home => key_code::HOME,
        Key::End => key_code::END,
        Key::PageUp => key_code::PAGE_UP,
        Key::PageDown => key_code::PAGE_DOWN,
        Key::Insert => key_code::INSERT,
        Key::F1 => key_code::F1,
        Key::F2 => key_code::F2,
        Key::F3 => key_code::F3,
        Key::F4 => key_code::F4,
        Key::F5 => key_code::F5,
        Key::F6 => key_code::F6,
        Key::F7 => key_code::F7,
        Key::F8 => key_code::F8,
        Key::F9 => key_code::F9,
        Key::F10 => key_code::F10,
        Key::F11 => key_code::F11,
        Key::F12 => key_code::F12,
        _ => return None,
    };
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_respect_shift() {
        assert_eq!(printable(Key::A, false), Some('a'));
        assert_eq!(printable(Key::A, true), Some('A'));
        assert_eq!(printable(Key::Z, false), Some('z'));
    }

    #[test]
    fn digits_and_punctuation_use_us_shifted_symbols() {
        assert_eq!(printable(Key::Key0, false), Some('0'));
        assert_eq!(printable(Key::Key0, true), Some(')'));
        assert_eq!(printable(Key::Key1, true), Some('!'));
        assert_eq!(printable(Key::Slash, false), Some('/'));
        assert_eq!(printable(Key::Slash, true), Some('?'));
        assert_eq!(printable(Key::Space, false), Some(' '));
    }

    #[test]
    fn special_keys_and_modifiers_are_separate() {
        assert_eq!(printable(Key::Left, false), None);
        let event = key_to_event(Key::Left, key_flag::SHIFT, false).unwrap();
        assert_eq!(sver_vm::input::event_code(event), key_code::LEFT);
        assert_eq!(sver_vm::input::event_flags(event), key_flag::SHIFT);
        let event = key_to_event(Key::A, 0, true).unwrap();
        assert_eq!(sver_vm::input::event_character(event), 'a' as u32);
        assert_eq!(
            sver_vm::input::event_flags(event),
            key_flag::RELEASED
        );
        assert_eq!(key_to_event(Key::LeftShift, 0, false), None);
    }
}

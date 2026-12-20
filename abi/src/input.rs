//! Keyboard event and mouse state registers in the device window.
//!
//! All registers are 32-bit words. Reading `KEY_EVENT` removes the next event
//! from the keyboard queue. A read returns 0 when the queue is empty.

/// Input registers start here.
pub const INPUT_BASE: u32 = 0x1000_0400;
/// Read-only (read pops): next keyboard event, or 0 when empty.
pub const KEY_EVENT: u32 = INPUT_BASE;
/// Read-only: mouse X in framebuffer pixels.
pub const MOUSE_X: u32 = INPUT_BASE + 4;
/// Read-only: mouse Y in framebuffer pixels.
pub const MOUSE_Y: u32 = INPUT_BASE + 8;
/// Read-only: mouse button state bits. See [`mouse_button`].
pub const MOUSE_BUTTONS: u32 = INPUT_BASE + 12;
/// End of the input register block.
pub const INPUT_REGS_END: u32 = INPUT_BASE + 16;

/// Keyboard event layout: bits 0–15 are a Unicode code point (0 for special
/// keys), bits 16–23 are a [`key_code`] value (0 for character keys), and
/// bits 24–31 are [`key_flag`] bits. Event word 0 means "no event".
pub const KEY_CHAR_MASK: u32 = 0x0000_ffff;
pub const KEY_CODE_MASK: u32 = 0x00ff_0000;
pub const KEY_CODE_SHIFT: u32 = 16;
pub const KEY_FLAG_SHIFT: u32 = 24;

/// Keyboard event flag bits.
pub mod key_flag {
    /// The key was released. Clear for a press.
    pub const RELEASED: u32 = 1;
    /// Shift was held when the event happened.
    pub const SHIFT: u32 = 2;
    /// Ctrl was held when the event happened.
    pub const CTRL: u32 = 4;
    /// Alt was held when the event happened.
    pub const ALT: u32 = 8;
}

/// Special keys. Character keys use code 0 and put their character in the
/// low 16 bits instead.
pub mod key_code {
    pub const UP: u32 = 1;
    pub const DOWN: u32 = 2;
    pub const LEFT: u32 = 3;
    pub const RIGHT: u32 = 4;
    pub const ESCAPE: u32 = 5;
    pub const ENTER: u32 = 6;
    pub const BACKSPACE: u32 = 7;
    pub const TAB: u32 = 8;
    pub const DELETE: u32 = 9;
    pub const HOME: u32 = 10;
    pub const END: u32 = 11;
    pub const PAGE_UP: u32 = 12;
    pub const PAGE_DOWN: u32 = 13;
    pub const INSERT: u32 = 14;
    pub const F1: u32 = 15;
    pub const F2: u32 = 16;
    pub const F3: u32 = 17;
    pub const F4: u32 = 18;
    pub const F5: u32 = 19;
    pub const F6: u32 = 20;
    pub const F7: u32 = 21;
    pub const F8: u32 = 22;
    pub const F9: u32 = 23;
    pub const F10: u32 = 24;
    pub const F11: u32 = 25;
    pub const F12: u32 = 26;
}

/// Mouse button bits for `MOUSE_BUTTONS`.
pub mod mouse_button {
    pub const LEFT: u32 = 1;
    pub const RIGHT: u32 = 2;
    pub const MIDDLE: u32 = 4;
}

/// Build a keyboard event word from a character, special key code and flags.
pub const fn key_event(character: u32, code: u32, flags: u32) -> u32 {
    (character & KEY_CHAR_MASK)
        | ((code & 0xff) << KEY_CODE_SHIFT)
        | ((flags & 0xff) << KEY_FLAG_SHIFT)
}

/// The Unicode code point of a keyboard event, or 0 for a special key.
pub const fn event_character(event: u32) -> u32 {
    event & KEY_CHAR_MASK
}

/// The special key code of a keyboard event, or 0 for a character key.
pub const fn event_code(event: u32) -> u32 {
    (event & KEY_CODE_MASK) >> KEY_CODE_SHIFT
}

/// The flags of a keyboard event.
pub const fn event_flags(event: u32) -> u32 {
    event >> KEY_FLAG_SHIFT
}

/// Read and remove the next keyboard event, or 0 when none is ready.
pub fn read_key_event() -> u32 {
    unsafe { core::ptr::read_volatile(KEY_EVENT as *const u32) }
}

/// Read the current mouse position and button bits.
pub fn mouse_state() -> (u32, u32, u32) {
    unsafe {
        (
            core::ptr::read_volatile(MOUSE_X as *const u32),
            core::ptr::read_volatile(MOUSE_Y as *const u32),
            core::ptr::read_volatile(MOUSE_BUTTONS as *const u32),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_do_not_overlap_each_other() {
        assert_eq!(KEY_EVENT, INPUT_BASE);
        assert_eq!(MOUSE_X, INPUT_BASE + 4);
        assert_eq!(MOUSE_Y, INPUT_BASE + 8);
        assert_eq!(MOUSE_BUTTONS, INPUT_BASE + 12);
        assert_eq!(INPUT_REGS_END, INPUT_BASE + 16);
    }

    #[test]
    fn event_fields_round_trip() {
        let event = key_event('A' as u32, 0, key_flag::SHIFT);
        assert_eq!(event_character(event), 'A' as u32);
        assert_eq!(event_code(event), 0);
        assert_eq!(event_flags(event), key_flag::SHIFT);
        let event = key_event(0, key_code::LEFT, key_flag::RELEASED);
        assert_eq!(event_character(event), 0);
        assert_eq!(event_code(event), key_code::LEFT);
        assert_eq!(event_flags(event), key_flag::RELEASED);
        assert_ne!(event, 0);
    }
}

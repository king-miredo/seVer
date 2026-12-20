//! seVer draw-engine and input demo.
//!
//! Builds a draw list in a static buffer, submits it to the screen surface,
//! and responds to the keyboard and mouse. It uses only the bare-machine
//! devices, so it runs without a kernel.

#![no_std]
#![no_main]

use sver_abi::display::Frame;
use sver_abi::draw::{LIST_MAGIC, LIST_VERSION, gray, image_format, op, submit};
use sver_abi::input::{
    event_character, event_code, event_flags, key_code, key_flag, mouse_state, read_key_event,
};

sver_rt::entry!();

/// The whole list buffer: 8 KiB of words for the header and ops, then 8 KiB
/// of data (strings, masks, bitmaps). Data is referenced by a fixed byte
/// offset from the start of the buffer.
const BUF_WORDS: usize = 4096;
const DATA_BASE: usize = (BUF_WORDS / 2) * 4;

static mut BUF: [u32; BUF_WORDS] = [0; BUF_WORDS];

/// 8x8 gray4 sprite: a bright ring with a dark diamond center.
const SPRITE: [u8; 32] = [
    0x00, 0xcc, 0xcc, 0x00, 0xc0, 0xff, 0xff, 0x0c, 0xfc, 0xfa, 0xaf, 0xcf, 0xfc, 0xaf, 0xfa,
    0xcf, 0xfc, 0xaf, 0xfa, 0xcf, 0xfc, 0xfa, 0xaf, 0xcf, 0xc0, 0xff, 0xff, 0x0c, 0x00, 0xcc,
    0xcc, 0x00,
];

/// 8x8 1-bit heart mask. Bit 0 of each byte is the leftmost pixel.
const HEART: [u8; 8] = [0x66, 0xff, 0xff, 0xff, 0x7e, 0x3c, 0x18, 0x00];

struct List {
    base: *mut u8,
    words: usize,
    data: usize,
}

impl List {
    fn new(base: *mut u8) -> Self {
        Self {
            base,
            words: 0,
            data: 0,
        }
    }

    fn push_word(&mut self, word: u32) {
        unsafe {
            core::ptr::write_volatile(self.base.add(self.words * 4) as *mut u32, word);
        }
        self.words += 1;
    }

    fn begin(&mut self, target: u32) {
        self.words = 0;
        self.data = 0;
        self.push_word(LIST_MAGIC);
        self.push_word(LIST_VERSION);
        self.push_word(target);
        self.push_word(0); // clip count 0: whole surface
    }

    fn push_op(&mut self, opcode: u32, fields: &[u32]) {
        self.push_word(opcode);
        self.push_word(fields.len() as u32 + 2);
        for &field in fields {
            self.push_word(field);
        }
    }

    /// Copy bytes into the data area and return their byte offset.
    fn push_data(&mut self, bytes: &[u8]) -> u32 {
        self.data = (self.data + 3) & !3;
        let offset = DATA_BASE + self.data;
        for (index, &byte) in bytes.iter().enumerate() {
            unsafe {
                core::ptr::write_volatile(self.base.add(offset + index), byte);
            }
        }
        self.data += bytes.len();
        offset as u32
    }

    fn text(&mut self, x: i32, y: i32, color: u32, text: &str, scale: u32) {
        let offset = self.push_data(text.as_bytes());
        self.push_op(
            op::TEXT,
            &[x as u32, y as u32, color, offset, text.len() as u32, scale],
        );
    }

    fn submit(&mut self) -> u32 {
        self.push_op(op::END, &[]);
        let slice =
            unsafe { core::slice::from_raw_parts(self.base as *const u32, BUF_WORDS) };
        submit(slice)
    }
}

fn push_bytes(dst: &mut [u8], length: &mut usize, bytes: &[u8]) {
    for &byte in bytes {
        if *length < dst.len() {
            dst[*length] = byte;
            *length += 1;
        }
    }
}

fn push_str(dst: &mut [u8], length: &mut usize, text: &str) {
    push_bytes(dst, length, text.as_bytes());
}

fn push_u32(dst: &mut [u8], length: &mut usize, mut value: u32) {
    let mut digits = [0u8; 10];
    let mut count = 0;
    loop {
        digits[count] = b'0' + (value % 10) as u8;
        count += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    while count > 0 {
        count -= 1;
        push_bytes(dst, length, &[digits[count]]);
    }
}

fn code_name(code: u32) -> &'static str {
    match code {
        key_code::UP => "UP",
        key_code::DOWN => "DOWN",
        key_code::LEFT => "LEFT",
        key_code::RIGHT => "RIGHT",
        key_code::ESCAPE => "ESC",
        key_code::ENTER => "ENTER",
        key_code::BACKSPACE => "BACKSPACE",
        key_code::TAB => "TAB",
        key_code::DELETE => "DELETE",
        key_code::HOME => "HOME",
        key_code::END => "END",
        key_code::PAGE_UP => "PAGEUP",
        key_code::PAGE_DOWN => "PAGEDOWN",
        key_code::INSERT => "INSERT",
        _ => "KEY",
    }
}

struct State {
    typed: [u8; 64],
    typed_len: usize,
    last: [u8; 32],
    last_len: usize,
    box_x: i32,
    box_y: i32,
}

fn handle_event(event: u32, state: &mut State, width: i32, height: i32) {
    let flags = event_flags(event);
    let released = flags & key_flag::RELEASED != 0;
    state.last_len = 0;
    push_str(
        &mut state.last,
        &mut state.last_len,
        if released { "up: " } else { "down: " },
    );

    let character = event_character(event);
    if character != 0 {
        if character >= 0x20 && character < 0x7f {
            let byte = character as u8;
            push_bytes(&mut state.last, &mut state.last_len, &[byte]);
            if !released && state.typed_len < state.typed.len() {
                state.typed[state.typed_len] = byte;
                state.typed_len += 1;
            }
        } else {
            push_bytes(&mut state.last, &mut state.last_len, b"?");
        }
        return;
    }

    let code = event_code(event);
    push_str(&mut state.last, &mut state.last_len, code_name(code));
    if released {
        return;
    }
    match code {
        key_code::LEFT => state.box_x = (state.box_x - 8).max(4),
        key_code::RIGHT => state.box_x = (state.box_x + 8).min(width - 36),
        key_code::UP => state.box_y = (state.box_y - 8).max(40),
        key_code::DOWN => state.box_y = (state.box_y + 8).min(height - 104),
        key_code::BACKSPACE => {
            state.typed_len = state.typed_len.saturating_sub(1);
        }
        key_code::ESCAPE => state.typed_len = 0,
        _ => {}
    }
}

fn draw(list: &mut List, frame: &Frame, state: &State) {
    let width = frame.width() as i32;
    let height = frame.height() as i32;
    let (mouse_x, mouse_y, mouse_buttons) = mouse_state();
    let mouse_x = mouse_x as i32;
    let mouse_y = mouse_y as i32;

    list.begin(0);

    // Background and title bar.
    list.push_op(op::FILL, &[0, 0, width as u32, height as u32, gray(2)]);
    list.push_op(op::FILL, &[0, 0, width as u32, 36, gray(13)]);
    list.text(8, 2, gray(0), "seVer", 2);
    list.text(width - 136, 14, gray(0), "draw engine demo", 1);

    // Headings, including wide Japanese glyphs.
    list.text(16, 48, gray(15), "Hello, seVer!", 2);
    list.text(
        16,
        88,
        gray(15),
        "日本語とかな: あいうえお カタカナ",
        1,
    );

    // Gray-level palette: levels 0 to 15.
    for level in 0..16u32 {
        list.push_op(
            op::FILL,
            &[16 + level * 22, 112, 18, 18, gray(level as u8)],
        );
    }

    // Two crossing lines.
    list.push_op(op::LINE, &[16, 142, (width - 16) as u32, 166, gray(9)]);
    list.push_op(op::LINE, &[(width - 16) as u32, 142, 16, 166, gray(5)]);

    // Scaled gray image blit.
    let sprite_offset = list.push_data(&SPRITE);
    list.push_op(
        op::IMAGE_BLIT,
        &[
            20,
            176,
            8,
            8,
            sprite_offset,
            image_format::GRAY4,
            4,
        ],
    );

    // Scaled 1-bit heart mask blit.
    let heart_offset = list.push_data(&HEART);
    list.push_op(
        op::MASK_BLIT,
        &[64, 176, 8, 8, gray(15), heart_offset, 4],
    );

    // Big built-in text.
    list.text(112, 176, gray(15), "Aa", 3);

    // Movable box for the arrow keys.
    list.push_op(
        op::FILL,
        &[state.box_x as u32, state.box_y as u32, 32, 32, gray(15)],
    );
    list.push_op(
        op::FILL,
        &[
            (state.box_x + 2) as u32,
            (state.box_y + 2) as u32,
            28,
            28,
            gray(3),
        ],
    );
    list.text(width - 184, 220, gray(12), "Arrows move the box", 1);

    // Mouse crosshair, clipped by the engine at the screen edges.
    list.push_op(op::LINE, &[(mouse_x - 8) as u32, mouse_y as u32, (mouse_x + 8) as u32, mouse_y as u32, gray(15)]);
    list.push_op(op::LINE, &[mouse_x as u32, (mouse_y - 8) as u32, mouse_x as u32, (mouse_y + 8) as u32, gray(15)]);

    // Input echo.
    let mut line = [0u8; 96];
    let mut length = 0;
    push_str(&mut line, &mut length, "Type: ");
    push_bytes(&mut line, &mut length, &state.typed[..state.typed_len]);
    let typed_text = core::str::from_utf8(&line[..length]).unwrap_or("Type: ?");
    list.text(16, height - 64, gray(15), typed_text, 1);

    let last_text = core::str::from_utf8(&state.last[..state.last_len]).unwrap_or("?");
    list.text(16, height - 44, gray(12), last_text, 1);

    let mut mouse_line = [0u8; 64];
    let mut mouse_len = 0;
    push_str(&mut mouse_line, &mut mouse_len, "Mouse: x=");
    push_u32(&mut mouse_line, &mut mouse_len, mouse_x.max(0) as u32);
    push_str(&mut mouse_line, &mut mouse_len, " y=");
    push_u32(&mut mouse_line, &mut mouse_len, mouse_y.max(0) as u32);
    push_str(&mut mouse_line, &mut mouse_len, " buttons=");
    push_u32(&mut mouse_line, &mut mouse_len, mouse_buttons);
    let mouse_text = core::str::from_utf8(&mouse_line[..mouse_len]).unwrap_or("Mouse: ?");
    list.text(16, height - 24, gray(12), mouse_text, 1);

    let _ = list.submit();
}

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let frame = Frame::new();
    let width = frame.width() as i32;
    let height = frame.height() as i32;
    let base = core::ptr::addr_of_mut!(BUF) as *mut u8;
    let mut list = List::new(base);

    let mut last = [0u8; 32];
    last[..10].copy_from_slice(b"last: none");
    let mut state = State {
        typed: [0; 64],
        typed_len: 0,
        last,
        last_len: 10,
        box_x: (width - 64).max(4),
        box_y: 176,
    };

    loop {
        loop {
            let event = read_key_event();
            if event == 0 {
                break;
            }
            handle_event(event, &mut state, width, height);
        }
        draw(&mut list, &frame, &state);
        frame.present();
    }
}

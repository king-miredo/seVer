//! Text editor app.
//!
//! Opens the launch argument path (or `notes.txt`), edits up to 8 KiB of text,
//! and saves with Ctrl+S.

#![no_std]
#![no_main]

#[path = "../../ui.rs"]
mod ui;

use sver_abi::draw::gray;
use sver_abi::input::{event_character, event_code, event_flags, key_code, key_flag};
use sver_abi::syscall::{
    self, ERR_NOT_FOUND, WINDOW_EVENT_CLOSE, WINDOW_EVENT_KEY, is_error,
};

const WIN_W: u16 = 400;
const WIN_H: u16 = 240;
const MAX_TEXT: usize = 8192;
const PATH_MAX: usize = 256;
const TEXT_X: i32 = 8;
const TEXT_Y: i32 = 16;
const ROW_H: i32 = 16;
const COLS: usize = 48;
const ROWS: usize = 14;
const STATUS_MAX: usize = 20;

struct Editor {
    path: [u8; PATH_MAX],
    path_len: usize,
    text: [u8; MAX_TEXT],
    len: usize,
    caret: usize,
    top_line: usize,
    status: [u8; STATUS_MAX],
    status_len: usize,
}

impl Editor {
    const fn new() -> Self {
        Self {
            path: [0; PATH_MAX],
            path_len: 0,
            text: [0; MAX_TEXT],
            len: 0,
            caret: 0,
            top_line: 0,
            status: [0; STATUS_MAX],
            status_len: 0,
        }
    }

    fn set_status(&mut self, message: &[u8]) {
        let count = message.len().min(STATUS_MAX);
        self.status[..count].copy_from_slice(&message[..count]);
        self.status_len = count;
    }

    fn clear_status(&mut self) {
        self.status_len = 0;
    }

    fn init_path(&mut self) {
        let mut arg = [0u8; PATH_MAX];
        let count = syscall::app_arg(&mut arg);
        if !is_error(count) && count > 0 {
            let n = (count as usize).min(PATH_MAX - 1);
            self.path[..n].copy_from_slice(&arg[..n]);
            self.path_len = n;
        } else {
            let name = b"notes.txt";
            self.path[..name.len()].copy_from_slice(name);
            self.path_len = name.len();
        }
    }

    fn load(&mut self) {
        let mut stat = [0u8; 8];
        let result = syscall::file_stat(&self.path[..self.path_len], &mut stat);
        if result == ERR_NOT_FOUND {
            self.len = 0;
            self.caret = 0;
            self.top_line = 0;
            self.set_status(b"new file");
            return;
        }
        if result != 0 {
            self.len = 0;
            self.caret = 0;
            self.top_line = 0;
            self.set_status(b"open failed");
            return;
        }
        let kind = u32::from_le_bytes([stat[0], stat[1], stat[2], stat[3]]);
        let size = u32::from_le_bytes([stat[4], stat[5], stat[6], stat[7]]);
        if kind != 1 {
            self.len = 0;
            self.caret = 0;
            self.top_line = 0;
            self.set_status(b"not a file");
            return;
        }
        if size as usize > MAX_TEXT {
            self.len = 0;
            self.caret = 0;
            self.top_line = 0;
            self.set_status(b"file too big");
            return;
        }
        let fd = syscall::file_open(&self.path[..self.path_len], false);
        if is_error(fd) {
            self.len = 0;
            self.caret = 0;
            self.top_line = 0;
            self.set_status(b"open failed");
            return;
        }
        let mut total = 0usize;
        loop {
            let count = syscall::file_read(fd, &mut self.text[total..]);
            if is_error(count) {
                let _ = syscall::file_close(fd);
                self.len = 0;
                self.caret = 0;
                self.top_line = 0;
                self.set_status(b"read failed");
                return;
            }
            if count == 0 {
                break;
            }
            total += count as usize;
            if total >= MAX_TEXT {
                break;
            }
        }
        let _ = syscall::file_close(fd);
        self.len = total;
        self.caret = 0;
        self.top_line = 0;
        self.clear_status();
    }

    fn save(&mut self) {
        if syscall::file_create(&self.path[..self.path_len]) != 0 {
            self.set_status(b"save failed");
            return;
        }
        let fd = syscall::file_open(&self.path[..self.path_len], true);
        if is_error(fd) {
            self.set_status(b"save failed");
            return;
        }
        let mut offset = 0usize;
        while offset < self.len {
            let count = syscall::file_write(fd, &self.text[offset..self.len]);
            if is_error(count) || count == 0 {
                let _ = syscall::file_close(fd);
                self.set_status(b"save failed");
                return;
            }
            offset += count as usize;
        }
        if syscall::file_close(fd) != 0 {
            self.set_status(b"save failed");
            return;
        }
        self.set_status(b"saved");
    }

    fn line_start(&self, pos: usize) -> usize {
        let mut start = pos.min(self.len);
        while start > 0 && self.text[start - 1] != b'\n' {
            start -= 1;
        }
        start
    }

    fn line_end(&self, pos: usize) -> usize {
        let mut end = pos.min(self.len);
        while end < self.len && self.text[end] != b'\n' {
            end += 1;
        }
        end
    }

    fn line_number(&self, pos: usize) -> usize {
        let mut line = 0usize;
        let limit = pos.min(self.len);
        for &byte in &self.text[..limit] {
            if byte == b'\n' {
                line += 1;
            }
        }
        line
    }

    fn line_start_at(&self, line: usize) -> usize {
        let mut current = 0usize;
        let mut start = 0usize;
        while current < line && start < self.len {
            if self.text[start] == b'\n' {
                current += 1;
            }
            start += 1;
        }
        start
    }

    fn insert(&mut self, byte: u8) {
        if self.len >= MAX_TEXT {
            self.set_status(b"full");
            return;
        }
        let caret = self.caret.min(self.len);
        self.text.copy_within(caret..self.len, caret + 1);
        self.text[caret] = byte;
        self.len += 1;
        self.caret = caret + 1;
        self.set_status(b"modified");
    }

    fn backspace(&mut self) {
        if self.caret == 0 {
            return;
        }
        let caret = self.caret.min(self.len);
        self.text.copy_within(caret..self.len, caret - 1);
        self.len -= 1;
        self.caret = caret - 1;
        self.set_status(b"modified");
    }

    fn delete(&mut self) {
        let caret = self.caret.min(self.len);
        if caret >= self.len {
            return;
        }
        self.text.copy_within(caret + 1..self.len, caret);
        self.len -= 1;
        self.set_status(b"modified");
    }

    fn move_vertical(&mut self, down: bool) {
        let start = self.line_start(self.caret);
        let column = self.caret - start;
        if down {
            let end = self.line_end(self.caret);
            if end >= self.len {
                return;
            }
            let next_start = end + 1;
            let next_end = self.line_end(next_start);
            self.caret = next_start + column.min(next_end - next_start);
        } else {
            if start == 0 {
                return;
            }
            let prev_end = start - 1;
            let prev_start = self.line_start(prev_end);
            let prev_len = prev_end - prev_start;
            self.caret = prev_start + column.min(prev_len);
        }
    }

    fn handle_key(&mut self, event: u32) {
        let flags = event_flags(event);
        if flags & key_flag::RELEASED != 0 {
            return;
        }
        let ctrl = flags & key_flag::CTRL != 0;
        let character = event_character(event);
        if character != 0 {
            if ctrl {
                if character == b's' as u32 || character == b'S' as u32 {
                    self.save();
                }
                return;
            }
            if (0x20..=0x7e).contains(&character) {
                self.insert(character as u8);
            }
            return;
        }
        if ctrl {
            return;
        }
        match event_code(event) {
            key_code::ENTER => self.insert(b'\n'),
            key_code::BACKSPACE => self.backspace(),
            key_code::DELETE => self.delete(),
            key_code::LEFT => {
                if self.caret > 0 {
                    self.caret -= 1;
                }
            }
            key_code::RIGHT => {
                if self.caret < self.len {
                    self.caret += 1;
                }
            }
            key_code::UP => self.move_vertical(false),
            key_code::DOWN => self.move_vertical(true),
            key_code::HOME => self.caret = self.line_start(self.caret),
            key_code::END => self.caret = self.line_end(self.caret),
            _ => {}
        }
    }

    fn draw(&mut self, list: &mut ui::List, handle: u32) {
        let caret_line = self.line_number(self.caret);
        if caret_line < self.top_line {
            self.top_line = caret_line;
        } else if caret_line >= self.top_line + ROWS {
            self.top_line = caret_line + 1 - ROWS;
        }

        list.begin(handle);
        list.fill(0, 0, WIN_W as u32, WIN_H as u32, gray(15));
        list.fill(0, 0, WIN_W as u32, 16, gray(5));
        let path_len = self.path_len.min(26);
        list.text(8, 0, gray(15), &self.path[..path_len], 1);
        if self.status_len > 0 {
            let x = WIN_W as i32 - 8 - self.status_len as i32 * 8;
            list.text(x, 0, gray(0), &self.status[..self.status_len], 1);
        }

        let mut start = self.line_start_at(self.top_line);
        for row in 0..ROWS {
            if start > self.len {
                break;
            }
            let end = self.line_end(start);
            let count = (end - start).min(COLS);
            if count > 0 {
                list.text(
                    TEXT_X,
                    TEXT_Y + row as i32 * ROW_H,
                    gray(0),
                    &self.text[start..start + count],
                    1,
                );
            }
            if end >= self.len {
                break;
            }
            start = end + 1;
        }

        let caret_start = self.line_start(self.caret);
        let row = caret_line - self.top_line;
        if row < ROWS {
            let column = (self.caret - caret_start).min(COLS);
            let x = TEXT_X + column as i32 * 8;
            let y = TEXT_Y + row as i32 * ROW_H;
            list.fill(x, y, 2, 16, gray(0));
        }
    }
}

static EDITOR: ui::StaticCell<Editor> = ui::StaticCell::new(Editor::new());
static LIST_BUF: ui::StaticCell<[u32; ui::LIST_WORDS]> =
    ui::StaticCell::new([0; ui::LIST_WORDS]);

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let editor = unsafe { &mut *EDITOR.get() };
    let mut list = ui::List::new(unsafe { &mut *LIST_BUF.get() });
    let handle = syscall::window_create(WIN_W, WIN_H, b"Editor");
    if is_error(handle) {
        syscall::exit(1);
    }
    editor.init_path();
    editor.load();

    let mut event = [0u32; 4];
    loop {
        loop {
            let result = syscall::window_get_event(handle, &mut event);
            if result == 0 {
                break;
            }
            if is_error(result) {
                syscall::exit(1);
            }
            match event[0] {
                WINDOW_EVENT_CLOSE => syscall::exit(0),
                WINDOW_EVENT_KEY => editor.handle_key(event[1]),
                _ => {}
            }
        }
        editor.draw(&mut list, handle);
        if list.submit() != 0 {
            syscall::exit(1);
        }
        if syscall::window_present(handle) != 0 {
            syscall::exit(1);
        }
        syscall::yield_now();
    }
}

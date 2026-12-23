//! Text editor app.
//!
//! Opens the launch argument path (or `notes.txt`), edits up to 8 KiB of text
//! in a system text area control, and saves with Ctrl+S, the Save button or
//! the File menu.

#![no_std]
#![no_main]

use sver_sdk::abi::draw::gray;
use sver_sdk::abi::input::{event_character, event_flags, key_flag};
use sver_sdk::abi::syscall::{self, ERR_NOT_FOUND, is_error};
use sver_sdk::abi::ui::control_kind::{BUTTON, LABEL, TEXT_AREA};
use sver_sdk::{DrawList, Event, LIST_WORDS, StaticCell, Window, entry};

entry!();

const WIN_W: u16 = 400;
const WIN_H: u16 = 240;
const MAX_TEXT: usize = 8192;
const PATH_MAX: usize = 256;
const STATUS_MAX: usize = 40;
const PATH_ID: u32 = 1;
const STATUS_ID: u32 = 2;
const SAVE_ID: u32 = 3;
const TEXT_ID: u32 = 4;
const MENU_SAVE: u32 = 1;
const MENU_CLOSE: u32 = 2;

struct Editor {
    path: [u8; PATH_MAX],
    path_len: usize,
    text: [u8; MAX_TEXT],
    len: usize,
    status: [u8; STATUS_MAX],
    status_len: usize,
}

/// Longest prefix of `bytes` up to `max` bytes that ends on a UTF-8 boundary.
fn truncate_utf8(bytes: &[u8], max: usize) -> &[u8] {
    let mut end = bytes.len().min(max);
    while end > 0 && end < bytes.len() && (bytes[end] & 0xc0) == 0x80 {
        end -= 1;
    }
    &bytes[..end]
}

impl Editor {
    const fn new() -> Self {
        Self {
            path: [0; PATH_MAX],
            path_len: 0,
            text: [0; MAX_TEXT],
            len: 0,
            status: [0; STATUS_MAX],
            status_len: 0,
        }
    }

    fn set_status(&mut self, message: &[u8]) {
        let visible = truncate_utf8(message, STATUS_MAX);
        self.status[..visible.len()].copy_from_slice(visible);
        self.status_len = visible.len();
    }

    fn clear_status(&mut self) {
        self.status_len = 0;
    }

    fn show_status(&self, window: &Window) {
        let _ = window.control_set_text(STATUS_ID, &self.status[..self.status_len]);
    }

    fn show_path(&self, window: &Window) {
        let visible = truncate_utf8(&self.path[..self.path_len], 255);
        let _ = window.control_set_text(PATH_ID, visible);
    }

    fn init_path(&mut self) {
        let mut arg = [0u8; PATH_MAX];
        let count = syscall::app_arg(&mut arg);
        if !is_error(count) && count > 0 {
            let n = (count as usize).min(PATH_MAX - 1);
            let visible = truncate_utf8(&arg[..n], n);
            self.path[..visible.len()].copy_from_slice(visible);
            self.path_len = visible.len();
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
            self.set_status(b"new file");
            return;
        }
        if result != 0 {
            self.len = 0;
            self.set_status(b"open failed");
            return;
        }
        let kind = u32::from_le_bytes([stat[0], stat[1], stat[2], stat[3]]);
        let size = u32::from_le_bytes([stat[4], stat[5], stat[6], stat[7]]);
        if kind != 1 {
            self.len = 0;
            self.set_status(b"not a file");
            return;
        }
        if size as usize > MAX_TEXT {
            self.len = 0;
            self.set_status(b"file too big");
            return;
        }
        let fd = syscall::file_open(&self.path[..self.path_len], false);
        if is_error(fd) {
            self.len = 0;
            self.set_status(b"open failed");
            return;
        }
        let mut total = 0usize;
        loop {
            let count = syscall::file_read(fd, &mut self.text[total..]);
            if is_error(count) {
                let _ = syscall::file_close(fd);
                self.len = 0;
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
        if core::str::from_utf8(&self.text[..total]).is_err() {
            self.len = 0;
            self.set_status(b"not UTF-8");
            return;
        }
        self.len = total;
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

    /// Returns true when the key saved the file.
    fn handle_key(&mut self, event: u32) -> bool {
        let flags = event_flags(event);
        if flags & key_flag::RELEASED != 0 {
            return false;
        }
        if flags & key_flag::CTRL == 0 {
            return false;
        }
        let character = event_character(event);
        if character == b's' as u32 || character == b'S' as u32 {
            self.save();
            return true;
        }
        false
    }
}

static EDITOR: StaticCell<Editor> = StaticCell::new(Editor::new());
static LIST_BUF: StaticCell<[u32; LIST_WORDS]> = StaticCell::new([0; LIST_WORDS]);

fn push_u32(buf: &mut [u8], len: &mut usize, value: u32) {
    buf[*len..*len + 4].copy_from_slice(&value.to_le_bytes());
    *len += 4;
}

fn push_bytes(buf: &mut [u8], len: &mut usize, bytes: &[u8]) {
    buf[*len..*len + bytes.len()].copy_from_slice(bytes);
    *len += bytes.len();
}

/// Build the Editor menu bar definition: File -> Save, Close.
fn build_menubar(buf: &mut [u8]) -> usize {
    let mut len = 0usize;
    push_u32(buf, &mut len, 1);
    push_u32(buf, &mut len, 4);
    push_bytes(buf, &mut len, b"File");
    push_u32(buf, &mut len, 2);
    push_u32(buf, &mut len, MENU_SAVE);
    push_u32(buf, &mut len, 4);
    push_bytes(buf, &mut len, b"Save");
    push_u32(buf, &mut len, MENU_CLOSE);
    push_u32(buf, &mut len, 5);
    push_bytes(buf, &mut len, b"Close");
    len
}

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let editor = unsafe { &mut *EDITOR.get() };
    let mut list = DrawList::new(unsafe { &mut *LIST_BUF.get() });
    let window = match Window::create(WIN_W, WIN_H, b"Editor") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    let handle = window.handle();
    let mut menubar = [0u8; 128];
    let menubar_len = build_menubar(&mut menubar);
    let _ = window.set_menubar(&menubar[..menubar_len]);
    let _ = window.control_set(LABEL, PATH_ID, 8, 4, 384, 16, b"");
    let _ = window.control_set(TEXT_AREA, TEXT_ID, 4, 24, 392, 188, b"");
    let _ = window.control_set(LABEL, STATUS_ID, 8, 222, 320, 16, b"");
    let _ = window.control_set(BUTTON, SAVE_ID, 336, 220, 56, 20, b"Save");
    // Draw the window background once; the host draws the controls.
    list.begin(handle);
    list.fill(0, 0, WIN_W as u32, WIN_H as u32, gray(5));
    if list.submit().is_err() {
        syscall::exit(1);
    }
    editor.init_path();
    editor.load();
    editor.show_path(&window);
    editor.show_status(&window);
    let _ = window.control_set_text(TEXT_ID, &editor.text[..editor.len]);
    if window.present().is_err() {
        syscall::exit(1);
    }

    loop {
        let mut changed = false;
        loop {
            match window.next_event() {
                Ok(Some(Event::Close)) => syscall::exit(0),
                Ok(Some(Event::Change { control, .. })) => {
                    if control == TEXT_ID {
                        match window.control_get_text(TEXT_ID, &mut editor.text) {
                            Ok(count) => {
                                editor.len = count;
                                editor.set_status(b"modified");
                            }
                            Err(_) => editor.set_status(b"read failed"),
                        }
                        editor.show_status(&window);
                        changed = true;
                    }
                }
                Ok(Some(Event::Press { control, .. })) => {
                    if control == SAVE_ID {
                        editor.save();
                        editor.show_status(&window);
                        changed = true;
                    }
                }
                Ok(Some(Event::Key(word))) => {
                    if editor.handle_key(word) {
                        editor.show_status(&window);
                        changed = true;
                    }
                }
                Ok(Some(Event::Menu { id })) => {
                    if id == MENU_SAVE {
                        editor.save();
                        editor.show_status(&window);
                        changed = true;
                    } else if id == MENU_CLOSE {
                        syscall::exit(0);
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => syscall::exit(1),
            }
        }
        if changed && window.present().is_err() {
            syscall::exit(1);
        }
        if window.wait_event().is_err() {
            syscall::exit(1);
        }
    }
}

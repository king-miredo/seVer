//! Text editor app.
//!
//! Opens the launch argument path (or `notes.txt`), edits up to 8 KiB of text
//! in a system text area control, and saves with Ctrl+S, the Save button or
//! the File menu. Open and Save as use the host file dialog.

#![no_std]
#![no_main]

use sver_sdk::abi::draw::gray;
use sver_sdk::abi::input::{event_character, event_flags, key_flag};
use sver_sdk::abi::syscall::{
    self, DIALOG_BUTTON_CANCEL, DIALOG_BUTTON_NO, DIALOG_BUTTON_YES, ERR_NOT_FOUND, is_error,
};
use sver_sdk::abi::ui::anchor;
use sver_sdk::abi::ui::control_kind::{BUTTON, LABEL, ROW, TEXT_AREA};
use sver_sdk::{ControlDesc, DrawList, Event, LIST_WORDS, StaticCell, Window, entry};

entry!();

const WIN_W: u16 = 400;
const WIN_H: u16 = 240;
const MIN_W: u16 = 240;
const MIN_H: u16 = 140;
const MAX_TEXT: usize = 8192;
const PATH_MAX: usize = 256;
const STATUS_MAX: usize = 40;
const PATH_ID: u32 = 1;
const STATUS_ID: u32 = 2;
const SAVE_ID: u32 = 3;
const TEXT_ID: u32 = 4;
const OPEN_ID: u32 = 5;
const BUTTON_ROW_ID: u32 = 10;
const MENU_SAVE: u32 = 1;
const MENU_CLOSE: u32 = 2;
const MENU_OPEN: u32 = 3;
const MENU_SAVE_AS: u32 = 4;
const DIALOG_NONE: u32 = 0;

struct Editor {
    path: [u8; PATH_MAX],
    path_len: usize,
    text: [u8; MAX_TEXT],
    len: usize,
    status: [u8; STATUS_MAX],
    status_len: usize,
    /// Kind of the open file dialog, or `DIALOG_NONE`.
    dialog: u32,
    /// True after an edit that is not saved yet.
    changed: bool,
    /// True while the close confirm dialog is open.
    close_asked: bool,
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
            dialog: DIALOG_NONE,
            changed: false,
            close_asked: false,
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
        self.changed = false;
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

    fn save(&mut self) -> bool {
        if syscall::file_create(&self.path[..self.path_len]) != 0 {
            self.set_status(b"save failed");
            return false;
        }
        let fd = syscall::file_open(&self.path[..self.path_len], true);
        if is_error(fd) {
            self.set_status(b"save failed");
            return false;
        }
        let mut offset = 0usize;
        while offset < self.len {
            let count = syscall::file_write(fd, &self.text[offset..self.len]);
            if is_error(count) || count == 0 {
                let _ = syscall::file_close(fd);
                self.set_status(b"save failed");
                return false;
            }
            offset += count as usize;
        }
        if syscall::file_close(fd) != 0 {
            self.set_status(b"save failed");
            return false;
        }
        self.changed = false;
        self.set_status(b"saved");
        true
    }

    /// Close the window, or ask first when there are unsaved changes.
    /// Returns true when the view must refresh.
    fn request_close(&mut self, window: &Window) -> bool {
        if !self.changed {
            syscall::exit(0);
        }
        if self.close_asked {
            return false;
        }
        let buttons = DIALOG_BUTTON_YES | DIALOG_BUTTON_NO | DIALOG_BUTTON_CANCEL;
        if window
            .confirm(b"Save changes", b"Save changes before closing?", buttons)
            .is_ok()
        {
            self.close_asked = true;
            true
        } else {
            self.set_status(b"dialog failed");
            true
        }
    }

    /// Handle the answer to the close confirm dialog. Returns true when the
    /// view must refresh.
    fn handle_dialog(&mut self, window: &Window, button: u32) -> bool {
        if !self.close_asked {
            return false;
        }
        self.close_asked = false;
        match button {
            DIALOG_BUTTON_YES => {
                if self.save() {
                    syscall::exit(0);
                }
                true
            }
            DIALOG_BUTTON_NO => syscall::exit(0),
            _ => {
                self.clear_status();
                true
            }
        }
    }

    /// Open the host file dialog for Open or Save as.
    fn begin_dialog(&mut self, window: &Window, kind: u32) {
        if self.dialog != DIALOG_NONE {
            return;
        }
        let title = if kind == syscall::FILE_DIALOG_OPEN {
            &b"Open file"[..]
        } else {
            &b"Save file"[..]
        };
        if window.file_dialog(kind, title, b"").is_ok() {
            self.dialog = kind;
            if kind == syscall::FILE_DIALOG_OPEN {
                self.set_status(b"choose a file");
            } else {
                self.set_status(b"choose a name");
            }
        } else {
            self.set_status(b"dialog failed");
        }
    }

    /// Apply the file dialog result. Returns true when the view must refresh.
    fn handle_file_dialog(&mut self, window: &Window, chosen: bool) -> bool {
        let kind = self.dialog;
        self.dialog = DIALOG_NONE;
        if kind == DIALOG_NONE {
            return false;
        }
        if !chosen {
            self.clear_status();
            return true;
        }
        let mut path = [0u8; PATH_MAX];
        let count = match window.file_dialog_path(&mut path) {
            Ok(count) if count > 0 && count < PATH_MAX => count,
            _ => {
                self.set_status(b"path failed");
                return true;
            }
        };
        self.path[..count].copy_from_slice(&path[..count]);
        self.path_len = count;
        if kind == syscall::FILE_DIALOG_OPEN {
            self.load();
        } else {
            let _ = self.save();
        }
        true
    }

    /// Returns true when the key changed the view or saved the file.
    fn handle_key(&mut self, window: &Window, event: u32) -> bool {
        let flags = event_flags(event);
        if flags & key_flag::RELEASED != 0 {
            return false;
        }
        if flags & key_flag::CTRL == 0 {
            return false;
        }
        let character = event_character(event);
        if character == b'o' as u32 || character == b'O' as u32 {
            self.begin_dialog(window, syscall::FILE_DIALOG_OPEN);
            return true;
        }
        if character == b's' as u32 || character == b'S' as u32 {
            if flags & key_flag::SHIFT != 0 {
                self.begin_dialog(window, syscall::FILE_DIALOG_SAVE);
            } else {
                let _ = self.save();
            }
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

/// Build the Editor menu bar definition: File -> Open, Save, Save as, Close.
fn build_menubar(buf: &mut [u8]) -> usize {
    let mut len = 0usize;
    push_u32(buf, &mut len, 1);
    push_u32(buf, &mut len, 4);
    push_bytes(buf, &mut len, b"File");
    push_u32(buf, &mut len, 4);
    push_u32(buf, &mut len, MENU_OPEN);
    push_u32(buf, &mut len, 4);
    push_bytes(buf, &mut len, b"Open");
    push_u32(buf, &mut len, MENU_SAVE);
    push_u32(buf, &mut len, 4);
    push_bytes(buf, &mut len, b"Save");
    push_u32(buf, &mut len, MENU_SAVE_AS);
    push_u32(buf, &mut len, 7);
    push_bytes(buf, &mut len, b"Save as");
    push_u32(buf, &mut len, MENU_CLOSE);
    push_u32(buf, &mut len, 5);
    push_bytes(buf, &mut len, b"Close");
    len
}

/// Draw the window background for a client area of `width` x `height`.
fn draw_background(list: &mut DrawList, handle: u32, width: u32, height: u32) -> bool {
    list.begin(handle);
    list.fill(0, 0, width, height, gray(15));
    list.submit().is_ok()
}

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let editor = unsafe { &mut *EDITOR.get() };
    let mut list = DrawList::new(unsafe { &mut *LIST_BUF.get() });
    let window = match Window::create_resizable(WIN_W, WIN_H, MIN_W, MIN_H, b"Editor") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    let handle = window.handle();
    let mut menubar = [0u8; 128];
    let menubar_len = build_menubar(&mut menubar);
    let _ = window.set_menubar(&menubar[..menubar_len]);
    let path_anchors = anchor::LEFT | anchor::RIGHT | anchor::TOP;
    let area_anchors = anchor::LEFT | anchor::RIGHT | anchor::TOP | anchor::BOTTOM;
    let status_anchors = anchor::LEFT | anchor::RIGHT | anchor::BOTTOM;
    let _ = window.control_set_desc(
        ControlDesc::anchored(LABEL, PATH_ID, 8, 4, 384, 16, path_anchors),
        b"",
    );
    let _ = window.control_set_desc(
        ControlDesc::anchored(TEXT_AREA, TEXT_ID, 4, 24, 392, 188, area_anchors),
        b"",
    );
    let _ = window.control_set_desc(
        ControlDesc::anchored(LABEL, STATUS_ID, 8, 222, 272, 16, status_anchors),
        b"",
    );
    // The Open and Save buttons sit in one anchored row container.
    let mut buttons = ControlDesc::container(ROW, BUTTON_ROW_ID, 288, 220, 100, 20, 0, 4);
    buttons.anchors = anchor::RIGHT | anchor::BOTTOM;
    let _ = window.control_set_desc(buttons, b"");
    let _ = window.control_set_desc(
        ControlDesc::child(BUTTON, OPEN_ID, 48, 20, BUTTON_ROW_ID),
        b"Open",
    );
    let _ = window.control_set_desc(
        ControlDesc::child(BUTTON, SAVE_ID, 48, 20, BUTTON_ROW_ID),
        b"Save",
    );
    // Draw the window background once; the host draws the controls.
    if !draw_background(&mut list, handle, WIN_W as u32, WIN_H as u32) {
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
                Ok(Some(Event::Close)) => {
                    if editor.request_close(&window) {
                        editor.show_status(&window);
                    }
                    changed = true;
                }
                Ok(Some(Event::Resize { width, height })) => {
                    if !draw_background(&mut list, handle, width, height) {
                        syscall::exit(1);
                    }
                    changed = true;
                }
                Ok(Some(Event::Change { control, .. })) => {
                    if control == TEXT_ID {
                        match window.control_get_text(TEXT_ID, &mut editor.text) {
                            Ok(count) => {
                                editor.len = count;
                                editor.changed = true;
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
                        let _ = editor.save();
                        editor.show_status(&window);
                        changed = true;
                    } else if control == OPEN_ID {
                        editor.begin_dialog(&window, syscall::FILE_DIALOG_OPEN);
                        editor.show_status(&window);
                        changed = true;
                    }
                }
                Ok(Some(Event::Key(word))) => {
                    if editor.handle_key(&window, word) {
                        editor.show_status(&window);
                        changed = true;
                    }
                }
                Ok(Some(Event::FileDialog { chosen })) => {
                    if editor.handle_file_dialog(&window, chosen) {
                        editor.show_path(&window);
                        editor.show_status(&window);
                        let _ = window.control_set_text(TEXT_ID, &editor.text[..editor.len]);
                        changed = true;
                    }
                }
                Ok(Some(Event::Dialog { button, .. })) => {
                    if editor.handle_dialog(&window, button) {
                        editor.show_status(&window);
                        changed = true;
                    }
                }
                Ok(Some(Event::Menu { id })) => {
                    if id == MENU_OPEN {
                        editor.begin_dialog(&window, syscall::FILE_DIALOG_OPEN);
                        editor.show_status(&window);
                        changed = true;
                    } else if id == MENU_SAVE {
                        let _ = editor.save();
                        editor.show_status(&window);
                        changed = true;
                    } else if id == MENU_SAVE_AS {
                        editor.begin_dialog(&window, syscall::FILE_DIALOG_SAVE);
                        editor.show_status(&window);
                        changed = true;
                    } else if id == MENU_CLOSE {
                        if editor.request_close(&window) {
                            editor.show_status(&window);
                            changed = true;
                        }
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

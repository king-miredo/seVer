//! File manager app.
//!
//! Uses system controls: a path label, a list of entries, four buttons and a
//! status label. Up/Down selects, Enter or Open opens a folder or launches the
//! editor for a file, Backspace or Up goes up, Delete deletes a file and `n`
//! creates a new text file.

#![no_std]
#![no_main]

use sver_sdk::abi::draw::gray;
use sver_sdk::abi::input::{event_character, event_code, event_flags, key_code, key_flag};
use sver_sdk::abi::syscall::{self, ERR_NOT_FOUND, is_error};
use sver_sdk::abi::ui::anchor;
use sver_sdk::abi::ui::control_kind::{BUTTON, LABEL, LIST, ROW};
use sver_sdk::{ControlDesc, DrawList, Event, LIST_WORDS, StaticCell, Window, entry};

entry!();

const WIN_W: u16 = 360;
const WIN_H: u16 = 240;
const MIN_W: u16 = 260;
const MIN_H: u16 = 160;
const MAX_ENTRIES: usize = 64;
const LIST_BYTES: usize = 4096;
const PATH_MAX: usize = 256;
const STATUS_MAX: usize = 43;
const BUTTON_ROW_ID: u32 = 11;
const PATH_ID: u32 = 1;
const LIST_ID: u32 = 2;
const STATUS_ID: u32 = 3;
const OPEN_ID: u32 = 4;
const UP_ID: u32 = 5;
const NEW_ID: u32 = 6;
const DELETE_ID: u32 = 7;
const HINT: &[u8] = b"Enter open  n new  Del delete";

struct Manager {
    dir: [u8; PATH_MAX],
    dir_len: usize,
    raw: [u8; LIST_BYTES],
    raw_len: usize,
    offsets: [u16; MAX_ENTRIES],
    count: usize,
    selected: usize,
    status: [u8; STATUS_MAX],
    status_len: usize,
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

/// Longest prefix of `bytes` up to `max` bytes that ends on a UTF-8 boundary.
fn truncate_utf8(bytes: &[u8], max: usize) -> &[u8] {
    let mut end = bytes.len().min(max);
    while end > 0 && end < bytes.len() && (bytes[end] & 0xc0) == 0x80 {
        end -= 1;
    }
    &bytes[..end]
}

impl Manager {
    const fn new() -> Self {
        Self {
            dir: [0; PATH_MAX],
            dir_len: 0,
            raw: [0; LIST_BYTES],
            raw_len: 0,
            offsets: [0; MAX_ENTRIES],
            count: 0,
            selected: 0,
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

    fn entry_name(&self, index: usize) -> &[u8] {
        let offset = self.offsets[index] as usize;
        let name_len = read_u32(&self.raw, offset) as usize;
        &self.raw[offset + 12..offset + 12 + name_len]
    }

    fn entry_kind(&self, index: usize) -> u32 {
        let offset = self.offsets[index] as usize;
        read_u32(&self.raw, offset + 4)
    }

    fn show_path(&self, window: &Window) {
        let mut path = [0u8; 255];
        path[0] = b'/';
        let visible = truncate_utf8(&self.dir[..self.dir_len], 254);
        let count = visible.len();
        path[1..1 + count].copy_from_slice(visible);
        let _ = window.control_set_text(PATH_ID, &path[..1 + count]);
    }

    fn show_status(&self, window: &Window) {
        if self.status_len > 0 {
            let _ = window.control_set_text(STATUS_ID, &self.status[..self.status_len]);
        } else {
            let _ = window.control_set_text(STATUS_ID, HINT);
        }
    }

    fn refresh(&mut self, window: &Window) {
        let result = syscall::file_list(&self.dir[..self.dir_len], &mut self.raw);
        self.count = 0;
        self.selected = 0;
        let _ = window.control_list_clear(LIST_ID);
        if is_error(result) {
            self.raw_len = 0;
            self.set_status(b"cannot list folder");
            self.show_path(window);
            self.show_status(window);
            return;
        }
        self.raw_len = result as usize;
        let mut offset = 0usize;
        while offset < self.raw_len {
            if offset + 12 > self.raw_len {
                self.count = 0;
                let _ = window.control_list_clear(LIST_ID);
                self.set_status(b"bad folder list");
                break;
            }
            let name_len = read_u32(&self.raw, offset) as usize;
            let record = 12 + (name_len + 3) / 4 * 4;
            if name_len == 0 || offset + record > self.raw_len {
                self.count = 0;
                let _ = window.control_list_clear(LIST_ID);
                self.set_status(b"bad folder list");
                break;
            }
            if self.count >= MAX_ENTRIES {
                self.set_status(b"too many entries");
                break;
            }
            self.offsets[self.count] = offset as u16;
            self.count += 1;
            let offset_here = offset;
            offset += record;
            let kind = read_u32(&self.raw, offset_here + 4);
            let name_len = read_u32(&self.raw, offset_here) as usize;
            if name_len > 255 {
                continue;
            }
            let mut item = [0u8; 256];
            item[..name_len]
                .copy_from_slice(&self.raw[offset_here + 12..offset_here + 12 + name_len]);
            let item_len = if kind == 2 && name_len < 255 {
                item[name_len] = b'/';
                name_len + 1
            } else {
                name_len
            };
            let _ = window.control_list_add(LIST_ID, &item[..item_len]);
        }
        self.show_path(window);
        self.show_status(window);
    }

    fn full_path(&self, name: &[u8], out: &mut [u8; PATH_MAX]) -> Result<usize, ()> {
        let mut len = self.dir_len;
        if len > 0 {
            if len + 1 + name.len() > 255 {
                return Err(());
            }
            out[..len].copy_from_slice(&self.dir[..len]);
            out[len] = b'/';
            len += 1;
        }
        if len + name.len() > 255 {
            return Err(());
        }
        out[len..len + name.len()].copy_from_slice(name);
        Ok(len + name.len())
    }

    fn enter(&mut self, window: &Window) {
        if self.count == 0 || self.selected >= self.count {
            return;
        }
        let mut name = [0u8; PATH_MAX];
        let name_len;
        let kind;
        {
            let source = self.entry_name(self.selected);
            name_len = source.len();
            if name_len > 255 {
                self.set_status(b"name too long");
                self.show_status(window);
                return;
            }
            name[..name_len].copy_from_slice(source);
            kind = self.entry_kind(self.selected);
        }
        if kind == 2 {
            if self.dir_len + if self.dir_len > 0 { 1 } else { 0 } + name_len > 255 {
                self.set_status(b"path too long");
                self.show_status(window);
                return;
            }
            if self.dir_len > 0 {
                self.dir[self.dir_len] = b'/';
                self.dir_len += 1;
            }
            self.dir[self.dir_len..self.dir_len + name_len].copy_from_slice(&name[..name_len]);
            self.dir_len += name_len;
            self.clear_status();
            self.refresh(window);
        } else {
            let mut path = [0u8; PATH_MAX];
            let len = match self.full_path(&name[..name_len], &mut path) {
                Ok(len) => len,
                Err(()) => {
                    self.set_status(b"path too long");
                    self.show_status(window);
                    return;
                }
            };
            let result = syscall::app_launch(b"editor", &path[..len]);
            if result == 0 {
                self.set_status(b"opened in editor");
            } else {
                self.set_status(b"launch failed");
            }
            self.show_status(window);
        }
    }

    fn go_up(&mut self, window: &Window) {
        if self.dir_len == 0 {
            return;
        }
        let mut len = self.dir_len;
        while len > 0 && self.dir[len - 1] != b'/' {
            len -= 1;
        }
        if len > 0 {
            len -= 1;
        }
        self.dir_len = len;
        self.clear_status();
        self.refresh(window);
    }

    fn delete_selected(&mut self, window: &Window) {
        if self.count == 0 || self.selected >= self.count {
            return;
        }
        let mut name = [0u8; PATH_MAX];
        let name_len;
        let kind;
        {
            let source = self.entry_name(self.selected);
            name_len = source.len();
            if name_len > 255 {
                self.set_status(b"name too long");
                self.show_status(window);
                return;
            }
            name[..name_len].copy_from_slice(source);
            kind = self.entry_kind(self.selected);
        }
        if kind != 1 {
            self.set_status(b"not a file");
            self.show_status(window);
            return;
        }
        let mut path = [0u8; PATH_MAX];
        let len = match self.full_path(&name[..name_len], &mut path) {
            Ok(len) => len,
            Err(()) => {
                self.set_status(b"path too long");
                self.show_status(window);
                return;
            }
        };
        if syscall::file_delete(&path[..len]) == 0 {
            let keep = self.selected;
            self.refresh(window);
            if self.count > 0 {
                self.selected = keep.min(self.count - 1);
            }
            self.set_status(b"deleted");
        } else {
            self.set_status(b"delete failed");
        }
        self.show_status(window);
    }

    fn create_new(&mut self, window: &Window) {
        let mut name = [0u8; 32];
        for index in 0..100u32 {
            name[0] = b'n';
            name[1] = b'e';
            name[2] = b'w';
            let mut len = 3usize;
            if index > 0 {
                let mut digits = [0u8; 10];
                let mut digit_count = 0usize;
                let mut value = index;
                loop {
                    digits[digit_count] = b'0' + (value % 10) as u8;
                    digit_count += 1;
                    value /= 10;
                    if value == 0 {
                        break;
                    }
                }
                while digit_count > 0 {
                    digit_count -= 1;
                    name[len] = digits[digit_count];
                    len += 1;
                }
            }
            name[len] = b'.';
            name[len + 1] = b't';
            name[len + 2] = b'x';
            name[len + 3] = b't';
            len += 4;
            let mut path = [0u8; PATH_MAX];
            let path_len = match self.full_path(&name[..len], &mut path) {
                Ok(path_len) => path_len,
                Err(()) => {
                    self.set_status(b"path too long");
                    self.show_status(window);
                    return;
                }
            };
            let mut stat = [0u8; 8];
            let result = syscall::file_stat(&path[..path_len], &mut stat);
            if result == ERR_NOT_FOUND {
                if syscall::file_create(&path[..path_len]) != 0 {
                    self.set_status(b"create failed");
                    self.show_status(window);
                    return;
                }
                self.clear_status();
                self.refresh(window);
                for entry in 0..self.count {
                    if self.entry_name(entry) == &name[..len] {
                        self.selected = entry;
                        break;
                    }
                }
                self.set_status(b"created");
                self.show_status(window);
                return;
            }
            if result != 0 {
                self.set_status(b"create failed");
                self.show_status(window);
                return;
            }
        }
        self.set_status(b"create failed");
        self.show_status(window);
    }

    fn handle_key(&mut self, event: u32, window: &Window) {
        let flags = event_flags(event);
        if flags & key_flag::RELEASED != 0 {
            return;
        }
        let character = event_character(event);
        if character != 0 {
            if flags & key_flag::CTRL != 0 {
                return;
            }
            if character == b'n' as u32 || character == b'N' as u32 {
                self.create_new(window);
            }
            return;
        }
        match event_code(event) {
            key_code::BACKSPACE => self.go_up(window),
            key_code::DELETE => self.delete_selected(window),
            _ => {}
        }
    }
}

fn draw_background(list: &mut DrawList, handle: u32, width: u32, height: u32) -> bool {
    list.begin(handle);
    list.fill(0, 0, width, height, gray(15));
    list.submit().is_ok()
}

static MANAGER: StaticCell<Manager> = StaticCell::new(Manager::new());
static LIST_BUF: StaticCell<[u32; LIST_WORDS]> = StaticCell::new([0; LIST_WORDS]);

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let manager = unsafe { &mut *MANAGER.get() };
    let mut list = DrawList::new(unsafe { &mut *LIST_BUF.get() });
    let window = match Window::create_resizable(WIN_W, WIN_H, MIN_W, MIN_H, b"Files") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    let handle = window.handle();
    // Path label and status stretch across the top and bottom. The list grows
    // between them, and the button row sits above the status label.
    let _ = window.control_set_desc(
        ControlDesc::anchored(
            LABEL,
            PATH_ID,
            6,
            6,
            348,
            16,
            anchor::LEFT | anchor::RIGHT | anchor::TOP,
        ),
        b"/",
    );
    let _ = window.control_set_desc(
        ControlDesc::anchored(
            LIST,
            LIST_ID,
            6,
            24,
            348,
            170,
            anchor::LEFT | anchor::RIGHT | anchor::TOP | anchor::BOTTOM,
        ),
        b"Empty folder",
    );
    let mut row = ControlDesc::container(ROW, BUTTON_ROW_ID, 6, 196, 348, 20, 0, 4);
    row.anchors = anchor::LEFT | anchor::RIGHT | anchor::BOTTOM;
    let _ = window.control_set_desc(row, b"");
    let _ = window.control_set_desc(
        ControlDesc::child(BUTTON, OPEN_ID, 56, 20, BUTTON_ROW_ID),
        b"Open",
    );
    let _ = window.control_set_desc(
        ControlDesc::child(BUTTON, UP_ID, 48, 20, BUTTON_ROW_ID),
        b"Up",
    );
    let _ = window.control_set_desc(
        ControlDesc::child(BUTTON, NEW_ID, 48, 20, BUTTON_ROW_ID),
        b"New",
    );
    let _ = window.control_set_desc(
        ControlDesc::child(BUTTON, DELETE_ID, 64, 20, BUTTON_ROW_ID),
        b"Delete",
    );
    let _ = window.control_set_desc(
        ControlDesc::anchored(
            LABEL,
            STATUS_ID,
            6,
            218,
            348,
            16,
            anchor::LEFT | anchor::RIGHT | anchor::BOTTOM,
        ),
        HINT,
    );
    // Draw the window background once; the host draws the controls.
    if !draw_background(&mut list, handle, WIN_W as u32, WIN_H as u32) {
        syscall::exit(1);
    }
    manager.refresh(&window);
    if window.present().is_err() {
        syscall::exit(1);
    }

    loop {
        let mut changed = false;
        loop {
            match window.next_event() {
                Ok(Some(Event::Close)) => syscall::exit(0),
                Ok(Some(Event::Select { control, data })) => {
                    if control == LIST_ID && (data as usize) < manager.count {
                        manager.selected = data as usize;
                    }
                }
                Ok(Some(Event::Press { control, .. })) => match control {
                    LIST_ID | OPEN_ID => {
                        manager.enter(&window);
                        changed = true;
                    }
                    UP_ID => {
                        manager.go_up(&window);
                        changed = true;
                    }
                    NEW_ID => {
                        manager.create_new(&window);
                        changed = true;
                    }
                    DELETE_ID => {
                        manager.delete_selected(&window);
                        changed = true;
                    }
                    _ => {}
                },
                Ok(Some(Event::Key(word))) => {
                    manager.handle_key(word, &window);
                    changed = true;
                }
                Ok(Some(Event::Resize { width, height })) => {
                    if !draw_background(&mut list, handle, width, height) {
                        syscall::exit(1);
                    }
                    changed = true;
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

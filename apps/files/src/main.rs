//! File manager app.
//!
//! Lists the volume root and its folders. Up/Down selects, Enter opens a folder
//! or launches the editor for a file, Backspace goes up, Delete deletes a file
//! and `n` creates a new text file.

#![no_std]
#![no_main]

#[path = "../../ui.rs"]
mod ui;

use sver_abi::draw::gray;
use sver_abi::input::{event_character, event_code, event_flags, key_code, key_flag};
use sver_abi::syscall::{
    self, ERR_NOT_FOUND, WINDOW_EVENT_CLOSE, WINDOW_EVENT_KEY, is_error,
};

const WIN_W: u16 = 360;
const WIN_H: u16 = 240;
const MAX_ENTRIES: usize = 64;
const LIST_BYTES: usize = 4096;
const PATH_MAX: usize = 256;
const ROWS: usize = 13;
const COLS: usize = 43;
const LIST_Y: i32 = 16;
const ROW_H: i32 = 16;
const STATUS_MAX: usize = 43;

struct Manager {
    dir: [u8; PATH_MAX],
    dir_len: usize,
    raw: [u8; LIST_BYTES],
    raw_len: usize,
    offsets: [u16; MAX_ENTRIES],
    count: usize,
    selected: usize,
    top: usize,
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
            top: 0,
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

    fn entry_name(&self, index: usize) -> &[u8] {
        let offset = self.offsets[index] as usize;
        let name_len = read_u32(&self.raw, offset) as usize;
        &self.raw[offset + 12..offset + 12 + name_len]
    }

    fn entry_kind(&self, index: usize) -> u32 {
        let offset = self.offsets[index] as usize;
        read_u32(&self.raw, offset + 4)
    }

    fn ensure_visible(&mut self) {
        if self.selected < self.top {
            self.top = self.selected;
        }
        if self.selected >= self.top + ROWS {
            self.top = self.selected + 1 - ROWS;
        }
    }

    fn refresh(&mut self) {
        let result = syscall::file_list(&self.dir[..self.dir_len], &mut self.raw);
        if is_error(result) {
            self.raw_len = 0;
            self.count = 0;
            self.selected = 0;
            self.top = 0;
            self.set_status(b"cannot list folder");
            return;
        }
        self.raw_len = result as usize;
        self.count = 0;
        self.selected = 0;
        self.top = 0;
        let mut offset = 0usize;
        while offset < self.raw_len {
            if offset + 12 > self.raw_len {
                self.count = 0;
                self.set_status(b"bad folder list");
                return;
            }
            let name_len = read_u32(&self.raw, offset) as usize;
            let record = 12 + (name_len + 3) / 4 * 4;
            if name_len == 0 || offset + record > self.raw_len {
                self.count = 0;
                self.set_status(b"bad folder list");
                return;
            }
            if self.count >= MAX_ENTRIES {
                self.set_status(b"too many entries");
                break;
            }
            self.offsets[self.count] = offset as u16;
            self.count += 1;
            offset += record;
        }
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

    fn move_selection(&mut self, delta: i32) {
        if self.count == 0 {
            return;
        }
        if delta < 0 {
            if self.selected > 0 {
                self.selected -= 1;
            }
        } else if self.selected + 1 < self.count {
            self.selected += 1;
        }
        self.ensure_visible();
    }

    fn enter(&mut self) {
        if self.count == 0 {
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
                return;
            }
            name[..name_len].copy_from_slice(source);
            kind = self.entry_kind(self.selected);
        }
        if kind == 2 {
            if self.dir_len + if self.dir_len > 0 { 1 } else { 0 } + name_len > 255 {
                self.set_status(b"path too long");
                return;
            }
            if self.dir_len > 0 {
                self.dir[self.dir_len] = b'/';
                self.dir_len += 1;
            }
            self.dir[self.dir_len..self.dir_len + name_len].copy_from_slice(&name[..name_len]);
            self.dir_len += name_len;
            self.refresh();
            self.clear_status();
        } else {
            let mut path = [0u8; PATH_MAX];
            let len = match self.full_path(&name[..name_len], &mut path) {
                Ok(len) => len,
                Err(()) => {
                    self.set_status(b"path too long");
                    return;
                }
            };
            let result = syscall::app_launch(b"editor", &path[..len]);
            if result == 0 {
                self.set_status(b"opened in editor");
            } else {
                self.set_status(b"launch failed");
            }
        }
    }

    fn go_up(&mut self) {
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
        self.refresh();
        self.clear_status();
    }

    fn delete_selected(&mut self) {
        if self.count == 0 {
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
                return;
            }
            name[..name_len].copy_from_slice(source);
            kind = self.entry_kind(self.selected);
        }
        if kind != 1 {
            self.set_status(b"not a file");
            return;
        }
        let mut path = [0u8; PATH_MAX];
        let len = match self.full_path(&name[..name_len], &mut path) {
            Ok(len) => len,
            Err(()) => {
                self.set_status(b"path too long");
                return;
            }
        };
        if syscall::file_delete(&path[..len]) == 0 {
            let keep = self.selected;
            self.refresh();
            if self.count > 0 {
                self.selected = keep.min(self.count - 1);
                self.ensure_visible();
            }
            self.set_status(b"deleted");
        } else {
            self.set_status(b"delete failed");
        }
    }

    fn create_new(&mut self) {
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
                    return;
                }
            };
            let mut stat = [0u8; 8];
            let result = syscall::file_stat(&path[..path_len], &mut stat);
            if result == ERR_NOT_FOUND {
                if syscall::file_create(&path[..path_len]) != 0 {
                    self.set_status(b"create failed");
                    return;
                }
                self.refresh();
                for entry in 0..self.count {
                    if self.entry_name(entry) == &name[..len] {
                        self.selected = entry;
                        break;
                    }
                }
                self.ensure_visible();
                self.set_status(b"created");
                return;
            }
            if result != 0 {
                self.set_status(b"create failed");
                return;
            }
        }
        self.set_status(b"create failed");
    }

    fn handle_key(&mut self, event: u32) {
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
                self.create_new();
            }
            return;
        }
        match event_code(event) {
            key_code::UP => self.move_selection(-1),
            key_code::DOWN => self.move_selection(1),
            key_code::ENTER => self.enter(),
            key_code::BACKSPACE => self.go_up(),
            key_code::DELETE => self.delete_selected(),
            _ => {}
        }
    }

    fn draw(&self, list: &mut ui::List, handle: u32) {
        list.begin(handle);
        list.fill(0, 0, WIN_W as u32, WIN_H as u32, gray(15));
        list.fill(0, 0, WIN_W as u32, 16, gray(5));
        list.text(8, 0, gray(15), b"/", 1);
        if self.dir_len > 0 {
            let count = self.dir_len.min(COLS - 1);
            list.text(16, 0, gray(15), &self.dir[..count], 1);
        }

        for row in 0..ROWS {
            let index = self.top + row;
            if index >= self.count {
                break;
            }
            let y = LIST_Y + row as i32 * ROW_H;
            let selected = index == self.selected;
            if selected {
                list.fill(4, y, WIN_W as u32 - 8, 16, gray(4));
            }
            let name = self.entry_name(index);
            let kind = self.entry_kind(index);
            let max_name = if kind == 2 { COLS - 1 } else { COLS };
            let count = name.len().min(max_name);
            if count > 0 {
                let color = if selected { gray(15) } else { gray(0) };
                list.text(8, y, color, &name[..count], 1);
                if kind == 2 {
                    list.text(8 + count as i32 * 8, y, color, b"/", 1);
                }
            }
        }
        if self.count == 0 {
            list.text(8, LIST_Y, gray(8), b"(empty)", 1);
        }

        list.fill(0, 224, WIN_W as u32, 16, gray(5));
        if self.status_len > 0 {
            let count = self.status_len.min(COLS);
            list.text(8, 224, gray(15), &self.status[..count], 1);
        } else {
            list.text(8, 224, gray(12), b"Enter open  n new  Del delete", 1);
        }
    }
}

static MANAGER: ui::StaticCell<Manager> = ui::StaticCell::new(Manager::new());
static LIST_BUF: ui::StaticCell<[u32; ui::LIST_WORDS]> =
    ui::StaticCell::new([0; ui::LIST_WORDS]);

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let manager = unsafe { &mut *MANAGER.get() };
    let mut list = ui::List::new(unsafe { &mut *LIST_BUF.get() });
    let handle = syscall::window_create(WIN_W, WIN_H, b"Files");
    if is_error(handle) {
        syscall::exit(1);
    }
    manager.refresh();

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
                WINDOW_EVENT_KEY => manager.handle_key(event[1]),
                _ => {}
            }
        }
        manager.draw(&mut list, handle);
        if list.submit() != 0 {
            syscall::exit(1);
        }
        if syscall::window_present(handle) != 0 {
            syscall::exit(1);
        }
        syscall::yield_now();
    }
}

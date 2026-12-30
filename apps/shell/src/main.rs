//! Shell app.
//!
//! Uses one terminal control that fills the window. Enter submits the input
//! line; the host sends `Event::Input` and the line is read with
//! `terminal_read`. Built-in commands work on the volume relative to a current
//! folder; `run`, `edit` and `files` start an app and wait for it to exit.

#![no_std]
#![no_main]

use sver_sdk::abi::draw::gray;
use sver_sdk::abi::file::{FILE_LIST_HEADER_BYTES, list_entry_bytes};
use sver_sdk::abi::syscall::{self, ERR_BAD_PATH, ERR_NOT_FOUND, ERR_TOO_SMALL, is_error};
use sver_sdk::abi::ui::anchor;
use sver_sdk::abi::ui::control_kind::TERMINAL;
use sver_sdk::abi::ui::{TERMINAL_LINE_MAX, terminal_mode};
use sver_sdk::{ControlDesc, DrawList, Event, LIST_WORDS, StaticCell, Window, entry};

entry!();

const WIN_W: u16 = 440;
const WIN_H: u16 = 272;
const MIN_W: u16 = 240;
const MIN_H: u16 = 140;
const TERM_ID: u32 = 1;
const TERM_W: u16 = 432;
const TERM_H: u16 = 264;
/// Largest file that `cat` prints, in bytes.
const CAT_MAX: usize = 2048;
/// Largest folder listing buffer, in bytes.
const LIST_MAX: usize = 2048;

const HELP: &[&[u8]] = &[
    b"help          show this list",
    b"ls [dir]      list a folder",
    b"cd [dir]      change folder",
    b"cat <file>    print a file",
    b"edit <file>   edit a file",
    b"files         open the file manager",
    b"run <app> [arg] start an app",
    b"rm <file>     delete a file",
    b"echo <text>   print text",
    b"clear         clear the screen",
    b"exit          close the shell",
];

struct Shell {
    cwd: [u8; 255],
    cwd_len: usize,
    /// Window handle for terminal writes. 0 before the window exists.
    window: u32,
}

fn trim_start(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if first == b' ' || first == b'\t' || first == b'\r' {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

fn trim_end(mut bytes: &[u8]) -> &[u8] {
    while let Some((&last, rest)) = bytes.split_last() {
        if last == b' ' || last == b'\t' || last == b'\r' {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

fn trim(bytes: &[u8]) -> &[u8] {
    trim_end(trim_start(bytes))
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn error_text(code: u32) -> &'static [u8] {
    if code == ERR_NOT_FOUND {
        b"not found"
    } else if code == ERR_BAD_PATH {
        b"bad path"
    } else if code == ERR_TOO_SMALL {
        b"too many entries"
    } else {
        b"failed"
    }
}

impl Shell {
    const fn new() -> Self {
        Self {
            cwd: [0; 255],
            cwd_len: 0,
            window: 0,
        }
    }

    fn write(&mut self, bytes: &[u8], mode: u32) {
        if self.window != 0 {
            let _ = syscall::terminal_write(self.window, TERM_ID, bytes, mode);
        }
    }

    fn newline(&mut self) {
        self.write(b"\n", 0);
    }

    fn push(&mut self, bytes: &[u8]) {
        self.write(bytes, 0);
    }

    fn line(&mut self, bytes: &[u8]) {
        self.push(bytes);
        self.newline();
    }

    fn number(&mut self, mut value: u32) {
        let mut digits = [0u8; 10];
        let mut count = 0usize;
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
            self.push(&digits[count..count + 1]);
        }
    }

    fn prompt(&mut self) {
        if self.cwd_len == 0 {
            self.push(b"/> ");
        } else {
            let mut temp = [0u8; 258];
            let count = self.cwd_len.min(255);
            temp[..count].copy_from_slice(&self.cwd[..count]);
            temp[count] = b'>';
            temp[count + 1] = b' ';
            self.push(&temp[..count + 2]);
        }
    }


    /// Resolve `arg` against the current folder and normalize the path. The
    /// result never starts with `/`; the volume root is an empty path.
    fn resolve(&self, arg: &[u8]) -> Result<([u8; 255], usize), ()> {
        let mut out = [0u8; 255];
        let mut len = 0usize;
        if !arg.starts_with(b"/") && self.cwd_len > 0 {
            out[..self.cwd_len].copy_from_slice(&self.cwd[..self.cwd_len]);
            len = self.cwd_len;
        }
        for part in arg.split(|&byte| byte == b'/') {
            if part.is_empty() || part == b"." {
                continue;
            }
            if part == b".." {
                while len > 0 && out[len - 1] != b'/' {
                    len -= 1;
                }
                len = len.saturating_sub(1);
                continue;
            }
            if part.contains(&0) {
                return Err(());
            }
            let need = len + if len > 0 { 1 } else { 0 } + part.len();
            if need > 255 {
                return Err(());
            }
            if len > 0 {
                out[len] = b'/';
                len += 1;
            }
            out[len..len + part.len()].copy_from_slice(part);
            len += part.len();
        }
        Ok((out, len))
    }

    fn stat(&self, path: &[u8]) -> Result<(u32, u32), u32> {
        let mut stat = [0u8; 8];
        let result = syscall::file_stat(path, &mut stat);
        if is_error(result) {
            return Err(result);
        }
        Ok((
            read_u32(&stat, 0),
            read_u32(&stat, 4),
        ))
    }

    fn cmd_ls(&mut self, arg: &[u8]) {
        let (path, len) = match self.resolve(trim(arg)) {
            Ok(path) => path,
            Err(()) => {
                self.line(b"ls: bad path");
                return;
            }
        };
        let mut buf = [0u8; LIST_MAX];
        let result = syscall::file_list(&path[..len], &mut buf);
        if is_error(result) {
            self.push(b"ls: ");
            self.line(error_text(result));
            return;
        }
        let count = (result as usize).min(LIST_MAX);
        let mut offset = 0usize;
        let mut any = false;
        while offset + FILE_LIST_HEADER_BYTES <= count {
            let name_len = read_u32(&buf, offset) as usize;
            let kind = read_u32(&buf, offset + 4);
            let record = list_entry_bytes(name_len);
            if name_len == 0 || offset + record > count {
                break;
            }
            let start = offset + FILE_LIST_HEADER_BYTES;
            self.push(&buf[start..start + name_len]);
            if kind == 2 {
                self.push(b"/");
            }
            self.newline();
            any = true;
            offset += record;
        }
        if !any {
            self.line(b"(empty)");
        }
    }

    fn cmd_cd(&mut self, arg: &[u8]) {
        let arg = trim(arg);
        if arg.is_empty() {
            self.cwd_len = 0;
            return;
        }
        let (path, len) = match self.resolve(arg) {
            Ok(path) => path,
            Err(()) => {
                self.line(b"cd: bad path");
                return;
            }
        };
        if len == 0 {
            // The volume root has no stat path; it always exists.
            self.cwd_len = 0;
            return;
        }
        match self.stat(&path[..len]) {
            Ok((2, _)) => {
                self.cwd[..len].copy_from_slice(&path[..len]);
                self.cwd_len = len;
            }
            Ok(_) => self.line(b"cd: not a folder"),
            Err(code) => {
                self.push(b"cd: ");
                self.line(error_text(code));
            }
        }
    }

    fn cmd_cat(&mut self, arg: &[u8]) {
        let arg = trim(arg);
        if arg.is_empty() {
            self.line(b"cat: missing file");
            return;
        }
        let (path, len) = match self.resolve(arg) {
            Ok(path) => path,
            Err(()) => {
                self.line(b"cat: bad path");
                return;
            }
        };
        let size = match self.stat(&path[..len]) {
            Ok((1, size)) => size,
            Ok(_) => {
                self.line(b"cat: not a file");
                return;
            }
            Err(code) => {
                self.push(b"cat: ");
                self.line(error_text(code));
                return;
            }
        };
        if size as usize > CAT_MAX {
            self.push(b"cat: file too long (max ");
            self.number(CAT_MAX as u32);
            self.line(b" bytes)");
            return;
        }
        let fd = syscall::file_open(&path[..len], false);
        if is_error(fd) {
            self.push(b"cat: ");
            self.line(error_text(fd));
            return;
        }
        let mut buf = [0u8; CAT_MAX];
        let mut total = 0usize;
        let mut error = 0u32;
        loop {
            let count = syscall::file_read(fd, &mut buf[total..]);
            if is_error(count) {
                error = count;
                break;
            }
            if count == 0 {
                break;
            }
            total += count as usize;
            if total >= CAT_MAX {
                break;
            }
        }
        let _ = syscall::file_close(fd);
        if error != 0 {
            self.push(b"cat: ");
            self.line(error_text(error));
        }
        if total > 0 {
            self.push(&buf[..total]);
            if buf[total - 1] != b'\n' {
                self.newline();
            }
        }
    }

    fn cmd_rm(&mut self, arg: &[u8]) {
        let arg = trim(arg);
        if arg.is_empty() {
            self.line(b"rm: missing file");
            return;
        }
        let (path, len) = match self.resolve(arg) {
            Ok(path) => path,
            Err(()) => {
                self.line(b"rm: bad path");
                return;
            }
        };
        let result = syscall::file_delete(&path[..len]);
        if is_error(result) {
            self.push(b"rm: ");
            self.line(error_text(result));
        } else {
            self.push(b"removed ");
            self.line(&path[..len]);
        }
    }

    /// Start app `id` with `arg` and wait until it exits.
    fn launch_and_wait(&mut self, id: &[u8], arg: &[u8]) {
        let result = syscall::app_launch(id, arg);
        if is_error(result) {
            self.push(b"launch failed: ");
            self.line(error_text(result));
            return;
        }
        let mut pid = 0u32;
        let code = syscall::app_wait(&mut pid);
        if is_error(code) {
            self.push(b"wait failed: ");
            self.line(error_text(code));
        } else if code != 0 {
            self.push(b"app exited with code ");
            self.number(code);
            self.newline();
        }
    }

    fn cmd_edit(&mut self, arg: &[u8]) {
        let arg = trim(arg);
        if arg.is_empty() {
            self.line(b"edit: missing file");
            return;
        }
        let (path, len) = match self.resolve(arg) {
            Ok(path) => path,
            Err(()) => {
                self.line(b"edit: bad path");
                return;
            }
        };
        self.launch_and_wait(b"editor", &path[..len]);
    }

    fn cmd_files(&mut self) {
        let (path, len) = match self.resolve(b"") {
            Ok(path) => path,
            Err(()) => {
                self.line(b"files: bad path");
                return;
            }
        };
        self.launch_and_wait(b"files", &path[..len]);
    }

    fn cmd_run(&mut self, arg: &[u8]) {
        let rest = trim_start(arg);
        if rest.is_empty() {
            self.line(b"usage: run <app> [arg]");
            return;
        }
        let split = rest
            .iter()
            .position(|&byte| byte == b' ' || byte == b'\t')
            .unwrap_or(rest.len());
        let id = &rest[..split];
        let app_arg = trim(&rest[split..]);
        self.launch_and_wait(id, app_arg);
    }

    fn run_line(&mut self, line: &[u8]) {
        let split = line
            .iter()
            .position(|&byte| byte == b' ' || byte == b'\t')
            .unwrap_or(line.len());
        let command = &line[..split];
        let rest = &line[split..];
        match command {
            b"help" => {
                for text in HELP {
                    self.line(text);
                }
            }
            b"ls" => self.cmd_ls(rest),
            b"cd" => self.cmd_cd(rest),
            b"cat" => self.cmd_cat(rest),
            b"edit" => self.cmd_edit(rest),
            b"files" => self.cmd_files(),
            b"run" => self.cmd_run(rest),
            b"rm" => self.cmd_rm(rest),
            b"echo" => self.line(trim_end(trim_start(rest))),
            b"clear" => self.write(b"", terminal_mode::CLEAR),
            b"exit" => syscall::exit(0),
            _ => {
                self.push(b"unknown command: ");
                self.line(command);
            }
        }
    }

    /// Read the submitted line, run it, and show the next prompt.
    fn command(&mut self, window: &Window) {
        let mut buf = [0u8; TERMINAL_LINE_MAX];
        let count = match window.terminal_read(TERM_ID, &mut buf) {
            Ok(count) => count.min(TERMINAL_LINE_MAX),
            Err(_) => return,
        };
        let line = trim(&buf[..count]);
        if !line.is_empty() {
            self.run_line(line);
        }
        self.prompt();
    }
}

fn draw_background(list: &mut DrawList, handle: u32, width: u32, height: u32) -> bool {
    list.begin(handle);
    list.fill(0, 0, width, height, gray(15));
    list.submit().is_ok()
}

static SHELL: StaticCell<Shell> = StaticCell::new(Shell::new());
static LIST_BUF: StaticCell<[u32; LIST_WORDS]> = StaticCell::new([0; LIST_WORDS]);

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let shell = unsafe { &mut *SHELL.get() };
    let mut list = DrawList::new(unsafe { &mut *LIST_BUF.get() });
    let window = match Window::create_resizable(WIN_W, WIN_H, MIN_W, MIN_H, b"Shell") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    let handle = window.handle();
    shell.window = handle;
    // One anchored terminal control fills the window.
    let anchors = anchor::LEFT | anchor::RIGHT | anchor::TOP | anchor::BOTTOM;
    if window
        .control_set_desc(
            ControlDesc::anchored(TERMINAL, TERM_ID, 4, 4, TERM_W, TERM_H, anchors),
            b"type a command",
        )
        .is_err()
    {
        syscall::exit(1);
    }
    let _ = window.control_focus(TERM_ID);
    // Draw the window background once; the host draws the control.
    if !draw_background(&mut list, handle, WIN_W as u32, WIN_H as u32) {
        syscall::exit(1);
    }
    shell.line(b"seVer shell. Type help.");
    shell.prompt();
    if window.present().is_err() {
        syscall::exit(1);
    }

    loop {
        let mut changed = false;
        loop {
            match window.next_event() {
                Ok(Some(Event::Close)) => syscall::exit(0),
                Ok(Some(Event::Input { control })) => {
                    if control == TERM_ID {
                        shell.command(&window);
                        changed = true;
                    }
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

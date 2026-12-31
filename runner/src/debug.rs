//! Interactive debug monitor for `sver debug`.
//!
//! The monitor runs on the host and drives the machine directly. The command
//! core is kept separate from the terminal loop so a local socket front end
//! can reuse it later.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{self, Write};

use sver_vm::input::{key_code, key_event, key_flag};
use sver_vm::syscall::{
    APP_ARG, APP_LAUNCH, CONSOLE_WRITE, CONTROL_FOCUS, CONTROL_GET_CHECKED, CONTROL_GET_TEXT,
    CONTROL_LIST_ADD, CONTROL_LIST_CLEAR, CONTROL_REMOVE, CONTROL_SCROLL_GET, CONTROL_SCROLL_SET,
    CONTROL_SET, CONTROL_SET_CHECKED, CONTROL_SET_GROUP, CONTROL_SET_TEXT, DIALOG_BUTTON_CANCEL,
    DIALOG_BUTTON_NO, DIALOG_BUTTON_OK, DIALOG_BUTTON_YES, DIALOG_REQUEST, DISPLAY_GET_SCALE,
    DISPLAY_GET_SIZE, DISPLAY_SET_GEOMETRY, DRAW_SUBMIT, ERR_BAD_BUFFER, ERR_BAD_COMMAND,
    ERR_BAD_FD, ERR_BAD_NUMBER, ERR_BAD_PATH, ERR_BAD_WINDOW, ERR_IO, ERR_NO_FIT, ERR_NO_SPACE,
    ERR_NOT_FOUND, ERR_TOO_SMALL, EXIT, FILE_CLOSE, FILE_CREATE, FILE_DELETE, FILE_DIALOG,
    FILE_DIALOG_PATH, FILE_LIST, FILE_MKDIR, FILE_OPEN, FILE_READ, FILE_STAT, FILE_WRITE,
    INFO_TEXT, NET_CLOSE, NET_OPEN, NET_RECV, NET_SEND, NET_STATE, TERMINAL_READ, TERMINAL_WRITE,
    WINDOW_CREATE, WINDOW_GET_EVENT, WINDOW_PRESENT, WINDOW_SET_TITLE, WINDOW_WAIT_EVENT, YIELD,
    is_error,
};
use sver_vm::{DebugEvent, Machine, Privilege, RAM_BASE, RunResult};

use crate::cli::Config;
use crate::ui::{SnapshotWindow, UiAction, UiService};

const MAX_BREAKPOINTS: usize = 16;
const MAX_DUMP_WORDS: u32 = 256;
const DEFAULT_DUMP_WORDS: u32 = 16;

#[derive(Clone, Copy)]
struct PendingSyscall {
    pc: u32,
    number: u32,
    args: [u32; 4],
}

enum Stop {
    Halted(u8),
    Breakpoint,
    WindowClosed,
}

enum StepOutcome {
    Paused,
    Halted(u8),
    WindowClosed,
}

struct Monitor {
    machine: Machine,
    breakpoints: Vec<u32>,
    trace_syscalls: bool,
    pending: HashMap<u32, PendingSyscall>,
    window: Option<crate::HostWindow>,
    pixels: Vec<u32>,
    fullscreen: bool,
    max_steps: u64,
    total_steps: u64,
    ui: UiService,
}

fn privilege_name(privilege: Privilege) -> &'static str {
    match privilege {
        Privilege::Supervisor => "supervisor",
        Privilege::User => "user",
    }
}

fn syscall_name(number: u32) -> &'static str {
    match number {
        YIELD => "yield",
        EXIT => "exit",
        CONSOLE_WRITE => "console_write",
        DRAW_SUBMIT => "draw_submit",
        WINDOW_CREATE => "window_create",
        WINDOW_SET_TITLE => "window_set_title",
        WINDOW_PRESENT => "window_present",
        WINDOW_GET_EVENT => "window_get_event",
        WINDOW_WAIT_EVENT => "window_wait_event",
        CONTROL_SET => "control_set",
        CONTROL_REMOVE => "control_remove",
        CONTROL_GET_TEXT => "control_get_text",
        CONTROL_SET_TEXT => "control_set_text",
        CONTROL_LIST_CLEAR => "control_list_clear",
        CONTROL_LIST_ADD => "control_list_add",
        CONTROL_SCROLL_SET => "control_scroll_set",
        CONTROL_SCROLL_GET => "control_scroll_get",
        CONTROL_SET_CHECKED => "control_set_checked",
        CONTROL_GET_CHECKED => "control_get_checked",
        CONTROL_SET_GROUP => "control_set_group",
        CONTROL_FOCUS => "control_focus",
        TERMINAL_WRITE => "terminal_write",
        TERMINAL_READ => "terminal_read",
        NET_OPEN => "net_open",
        NET_STATE => "net_state",
        NET_SEND => "net_send",
        NET_RECV => "net_recv",
        NET_CLOSE => "net_close",
        DIALOG_REQUEST => "dialog_request",
        FILE_DIALOG => "file_dialog",
        FILE_DIALOG_PATH => "file_dialog_path",
        FILE_OPEN => "file_open",
        FILE_READ => "file_read",
        FILE_WRITE => "file_write",
        FILE_CLOSE => "file_close",
        FILE_STAT => "file_stat",
        FILE_LIST => "file_list",
        FILE_CREATE => "file_create",
        FILE_DELETE => "file_delete",
        FILE_MKDIR => "file_mkdir",
        APP_LAUNCH => "app_launch",
        APP_ARG => "app_arg",
        DISPLAY_GET_SIZE => "display_get_size",
        DISPLAY_GET_SCALE => "display_get_scale",
        DISPLAY_SET_GEOMETRY => "display_set_geometry",
        INFO_TEXT => "info_text",
        _ => "unknown",
    }
}

fn error_name(code: u32) -> Option<&'static str> {
    match code {
        ERR_BAD_BUFFER => Some("ERR_BAD_BUFFER"),
        ERR_BAD_NUMBER => Some("ERR_BAD_NUMBER"),
        ERR_BAD_WINDOW => Some("ERR_BAD_WINDOW"),
        ERR_BAD_COMMAND => Some("ERR_BAD_COMMAND"),
        ERR_BAD_FD => Some("ERR_BAD_FD"),
        ERR_BAD_PATH => Some("ERR_BAD_PATH"),
        ERR_NOT_FOUND => Some("ERR_NOT_FOUND"),
        ERR_TOO_SMALL => Some("ERR_TOO_SMALL"),
        ERR_IO => Some("ERR_IO"),
        ERR_NO_SPACE => Some("ERR_NO_SPACE"),
        ERR_NO_FIT => Some("ERR_NO_FIT"),
        _ => None,
    }
}

fn format_result(result: u32) -> String {
    if is_error(result) {
        match error_name(result) {
            Some(name) => format!("0x{result:08x} ({name})"),
            None => format!("0x{result:08x}"),
        }
    } else {
        format!("{result} (0x{result:08x})")
    }
}

fn print_syscall(pending: PendingSyscall, result: Option<u32>) {
    print!(
        "syscall {} {} pc=0x{:08x}",
        pending.number,
        syscall_name(pending.number),
        pending.pc
    );
    for (index, arg) in pending.args.iter().enumerate() {
        print!(" a{index}=0x{arg:08x}");
    }
    match result {
        Some(value) => println!(" -> {}", format_result(value)),
        None => println!(" (no return)"),
    }
}

fn handle_trace_event(pending: &mut HashMap<u32, PendingSyscall>, event: DebugEvent) {
    match event {
        DebugEvent::Syscall {
            satp,
            pc,
            number,
            args,
        } => {
            if let Some(old) = pending.insert(satp, PendingSyscall { pc, number, args }) {
                print_syscall(old, None);
            }
        }
        DebugEvent::SyscallReturn { satp, result } => {
            if let Some(old) = pending.remove(&satp) {
                print_syscall(old, Some(result));
            }
        }
    }
}

fn flush_pending(pending: &mut HashMap<u32, PendingSyscall>) {
    for (_, old) in pending.drain() {
        print_syscall(old, None);
    }
}

fn parse_u32(text: &str) -> Result<u32, String> {
    let text = text.trim();
    let (digits, radix) = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => (hex, 16),
        None => (text, 10),
    };
    if digits.is_empty() {
        return Err(format!("bad number: {text}"));
    }
    u32::from_str_radix(digits, radix).map_err(|_| format!("bad number: {text}"))
}

impl Monitor {
    fn new(mut machine: Machine, config: &Config) -> Self {
        let mut ui = UiService::new();
        machine
            .bus
            .set_file_guard(Box::new(crate::perm::SharedPermissions(ui.permissions())));
        machine
            .bus
            .set_net_guard(Box::new(crate::perm::SharedPermissions(ui.permissions())));
        machine
            .bus
            .set_host_net(Box::new(crate::net::TcpNet::new()));
        ui.set_start_apps(config.run_apps.clone());
        Self {
            machine,
            breakpoints: Vec::new(),
            trace_syscalls: false,
            pending: HashMap::new(),
            window: None,
            pixels: Vec::new(),
            fullscreen: config.fullscreen,
            max_steps: config.max_steps,
            total_steps: 0,
            ui,
        }
    }

    fn service_ui(&mut self) -> bool {
        let (seconds, offset_minutes) = crate::clock::now();
        let minute = crate::ui::local_minute(seconds, offset_minutes);
        self.ui.service(&mut self.machine.bus, minute)
    }

    fn print_position(&self) {
        println!(
            "paused at 0x{:08x} ({})",
            self.machine.cpu.pc,
            privilege_name(self.machine.cpu.privilege)
        );
    }

    fn print_help(&self) {
        println!("commands:");
        println!("  help                  show this help");
        println!("  b [addr]              list or set a virtual address breakpoint");
        println!("  bd addr               delete a breakpoint");
        println!("  c                     continue until a breakpoint or stop");
        println!("  s                     step one instruction");
        println!("  r                     show registers");
        println!("  x addr [words]        dump physical RAM (default 16, max 256)");
        println!("  trace syscalls on|off show user syscalls and results");
        println!("  ui                    show windows, controls and dialogs");
        println!("  ui focus <handle> <id>          focus a control");
        println!("  ui press <handle> <id>          press a control");
        println!(
            "  ui set <handle> <id> <text>     replace a text value; quoted text takes \\n escapes"
        );
        println!(
            "  ui key <handle> <key>           send a key to the focused control (e.g. enter, ctrl+s)"
        );
        println!("  ui select <handle> <id> <index> select a list item");
        println!("  ui answer <handle> <button>     answer a dialog (ok, yes, no, cancel)");
        println!("  q                     quit");
    }

    fn print_ui(&self) {
        print!("{}", format_snapshot(&self.ui.snapshot()));
    }

    /// Run one `ui` command line. Returns `Ok(false)` when the host window
    /// closed and the monitor must exit.
    fn ui_command(&mut self, line: &str) -> Result<bool, String> {
        let (_, rest) = take_word(line).ok_or_else(|| "usage: ui".to_string())?;
        let Some((sub, rest)) = take_word(rest) else {
            self.print_ui();
            return Ok(true);
        };
        let text_value;
        let action = match sub {
            "focus" => {
                let usage = "usage: ui focus <handle> <id>";
                let (window, control, rest) = parse_window_control(rest, usage)?;
                expect_end(rest, usage)?;
                UiAction::Focus { window, control }
            }
            "press" => {
                let usage = "usage: ui press <handle> <id>";
                let (window, control, rest) = parse_window_control(rest, usage)?;
                expect_end(rest, usage)?;
                UiAction::Press { window, control }
            }
            "set" => {
                let usage = "usage: ui set <handle> <id> [text]";
                let (window, control, rest) = parse_window_control(rest, usage)?;
                text_value = parse_text_value(rest.trim_start())?;
                UiAction::SetText {
                    window,
                    control,
                    text: &text_value,
                }
            }
            "key" => {
                let usage = "usage: ui key <handle> <key>";
                let (word, rest) = take_word(rest).ok_or_else(|| usage.to_string())?;
                let window = parse_u32(word)?;
                let (word, rest) = take_word(rest).ok_or_else(|| usage.to_string())?;
                let event = parse_key(word)?;
                expect_end(rest, usage)?;
                UiAction::Key { window, event }
            }
            "select" => {
                let usage = "usage: ui select <handle> <id> <index>";
                let (window, control, rest) = parse_window_control(rest, usage)?;
                let (word, rest) = take_word(rest).ok_or_else(|| usage.to_string())?;
                let index = parse_u32(word)? as usize;
                expect_end(rest, usage)?;
                UiAction::Select {
                    window,
                    control,
                    index,
                }
            }
            "answer" => {
                let usage = "usage: ui answer <handle> <button>";
                let (word, rest) = take_word(rest).ok_or_else(|| usage.to_string())?;
                let window = parse_u32(word)?;
                let (word, rest) = take_word(rest).ok_or_else(|| usage.to_string())?;
                let button = parse_dialog_button(word)?;
                expect_end(rest, usage)?;
                UiAction::Answer { window, button }
            }
            _ => return Err(format!("unknown ui command: {sub} (try help)")),
        };
        match self.ui.action(&mut self.machine.bus, action) {
            Ok(()) => {
                self.service_ui();
                if self.window.is_some() && !self.show_frame()? {
                    return Ok(false);
                }
                Ok(true)
            }
            Err(message) => {
                print_command_error(&message);
                Ok(true)
            }
        }
    }

    fn print_registers(&self) {
        let cpu = &self.machine.cpu;
        println!(
            "pc=0x{:08x} privilege={} satp=0x{:08x}",
            cpu.pc,
            privilege_name(cpu.privilege),
            cpu.satp()
        );
        for row in (0..32).step_by(4) {
            for index in row..row + 4 {
                print!(" x{index:<2}=0x{:08x}", cpu.reg(index));
            }
            println!();
        }
    }

    fn list_breakpoints(&self) {
        if self.breakpoints.is_empty() {
            println!("no breakpoints");
            return;
        }
        for &address in &self.breakpoints {
            println!("breakpoint at 0x{address:08x}");
        }
    }

    fn set_breakpoint(&mut self, address: u32) {
        if self.breakpoints.contains(&address) {
            println!("breakpoint already set at 0x{address:08x}");
            return;
        }
        if self.breakpoints.len() >= MAX_BREAKPOINTS {
            println!("too many breakpoints (max {MAX_BREAKPOINTS})");
            return;
        }
        self.breakpoints.push(address);
        self.breakpoints.sort_unstable();
        println!("breakpoint at 0x{address:08x}");
    }

    fn delete_breakpoint(&mut self, address: u32) {
        if let Some(index) = self.breakpoints.iter().position(|&item| item == address) {
            self.breakpoints.remove(index);
            println!("deleted breakpoint at 0x{address:08x}");
        } else {
            println!("no breakpoint at 0x{address:08x}");
        }
    }

    fn dump_memory(&self, address: u32, count: u32) -> Result<(), String> {
        if address % 4 != 0 {
            return Err("address must be 4-byte aligned".to_string());
        }
        let start = u64::from(address);
        let end = start + u64::from(count) * 4;
        let ram_start = u64::from(RAM_BASE);
        let ram_end = ram_start + self.machine.bus.ram_size() as u64;
        if start < ram_start || end > ram_end {
            return Err("memory view reads physical RAM only".to_string());
        }
        let mut index = 0u32;
        while index < count {
            print!("0x{:08x}:", address + index * 4);
            let row_end = (index + 4).min(count);
            while index < row_end {
                let word = self
                    .machine
                    .bus
                    .read32(address + index * 4)
                    .map_err(|e| e.to_string())?;
                print!(" {word:08x}");
                index += 1;
            }
            println!();
        }
        Ok(())
    }

    fn show_frame(&mut self) -> Result<bool, String> {
        let (seconds, offset_minutes) = crate::clock::now();
        let minute = crate::ui::local_minute(seconds, offset_minutes);
        self.ui.render_if_dirty(&mut self.machine.bus, minute);
        crate::show_frame(
            &mut self.window,
            &mut self.pixels,
            self.machine.bus.display(),
            self.fullscreen,
            None,
        )?;
        let win = self.window.as_mut().expect("show_frame opens the window");
        let redraw = crate::poll_host_window(win, &mut self.machine);
        if !win.is_open() {
            return Ok(false);
        }
        if redraw {
            crate::show_frame(
                &mut self.window,
                &mut self.pixels,
                self.machine.bus.display(),
                self.fullscreen,
                None,
            )?;
        }
        self.window
            .as_mut()
            .expect("show_frame keeps the window open")
            .feed(&mut self.machine);
        Ok(true)
    }

    fn set_wall_time(&mut self) {
        let (seconds, offset_minutes) = crate::clock::now();
        self.machine.bus.set_wall_time(seconds, offset_minutes);
        self.machine
            .bus
            .set_monotonic_millis(crate::clock::monotonic_millis());
    }

    fn run_chunks(&mut self) -> Result<Stop, String> {
        // Continuing from a breakpoint runs one instruction before breakpoint
        // checks resume, so the same address does not stop it again.
        if self.breakpoints.contains(&self.machine.cpu.pc) {
            match self.step_debug()? {
                StepOutcome::Paused => {}
                StepOutcome::Halted(code) => return Ok(Stop::Halted(code)),
                StepOutcome::WindowClosed => return Ok(Stop::WindowClosed),
            }
        }
        loop {
            if self.total_steps >= self.max_steps {
                return Err(format!(
                    "step limit reached after {} steps",
                    self.total_steps
                ));
            }
            let budget = (self.max_steps - self.total_steps).min(crate::RUN_CHUNK);
            self.set_wall_time();
            let trace = self.trace_syscalls;
            let Monitor {
                machine,
                breakpoints,
                pending,
                ..
            } = self;
            let result = machine
                .run_debug(budget, breakpoints, trace, &mut |event| {
                    handle_trace_event(pending, event)
                })
                .map_err(|trap| format!("trap: {trap}"))?;
            match result {
                RunResult::Halted { code, steps } => {
                    self.total_steps += steps;
                    flush_pending(&mut self.pending);
                    return Ok(Stop::Halted(code));
                }
                RunResult::Presented { steps } => {
                    self.total_steps += steps;
                    let _ = self.service_ui();
                    if !self.show_frame()? {
                        return Ok(Stop::WindowClosed);
                    }
                }
                RunResult::UiWake { steps } | RunResult::StepLimit { steps } => {
                    self.total_steps += steps;
                    if self.service_ui() && !self.show_frame()? {
                        return Ok(Stop::WindowClosed);
                    }
                }
                RunResult::Idle { steps } => {
                    self.total_steps += steps;
                    let redraw = if let Some(win) = self.window.as_mut() {
                        let redraw = crate::poll_host_window(win, &mut self.machine);
                        if !win.is_open() {
                            return Ok(Stop::WindowClosed);
                        }
                        win.feed(&mut self.machine);
                        redraw
                    } else {
                        false
                    };
                    let changed = self.service_ui();
                    if (changed || redraw) && !self.show_frame()? {
                        return Ok(Stop::WindowClosed);
                    }
                    if crate::ui::guest_events_pending(&self.machine.bus) {
                        self.machine.bus.raise_timer_interrupt();
                        continue;
                    }
                    if let Some(win) = self.window.as_mut() {
                        win.wait_event(std::time::Duration::from_millis(50));
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                }
                RunResult::Breakpoint { steps, .. } => {
                    self.total_steps += steps;
                    return Ok(Stop::Breakpoint);
                }
            }
        }
    }

    fn step_debug(&mut self) -> Result<StepOutcome, String> {
        if self.total_steps >= self.max_steps {
            return Err(format!(
                "step limit reached after {} steps",
                self.total_steps
            ));
        }
        self.set_wall_time();
        let trace = self.trace_syscalls;
        let Monitor {
            machine, pending, ..
        } = self;
        let result = machine
            .run_debug(1, &[], trace, &mut |event| {
                handle_trace_event(pending, event)
            })
            .map_err(|trap| format!("trap: {trap}"))?;
        match result {
            RunResult::Halted { code, steps } => {
                self.total_steps += steps;
                flush_pending(&mut self.pending);
                println!("halted with code {code}");
                Ok(StepOutcome::Halted(code))
            }
            RunResult::Presented { steps } => {
                self.total_steps += steps;
                let _ = self.service_ui();
                if !self.show_frame()? {
                    Ok(StepOutcome::WindowClosed)
                } else {
                    Ok(StepOutcome::Paused)
                }
            }
            RunResult::UiWake { steps } | RunResult::StepLimit { steps } => {
                self.total_steps += steps;
                if self.service_ui() && !self.show_frame()? {
                    Ok(StepOutcome::WindowClosed)
                } else {
                    Ok(StepOutcome::Paused)
                }
            }
            RunResult::Idle { steps } => {
                self.total_steps += steps;
                Ok(StepOutcome::Paused)
            }
            RunResult::Breakpoint { .. } => unreachable!("step uses no breakpoints"),
        }
    }

    fn step_once(&mut self) -> Result<StepOutcome, String> {
        let outcome = self.step_debug()?;
        if matches!(outcome, StepOutcome::Paused) {
            self.print_position();
        }
        Ok(outcome)
    }
}

fn print_command_error(message: &str) {
    println!("error: {message}");
}

/// Split the first word from `text`. Returns `None` when no word is left.
fn take_word(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    if text.is_empty() {
        return None;
    }
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    Some((&text[..end], &text[end..]))
}

fn parse_window_control<'a>(rest: &'a str, usage: &str) -> Result<(u32, u32, &'a str), String> {
    let (word, rest) = take_word(rest).ok_or_else(|| usage.to_string())?;
    let window = parse_u32(word)?;
    let (word, rest) = take_word(rest).ok_or_else(|| usage.to_string())?;
    let control = parse_u32(word)?;
    Ok((window, control, rest))
}

fn expect_end(rest: &str, usage: &str) -> Result<(), String> {
    if rest.trim().is_empty() {
        Ok(())
    } else {
        Err(usage.to_string())
    }
}

/// Parse `ui set` text. Quoted text uses the snapshot escapes: `\\`, `\"`,
/// `\n`, `\r`, `\t` and `\xNN`. Other text is used as written.
fn parse_text_value(text: &str) -> Result<String, String> {
    if !text.starts_with('"') {
        return Ok(text.to_string());
    }
    if text.len() < 2 || !text.ends_with('"') {
        return Err("bad quoted text: missing closing quote".to_string());
    }
    let inner = &text[1..text.len() - 1];
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(character) = chars.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        let Some(escaped) = chars.next() else {
            return Err("bad quoted text: trailing backslash".to_string());
        };
        match escaped {
            '\\' => out.push('\\'),
            '"' => out.push('"'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'x' => {
                let high = chars.next().and_then(|c| c.to_digit(16));
                let low = chars.next().and_then(|c| c.to_digit(16));
                match (high, low) {
                    (Some(high), Some(low)) => {
                        let code = high * 16 + low;
                        out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                    }
                    _ => {
                        return Err("bad quoted text: \\x needs two hex digits".to_string());
                    }
                }
            }
            other => return Err(format!("bad quoted text: \\{other}")),
        }
    }
    Ok(out)
}

/// Parse one `ui key` key: a single character, a key name, or modifiers
/// joined with `+` (for example `enter`, `ctrl+s` or `shift+tab`).
fn parse_key(text: &str) -> Result<u32, String> {
    let mut flags = 0u32;
    let mut rest = text;
    loop {
        let Some(plus) = rest.find('+') else {
            break;
        };
        let flag = match rest[..plus].to_ascii_lowercase().as_str() {
            "shift" => key_flag::SHIFT,
            "ctrl" => key_flag::CTRL,
            "alt" => key_flag::ALT,
            _ => break,
        };
        flags |= flag;
        rest = &rest[plus + 1..];
    }
    let mut chars = rest.chars();
    if let (Some(mut character), None) = (chars.next(), chars.next()) {
        if flags & key_flag::SHIFT != 0 && character.is_ascii_lowercase() {
            character = character.to_ascii_uppercase();
        }
        return Ok(key_event(character as u32, 0, flags));
    }
    let lower = rest.to_ascii_lowercase();
    if lower == "space" {
        return Ok(key_event(' ' as u32, 0, flags));
    }
    let code = match lower.as_str() {
        "enter" | "return" => key_code::ENTER,
        "backspace" => key_code::BACKSPACE,
        "delete" | "del" => key_code::DELETE,
        "left" => key_code::LEFT,
        "right" => key_code::RIGHT,
        "up" => key_code::UP,
        "down" => key_code::DOWN,
        "home" => key_code::HOME,
        "end" => key_code::END,
        "pageup" | "pgup" => key_code::PAGE_UP,
        "pagedown" | "pgdn" => key_code::PAGE_DOWN,
        "tab" => key_code::TAB,
        "esc" | "escape" => key_code::ESCAPE,
        "insert" | "ins" => key_code::INSERT,
        "f1" => key_code::F1,
        "f2" => key_code::F2,
        "f3" => key_code::F3,
        "f4" => key_code::F4,
        "f5" => key_code::F5,
        "f6" => key_code::F6,
        "f7" => key_code::F7,
        "f8" => key_code::F8,
        "f9" => key_code::F9,
        "f10" => key_code::F10,
        "f11" => key_code::F11,
        "f12" => key_code::F12,
        _ => {
            return Err(format!(
                "bad key: {text} (use one character or a key name like enter, tab, up or ctrl+s)"
            ));
        }
    };
    Ok(key_event(0, code, flags))
}

fn parse_dialog_button(text: &str) -> Result<u32, String> {
    match text.to_ascii_lowercase().as_str() {
        "ok" => Ok(DIALOG_BUTTON_OK),
        "yes" => Ok(DIALOG_BUTTON_YES),
        "no" => Ok(DIALOG_BUTTON_NO),
        "cancel" => Ok(DIALOG_BUTTON_CANCEL),
        _ => match parse_u32(text) {
            Ok(DIALOG_BUTTON_OK) => Ok(DIALOG_BUTTON_OK),
            Ok(DIALOG_BUTTON_YES) => Ok(DIALOG_BUTTON_YES),
            Ok(DIALOG_BUTTON_NO) => Ok(DIALOG_BUTTON_NO),
            Ok(DIALOG_BUTTON_CANCEL) => Ok(DIALOG_BUTTON_CANCEL),
            _ => Err(format!(
                "bad dialog button: {text} (use ok, yes, no or cancel)"
            )),
        },
    }
}

fn quote_text(text: &str) -> String {
    let mut out = String::from("\"");
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

/// Format a UI snapshot as text lines, one line per window, dialog or control.
fn format_snapshot(windows: &[SnapshotWindow]) -> String {
    if windows.is_empty() {
        return "no windows\n".to_string();
    }
    let mut out = String::new();
    for window in windows {
        let _ = writeln!(
            out,
            "window handle={} title={} rect={},{},{},{} focus={}",
            window.handle,
            quote_text(&window.title),
            window.x,
            window.y,
            window.w,
            window.h,
            yes_no(window.focus)
        );
        if let Some(dialog) = &window.dialog {
            let _ = writeln!(
                out,
                "  dialog title={} message={} rect={},{},{},{} focus={} buttons={}",
                quote_text(&dialog.title),
                quote_text(&dialog.message),
                dialog.x,
                dialog.y,
                dialog.w,
                dialog.h,
                dialog.focus,
                dialog.buttons.join(",")
            );
        }
        for control in &window.controls {
            let _ = write!(
                out,
                "  control id={} role={} name={} value={} rect={},{},{},{} focus={} enabled=yes",
                control.id,
                control.role,
                quote_text(&control.name),
                quote_text(&control.value),
                control.x,
                control.y,
                control.w,
                control.h,
                yes_no(control.focus)
            );
            if let Some(list) = &control.list {
                let _ = write!(out, " selected={} items=[", list.selected);
                for (index, item) in list.items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    out.push_str(&quote_text(item));
                }
                out.push(']');
            }
            if let Some((content_h, top)) = control.scroll {
                let _ = write!(out, " content_h={content_h} top={top}");
            }
            if let Some((lines, top)) = control.text_scroll {
                let _ = write!(out, " lines={lines} top={top}");
            }
            out.push('\n');
        }
    }
    out
}

/// Run an interactive debug session for `config`. Returns the process exit code.
pub fn run(config: Config) -> Result<u8, String> {
    if config.clockspeed.is_some() {
        return Err("--clockspeed is for normal runs only".to_string());
    }
    if config.time_limit.is_some() {
        return Err("--time-limit is for normal runs only".to_string());
    }
    if config.warmup != std::time::Duration::ZERO {
        return Err("--warmup is for normal runs only".to_string());
    }
    if config.stats || config.stats_file.is_some() {
        return Err("--stats is for normal runs only".to_string());
    }
    let machine = crate::prepare_machine(&config)?;
    let mut monitor = Monitor::new(machine, &config);
    monitor.print_position();
    println!("type help for commands");
    loop {
        print!("(sver) ");
        io::stdout()
            .flush()
            .map_err(|e| format!("cannot write prompt: {e}"))?;
        let mut line = String::new();
        let read = io::stdin()
            .read_line(&mut line)
            .map_err(|e| format!("cannot read command: {e}"))?;
        if read == 0 {
            println!();
            return Ok(0);
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut words = line.split_whitespace();
        let command = words.next().unwrap_or("");
        let args: Vec<&str> = words.collect();
        match command {
            "help" | "?" => monitor.print_help(),
            "b" => match args.as_slice() {
                [] => monitor.list_breakpoints(),
                [address] => match parse_u32(address) {
                    Ok(address) => monitor.set_breakpoint(address),
                    Err(message) => print_command_error(&message),
                },
                _ => println!("usage: b [addr]"),
            },
            "bd" => match args.as_slice() {
                [address] => match parse_u32(address) {
                    Ok(address) => monitor.delete_breakpoint(address),
                    Err(message) => print_command_error(&message),
                },
                _ => println!("usage: bd addr"),
            },
            "c" | "continue" => {
                if !args.is_empty() {
                    println!("usage: c");
                    continue;
                }
                match monitor.run_chunks()? {
                    Stop::Halted(code) => return Ok(code),
                    Stop::Breakpoint => {
                        println!("breakpoint hit");
                        monitor.print_position();
                    }
                    Stop::WindowClosed => return Ok(0),
                }
            }
            "s" | "step" => {
                if !args.is_empty() {
                    println!("usage: s");
                    continue;
                }
                match monitor.step_once()? {
                    StepOutcome::Paused => {}
                    StepOutcome::Halted(code) => return Ok(code),
                    StepOutcome::WindowClosed => return Ok(0),
                }
            }
            "r" | "regs" => monitor.print_registers(),
            "x" => {
                if args.is_empty() || args.len() > 2 {
                    println!("usage: x addr [words]");
                    continue;
                }
                let address = match parse_u32(args[0]) {
                    Ok(address) => address,
                    Err(message) => {
                        print_command_error(&message);
                        continue;
                    }
                };
                let count = match args.get(1) {
                    Some(text) => match parse_u32(text) {
                        Ok(count) if (1..=MAX_DUMP_WORDS).contains(&count) => count,
                        Ok(_) => {
                            println!("word count must be 1 to {MAX_DUMP_WORDS}");
                            continue;
                        }
                        Err(message) => {
                            print_command_error(&message);
                            continue;
                        }
                    },
                    None => DEFAULT_DUMP_WORDS,
                };
                if let Err(message) = monitor.dump_memory(address, count) {
                    print_command_error(&message);
                }
            }
            "trace" => match args.as_slice() {
                ["syscalls", "on"] => {
                    monitor.trace_syscalls = true;
                    monitor.pending.clear();
                    println!("syscall trace: on");
                }
                ["syscalls", "off"] => {
                    flush_pending(&mut monitor.pending);
                    monitor.trace_syscalls = false;
                    println!("syscall trace: off");
                }
                [] | ["syscalls"] => println!(
                    "syscall trace: {}",
                    if monitor.trace_syscalls { "on" } else { "off" }
                ),
                _ => println!("usage: trace syscalls on|off"),
            },
            "ui" => match monitor.ui_command(line) {
                Ok(true) => {}
                Ok(false) => return Ok(0),
                Err(message) => print_command_error(&message),
            },
            "q" | "quit" => return Ok(0),
            _ => println!("unknown command: {command} (try help)"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_decimal_and_hex_addresses() {
        assert_eq!(parse_u32("0"), Ok(0));
        assert_eq!(parse_u32("4096"), Ok(4096));
        assert_eq!(parse_u32("0x80000000"), Ok(0x8000_0000));
        assert_eq!(parse_u32("0X10"), Ok(16));
        assert!(parse_u32("").is_err());
        assert!(parse_u32("0x").is_err());
        assert!(parse_u32("-1").is_err());
        assert!(parse_u32("xyz").is_err());
    }

    #[test]
    fn formats_syscall_errors_and_values() {
        assert_eq!(format_result(42), "42 (0x0000002a)");
        assert_eq!(format_result(ERR_BAD_BUFFER), "0xffffffff (ERR_BAD_BUFFER)");
        assert_eq!(format_result(ERR_IO), "0xfffffff7 (ERR_IO)");
    }

    #[test]
    fn takes_words_and_keeps_the_text_rest() {
        assert_eq!(take_word("  a b c"), Some(("a", " b c")));
        assert_eq!(take_word("one"), Some(("one", "")));
        assert_eq!(take_word("   "), None);
        let (_, rest) = take_word("ui set 1 3").unwrap();
        let (_, rest) = take_word(rest).unwrap();
        let (_, rest) = take_word(rest).unwrap();
        let (_, rest) = take_word(rest).unwrap();
        assert_eq!(rest, "");
        let (_, rest) = take_word("ui set 1 3 hello  world").unwrap();
        let (_, rest) = take_word(rest).unwrap();
        let (_, rest) = take_word(rest).unwrap();
        let (_, rest) = take_word(rest).unwrap();
        assert_eq!(rest, " hello  world");
        assert_eq!(rest.trim_start(), "hello  world");
    }

    #[test]
    fn parses_dialog_button_names_and_values() {
        assert_eq!(parse_dialog_button("ok"), Ok(DIALOG_BUTTON_OK));
        assert_eq!(parse_dialog_button("YES"), Ok(DIALOG_BUTTON_YES));
        assert_eq!(parse_dialog_button("No"), Ok(DIALOG_BUTTON_NO));
        assert_eq!(parse_dialog_button("cancel"), Ok(DIALOG_BUTTON_CANCEL));
        assert_eq!(parse_dialog_button("4"), Ok(DIALOG_BUTTON_NO));
        assert!(parse_dialog_button("maybe").is_err());
        assert!(parse_dialog_button("3").is_err());
    }

    #[test]
    fn formats_a_ui_snapshot() {
        use crate::ui::{SnapshotControl, SnapshotDialog, SnapshotList};
        assert_eq!(format_snapshot(&[]), "no windows\n");
        let window = SnapshotWindow {
            handle: 1,
            title: "Controls".to_string(),
            x: 40,
            y: 40,
            w: 260,
            h: 220,
            focus: true,
            controls: vec![
                SnapshotControl {
                    id: 3,
                    role: "text_field",
                    name: "Name".to_string(),
                    value: "Bo\"b".to_string(),
                    x: 49,
                    y: 73,
                    w: 120,
                    h: 20,
                    focus: true,
                    list: None,
                    scroll: None,
                    text_scroll: None,
                },
                SnapshotControl {
                    id: 5,
                    role: "list",
                    name: String::new(),
                    value: "Pear".to_string(),
                    x: 49,
                    y: 100,
                    w: 120,
                    h: 80,
                    focus: false,
                    list: Some(SnapshotList {
                        selected: 1,
                        items: vec!["Apple".to_string(), "Pear".to_string()],
                    }),
                    scroll: None,
                    text_scroll: None,
                },
                SnapshotControl {
                    id: 6,
                    role: "scroll_area",
                    name: "Items".to_string(),
                    value: String::new(),
                    x: 49,
                    y: 100,
                    w: 120,
                    h: 80,
                    focus: false,
                    list: None,
                    scroll: Some((200, 16)),
                    text_scroll: None,
                },
                SnapshotControl {
                    id: 8,
                    role: "text_area",
                    name: "Write".to_string(),
                    value: "one\ntwo".to_string(),
                    x: 49,
                    y: 73,
                    w: 200,
                    h: 80,
                    focus: false,
                    list: None,
                    scroll: None,
                    text_scroll: Some((12, 3)),
                },
            ],
            dialog: Some(SnapshotDialog {
                title: "Confirm".to_string(),
                message: "Clear\nall?".to_string(),
                buttons: vec!["Yes".to_string(), "No".to_string()],
                focus: "Yes".to_string(),
                x: 200,
                y: 134,
                w: 240,
                h: 76,
            }),
        };
        let text = format_snapshot(&[window]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            "window handle=1 title=\"Controls\" rect=40,40,260,220 focus=yes"
        );
        assert_eq!(
            lines[1],
            "  dialog title=\"Confirm\" message=\"Clear\\nall?\" rect=200,134,240,76 focus=Yes buttons=Yes,No"
        );
        assert_eq!(
            lines[2],
            "  control id=3 role=text_field name=\"Name\" value=\"Bo\\\"b\" rect=49,73,120,20 focus=yes enabled=yes"
        );
        assert_eq!(
            lines[3],
            "  control id=5 role=list name=\"\" value=\"Pear\" rect=49,100,120,80 focus=no enabled=yes selected=1 items=[\"Apple\",\"Pear\"]"
        );
        assert_eq!(
            lines[4],
            "  control id=6 role=scroll_area name=\"Items\" value=\"\" rect=49,100,120,80 focus=no enabled=yes content_h=200 top=16"
        );
        assert_eq!(
            lines[5],
            "  control id=8 role=text_area name=\"Write\" value=\"one\\ntwo\" rect=49,73,200,80 focus=no enabled=yes lines=12 top=3"
        );
        assert_eq!(lines.len(), 6);
    }

    #[test]
    fn formats_check_box_and_radio_controls() {
        use crate::ui::SnapshotControl;
        let window = SnapshotWindow {
            handle: 2,
            title: "Options".to_string(),
            x: 40,
            y: 40,
            w: 260,
            h: 160,
            focus: true,
            controls: vec![
                SnapshotControl {
                    id: 1,
                    role: "checkbox",
                    name: "Wrap".to_string(),
                    value: "1".to_string(),
                    x: 49,
                    y: 57,
                    w: 80,
                    h: 16,
                    focus: true,
                    list: None,
                    scroll: None,
                    text_scroll: None,
                },
                SnapshotControl {
                    id: 2,
                    role: "radio",
                    name: "Gray".to_string(),
                    value: "0".to_string(),
                    x: 49,
                    y: 73,
                    w: 64,
                    h: 16,
                    focus: false,
                    list: None,
                    scroll: None,
                    text_scroll: None,
                },
            ],
            dialog: None,
        };
        let text = format_snapshot(&[window]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[1],
            "  control id=1 role=checkbox name=\"Wrap\" value=\"1\" rect=49,57,80,16 focus=yes enabled=yes"
        );
        assert_eq!(
            lines[2],
            "  control id=2 role=radio name=\"Gray\" value=\"0\" rect=49,73,64,16 focus=no enabled=yes"
        );
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn parses_text_values_and_escapes() {
        assert_eq!(
            parse_text_value("hello  world"),
            Ok("hello  world".to_string())
        );
        assert_eq!(parse_text_value(""), Ok(String::new()));
        assert_eq!(parse_text_value("\"\""), Ok(String::new()));
        assert_eq!(
            parse_text_value("\"a\\nb\\t\\\"c\\\"\\\\d\\x41\""),
            Ok("a\nb\t\"c\"\\dA".to_string())
        );
        assert_eq!(
            parse_text_value("\"  spaced  \""),
            Ok("  spaced  ".to_string())
        );
        assert_eq!(parse_text_value("\"x\\ry\""), Ok("x\ry".to_string()));
        assert!(parse_text_value("\"abc").is_err());
        assert!(parse_text_value("\"abc\\").is_err());
        assert!(parse_text_value("\"abc\\q\"").is_err());
        assert!(parse_text_value("\"abc\\x4\"").is_err());
        assert!(parse_text_value("\"abc\\xzz\"").is_err());
    }

    #[test]
    fn parses_key_names_and_combos() {
        assert_eq!(parse_key("a"), Ok(key_event('a' as u32, 0, 0)));
        assert_eq!(parse_key("A"), Ok(key_event('A' as u32, 0, 0)));
        assert_eq!(parse_key("+"), Ok(key_event('+' as u32, 0, 0)));
        assert_eq!(parse_key("space"), Ok(key_event(' ' as u32, 0, 0)));
        assert_eq!(
            parse_key("shift+a"),
            Ok(key_event('A' as u32, 0, key_flag::SHIFT))
        );
        assert_eq!(
            parse_key("ctrl+s"),
            Ok(key_event('s' as u32, 0, key_flag::CTRL))
        );
        assert_eq!(
            parse_key("ctrl++"),
            Ok(key_event('+' as u32, 0, key_flag::CTRL))
        );
        assert_eq!(parse_key("enter"), Ok(key_event(0, key_code::ENTER, 0)));
        assert_eq!(parse_key("UP"), Ok(key_event(0, key_code::UP, 0)));
        assert_eq!(
            parse_key("ctrl+shift+tab"),
            Ok(key_event(
                0,
                key_code::TAB,
                key_flag::CTRL | key_flag::SHIFT
            ))
        );
        assert_eq!(parse_key("pageup"), Ok(key_event(0, key_code::PAGE_UP, 0)));
        assert_eq!(parse_key("f12"), Ok(key_event(0, key_code::F12, 0)));
        assert!(parse_key("nope").is_err());
        assert!(parse_key("").is_err());
        assert!(parse_key("ctrl+").is_err());
        assert!(parse_key("meta+a").is_err());
    }
}

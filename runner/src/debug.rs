//! Interactive debug monitor for `sver debug`.
//!
//! The monitor runs on the host and drives the machine directly. The command
//! core is kept separate from the terminal loop so a local socket front end
//! can reuse it later.

use std::collections::HashMap;
use std::io::{self, Write};

use sver_vm::syscall::{
    APP_ARG, APP_LAUNCH, CONSOLE_WRITE, DRAW_SUBMIT, ERR_BAD_BUFFER, ERR_BAD_COMMAND, ERR_BAD_FD,
    ERR_BAD_NUMBER, ERR_BAD_PATH, ERR_BAD_WINDOW, ERR_IO, ERR_NOT_FOUND, ERR_NO_SPACE,
    ERR_TOO_SMALL, EXIT, FILE_CLOSE, FILE_CREATE, FILE_DELETE, FILE_LIST, FILE_OPEN, FILE_READ,
    FILE_STAT, FILE_WRITE, WINDOW_CREATE, WINDOW_GET_EVENT, WINDOW_PRESENT,
    CONTROL_GET_TEXT, CONTROL_LIST_ADD, CONTROL_LIST_CLEAR, CONTROL_REMOVE, CONTROL_SCROLL_GET,
    CONTROL_SCROLL_SET, CONTROL_SET, CONTROL_SET_TEXT, DIALOG_REQUEST, WINDOW_SET_TITLE, YIELD,
    is_error,
};
use sver_vm::{DebugEvent, Machine, Privilege, RAM_BASE, RunResult};

use crate::cli::Config;
use crate::ui::UiService;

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
    pixel_scale: u32,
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
        CONTROL_SET => "control_set",
        CONTROL_REMOVE => "control_remove",
        CONTROL_GET_TEXT => "control_get_text",
        CONTROL_SET_TEXT => "control_set_text",
        CONTROL_LIST_CLEAR => "control_list_clear",
        CONTROL_LIST_ADD => "control_list_add",
        CONTROL_SCROLL_SET => "control_scroll_set",
        CONTROL_SCROLL_GET => "control_scroll_get",
        DIALOG_REQUEST => "dialog_request",
        FILE_OPEN => "file_open",
        FILE_READ => "file_read",
        FILE_WRITE => "file_write",
        FILE_CLOSE => "file_close",
        FILE_STAT => "file_stat",
        FILE_LIST => "file_list",
        FILE_CREATE => "file_create",
        FILE_DELETE => "file_delete",
        APP_LAUNCH => "app_launch",
        APP_ARG => "app_arg",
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
            if let Some(old) = pending.insert(
                satp,
                PendingSyscall { pc, number, args },
            ) {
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
    fn new(machine: Machine, config: &Config) -> Self {
        Self {
            machine,
            breakpoints: Vec::new(),
            trace_syscalls: false,
            pending: HashMap::new(),
            window: None,
            pixels: Vec::new(),
            pixel_scale: config.scale,
            max_steps: config.max_steps,
            total_steps: 0,
            ui: UiService::new(),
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
        println!("  q                     quit");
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
        crate::show_frame(
            &mut self.window,
            &mut self.pixels,
            self.machine.bus.display(),
            self.pixel_scale,
        )?;
        let win = self.window.as_mut().expect("show_frame opens the window");
        win.poll();
        if !win.is_open() {
            return Ok(false);
        }
        win.feed(&mut self.machine);
        Ok(true)
    }

    fn set_wall_time(&mut self) {
        let (seconds, offset_minutes) = crate::clock::now();
        self.machine
            .bus
            .set_wall_time(seconds, offset_minutes);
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
                RunResult::StepLimit { steps } => {
                    self.total_steps += steps;
                    if self.service_ui() && !self.show_frame()? {
                        return Ok(Stop::WindowClosed);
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
        let Monitor { machine, pending, .. } = self;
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
            RunResult::StepLimit { steps } => {
                self.total_steps += steps;
                if self.service_ui() && !self.show_frame()? {
                    Ok(StepOutcome::WindowClosed)
                } else {
                    Ok(StepOutcome::Paused)
                }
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

/// Run an interactive debug session for `config`. Returns the process exit code.
pub fn run(config: Config) -> Result<u8, String> {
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
}

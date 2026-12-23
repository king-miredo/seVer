//! Resource monitor app.
//!
//! Shows a few guest facts as label rows and refreshes them once a second.
//! The values come from the text info API (`info_text`); the millisecond
//! clock sets the refresh time and the uptime row.

#![no_std]
#![no_main]

use sver_sdk::abi::draw::gray;
use sver_sdk::abi::info;
use sver_sdk::abi::syscall;
use sver_sdk::abi::ui::control_kind::LABEL;
use sver_sdk::{DrawList, Event, LIST_WORDS, StaticCell, Window, entry};

entry!();

static LIST_BUF: StaticCell<[u32; LIST_WORDS]> = StaticCell::new([0; LIST_WORDS]);

const WIN_W: u16 = 300;
const WIN_H: u16 = 152;
const NAME_X: u16 = 12;
const NAME_W: u16 = 72;
const VALUE_X: u16 = 92;
const VALUE_W: u16 = 196;
const ROW_H: u16 = 20;
const FIRST_Y: u16 = 12;
const REFRESH_MS: u64 = 1000;

const ID_SCREEN: u32 = 1;
const ID_HOST: u32 = 2;
const ID_RAM: u32 = 3;
const ID_CPU: u32 = 4;
const ID_PROCESSES: u32 = 5;
const ID_UPTIME: u32 = 6;
const NAME_ID_BASE: u32 = 100;

const ROWS: [(&[u8], u32); 6] = [
    (b"Screen", ID_SCREEN),
    (b"Host", ID_HOST),
    (b"RAM", ID_RAM),
    (b"CPU", ID_CPU),
    (b"Processes", ID_PROCESSES),
    (b"Uptime", ID_UPTIME),
];

/// Small text builder for label values.
struct Line {
    buf: [u8; 64],
    len: usize,
}

impl Line {
    fn new() -> Self {
        Self {
            buf: [0; 64],
            len: 0,
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if self.len < self.buf.len() {
                self.buf[self.len] = byte;
                self.len += 1;
            }
        }
    }

    fn push_u64(&mut self, mut value: u64) {
        let mut digits = [0u8; 20];
        let mut count = 0usize;
        loop {
            digits[count] = b'0' + (value % 10) as u8;
            count += 1;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        for index in (0..count).rev() {
            self.push(&digits[index..index + 1]);
        }
    }

    /// Push a byte count in MiB with one decimal (rounded).
    fn push_mib(&mut self, bytes: u64) {
        let tenths = (bytes.saturating_mul(10) + 524_288) / 1_048_576;
        self.push_u64(tenths / 10);
        self.push(b".");
        let digit = b'0' + (tenths % 10) as u8;
        self.push(&[digit]);
    }

    fn bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

fn query(name: &[u8], buf: &mut [u8]) -> Option<usize> {
    let len = syscall::info_text(name, buf);
    if syscall::is_error(len) {
        None
    } else {
        Some(len as usize)
    }
}

fn number(name: &[u8]) -> Option<u64> {
    let mut buf = [0u8; 32];
    let len = query(name, &mut buf)?;
    let bytes = &buf[..len];
    if bytes.is_empty() {
        return None;
    }
    let mut value = 0u64;
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u64::from(byte - b'0'))?;
    }
    Some(value)
}

fn screen_text() -> Line {
    let mut line = Line::new();
    let mut mode_buf = [0u8; 16];
    let mode_len = query(info::name::SCREEN_MODE, &mut mode_buf);
    match (
        number(info::name::SCREEN_WIDTH),
        number(info::name::SCREEN_HEIGHT),
        number(info::name::SCREEN_SCALE),
        mode_len,
    ) {
        (Some(width), Some(height), Some(scale), Some(mode_len)) => {
            line.push_u64(width);
            line.push(b"x");
            line.push_u64(height);
            line.push(b" x");
            line.push_u64(scale);
            line.push(b" ");
            line.push(&mode_buf[..mode_len]);
        }
        _ => line.push(b"?"),
    }
    line
}

fn host_text() -> Line {
    let mut line = Line::new();
    match (
        number(info::name::HOST_WIDTH),
        number(info::name::HOST_HEIGHT),
    ) {
        (Some(width), Some(height)) => {
            line.push_u64(width);
            line.push(b"x");
            line.push_u64(height);
        }
        _ => line.push(b"?"),
    }
    line
}

fn ram_text() -> Line {
    let mut line = Line::new();
    match (
        number(info::name::RAM_FREE),
        number(info::name::RAM_TOTAL),
    ) {
        (Some(free), Some(total)) => {
            line.push_mib(free);
            line.push(b" MB free of ");
            line.push_mib(total);
            line.push(b" MB");
        }
        _ => line.push(b"?"),
    }
    line
}

fn process_text() -> Line {
    let mut line = Line::new();
    match (
        number(info::name::PROCESS_COUNT),
        number(info::name::PROCESS_MAX),
    ) {
        (Some(count), Some(max)) => {
            line.push_u64(count);
            line.push(b" of ");
            line.push_u64(max);
        }
        _ => line.push(b"?"),
    }
    line
}

fn uptime_text(millis: u64) -> Line {
    let secs = millis / 1000;
    let hours = secs / 3600;
    let minutes = (secs / 60) % 60;
    let seconds = secs % 60;
    let mut line = Line::new();
    line.push_u64(hours);
    line.push(b":");
    let mut pair = [
        b'0' + (minutes / 10) as u8,
        b'0' + (minutes % 10) as u8,
    ];
    line.push(&pair);
    line.push(b":");
    pair[0] = b'0' + (seconds / 10) as u8;
    pair[1] = b'0' + (seconds % 10) as u8;
    line.push(&pair);
    line
}

fn set_label(window: &Window, id: u32, line: &Line) {
    let _ = window.control_set_text(id, line.bytes());
}

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let window = match Window::create(WIN_W, WIN_H, b"Resource Monitor") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    for (row, &(name, id)) in ROWS.iter().enumerate() {
        let y = FIRST_Y + row as u16 * ROW_H;
        let _ = window.control_set(LABEL, NAME_ID_BASE + id, NAME_X, y, NAME_W, 16, name);
        let _ = window.control_set(LABEL, id, VALUE_X, y, VALUE_W, 16, b"?");
    }
    // Labels draw dark text, so fill the client background once.
    let mut list = DrawList::new(unsafe { &mut *LIST_BUF.get() });
    list.begin(window.handle());
    list.fill(0, 0, WIN_W as u32, WIN_H as u32, gray(15));
    if list.submit().is_err() {
        syscall::exit(1);
    }

    let start = match syscall::clock_millis() {
        Ok(now) => now,
        Err(_) => syscall::exit(1),
    };
    let mut next_tick = start;
    let mut first = true;
    let mut prev_clock = 0u64;
    let mut prev_busy = 0u64;

    loop {
        loop {
            match window.next_event() {
                Ok(Some(Event::Close)) => syscall::exit(0),
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => syscall::exit(1),
            }
        }
        let now = match syscall::clock_millis() {
            Ok(now) => now,
            Err(_) => syscall::exit(1),
        };
        if now >= next_tick {
            let busy = number(info::name::CPU_BUSY_MS).unwrap_or(0);
            let percent = if first {
                if now > 0 {
                    (busy.saturating_mul(100) + now / 2) / now
                } else {
                    0
                }
            } else {
                let dclock = now.saturating_sub(prev_clock);
                let dbusy = busy.saturating_sub(prev_busy);
                if dclock > 0 {
                    (dbusy.saturating_mul(100) + dclock / 2) / dclock
                } else {
                    0
                }
            };
            let percent = percent.min(100);
            first = false;
            prev_clock = now;
            prev_busy = busy;

            set_label(&window, ID_SCREEN, &screen_text());
            set_label(&window, ID_HOST, &host_text());
            set_label(&window, ID_RAM, &ram_text());
            let mut cpu = Line::new();
            cpu.push_u64(percent);
            cpu.push(b"%");
            set_label(&window, ID_CPU, &cpu);
            set_label(&window, ID_PROCESSES, &process_text());
            set_label(&window, ID_UPTIME, &uptime_text(now));
            if window.present().is_err() {
                syscall::exit(1);
            }
            while next_tick <= now {
                next_tick += REFRESH_MS;
            }
            continue;
        }
        let wait = (next_tick - now) as u32;
        match window.wait_event_timeout(wait) {
            Ok(_) => {}
            Err(_) => syscall::exit(1),
        }
    }
}

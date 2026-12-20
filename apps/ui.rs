//! Shared helpers for seVer user apps.
//!
//! The app links at `0x4000_0000` with `programs/app.ld`. `_start` sets the
//! stack, clears `.bss`, calls `sver_main` and exits with code 0 if it
//! returns. App code uses only `ecall` syscalls for devices and files.

#![allow(dead_code)]

use core::arch::naked_asm;
use core::cell::UnsafeCell;

use sver_abi::draw::{LIST_MAGIC, LIST_VERSION, op};
use sver_abi::syscall;

/// Single-threaded mutable static cell. Apps have one thread, so one cell is
/// safe to mutate from the main loop.
pub struct StaticCell<T>(UnsafeCell<T>);

// SAFETY: each app has one thread and one event loop.
unsafe impl<T> Sync for StaticCell<T> {}

impl<T> StaticCell<T> {
    pub const fn new(value: T) -> Self {
        Self(UnsafeCell::new(value))
    }

    pub fn get(&self) -> *mut T {
        self.0.get()
    }
}

pub const STACK_SIZE: usize = 16 * 1024;

/// Draw list buffer: 8 KiB of words. The first 4 KiB hold the header and ops,
/// the rest holds text data referenced by byte offset.
pub const LIST_WORDS: usize = 2048;
const DATA_BASE: usize = 1024 * 4;

#[unsafe(link_section = ".bss.stack")]
static STACK: [u8; STACK_SIZE] = [0; STACK_SIZE];

#[unsafe(naked)]
#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    naked_asm!(
        "la sp, {stack}",
        "li t0, {stack_size}",
        "add sp, sp, t0",
        "la t0, __bss_start",
        "la t1, __bss_end",
        "2:",
        "bgeu t0, t1, 3f",
        "sw zero, 0(t0)",
        "addi t0, t0, 4",
        "j 2b",
        "3:",
        "call {main}",
        "li a7, 1",
        "li a0, 0",
        "ecall",
        "4:",
        "j 4b",
        stack = sym STACK,
        stack_size = const STACK_SIZE,
        main = sym sver_main,
    );
}

unsafe extern "C" {
    fn sver_main() -> !;
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    let _ = syscall::console_write(b"app panic\n");
    syscall::exit(1)
}

/// A draw list buffer for one window surface.
pub struct List {
    base: *mut u8,
    words: usize,
    data: usize,
}

impl List {
    pub fn new(buffer: &'static mut [u32; LIST_WORDS]) -> Self {
        Self {
            base: buffer.as_mut_ptr().cast::<u8>(),
            words: 0,
            data: 0,
        }
    }

    fn push_word(&mut self, word: u32) {
        unsafe {
            core::ptr::write_volatile((self.base as *mut u32).add(self.words), word);
        }
        self.words += 1;
    }

    fn push_op(&mut self, opcode: u32, fields: &[u32]) {
        self.push_word(opcode);
        self.push_word(fields.len() as u32 + 2);
        for &field in fields {
            self.push_word(field);
        }
    }

    pub fn begin(&mut self, target: u32) {
        self.words = 0;
        self.data = 0;
        self.push_word(LIST_MAGIC);
        self.push_word(LIST_VERSION);
        self.push_word(target);
        self.push_word(0);
    }

    pub fn fill(&mut self, x: i32, y: i32, w: u32, h: u32, color: u32) {
        self.push_op(op::FILL, &[x as u32, y as u32, w, h, color]);
    }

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

    pub fn text(&mut self, x: i32, y: i32, color: u32, bytes: &[u8], scale: u32) {
        if bytes.is_empty() {
            return;
        }
        let offset = self.push_data(bytes);
        self.push_op(
            op::TEXT,
            &[x as u32, y as u32, color, offset, bytes.len() as u32, scale],
        );
    }

    /// Finish the list and submit it to the kernel. Returns 0 on success.
    pub fn submit(&mut self) -> u32 {
        self.push_op(op::END, &[]);
        let length = DATA_BASE + ((self.data + 3) & !3);
        let list = unsafe {
            core::slice::from_raw_parts(self.base as *const u32, length / 4)
        };
        syscall::draw_submit(list)
    }
}

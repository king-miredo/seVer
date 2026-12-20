//! First seVer kernel skeleton.
//!
//! The VM loads this flat binary at `0x8000_0000` and starts in supervisor
//! mode. The kernel sets up a stack, clears `.bss`, installs a trap handler,
//! arms the timer, enables interrupts, and idles on `wfi`. It prints each
//! timer tick and halts after a few ticks to show that the trap path works.

#![no_std]
#![no_main]

use core::arch::{asm, naked_asm};
use sver_abi::console;
use sver_abi::{
    TIMER_MTIMECMP_HI, TIMER_MTIMECMP_LO, TIMER_MTIME_HI, TIMER_MTIME_LO, halt,
};

/// Kernel stack size in bytes.
const STACK_SIZE: usize = 16 * 1024;

/// Instructions between timer interrupts for the skeleton check.
const TIMER_INTERVAL: u32 = 50_000;

/// Number of timer ticks to show before the skeleton halts.
const TIMER_TICKS: u32 = 3;

/// Interrupt cause for a supervisor timer interrupt (`scause` code 5).
const TIMER_INTERRUPT: u32 = (1 << 31) | 5;

/// Number of timer ticks handled so far. Interrupts are disabled in the trap
/// handler, so volatile access is enough for the single core.
static mut TICKS: u32 = 0;

/// Kernel stack. The attribute keeps the top 16-byte aligned for calls.
#[repr(align(16))]
struct Stack(#[allow(dead_code)] [u8; STACK_SIZE]);

#[unsafe(link_section = ".bss.stack")]
static STACK: Stack = Stack([0; STACK_SIZE]);

/// Set the stack, clear `.bss`, then enter the Rust kernel entry.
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
        "sb zero, 0(t0)",
        "addi t0, t0, 1",
        "j 2b",
        "3:",
        "call {main}",
        stack = sym STACK,
        stack_size = const STACK_SIZE,
        main = sym kernel_main,
    );
}

/// Save all general-purpose registers, call the Rust trap handler, restore,
/// and return with `sret`. The 128-byte frame keeps the stack 16-byte aligned.
#[unsafe(naked)]
#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.trap")]
extern "C" fn trap_entry() {
    naked_asm!(
        "addi sp, sp, -128",
        "sw x1, 0(sp)",
        "sw x3, 12(sp)",
        "sw x4, 16(sp)",
        "sw x5, 20(sp)",
        "sw x6, 24(sp)",
        "sw x7, 28(sp)",
        "sw x8, 32(sp)",
        "sw x9, 36(sp)",
        "sw x10, 40(sp)",
        "sw x11, 44(sp)",
        "sw x12, 48(sp)",
        "sw x13, 52(sp)",
        "sw x14, 56(sp)",
        "sw x15, 60(sp)",
        "sw x16, 64(sp)",
        "sw x17, 68(sp)",
        "sw x18, 72(sp)",
        "sw x19, 76(sp)",
        "sw x20, 80(sp)",
        "sw x21, 84(sp)",
        "sw x22, 88(sp)",
        "sw x23, 92(sp)",
        "sw x24, 96(sp)",
        "sw x25, 100(sp)",
        "sw x26, 104(sp)",
        "sw x27, 108(sp)",
        "sw x28, 112(sp)",
        "sw x29, 116(sp)",
        "sw x30, 120(sp)",
        "sw x31, 124(sp)",
        "call {handler}",
        "lw x1, 0(sp)",
        "lw x3, 12(sp)",
        "lw x4, 16(sp)",
        "lw x5, 20(sp)",
        "lw x6, 24(sp)",
        "lw x7, 28(sp)",
        "lw x8, 32(sp)",
        "lw x9, 36(sp)",
        "lw x10, 40(sp)",
        "lw x11, 44(sp)",
        "lw x12, 48(sp)",
        "lw x13, 52(sp)",
        "lw x14, 56(sp)",
        "lw x15, 60(sp)",
        "lw x16, 64(sp)",
        "lw x17, 68(sp)",
        "lw x18, 72(sp)",
        "lw x19, 76(sp)",
        "lw x20, 80(sp)",
        "lw x21, 84(sp)",
        "lw x22, 88(sp)",
        "lw x23, 92(sp)",
        "lw x24, 96(sp)",
        "lw x25, 100(sp)",
        "lw x26, 104(sp)",
        "lw x27, 108(sp)",
        "lw x28, 112(sp)",
        "lw x29, 116(sp)",
        "lw x30, 120(sp)",
        "lw x31, 124(sp)",
        "addi sp, sp, 128",
        "sret",
        handler = sym trap_handler,
    );
}

#[unsafe(no_mangle)]
extern "C" fn kernel_main() -> ! {
    console::write_str("kernel: boot\n");

    let handler = trap_entry as *const () as u32;
    unsafe {
        asm!("csrw stvec, {handler}", handler = in(reg) handler, options(nomem, nostack));
    }

    arm_timer();
    // Enable supervisor timer interrupts, then global supervisor interrupts.
    let sie = read_csr_sie() | (1 << 5);
    write_csr_sie(sie);
    let sstatus = read_csr_sstatus() | (1 << 1);
    write_csr_sstatus(sstatus);

    loop {
        // The VM treats WFI as a no-op, so mtime advances and the timer fires.
        unsafe {
            asm!("wfi", options(nomem, nostack));
        }
    }
}

/// Set `mtimecmp` to the current `mtime` plus `TIMER_INTERVAL`.
fn arm_timer() {
    let lo = read32(TIMER_MTIME_LO);
    let hi = read32(TIMER_MTIME_HI);
    let (new_lo, carry) = lo.overflowing_add(TIMER_INTERVAL);
    let new_hi = hi.wrapping_add(u32::from(carry));
    write32(TIMER_MTIMECMP_HI, new_hi);
    write32(TIMER_MTIMECMP_LO, new_lo);
}

#[unsafe(no_mangle)]
extern "C" fn trap_handler() {
    let scause = read_scause();
    if scause == TIMER_INTERRUPT {
        let ticks = unsafe { core::ptr::addr_of!(TICKS).read() } + 1;
        // SAFETY: the trap handler runs with interrupts disabled on one core.
        unsafe {
            core::ptr::addr_of_mut!(TICKS).write(ticks);
        }
        arm_timer();
        console::write_str("kernel: timer tick\n");
        if ticks >= TIMER_TICKS {
            console::write_str("kernel: timer ok\n");
            halt(0);
        }
        return;
    }

    console::write_str("kernel: trap scause=0x");
    write_hex(scause);
    console::write_str(" sepc=0x");
    write_hex(read_sepc());
    console::write_str(" stval=0x");
    write_hex(read_stval());
    console::write_str("\n");
    halt(1);
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    console::write_str("kernel: panic\n");
    halt(1)
}

fn read32(addr: u32) -> u32 {
    unsafe { core::ptr::read_volatile(addr as *const u32) }
}

fn write32(addr: u32, value: u32) {
    unsafe {
        core::ptr::write_volatile(addr as *mut u32, value);
    }
}

fn write_hex(value: u32) {
    for shift in (0..32).step_by(4).rev() {
        let digit = ((value >> shift) & 0xf) as u8;
        let byte = if digit < 10 {
            b'0' + digit
        } else {
            b'a' + (digit - 10)
        };
        console::put_byte(byte);
    }
}

fn read_scause() -> u32 {
    let value;
    unsafe {
        asm!("csrr {value}, scause", value = out(reg) value, options(nomem, nostack));
    }
    value
}

fn read_sepc() -> u32 {
    let value;
    unsafe {
        asm!("csrr {value}, sepc", value = out(reg) value, options(nomem, nostack));
    }
    value
}

fn read_stval() -> u32 {
    let value;
    unsafe {
        asm!("csrr {value}, stval", value = out(reg) value, options(nomem, nostack));
    }
    value
}

fn read_csr_sie() -> u32 {
    let value;
    unsafe {
        asm!("csrr {value}, sie", value = out(reg) value, options(nomem, nostack));
    }
    value
}

fn write_csr_sie(value: u32) {
    unsafe {
        asm!("csrw sie, {value}", value = in(reg) value, options(nomem, nostack));
    }
}

fn read_csr_sstatus() -> u32 {
    let value;
    unsafe {
        asm!("csrr {value}, sstatus", value = out(reg) value, options(nomem, nostack));
    }
    value
}

fn write_csr_sstatus(value: u32) {
    unsafe {
        asm!("csrw sstatus, {value}", value = in(reg) value, options(nomem, nostack));
    }
}

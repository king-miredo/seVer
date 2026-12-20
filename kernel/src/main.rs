//! seVer kernel skeleton with two user-mode processes.
//!
//! The VM loads this flat binary at `0x8000_0000` and starts in supervisor
//! mode. The kernel builds one Sv32 page table per process, maps each process
//! to private code and data pages at `0x4000_0000`, and enters user mode. On
//! each timer interrupt the kernel saves the current process frame, switches
//! `satp` to the next process in round-robin order, restores that frame, and
//! returns with `sret`. After four ticks it prints the per-process counters
//! and halts.

#![no_std]
#![no_main]

use core::arch::{asm, naked_asm};
use core::cell::UnsafeCell;
use sver_abi::console;
use sver_abi::{
    DEFAULT_RAM_SIZE, DEVICE_ROOT_ENTRIES, KERNEL_BASE, KERNEL_ROOT_ENTRIES, SUPERPAGE_SIZE,
    TIMER_MTIMECMP_HI, TIMER_MTIMECMP_LO, TIMER_MTIME_HI, TIMER_MTIME_LO, USER_ROOT_ENTRIES,
    USER_SPACE_BASE, halt,
};

/// Size of the boot stack in bytes.
const BOOT_STACK_SIZE: usize = 16 * 1024;

/// Size of the kernel trap stack in bytes.
const TRAP_STACK_SIZE: usize = 16 * 1024;

/// Bytes reserved on the trap stack for one saved trap frame.
const TRAP_FRAME_SIZE: usize = 144;

/// Number of fixed demo processes.
const MAX_PROCS: usize = 2;

/// Instructions between timer interrupts.
const TIMER_INTERVAL: u32 = 50_000;

/// Number of timer ticks before the demo checks the processes and halts.
const TIMER_TICKS: u32 = 4;

/// Interrupt cause for a supervisor timer interrupt (`scause` code 5).
const TIMER_INTERRUPT: u32 = (1 << 31) | 5;

/// User virtual addresses for the demo processes.
const USER_CODE_VA: u32 = USER_SPACE_BASE;
const USER_STACK_TOP: u32 = USER_SPACE_BASE + 0x2000;

/// Page table flags.
const PTE_V: u32 = 1 << 0;
const PTE_R: u32 = 1 << 1;
const PTE_W: u32 = 1 << 2;
const PTE_X: u32 = 1 << 3;
const PTE_U: u32 = 1 << 4;
const PTE_A: u32 = 1 << 6;
const PTE_D: u32 = 1 << 7;

/// Five-instruction user loop: increment a counter at `0x4000_1000` forever.
/// ```
/// lui  x5, 0x40001     // x5 = 0x4000_1000
/// loop:
/// lw   x6, 0(x5)
/// addi x6, x6, 1
/// sw   x6, 0(x5)
/// jal  x0, loop
/// ```
const USER_PROGRAM: [u32; 5] = [
    0x4000_12b7, // lui x5, 0x40001
    0x0002_a303, // lw x6, 0(x5)
    0x0013_0313, // addi x6, x6, 1
    0x0062_a023, // sw x6, 0(x5)
    0xff5f_f06f, // jal x0, -12
];

/// Saved registers and return PC for one process.
///
/// The assembly trap frame puts `x0` at offset 0, `x1` at 4, `x2` at 8, ...
/// and `sepc` at offset 128. The total frame area is 144 bytes.
#[repr(C)]
#[derive(Clone, Copy)]
struct TrapFrame {
    regs: [u32; 32],
    sepc: u32,
}

impl TrapFrame {
    const fn new() -> Self {
        Self {
            regs: [0; 32],
            sepc: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct Process {
    satp: u32,
    data_addr: u32,
    frame: TrapFrame,
}

impl Process {
    const fn new() -> Self {
        Self {
            satp: 0,
            data_addr: 0,
            frame: TrapFrame::new(),
        }
    }
}

struct State {
    processes: [Process; MAX_PROCS],
    current: usize,
    ticks: u32,
}

impl State {
    const fn new() -> Self {
        Self {
            processes: [Process::new(), Process::new()],
            current: 0,
            ticks: 0,
        }
    }
}

/// Single-core mutable kernel state. Interrupts are disabled whenever it is
/// accessed after boot.
struct StateCell(UnsafeCell<State>);

// SAFETY: the kernel has one core. Setup runs before interrupts are enabled,
// and the trap handler runs with supervisor interrupts disabled.
unsafe impl Sync for StateCell {}

static STATE: StateCell = StateCell(UnsafeCell::new(State::new()));

/// Aligned kernel stack. The alignment keeps the top 16-byte aligned for calls.
#[repr(align(16))]
struct Stack<const N: usize>(#[allow(dead_code)] [u8; N]);

#[unsafe(link_section = ".bss.stack")]
static BOOT_STACK: Stack<BOOT_STACK_SIZE> = Stack([0; BOOT_STACK_SIZE]);

/// Kernel trap stack. Traps from user mode swap to this stack.
#[unsafe(link_section = ".bss.stack")]
static TRAP_STACK: Stack<TRAP_STACK_SIZE> = Stack([0; TRAP_STACK_SIZE]);

/// A 4 KiB Sv32 page table.
#[repr(C, align(4096))]
struct PageTable(UnsafeCell<[u32; 1024]>);

// SAFETY: page tables are set up before interrupts are enabled and then only
// read by the guest MMU.
unsafe impl Sync for PageTable {}

impl PageTable {
    const fn new() -> Self {
        Self(UnsafeCell::new([0; 1024]))
    }

    fn addr(&self) -> u32 {
        self as *const _ as u32
    }

    /// Write one PTE. The caller must ensure no other core reads the table.
    unsafe fn write(&self, index: usize, value: u32) {
        // SAFETY: index is in 0..1024 and setup runs with interrupts disabled.
        unsafe {
            core::ptr::write((*self.0.get()).as_mut_ptr().add(index), value);
        }
    }
}

/// A 4 KiB physical page for user code or data.
#[repr(C, align(4096))]
struct UserPage(UnsafeCell<[u8; 4096]>);

// SAFETY: user pages are set up before interrupts are enabled and then only
// accessed by their process or read by the kernel trap handler.
unsafe impl Sync for UserPage {}

impl UserPage {
    const fn new() -> Self {
        Self(UnsafeCell::new([0; 4096]))
    }

    fn addr(&self) -> u32 {
        self.0.get() as *const _ as u32
    }
}

static ROOT_TABLES: [PageTable; MAX_PROCS] = [PageTable::new(), PageTable::new()];
static L0_TABLES: [PageTable; MAX_PROCS] = [PageTable::new(), PageTable::new()];
static CODE_PAGES: [UserPage; MAX_PROCS] = [UserPage::new(), UserPage::new()];
static DATA_PAGES: [UserPage; MAX_PROCS] = [UserPage::new(), UserPage::new()];

/// Set the boot stack, clear `.bss`, then enter the Rust kernel entry.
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
        stack = sym BOOT_STACK,
        stack_size = const BOOT_STACK_SIZE,
        main = sym kernel_main,
    );
}

/// Save all general-purpose registers on the trap stack, call the Rust trap
/// handler, then restore the (possibly switched) frame in `trap_exit`.
///
/// `sscratch` holds the trap stack top while in user mode and 0 while in
/// supervisor mode.
#[unsafe(naked)]
#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.trap")]
extern "C" fn trap_entry() {
    naked_asm!(
        "csrrw sp, sscratch, sp",
        "bnez sp, 1f",
        "csrrw sp, sscratch, sp",
        "1:",
        "addi sp, sp, -144",
        "sw zero, 0(sp)",
        "sw x1, 4(sp)",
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
        "csrr x5, sscratch",
        "sw x5, 8(sp)",
        "csrw sscratch, zero",
        "csrr x5, sepc",
        "sw x5, 128(sp)",
        "mv a0, sp",
        "call {handler}",
        "j {exit}",
        handler = sym trap_handler,
        exit = sym trap_exit,
    );
}

/// Restore a frame at `sp` and return to user mode with `sret`.
#[unsafe(naked)]
#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.trap")]
extern "C" fn trap_exit() -> ! {
    naked_asm!(
        "addi t0, sp, 144",
        "csrw sscratch, t0",
        "lw t0, 128(sp)",
        "csrw sepc, t0",
        "lw x1, 4(sp)",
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
        "lw sp, 8(sp)",
        "sret",
    );
}

/// Switch to the trap stack at the initial frame, clear `sstatus`, and enter
/// user mode through `trap_exit`.
#[unsafe(naked)]
#[unsafe(link_section = ".text.trap")]
extern "C" fn enter_user() -> ! {
    naked_asm!(
        "la sp, {stack}",
        "li t0, {stack_size}",
        "add sp, sp, t0",
        "addi sp, sp, -144",
        "csrw sstatus, zero",
        "j {exit}",
        stack = sym TRAP_STACK,
        stack_size = const TRAP_STACK_SIZE,
        exit = sym trap_exit,
    );
}

#[unsafe(no_mangle)]
extern "C" fn kernel_main() -> ! {
    console::write_str("kernel: boot\n");

    let handler = trap_entry as *const () as u32;
    unsafe {
        asm!("csrw stvec, {handler}", handler = in(reg) handler, options(nomem, nostack));
    }

    setup_processes();
    arm_timer();
    // Enable supervisor timer interrupts. Supervisor mode stays non-interruptible
    // until `enter_user` clears sstatus and returns to user mode.
    write_csr_sie(read_csr_sie() | (1 << 5));

    start_first_process();
}

/// Build the page tables, copy the user loop, and create two processes.
fn setup_processes() {
    for index in 0..MAX_PROCS {
        setup_process(index);
    }
    let state = unsafe { &mut *STATE.0.get() };
    state.current = 0;
    state.ticks = 0;
}

fn setup_process(index: usize) {
    let root = &ROOT_TABLES[index];
    let l0 = &L0_TABLES[index];
    let code_addr = CODE_PAGES[index].addr();
    let data_addr = DATA_PAGES[index].addr();

    // Device window: identity superpages, supervisor-only read/write.
    for entry in DEVICE_ROOT_ENTRIES {
        let pa = (entry as u32) * SUPERPAGE_SIZE;
        unsafe {
            root.write(
                entry,
                pte(pa, PTE_V | PTE_R | PTE_W | PTE_A | PTE_D),
            );
        }
    }

    // Kernel area: identity superpages for the default RAM size, supervisor
    // read/write/execute.
    let kernel_pages = DEFAULT_RAM_SIZE / SUPERPAGE_SIZE as usize;
    for page in 0..kernel_pages {
        let entry = KERNEL_ROOT_ENTRIES.start + page;
        let pa = KERNEL_BASE + (page as u32) * SUPERPAGE_SIZE;
        unsafe {
            root.write(
                entry,
                pte(pa, PTE_V | PTE_R | PTE_W | PTE_X | PTE_A | PTE_D),
            );
        }
    }

    // User root entry 256 points to this process's level-0 table.
    unsafe {
        root.write(USER_ROOT_ENTRIES.start, pte(l0.addr(), PTE_V));
    }

    // User code at 0x4000_0000, read/execute; user data and stack at
    // 0x4000_1000, read/write.
    unsafe {
        l0.write(
            0,
            pte(code_addr, PTE_V | PTE_R | PTE_X | PTE_U | PTE_A | PTE_D),
        );
        l0.write(
            1,
            pte(data_addr, PTE_V | PTE_R | PTE_W | PTE_U | PTE_A | PTE_D),
        );
    }

    for (i, word) in USER_PROGRAM.iter().enumerate() {
        write32(code_addr + (i as u32) * 4, *word);
    }

    let mut frame = TrapFrame::new();
    frame.regs[2] = USER_STACK_TOP;
    frame.sepc = USER_CODE_VA;

    let satp = (1 << 31) | (root.addr() >> 12);
    let state = unsafe { &mut *STATE.0.get() };
    state.processes[index] = Process {
        satp,
        data_addr,
        frame,
    };
}

/// Copy process 0's frame to the top of the trap stack and enter user mode.
fn start_first_process() -> ! {
    let state = unsafe { &mut *STATE.0.get() };
    let frame_ptr = trap_frame_ptr();
    copy_frame(frame_ptr, core::ptr::addr_of!(state.processes[0].frame));
    write_csr_satp(state.processes[0].satp);
    unsafe {
        asm!("sfence.vma", options(nomem, nostack));
    }
    enter_user()
}

/// The frame sits at `TRAP_STACK_TOP - TRAP_FRAME_SIZE`.
fn trap_frame_ptr() -> *mut TrapFrame {
    unsafe {
        (core::ptr::addr_of!(TRAP_STACK) as *mut u8)
            .add(TRAP_STACK_SIZE - TRAP_FRAME_SIZE) as *mut TrapFrame
    }
}

/// Copy one trap frame word by word. Volatile access keeps the optimizer from
/// removing frame copies that only assembly reads or writes.
fn copy_frame(dst: *mut TrapFrame, src: *const TrapFrame) {
    let words = core::mem::size_of::<TrapFrame>() / core::mem::size_of::<u32>();
    let dst = dst as *mut u32;
    let src = src as *const u32;
    for i in 0..words {
        unsafe {
            let value = core::ptr::read_volatile(src.add(i));
            core::ptr::write_volatile(dst.add(i), value);
        }
    }
}

/// Build a Sv32 leaf or pointer PTE from a physical address and flags.
fn pte(pa: u32, flags: u32) -> u32 {
    ((pa >> 12) << 10) | flags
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
extern "C" fn trap_handler(frame: *mut TrapFrame) {
    let scause = read_scause();
    if scause == TIMER_INTERRUPT {
        let state = unsafe { &mut *STATE.0.get() };
        let current = state.current;

        // Save the interrupted process's registers and PC.
        copy_frame(core::ptr::addr_of_mut!(state.processes[current].frame), frame);
        state.ticks += 1;
        arm_timer();

        let p0 = read32(state.processes[0].data_addr);
        let p1 = read32(state.processes[1].data_addr);
        console::write_str("kernel: tick 0x");
        write_hex(state.ticks);
        console::write_str(" p0=0x");
        write_hex(p0);
        console::write_str(" p1=0x");
        write_hex(p1);
        console::write_str("\n");

        if state.ticks >= TIMER_TICKS {
            if p0 != 0 && p1 != 0 {
                console::write_str("kernel: processes ok\n");
                halt(0);
            } else {
                console::write_str("kernel: process check failed\n");
                halt(1);
            }
        }

        // Round-robin to the next process and switch its page table.
        let next = if current + 1 == MAX_PROCS { 0 } else { current + 1 };
        state.current = next;
        copy_frame(frame, core::ptr::addr_of!(state.processes[next].frame));
        write_csr_satp(state.processes[next].satp);
        unsafe {
            asm!("sfence.vma", options(nomem, nostack));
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

fn write_csr_satp(value: u32) {
    unsafe {
        asm!("csrw satp, {value}", value = in(reg) value, options(nomem, nostack));
    }
}

//! seVer kernel skeleton with user-mode processes and a small syscall ABI.
//!
//! The VM loads this flat binary at `0x8000_0000` and starts in supervisor
//! mode. The kernel builds one Sv32 page table per process, maps each process
//! to private code and data pages at `0x4000_0000`, and enters user mode. On
//! each timer interrupt the kernel saves the current process frame, switches
//! `satp` to the next process in round-robin order, restores that frame, and
//! returns with `sret`.
//!
//! User processes use `ecall` for `console_write`, `yield` and `exit`. Each
//! demo process prints its own message, increments a private counter in a
//! loop with yields, and exits. The kernel halts after every process exits.

#![no_std]
#![no_main]

use core::arch::{asm, naked_asm};
use core::cell::UnsafeCell;
use sver_abi::console;
use sver_abi::syscall::{
    CONSOLE_WRITE, ERR_BAD_BUFFER, ERR_BAD_NUMBER, EXIT, YIELD,
};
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

/// Interrupt cause for a supervisor timer interrupt (`scause` code 5).
const TIMER_INTERRUPT: u32 = (1 << 31) | 5;

/// Exception cause for `ecall` from user mode (`scause` code 8).
const ECALL_FROM_U: u32 = 8;

/// User virtual addresses for the demo processes.
const USER_CODE_VA: u32 = USER_SPACE_BASE;
const USER_STACK_TOP: u32 = USER_SPACE_BASE + 0x2000;

/// Offsets inside each process's data page.
const USER_MESSAGE_OFFSET: u32 = 0;
const USER_COUNTER_OFFSET: u32 = 0x100;

/// Page table flags.
const PTE_V: u32 = 1 << 0;
const PTE_R: u32 = 1 << 1;
const PTE_W: u32 = 1 << 2;
const PTE_X: u32 = 1 << 3;
const PTE_U: u32 = 1 << 4;
const PTE_A: u32 = 1 << 6;
const PTE_D: u32 = 1 << 7;

/// User demo program. Each process has the same code and its own data page.
///
/// ```text
/// lui  a0, 0x40001        # message at 0x4000_1000
/// addi a1, zero, 3        # 3 bytes
/// addi a7, zero, 2        # SYS_CONSOLE_WRITE
/// ecall
/// lui  t0, 0x40001
/// addi t0, t0, 0x100      # counter at 0x4000_1100
/// addi t2, zero, 500      # loop count
/// loop:
/// lw   t1, 0(t0)
/// addi t1, t1, 1
/// sw   t1, 0(t0)
/// addi a7, zero, 0        # SYS_YIELD
/// ecall
/// addi t2, t2, -1
/// bne  t2, zero, loop
/// lui  a0, 0x40002        # unmapped user address
/// addi a1, zero, 1
/// addi a7, zero, 2        # SYS_CONSOLE_WRITE
/// ecall
/// addi t0, zero, -1       # ERR_BAD_BUFFER
/// bne  a0, t0, fail
/// addi a7, zero, 99       # unknown syscall
/// ecall
/// addi t0, zero, -2       # ERR_BAD_NUMBER
/// bne  a0, t0, fail
/// addi a0, zero, 0        # exit code 0
/// addi a7, zero, 1        # SYS_EXIT
/// ecall
/// jal  zero, 0            # never reached
/// fail:
/// addi a0, zero, 1        # exit code 1
/// addi a7, zero, 1        # SYS_EXIT
/// ecall
/// jal  zero, 0            # never reached
/// ```
const USER_PROGRAM: [u32; 32] = [
    0x4000_1537, // 0:  lui a0, 0x40001
    0x0030_0593, // 1:  addi a1, zero, 3
    0x0020_0893, // 2:  addi a7, zero, 2
    0x0000_0073, // 3:  ecall
    0x4000_12b7, // 4:  lui t0, 0x40001
    0x1002_8293, // 5:  addi t0, t0, 0x100
    0x1f40_0393, // 6:  addi t2, zero, 500
    0x0002_a303, // 7:  lw t1, 0(t0)
    0x0013_0313, // 8:  addi t1, t1, 1
    0x0062_a023, // 9:  sw t1, 0(t0)
    0x0000_0893, // 10: addi a7, zero, 0
    0x0000_0073, // 11: ecall
    0xfff3_8393, // 12: addi t2, t2, -1
    0xfe03_94e3, // 13: bne t2, zero, loop
    0x4000_2537, // 14: lui a0, 0x40002
    0x0010_0593, // 15: addi a1, zero, 1
    0x0020_0893, // 16: addi a7, zero, 2
    0x0000_0073, // 17: ecall
    0xfff0_0293, // 18: addi t0, zero, -1
    0x0255_1263, // 19: bne a0, t0, fail
    0x0630_0893, // 20: addi a7, zero, 99
    0x0000_0073, // 21: ecall
    0xffe0_0293, // 22: addi t0, zero, -2
    0x0055_1a63, // 23: bne a0, t0, fail
    0x0000_0513, // 24: addi a0, zero, 0
    0x0010_0893, // 25: addi a7, zero, 1
    0x0000_0073, // 26: ecall
    0x0000_006f, // 27: jal zero, 0
    0x0010_0513, // 28: fail: addi a0, zero, 1
    0x0010_0893, // 29: addi a7, zero, 1
    0x0000_0073, // 30: ecall
    0x0000_006f, // 31: jal zero, 0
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
    exited: bool,
    exit_code: u32,
}

impl Process {
    const fn new() -> Self {
        Self {
            satp: 0,
            data_addr: 0,
            frame: TrapFrame::new(),
            exited: false,
            exit_code: 0,
        }
    }
}

struct State {
    processes: [Process; MAX_PROCS],
    current: usize,
    ticks: u32,
    writes: u32,
    yields: u32,
    exits: u32,
}

impl State {
    const fn new() -> Self {
        Self {
            processes: [Process::new(), Process::new()],
            current: 0,
            ticks: 0,
            writes: 0,
            yields: 0,
            exits: 0,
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

/// Build the page tables, copy the user loop and data, and create two processes.
fn setup_processes() {
    for index in 0..MAX_PROCS {
        setup_process(index);
    }
    let state = unsafe { &mut *STATE.0.get() };
    state.current = 0;
    state.ticks = 0;
    state.writes = 0;
    state.yields = 0;
    state.exits = 0;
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
            root.write(entry, pte(pa, PTE_V | PTE_R | PTE_W | PTE_A | PTE_D));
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

    let message: &[u8] = if index == 0 { b"p0\n" } else { b"p1\n" };
    for (i, byte) in message.iter().enumerate() {
        write8(data_addr + USER_MESSAGE_OFFSET + i as u32, *byte);
    }
    write32(data_addr + USER_COUNTER_OFFSET, 0);

    let mut frame = TrapFrame::new();
    frame.regs[2] = USER_STACK_TOP;
    frame.sepc = USER_CODE_VA;

    let satp = (1 << 31) | (root.addr() >> 12);
    let state = unsafe { &mut *STATE.0.get() };
    state.processes[index] = Process {
        satp,
        data_addr,
        frame,
        exited: false,
        exit_code: 0,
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

/// Index of the next runnable process after `current`, or `None` if all have
/// exited.
fn next_runnable(state: &State, current: usize) -> Option<usize> {
    let mut index = current;
    for _ in 0..MAX_PROCS {
        index += 1;
        if index == MAX_PROCS {
            index = 0;
        }
        if !state.processes[index].exited {
            return Some(index);
        }
    }
    None
}

/// Switch to process `next`: install its frame and page table.
fn switch_to(state: &mut State, frame: *mut TrapFrame, next: usize) {
    state.current = next;
    copy_frame(frame, core::ptr::addr_of!(state.processes[next].frame));
    write_csr_satp(state.processes[next].satp);
    unsafe {
        asm!("sfence.vma", options(nomem, nostack));
    }
}

#[unsafe(no_mangle)]
extern "C" fn trap_handler(frame: *mut TrapFrame) {
    let scause = read_scause();
    if scause == TIMER_INTERRUPT {
        handle_timer(frame);
        return;
    }
    if scause == ECALL_FROM_U {
        handle_syscall(frame);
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

fn handle_timer(frame: *mut TrapFrame) {
    let state = unsafe { &mut *STATE.0.get() };
    let current = state.current;
    copy_frame(core::ptr::addr_of_mut!(state.processes[current].frame), frame);
    state.ticks = state.ticks.wrapping_add(1);
    arm_timer();

    let p0 = read32(state.processes[0].data_addr + USER_COUNTER_OFFSET);
    let p1 = read32(state.processes[1].data_addr + USER_COUNTER_OFFSET);
    console::write_str("kernel: tick 0x");
    write_hex(state.ticks);
    console::write_str(" p0=0x");
    write_hex(p0);
    console::write_str(" p1=0x");
    write_hex(p1);
    console::write_str("\n");

    match next_runnable(state, current) {
        Some(next) => switch_to(state, frame, next),
        None => finish_processes(state),
    }
}

fn handle_syscall(frame: *mut TrapFrame) {
    let state = unsafe { &mut *STATE.0.get() };
    let current = state.current;

    let number = unsafe { (*frame).regs[17] };
    let arg0 = unsafe { (*frame).regs[10] };
    let arg1 = unsafe { (*frame).regs[11] };

    // Return to the instruction after the `ecall`.
    unsafe {
        (*frame).sepc = (*frame).sepc.wrapping_add(4);
    }

    match number {
        YIELD => {
            unsafe {
                (*frame).regs[10] = 0;
            }
            state.yields = state.yields.wrapping_add(1);
            copy_frame(core::ptr::addr_of_mut!(state.processes[current].frame), frame);
            match next_runnable(state, current) {
                Some(next) => switch_to(state, frame, next),
                None => finish_processes(state),
            }
        }
        EXIT => {
            state.processes[current].exited = true;
            state.processes[current].exit_code = arg0;
            state.exits = state.exits.wrapping_add(1);
            match next_runnable(state, current) {
                Some(next) => switch_to(state, frame, next),
                None => finish_processes(state),
            }
        }
        CONSOLE_WRITE => {
            let satp = state.processes[current].satp;
            let root_pa = (satp & 0x3f_ffff) << 12;
            let result = console_write(root_pa, arg0, arg1);
            if result == arg1 {
                state.writes = state.writes.wrapping_add(1);
            }
            unsafe {
                (*frame).regs[10] = result;
            }
        }
        _ => {
            unsafe {
                (*frame).regs[10] = ERR_BAD_NUMBER;
            }
        }
    }
}

/// Copy `len` bytes from the current process's readable user memory to the
/// console. Validate every page before writing anything.
fn console_write(root_pa: u32, ptr: u32, len: u32) -> u32 {
    if len == 0 {
        return 0;
    }
    let end = match ptr.checked_add(len) {
        Some(end) => end,
        None => return ERR_BAD_BUFFER,
    };

    let mut page = ptr & !0xfff;
    loop {
        if translate_user_read_page(root_pa, page).is_none() {
            return ERR_BAD_BUFFER;
        }
        let page_end = match page.checked_add(0x1000) {
            Some(end) => end,
            None => return ERR_BAD_BUFFER,
        };
        if end <= page_end {
            break;
        }
        page = page_end;
    }

    let mut addr = ptr;
    let mut remaining = len;
    while remaining > 0 {
        let page = addr & !0xfff;
        let offset = addr & 0xfff;
        let chunk = core::cmp::min(remaining, 0x1000 - offset);
        let page_pa = match translate_user_read_page(root_pa, page) {
            Some(pa) => pa,
            None => return ERR_BAD_BUFFER,
        };
        for i in 0..chunk {
            console::put_byte(read8(page_pa + offset + i));
        }
        addr += chunk;
        remaining -= chunk;
    }
    len
}

/// Translate an aligned user page virtual address for a read. Returns the
/// physical page base if the page has user read permission.
fn translate_user_read_page(root_pa: u32, page_va: u32) -> Option<u32> {
    let page_va = page_va & !0xfff;
    let l1_index = (page_va >> 22) & 0x3ff;
    let l1 = read32(root_pa + l1_index * 4);
    let flags = l1 & 0xff;
    if flags & PTE_V == 0 {
        return None;
    }

    if flags & (PTE_R | PTE_W | PTE_X) != 0 {
        // A superpage leaf. It must be aligned, user-readable and not have W
        // without R.
        if flags & PTE_R == 0 || flags & PTE_U == 0 || flags & PTE_W != 0 && flags & PTE_R == 0 {
            return None;
        }
        let ppn = l1 >> 10;
        if ppn & 0x3ff != 0 {
            return None;
        }
        let pa = ((ppn as u64) << 12) | ((page_va & 0x3f_f000) as u64);
        if pa > u32::MAX as u64 {
            return None;
        }
        return Some(pa as u32);
    }

    // Pointer to a level-0 table.
    let l0_ppn = l1 >> 10;
    if l0_ppn >= 0x10_0000 {
        return None;
    }
    let l0 = read32((l0_ppn << 12) + ((page_va >> 12) & 0x3ff) * 4);
    let flags = l0 & 0xff;
    if flags & PTE_V == 0 || flags & PTE_R == 0 || flags & PTE_U == 0 {
        return None;
    }
    if flags & PTE_W != 0 && flags & PTE_R == 0 {
        return None;
    }
    let ppn = l0 >> 10;
    if ppn >= 0x10_0000 {
        return None;
    }
    Some(ppn << 12)
}

fn finish_processes(state: &State) -> ! {
    let exit_ok = state
        .processes
        .iter()
        .all(|process| process.exited && process.exit_code == 0);
    let p0 = read32(state.processes[0].data_addr + USER_COUNTER_OFFSET);
    let p1 = read32(state.processes[1].data_addr + USER_COUNTER_OFFSET);
    console::write_str("kernel: all processes exited\n");
    if exit_ok
        && state.writes >= MAX_PROCS as u32
        && state.yields > 0
        && state.exits == MAX_PROCS as u32
        && p0 > 0
        && p1 > 0
    {
        console::write_str("kernel: syscalls ok\n");
        halt(0);
    } else {
        console::write_str("kernel: syscall check failed\n");
        halt(1);
    }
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

fn read8(addr: u32) -> u8 {
    unsafe { core::ptr::read_volatile(addr as *const u8) }
}

fn write8(addr: u32, value: u8) {
    unsafe {
        core::ptr::write_volatile(addr as *mut u8, value);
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

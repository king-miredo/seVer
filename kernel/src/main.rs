//! seVer kernel skeleton with user-mode processes, syscalls and a window server.
//!
//! The VM loads this flat binary at `0x8000_0000` and starts in supervisor
//! mode. The kernel builds one Sv32 page table per process, maps each process
//! to private code and data pages at `0x4000_0000`, and enters user mode. On
//! each timer interrupt the kernel saves the current process frame, switches
//! `satp` to the next process in round-robin order, restores that frame, and
//! returns with `sret`.
//!
//! Two fixed user apps use `ecall` to create windows, submit draw lists,
//! present, poll close events, yield and exit. The kernel window server
//! composites the desktop, windows and task bar, and handles mouse focus,
//! title-bar dragging and the close box.

#![no_std]
#![no_main]

use core::arch::{asm, global_asm, naked_asm};
use core::cell::UnsafeCell;
use sver_abi::console;
use sver_abi::syscall::{
    CONSOLE_WRITE, DRAW_SUBMIT, ERR_BAD_BUFFER, ERR_BAD_NUMBER, EXIT, FILE_CLOSE, FILE_CREATE,
    FILE_DELETE, FILE_LIST, FILE_OPEN, FILE_READ, FILE_STAT, FILE_WRITE, WINDOW_CREATE,
    WINDOW_GET_EVENT, WINDOW_PRESENT, WINDOW_SET_TITLE, YIELD,
};
use sver_abi::{
    DEFAULT_RAM_SIZE, DEVICE_ROOT_ENTRIES, KERNEL_BASE, KERNEL_ROOT_ENTRIES, SUPERPAGE_SIZE,
    TIMER_MTIMECMP_HI, TIMER_MTIMECMP_LO, TIMER_MTIME_HI, TIMER_MTIME_LO, USER_ROOT_ENTRIES,
    USER_SPACE_BASE, halt,
};

mod files;
mod window;

global_asm!(include_str!("user_app.S"));

unsafe extern "C" {
    static sver_user_app_start: u8;
    static sver_user_app_end: u8;
}

/// Size of the boot stack in bytes.
const BOOT_STACK_SIZE: usize = 16 * 1024;

/// Size of the kernel trap stack in bytes.
const TRAP_STACK_SIZE: usize = 16 * 1024;

/// Bytes reserved on the trap stack for one saved trap frame.
const TRAP_FRAME_SIZE: usize = 144;

/// Number of fixed demo processes.
const MAX_PROCS: usize = 2;

/// Size of one user page.
const USER_PAGE_SIZE: usize = 4096;

/// Instructions between timer interrupts.
const TIMER_INTERVAL: u32 = 50_000;

/// Interrupt cause for a supervisor timer interrupt (`scause` code 5).
const TIMER_INTERRUPT: u32 = (1 << 31) | 5;

/// Exception cause for `ecall` from user mode (`scause` code 8).
const ECALL_FROM_U: u32 = 8;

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
    frame: TrapFrame,
    exited: bool,
    exit_code: u32,
    fds: [u32; files::MAX_FDS],
}

impl Process {
    const fn new() -> Self {
        Self {
            satp: 0,
            frame: TrapFrame::new(),
            exited: false,
            exit_code: 0,
            fds: [0; files::MAX_FDS],
        }
    }
}

struct State {
    processes: [Process; MAX_PROCS],
    current: usize,
    exits: u32,
}

impl State {
    const fn new() -> Self {
        Self {
            processes: [Process::new(), Process::new()],
            current: 0,
            exits: 0,
        }
    }
}

/// Single-core mutable kernel state. Interrupts are disabled whenever it is
/// accessed after boot.
struct StateCell(UnsafeCell<State>);

// SAFETY: the kernel has one core. Setup runs before interrupts are enabled,
// and trap/syscall handlers run with supervisor interrupts disabled.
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
// accessed by their process or read by the kernel.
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

    window::init();
    setup_processes();
    arm_timer();
    // Enable supervisor timer interrupts. Supervisor mode stays non-interruptible
    // until `enter_user` clears sstatus and returns to user mode.
    write_csr_sie(read_csr_sie() | (1 << 5));

    start_first_process();
}

/// Build the page tables, copy the user app and data, and create two processes.
fn setup_processes() {
    for index in 0..MAX_PROCS {
        setup_process(index);
    }
    let state = unsafe { &mut *STATE.0.get() };
    state.current = 0;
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

    // Copy the user app from kernel rodata into the code page.
    let start = core::ptr::addr_of!(sver_user_app_start) as u32;
    let end = core::ptr::addr_of!(sver_user_app_end) as u32;
    let code_len = end.wrapping_sub(start) as usize;
    assert!(code_len <= USER_PAGE_SIZE);
    for offset in 0..code_len {
        write8(code_addr + offset as u32, read8(start + offset as u32));
    }

    // Fill the per-process strings in the data page:
    //   0x0C0: content label for the app draw list
    //   0x0C8: key character for the app draw list
    //   0x400: window title
    //   0x500: file test flag (process 0 only, when a host folder exists)
    //   0x510: file test path, content, messages and buffers
    let title: &[u8] = if index == 0 { b"Window A" } else { b"Window B" };
    let content: &[u8] = if index == 0 { b"App A" } else { b"App B" };
    for (i, byte) in content.iter().enumerate() {
        write8(data_addr + 0xC0 + i as u32, *byte);
    }
    write8(data_addr + 0xC8, b' ');
    for (i, byte) in title.iter().enumerate() {
        write8(data_addr + 0x400 + i as u32, *byte);
    }
    let file_test = index == 0 && files::available();
    write8(data_addr + 0x500, u8::from(file_test));
    if index == 0 {
        let strings: [(u32, &[u8]); 4] = [
            (0x510, b"sver_test.txt"),
            (0x520, b"hello file\n"),
            (0x530, b"files: ok\n"),
            (0x540, b"files: fail\n"),
        ];
        for (offset, bytes) in strings {
            for (i, byte) in bytes.iter().enumerate() {
                write8(data_addr + offset + i as u32, *byte);
            }
        }
    }

    let mut frame = TrapFrame::new();
    frame.regs[2] = USER_STACK_TOP;
    frame.sepc = USER_CODE_VA;

    let satp = (1 << 31) | (root.addr() >> 12);
    let state = unsafe { &mut *STATE.0.get() };
    state.processes[index] = Process {
        satp,
        frame,
        exited: false,
        exit_code: 0,
        fds: [0; files::MAX_FDS],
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
    arm_timer();
    window::poll_input();

    match next_runnable(state, current) {
        Some(next) => switch_to(state, frame, next),
        None => finish_processes(state),
    }
}

fn root_pa(state: &State, current: usize) -> u32 {
    (state.processes[current].satp & 0x3f_ffff) << 12
}

fn handle_syscall(frame: *mut TrapFrame) {
    let state = unsafe { &mut *STATE.0.get() };
    let current = state.current;

    let number = unsafe { (*frame).regs[17] };
    let arg0 = unsafe { (*frame).regs[10] };
    let arg1 = unsafe { (*frame).regs[11] };
    let arg2 = unsafe { (*frame).regs[12] };
    let arg3 = unsafe { (*frame).regs[13] };

    // Return to the instruction after the `ecall`.
    unsafe {
        (*frame).sepc = (*frame).sepc.wrapping_add(4);
    }

    let result = match number {
        YIELD => {
            unsafe {
                (*frame).regs[10] = 0;
            }
            copy_frame(core::ptr::addr_of_mut!(state.processes[current].frame), frame);
            match next_runnable(state, current) {
                Some(next) => switch_to(state, frame, next),
                None => finish_processes(state),
            }
            return;
        }
        EXIT => {
            state.processes[current].exited = true;
            state.processes[current].exit_code = arg0;
            state.exits = state.exits.wrapping_add(1);
            files::close_owned_by(current);
            window::close_owned_by(current);
            match next_runnable(state, current) {
                Some(next) => switch_to(state, frame, next),
                None => finish_processes(state),
            }
            return;
        }
        CONSOLE_WRITE => console_write(root_pa(state, current), arg0, arg1),
        DRAW_SUBMIT => window::submit_draw(current, root_pa(state, current), arg0, arg1),
        WINDOW_CREATE => window::create(current, root_pa(state, current), arg0, arg1, arg2),
        WINDOW_SET_TITLE => {
            window::set_title(current, root_pa(state, current), arg0, arg1, arg2)
        }
        WINDOW_PRESENT => window::present(current, arg0),
        WINDOW_GET_EVENT => {
            window::get_event(current, root_pa(state, current), arg0, arg1, arg2)
        }
        FILE_OPEN => files::open(current, root_pa(state, current), arg0, arg1, arg2),
        FILE_READ => files::read(current, root_pa(state, current), arg0, arg1, arg2),
        FILE_WRITE => files::write(current, root_pa(state, current), arg0, arg1, arg2),
        FILE_CLOSE => files::close(current, arg0),
        FILE_STAT => files::stat(root_pa(state, current), arg0, arg1, arg2),
        FILE_LIST => files::list(root_pa(state, current), arg0, arg1, arg2, arg3),
        FILE_CREATE => files::create(root_pa(state, current), arg0, arg1),
        FILE_DELETE => files::delete(root_pa(state, current), arg0, arg1),
        _ => ERR_BAD_NUMBER,
    };

    unsafe {
        (*frame).regs[10] = result;
    }
}

/// Copy `len` bytes from the current process's readable user memory to the
/// console. Validate every page before writing anything.
fn console_write(root_pa: u32, ptr: u32, len: u32) -> u32 {
    if len == 0 {
        return 0;
    }
    if !user_range_readable(root_pa, ptr, len) {
        return ERR_BAD_BUFFER;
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

/// Copy user bytes from `ptr` to `dst`. All pages are checked before any byte
/// is copied. Returns false if the range is bad or overflows.
pub(crate) fn copy_user_bytes(root_pa: u32, ptr: u32, len: u32, dst: *mut u8) -> bool {
    if len == 0 {
        return true;
    }
    if !user_range_readable(root_pa, ptr, len) {
        return false;
    }
    let mut addr = ptr;
    let mut copied = 0u32;
    let mut remaining = len;
    while remaining > 0 {
        let page = addr & !0xfff;
        let offset = addr & 0xfff;
        let chunk = core::cmp::min(remaining, 0x1000 - offset);
        let page_pa = match translate_user_read_page(root_pa, page) {
            Some(pa) => pa,
            None => return false,
        };
        for i in 0..chunk {
            let byte = read8(page_pa + offset + i);
            unsafe {
                core::ptr::write_volatile(dst.add((copied + i) as usize), byte);
            }
        }
        addr += chunk;
        copied += chunk;
        remaining -= chunk;
    }
    true
}

/// Copy kernel bytes at `src` to user memory at `ptr`. All pages are checked
/// for user write permission before any byte is written. Returns false if the
/// range is bad or overflows.
pub(crate) fn copy_bytes_to_user(root_pa: u32, src: *const u8, ptr: u32, len: u32) -> bool {
    if len == 0 {
        return true;
    }
    if !user_range_writable(root_pa, ptr, len) {
        return false;
    }
    let mut addr = ptr;
    let mut copied = 0u32;
    let mut remaining = len;
    while remaining > 0 {
        let page = addr & !0xfff;
        let offset = addr & 0xfff;
        let chunk = core::cmp::min(remaining, 0x1000 - offset);
        let page_pa = match translate_user_write_page(root_pa, page) {
            Some(pa) => pa,
            None => return false,
        };
        for i in 0..chunk {
            let byte = unsafe { core::ptr::read_volatile(src.add((copied + i) as usize)) };
            write8(page_pa + offset + i, byte);
        }
        addr += chunk;
        copied += chunk;
        remaining -= chunk;
    }
    true
}

pub(crate) fn user_range_readable(root_pa: u32, ptr: u32, len: u32) -> bool {
    if len == 0 {
        return true;
    }
    let end = match ptr.checked_add(len) {
        Some(end) => end,
        None => return false,
    };
    let mut page = ptr & !0xfff;
    loop {
        if translate_user_read_page(root_pa, page).is_none() {
            return false;
        }
        let page_end = match page.checked_add(0x1000) {
            Some(end) => end,
            None => return false,
        };
        if end <= page_end {
            return true;
        }
        page = page_end;
    }
}

/// Translate an aligned user page virtual address for a read. Returns the
/// physical page base if the page has user read permission.
fn user_range_writable(root_pa: u32, ptr: u32, len: u32) -> bool {
    if len == 0 {
        return true;
    }
    let end = match ptr.checked_add(len) {
        Some(end) => end,
        None => return false,
    };
    let mut page = ptr & !0xfff;
    loop {
        if translate_user_write_page(root_pa, page).is_none() {
            return false;
        }
        let page_end = match page.checked_add(0x1000) {
            Some(end) => end,
            None => return false,
        };
        if end <= page_end {
            return true;
        }
        page = page_end;
    }
}

/// Translate an aligned user page virtual address for a write. Returns the
/// physical page base if the page has user read and write permission.
fn translate_user_write_page(root_pa: u32, page_va: u32) -> Option<u32> {
    let page_va = page_va & !0xfff;
    let l1_index = (page_va >> 22) & 0x3ff;
    let l1 = read32(root_pa + l1_index * 4);
    let flags = l1 & 0xff;
    if flags & PTE_V == 0 {
        return None;
    }

    if flags & (PTE_R | PTE_W | PTE_X) != 0 {
        if flags & PTE_R == 0 || flags & PTE_W == 0 || flags & PTE_U == 0 {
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

    let l0_ppn = l1 >> 10;
    if l0_ppn >= 0x10_0000 {
        return None;
    }
    let l0 = read32((l0_ppn << 12) + ((page_va >> 12) & 0x3ff) * 4);
    let flags = l0 & 0xff;
    if flags & PTE_V == 0
        || flags & PTE_R == 0
        || flags & PTE_W == 0
        || flags & PTE_U == 0
    {
        return None;
    }
    let ppn = l0 >> 10;
    if ppn >= 0x10_0000 {
        return None;
    }
    Some(ppn << 12)
}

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
    console::write_str("kernel: all processes exited\n");
    if exit_ok && state.exits == MAX_PROCS as u32 && window::check_ok() {
        console::write_str("kernel: windows ok\n");
        halt(0);
    } else {
        console::write_str("kernel: window check failed\n");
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

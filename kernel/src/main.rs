//! seVer kernel with user-mode processes, syscalls and a window server.
//!
//! The VM loads this flat binary at `0x8000_0000` and starts in supervisor
//! mode. The kernel builds one Sv32 page table per process slot, maps each
//! process to a private 16 MiB image area at `0x4000_0000` and a heap at
//! `0x4100_0000`, and enters user mode. At boot it scans app folders in `<volume>/apps` through the manifest
//! and ELF loader in `apps.rs`, publishes an app table to the host UI service,
//! and enters an idle loop in supervisor mode. The host sends app launch
//! events; the kernel starts a new process for each one. On each timer
//! interrupt the kernel saves the current process frame, switches `satp` to
//! the next process in round-robin order, restores that frame, and returns
//! with `sret`. When no process is active, it returns to the idle loop.
//!
//! Apps use `ecall` to create windows, submit draw lists, present, poll
//! events, use files, start other apps, yield and exit. The kernel forwards
//! window requests to the host UI service in the runner through a request
//! ring in kernel RAM. Host events come back through an event ring.

#![no_std]
#![no_main]

use core::arch::{asm, naked_asm};
use core::cell::UnsafeCell;
use sver_abi::app::{APP_ARG_MAX, APP_ID_MAX};
use sver_abi::console;
use sver_abi::syscall::{
    APP_ARG, APP_LAUNCH, APP_WAIT, CLIP_GET, CLIP_SET, CLOCK_MILLIS, CONSOLE_WRITE, CONTROL_FOCUS, CONTROL_GET_CHECKED, CONTROL_GET_SLIDER, CONTROL_GET_TEXT, CONTROL_LIST_ADD,
    CONTROL_LIST_CLEAR, CONTROL_REMOVE, CONTROL_SCROLL_GET, CONTROL_SCROLL_SET, CONTROL_SET,
    CONTROL_SET_CHECKED, CONTROL_SET_GROUP, CONTROL_SET_SLIDER, CONTROL_SET_SLIDER_VALUE, CONTROL_SET_TEXT,
    DIALOG_REQUEST, DISPLAY_GET_MODE, DISPLAY_GET_SCALE, DISPLAY_GET_SIZE, DISPLAY_PREVIEW,
    DISPLAY_PREVIEW_RAMP, DISPLAY_SET_FULLSCREEN, DISPLAY_SET_GEOMETRY, DISPLAY_SET_MODE,
    DISPLAY_SET_RAMP, DRAW_SUBMIT, ERR_BAD_BUFFER,
    ERR_BAD_NUMBER, EXIT, FILE_CLOSE, FILE_CREATE, FILE_DELETE, FILE_DIALOG, FILE_DIALOG_PATH,
    FILE_MKDIR,
    FRAME_MS, INFO_TEXT, FILE_LIST, FILE_OPEN, FILE_READ, FILE_STAT, FILE_WRITE, MENUBAR_SET,
    MEM_GET_SIZE, MEM_SET_SIZE, NET_CLOSE, NET_OPEN, NET_RECV, NET_SEND, NET_STATE,
    PAGE_CREATE, PAGE_REMOVE, PAGE_SET, PAGE_SET_TITLE,
    TERMINAL_READ, TERMINAL_WRITE, THEME_PREVIEW, THEME_SET, TLS_OPEN,
    WINDOW_CREATE,
    WINDOW_GET_EVENT, WINDOW_GET_SIZE, WINDOW_PRESENT, WINDOW_SET_TITLE, WINDOW_WAIT_EVENT, YIELD,
};
use sver_abi::{
    TIMER_MTIMECMP_HI, TIMER_MTIMECMP_LO, TIMER_MTIME_HI, TIMER_MTIME_LO, USER_ROOT_ENTRIES,
    halt,
};
use sver_abi::ui::{UI_WAKE_MILLIS_HI, UI_WAKE_MILLIS_LO};

mod apps;
mod cpu;
mod files;
mod info;
mod mem;
mod net;
mod settings;
mod window;

/// Size of the boot stack in bytes.
const BOOT_STACK_SIZE: usize = 16 * 1024;

/// Size of the kernel trap stack in bytes.
const TRAP_STACK_SIZE: usize = 16 * 1024;

/// Number of process slots.
pub(crate) const MAX_PROCS: usize = 32;

/// Size of one user page.
const USER_PAGE_SIZE: usize = 4096;

/// Instructions between timer interrupts.
const TIMER_INTERVAL: u32 = 50_000;

/// Interrupt cause for a supervisor timer interrupt (`scause` code 5).
const TIMER_INTERRUPT: u32 = (1 << 31) | 5;

/// Exception cause for `ecall` from user mode (`scause` code 8).
const ECALL_FROM_U: u32 = 8;

/// `Process::image_cache` value when the process uses no shared image cache.
pub(crate) const NO_IMAGE_CACHE: u8 = u8::MAX;

/// Page table flags.
const PTE_V: u32 = 1 << 0;
const PTE_R: u32 = 1 << 1;
const PTE_W: u32 = 1 << 2;
const PTE_X: u32 = 1 << 3;
const PTE_U: u32 = 1 << 4;
const PTE_A: u32 = 1 << 6;
const PTE_D: u32 = 1 << 7;
/// Software PTE bit: the page is a shared read-only image page.
pub(crate) const PTE_SHARED: u32 = 1 << 8;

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
    active: bool,
    waiting: bool,
    wait_handle: u32,
    /// True when the process sleeps in `app_wait` for a child to exit.
    wait_child: bool,
    /// Monotonic millisecond deadline for a `window_wait_event` timeout, or 0
    /// when the wait has no time limit.
    wait_deadline: u64,
    /// Unique process id (never 0).
    id: u32,
    /// Id of the process that started this one with `app_launch`, or 0.
    parent_id: u32,
    /// Children started by this process that are still active.
    live_children: u32,
    /// Exit codes of children that exited before this process collected them.
    exit_codes: [u32; MAX_PROCS],
    /// Process ids that match `exit_codes`.
    exit_pids: [u32; MAX_PROCS],
    exit_head: u32,
    exit_count: u32,
    /// Child exits dropped because the exit queue was full.
    exit_overflow: u32,
    /// User address for the child id while the process sleeps in `app_wait`.
    wait_pid_ptr: u32,
    /// Shared image cache slot for read-only pages, or `NO_IMAGE_CACHE`.
    image_cache: u8,
    /// Current heap size in bytes. It is a multiple of `USER_PAGE_SIZE`.
    heap_size: u32,
    fds: [u32; files::MAX_FDS],
    sockets: [u32; net::MAX_SOCKETS],
    arg: [u8; APP_ARG_MAX],
    arg_len: u32,
    /// App table folder id of this process.
    app_id: [u8; APP_ID_MAX],
    app_id_len: u32,
}

impl Process {
    const fn new() -> Self {
        Self {
            satp: 0,
            frame: TrapFrame::new(),
            active: false,
            waiting: false,
            wait_handle: 0,
            wait_child: false,
            wait_deadline: 0,
            id: 0,
            parent_id: 0,
            live_children: 0,
            exit_codes: [0; MAX_PROCS],
            exit_pids: [0; MAX_PROCS],
            exit_head: 0,
            exit_count: 0,
            exit_overflow: 0,
            wait_pid_ptr: 0,
            image_cache: NO_IMAGE_CACHE,
            heap_size: 0,
            fds: [0; files::MAX_FDS],
            sockets: [0; net::MAX_SOCKETS],
            arg: [0; APP_ARG_MAX],
            arg_len: 0,
            app_id: [0; APP_ID_MAX],
            app_id_len: 0,
        }
    }
}

struct State {
    processes: [Process; MAX_PROCS],
    current: usize,
    next_id: u32,
    launches: u32,
    preview: Option<settings::Preview>,
}

impl State {
    const fn new() -> Self {
        Self {
            processes: [Process::new(); MAX_PROCS],
            current: 0,
            next_id: 1,
            launches: 0,
            preview: None,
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
#[repr(C, align(16))]
struct Stack<const N: usize>(UnsafeCell<[u8; N]>);

// SAFETY: the kernel has one core. A stack is written by the CPU while it is
// in use, and the canary word by the kernel with interrupts disabled.
unsafe impl<const N: usize> Sync for Stack<N> {}

impl<const N: usize> Stack<N> {
    const fn new() -> Self {
        Self(UnsafeCell::new([0; N]))
    }

    /// Address of the first word of the stack, where the canary lives.
    fn guard(&self) -> *mut u32 {
        self.0.get().cast::<u32>()
    }
}

#[unsafe(link_section = ".bss.stack")]
static BOOT_STACK: Stack<BOOT_STACK_SIZE> = Stack::new();

/// Kernel trap stack. Traps from user mode swap to this stack.
#[unsafe(link_section = ".bss.stack")]
static TRAP_STACK: Stack<TRAP_STACK_SIZE> = Stack::new();

/// Canary word at the low end of each kernel stack. The CPU writes it only
/// when a stack grows past its limit. The timer handler checks it every tick.
const STACK_CANARY: u32 = 0x5E5E_A5A5;

/// Paint the canary word at the low end of both kernel stacks.
fn init_stack_guards() {
    unsafe {
        core::ptr::write_volatile(BOOT_STACK.guard(), STACK_CANARY);
        core::ptr::write_volatile(TRAP_STACK.guard(), STACK_CANARY);
    }
}

/// Stop the kernel with a clear message when a kernel stack overflowed.
fn check_stack_guards() {
    let intact = unsafe {
        core::ptr::read_volatile(BOOT_STACK.guard()) == STACK_CANARY
            && core::ptr::read_volatile(TRAP_STACK.guard()) == STACK_CANARY
    };
    if !intact {
        console::write_str("kernel: stack overflow\n");
        halt(1);
    }
}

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

static ROOT_TABLES: [PageTable; MAX_PROCS] = [const { PageTable::new() }; MAX_PROCS];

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
        "sw zero, 0(t0)",
        "addi t0, t0, 4",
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
        "bnez x5, 5f",
        "addi x5, sp, 144",
        "5:",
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
        "csrr t0, sstatus",
        "andi t0, t0, 256",
        "bnez t0, 2f",
        "la t0, {trap_stack}",
        "li t1, {trap_stack_size}",
        "add t0, t0, t1",
        "csrw sscratch, t0",
        "2:",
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
        trap_stack = sym TRAP_STACK,
        trap_stack_size = const TRAP_STACK_SIZE,
    );
}

/// Drop user state and run the kernel idle loop in supervisor mode with timer
/// interrupts enabled. The host UI service can start apps while the kernel is
/// idle.
#[unsafe(naked)]
extern "C" fn enter_idle() -> ! {
    naked_asm!(
        "la sp, {stack}",
        "li t0, {stack_size}",
        "add sp, sp, t0",
        "csrw satp, zero",
        "csrw sscratch, zero",
        "csrw sstatus, zero",
        "li t0, 2",
        "csrs sstatus, t0",
        "j {idle}",
        stack = sym BOOT_STACK,
        stack_size = const BOOT_STACK_SIZE,
        idle = sym idle_loop,
    );
}

fn idle_loop() -> ! {
    loop {
        cpu::enter_idle();
        publish_wake_deadline();
        unsafe {
            asm!("wfi", options(nomem, nostack));
        }
    }
}

/// Publish the earliest `window_wait_event` timeout deadline or preview
/// deadline to the runner, or 0 when there is none. The runner reads this
/// register in its idle loop and wakes the guest at that time.
fn publish_wake_deadline() {
    let state = unsafe { &*STATE.0.get() };
    let mut earliest = settings::preview_wake_millis();
    for process in &state.processes {
        if process.active
            && process.waiting
            && !process.wait_child
            && process.wait_deadline != 0
            && (earliest == 0 || process.wait_deadline < earliest)
        {
            earliest = process.wait_deadline;
        }
    }
    write32(UI_WAKE_MILLIS_HI, (earliest >> 32) as u32);
    write32(UI_WAKE_MILLIS_LO, earliest as u32);
}

#[unsafe(no_mangle)]
extern "C" fn kernel_main() -> ! {
    init_stack_guards();
    console::write_str("kernel: boot\n");

    let handler = trap_entry as *const () as u32;
    unsafe {
        asm!("csrw stvec, {handler}", handler = in(reg) handler, options(nomem, nostack));
    }

    window::init();
    mem::init();
    settings::load_at_boot();
    cpu::init();
    apps::load_app_list();
    if apps::queue_boot_apps() > 0 {
        arm_timer_now();
    } else {
        arm_timer();
    }
    write_csr_sie(read_csr_sie() | (1 << 5));
    enter_idle();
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

/// Flush cached translations after a page-table change.
pub(crate) fn flush_tlb() {
    unsafe {
        asm!("sfence.vma", options(nomem, nostack));
    }
}

/// Leaf table base address for user page `page_va`, when the root entry
/// points to a leaf table. Returns `None` for a missing entry, an entry that
/// is a superpage, or an entry outside user space.
fn user_leaf_table(root_pa: u32, page_va: u32) -> Option<u32> {
    let l1_index = (page_va >> 22) & 0x3ff;
    if !USER_ROOT_ENTRIES.contains(&(l1_index as usize)) {
        return None;
    }
    let entry = read32(root_pa + l1_index * 4);
    if entry & PTE_V == 0 || entry & (PTE_R | PTE_W | PTE_X) != 0 {
        return None;
    }
    let ppn = entry >> 10;
    if ppn >= 0x10_0000 {
        return None;
    }
    Some(ppn << 12)
}

/// Physical address of the leaf PTE word for user page `page_va`, or `None`
/// when the root entry has no leaf table.
pub(crate) fn user_pte_addr(root_pa: u32, page_va: u32) -> Option<u32> {
    let table = user_leaf_table(root_pa, page_va)?;
    Some(table + ((page_va >> 12) & 0x3ff) * 4)
}

/// Like `user_pte_addr`, but allocate and zero a leaf table from RAM when the
/// root entry is empty. Returns `None` when the entry is a superpage, outside
/// user space, or no page is free.
pub(crate) fn ensure_user_pte_addr(root_pa: u32, page_va: u32) -> Option<u32> {
    let l1_index = (page_va >> 22) & 0x3ff;
    if !USER_ROOT_ENTRIES.contains(&(l1_index as usize)) {
        return None;
    }
    let entry = read32(root_pa + l1_index * 4);
    let table = if entry & PTE_V == 0 {
        let table = mem::alloc_zeroed_page()?;
        write32(root_pa + l1_index * 4, pte(table, PTE_V));
        table
    } else {
        if entry & (PTE_R | PTE_W | PTE_X) != 0 {
            return None;
        }
        let ppn = entry >> 10;
        if ppn >= 0x10_0000 {
            return None;
        }
        ppn << 12
    };
    Some(table + ((page_va >> 12) & 0x3ff) * 4)
}

/// Make the timer interrupt pending now, so the first idle trap starts queued
/// boot apps.
fn arm_timer_now() {
    write32(TIMER_MTIMECMP_HI, 0);
    write32(TIMER_MTIMECMP_LO, 0);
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
        if state.processes[index].active && !state.processes[index].waiting {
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
    clear_sstatus_spp();
    unsafe {
        asm!("sfence.vma", options(nomem, nostack));
    }
}

/// Clear `sstatus.SPP` so `sret` returns to user mode when the kernel switches
/// from an idle supervisor trap to a new process.
fn clear_sstatus_spp() {
    let mut value: u32;
    unsafe {
        asm!("csrr {value}, sstatus", value = out(reg) value, options(nomem, nostack));
        value &= !(1 << 8);
        asm!("csrw sstatus, {value}", value = in(reg) value, options(nomem, nostack));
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
    // A trap from user mode kills only that process, except a page fault on
    // a lazy zero page of the app image, which maps the page and retries. An
    // interrupt or a trap from supervisor mode is a kernel fault.
    if scause & (1 << 31) == 0 && !read_sstatus_spp() {
        if scause == 12 || scause == 13 || scause == 15 {
            let access = match scause {
                12 => PTE_X as u8,
                13 => PTE_R as u8,
                _ => (PTE_R | PTE_W) as u8,
            };
            let slot = unsafe { (*STATE.0.get()).current };
            match apps::handle_user_page_fault(slot, read_stval(), access) {
                apps::PageFaultAction::Retry => return,
                apps::PageFaultAction::OutOfMemory => {
                    console::write_str("kernel: app killed: out of memory\n");
                    kill_current(frame);
                    return;
                }
                apps::PageFaultAction::Kill => handle_user_trap(frame, scause),
            }
            return;
        }
        handle_user_trap(frame, scause);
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

/// Mark a process exited and release its resources. `child_exited` reports
/// the exit code to the parent, if any.
fn terminate_process(state: &mut State, current: usize, code: u32) {
    let parent_id = state.processes[current].parent_id;
    let pid = state.processes[current].id;
    let process = &mut state.processes[current];
    process.active = false;
    process.waiting = false;
    process.wait_child = false;
    process.wait_deadline = 0;
    apps::free_process_pages(process);
    files::close_owned_by(current);
    net::close_owned_by(current);
    window::close_owned_by(current);
    settings::cancel_preview(state);
    apps::child_exited(parent_id, pid, code);
}

/// Exit code reported by `app_wait` when a process was killed by a trap.
const FAULT_EXIT_CODE: u32 = 0xffff_ff00;

/// Kill the current process after a user-mode trap, then switch to the next
/// runnable process or enter the idle loop. Other apps keep running.
fn handle_user_trap(frame: *mut TrapFrame, scause: u32) {
    console::write_str("kernel: app killed: scause=0x");
    write_hex(scause);
    console::write_str(" sepc=0x");
    write_hex(read_sepc());
    console::write_str(" stval=0x");
    write_hex(read_stval());
    console::write_str("\n");
    kill_current(frame);
}

/// Kill the current process with `FAULT_EXIT_CODE`, then switch to the next
/// runnable process or enter the idle loop.
fn kill_current(frame: *mut TrapFrame) {
    let state = unsafe { &mut *STATE.0.get() };
    let current = state.current;
    if !state.processes[current].active {
        enter_idle();
    }
    terminate_process(state, current, FAULT_EXIT_CODE);
    match next_runnable(state, current) {
        Some(next) => switch_to(state, frame, next),
        None => enter_idle(),
    }
}

fn handle_timer(frame: *mut TrapFrame) {
    check_stack_guards();
    let from_idle = {
        let state = unsafe { &mut *STATE.0.get() };
        let current = state.current;
        let from_idle = !state.processes[current].active || state.processes[current].waiting;
        if !from_idle {
            copy_frame(core::ptr::addr_of_mut!(state.processes[current].frame), frame);
        }
        arm_timer();
        settings::check_preview(state);
        from_idle
    };
    settings::check_host_area();
    window::poll_events();
    wake_waiting(unsafe { &mut *STATE.0.get() });
    while let Some(index) = window::next_launch() {
        apps::launch_index(index);
    }

    let state = unsafe { &mut *STATE.0.get() };
    let current = state.current;
    match next_runnable(state, current) {
        Some(next) => {
            if from_idle {
                cpu::leave_idle();
            }
            switch_to(state, frame, next)
        }
        None if !from_idle => enter_idle(),
        None => {}
    }
}

/// Make a waiting process runnable again when its window has an event or its
/// wait timeout passed. A ready event returns 0 from `window_wait_event`; a
/// timeout returns 1. An event wins when both are ready at the same time.
fn wake_waiting(state: &mut State) {
    let now = settings::now_millis();
    for index in 0..MAX_PROCS {
        let process = &mut state.processes[index];
        if process.active && process.waiting && !process.wait_child {
            let result = if window::has_event(index, process.wait_handle) {
                Some(0u32)
            } else if process.wait_deadline != 0 && now >= process.wait_deadline {
                Some(1u32)
            } else {
                None
            };
            if let Some(value) = result {
                process.waiting = false;
                process.wait_deadline = 0;
                process.frame.regs[10] = value;
            }
        }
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
    let arg4 = unsafe { (*frame).regs[14] };
    let arg5 = unsafe { (*frame).regs[15] };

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
                None => enter_idle(),
            }
            return;
        }
        EXIT => {
            terminate_process(state, current, arg0);
            match next_runnable(state, current) {
                Some(next) => switch_to(state, frame, next),
                None => enter_idle(),
            }
            return;
        }
        CONSOLE_WRITE => console_write(root_pa(state, current), arg0, arg1),
        DRAW_SUBMIT => window::submit_draw(current, root_pa(state, current), arg0, arg1),
        WINDOW_CREATE => window::create(
            current,
            root_pa(state, current),
            arg0,
            arg1,
            arg2,
            arg3,
        ),
        WINDOW_SET_TITLE => {
            window::set_title(current, root_pa(state, current), arg0, arg1, arg2)
        }
        WINDOW_PRESENT => window::present(current, arg0),
        WINDOW_GET_SIZE => window::get_size(current, arg0),
        WINDOW_GET_EVENT => {
            window::get_event(current, root_pa(state, current), arg0, arg1, arg2)
        }
        WINDOW_WAIT_EVENT => {
            let result = window::wait_event(current, arg0);
            if result != 1 {
                result
            } else {
                state.processes[current].waiting = true;
                state.processes[current].wait_child = false;
                state.processes[current].wait_handle = arg0;
                state.processes[current].wait_deadline = if arg1 == 0 {
                    0
                } else {
                    settings::now_millis().saturating_add(u64::from(arg1))
                };
                unsafe {
                    (*frame).regs[10] = 0;
                }
                copy_frame(core::ptr::addr_of_mut!(state.processes[current].frame), frame);
                match next_runnable(state, current) {
                    Some(next) => switch_to(state, frame, next),
                    None => enter_idle(),
                }
                return;
            }
        }
        CONTROL_SET => {
            window::control_set(current, root_pa(state, current), arg0, arg1, arg2, arg3)
        }
        CONTROL_REMOVE => window::control_remove(current, arg0, arg1),
        CONTROL_GET_TEXT => {
            window::control_get_text(current, root_pa(state, current), arg0, arg1, arg2, arg3)
        }
        CONTROL_SET_TEXT => {
            window::control_set_text(current, root_pa(state, current), arg0, arg1, arg2, arg3)
        }
        CONTROL_LIST_CLEAR => window::control_list_clear(current, arg0, arg1),
        CONTROL_LIST_ADD => {
            window::control_list_add(current, root_pa(state, current), arg0, arg1, arg2, arg3)
        }
        CONTROL_SCROLL_SET => window::control_scroll_set(current, arg0, arg1, arg2),
        CONTROL_SCROLL_GET => window::control_scroll_get(current, arg0, arg1),
        CONTROL_SET_CHECKED => window::control_set_checked(current, arg0, arg1, arg2),
        CONTROL_GET_CHECKED => window::control_get_checked(current, arg0, arg1),
        CONTROL_SET_GROUP => window::control_set_group(current, arg0, arg1, arg2),
        CONTROL_SET_SLIDER => window::control_set_slider(current, arg0, arg1, arg2, arg3),
        CONTROL_GET_SLIDER => window::control_get_slider(current, arg0, arg1),
        CONTROL_SET_SLIDER_VALUE => window::control_set_slider_value(current, arg0, arg1, arg2),
        CONTROL_FOCUS => window::control_focus(current, arg0, arg1),
        PAGE_CREATE => window::page_create(
            current,
            root_pa(state, current),
            arg0,
            arg1,
            arg2,
            arg3,
        ),
        PAGE_REMOVE => window::page_remove(current, arg0, arg1),
        PAGE_SET => window::page_set(current, arg0, arg1),
        PAGE_SET_TITLE => window::page_set_title(
            current,
            root_pa(state, current),
            arg0,
            arg1,
            arg2,
            arg3,
        ),
        TERMINAL_WRITE => {
            window::terminal_write(current, root_pa(state, current), arg0, arg1, arg2, arg3)
        }
        TERMINAL_READ => {
            window::terminal_read(current, root_pa(state, current), arg0, arg1, arg2, arg3)
        }
        THEME_SET => settings::set_theme(root_pa(state, current), arg0, arg1, arg2),
        THEME_PREVIEW => settings::preview_theme(root_pa(state, current), arg0, arg1, arg2),
        DIALOG_REQUEST => window::dialog_request(
            current,
            root_pa(state, current),
            arg0,
            arg1,
            arg2,
            arg3,
        ),
        MENUBAR_SET => {
            window::menubar_set(current, root_pa(state, current), arg0, arg1, arg2)
        }
        FILE_DIALOG => {
            let app_id_len = state.processes[current].app_id_len as usize;
            let mut app_id = [0u8; APP_ID_MAX];
            app_id[..app_id_len]
                .copy_from_slice(&state.processes[current].app_id[..app_id_len]);
            window::file_dialog(
                current,
                root_pa(state, current),
                arg0,
                arg1,
                arg2,
                arg3,
                &app_id[..app_id_len],
                arg4,
                arg5,
            )
        }
        FILE_DIALOG_PATH => {
            window::file_dialog_path(current, root_pa(state, current), arg0, arg1, arg2)
        }
        FILE_OPEN => files::open(current, root_pa(state, current), arg0, arg1, arg2),
        FILE_READ => files::read(current, root_pa(state, current), arg0, arg1, arg2),
        FILE_WRITE => files::write(current, root_pa(state, current), arg0, arg1, arg2),
        FILE_CLOSE => files::close(current, arg0),
        FILE_STAT => files::stat(current, root_pa(state, current), arg0, arg1, arg2),
        FILE_LIST => files::list(current, root_pa(state, current), arg0, arg1, arg2, arg3),
        FILE_CREATE => files::create(current, root_pa(state, current), arg0, arg1),
        FILE_DELETE => files::delete(current, root_pa(state, current), arg0, arg1),
        FILE_MKDIR => files::mkdir(current, root_pa(state, current), arg0, arg1),
        NET_OPEN => net::open(current, root_pa(state, current), arg0, arg1, arg2),
        TLS_OPEN => net::open_tls(current, root_pa(state, current), arg0, arg1, arg2),
        NET_STATE => net::state(current, arg0),
        NET_SEND => net::send(current, root_pa(state, current), arg0, arg1, arg2),
        NET_RECV => net::recv(current, root_pa(state, current), arg0, arg1, arg2),
        NET_CLOSE => net::close(current, arg0),
        MEM_GET_SIZE => apps::mem_get_size(current),
        MEM_SET_SIZE => apps::mem_set_size(current, arg0),
        APP_LAUNCH => apps::launch_user(
            current,
            root_pa(state, current),
            arg0,
            arg1,
            arg2,
            arg3,
        ),
        APP_ARG => apps::arg_user(current, root_pa(state, current), arg0, arg1),
        APP_WAIT => match apps::wait_user(current, root_pa(state, current), arg0, arg1) {
            apps::WaitResult::Ready(value) => value,
            apps::WaitResult::Blocked => {
                state.processes[current].waiting = true;
                state.processes[current].wait_child = true;
                state.processes[current].wait_deadline = 0;
                unsafe {
                    (*frame).regs[10] = 0;
                }
                copy_frame(core::ptr::addr_of_mut!(state.processes[current].frame), frame);
                match next_runnable(state, current) {
                    Some(next) => switch_to(state, frame, next),
                    None => enter_idle(),
                }
                return;
            }
        },
        DISPLAY_GET_MODE => settings::get_mode(),
        DISPLAY_SET_MODE => settings::set_mode(arg0),
        DISPLAY_SET_RAMP => settings::set_ramp(root_pa(state, current), arg0),
        DISPLAY_PREVIEW_RAMP => settings::preview_ramp(root_pa(state, current), arg0),
        DISPLAY_GET_SIZE => settings::get_size(),
        DISPLAY_GET_SCALE => settings::get_scale(),
        DISPLAY_SET_GEOMETRY => settings::set_geometry(arg0, arg1, arg2),
        DISPLAY_PREVIEW => settings::preview_display(
            root_pa(state, current),
            arg0,
            arg1,
            arg2,
            arg3,
        ),
        DISPLAY_SET_FULLSCREEN => settings::set_fullscreen(arg0),
        CLOCK_MILLIS => settings::clock_millis(root_pa(state, current), arg0),
        INFO_TEXT => info::info_text(
            root_pa(state, current),
            arg0,
            arg1,
            arg2,
            arg3,
            state
                .processes
                .iter()
                .filter(|process| process.active)
                .count() as u32,
        ),
        CLIP_SET => window::clip_set(current, root_pa(state, current), arg0, arg1),
        CLIP_GET => window::clip_get(current, root_pa(state, current), arg0, arg1),
        FRAME_MS => window::frame_ms(),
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
    let word_copy = (ptr & 3) == 0 && (dst as usize & 3) == 0 && (len & 3) == 0;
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
        if word_copy {
            let mut i = 0u32;
            while i < chunk {
                let word = read32(page_pa + offset + i);
                unsafe {
                    core::ptr::write_volatile(
                        dst.add((copied + i) as usize) as *mut u32,
                        word,
                    );
                }
                i += 4;
            }
        } else {
            for i in 0..chunk {
                let byte = read8(page_pa + offset + i);
                unsafe {
                    core::ptr::write_volatile(dst.add((copied + i) as usize), byte);
                }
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
    let word_copy = (ptr & 3) == 0 && (src as usize & 3) == 0 && (len & 3) == 0;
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
        if word_copy {
            let mut i = 0u32;
            while i < chunk {
                let word =
                    unsafe { core::ptr::read_volatile(src.add((copied + i) as usize) as *const u32) };
                write32(page_pa + offset + i, word);
                i += 4;
            }
        } else {
            for i in 0..chunk {
                let byte = unsafe { core::ptr::read_volatile(src.add((copied + i) as usize)) };
                write8(page_pa + offset + i, byte);
            }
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

    let pte_addr = user_pte_addr(root_pa, page_va)?;
    let mut l0 = read32(pte_addr);
    if l0 & PTE_V == 0 {
        crate::apps::ensure_user_page(root_pa, page_va, true)?;
        l0 = read32(pte_addr);
    }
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
    let pte_addr = user_pte_addr(root_pa, page_va)?;
    let mut l0 = read32(pte_addr);
    if l0 & PTE_V == 0 {
        crate::apps::ensure_user_page(root_pa, page_va, false)?;
        l0 = read32(pte_addr);
    }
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

/// Zero `len` bytes at a RAM address.
pub(crate) fn zero_words(addr: u32, len: usize) {
    let mut offset = 0usize;
    while offset < len && ((addr + offset as u32) & 3) != 0 {
        write8(addr + offset as u32, 0);
        offset += 1;
    }
    let mut dst = addr + offset as u32;
    let mut words = (len - offset) / 4;
    while words >= 8 {
        // SAFETY: `dst` is aligned RAM inside the kernel area and the loop
        // stays inside the requested range.
        unsafe {
            asm!(
                "sw zero, 0({d})",
                "sw zero, 4({d})",
                "sw zero, 8({d})",
                "sw zero, 12({d})",
                "sw zero, 16({d})",
                "sw zero, 20({d})",
                "sw zero, 24({d})",
                "sw zero, 28({d})",
                d = in(reg) dst,
                options(nostack)
            );
        }
        dst += 32;
        words -= 8;
    }
    while words > 0 {
        write32(dst, 0);
        dst += 4;
        words -= 1;
    }
    offset = len - (len - offset) % 4;
    while offset < len {
        write8(addr + offset as u32, 0);
        offset += 1;
    }
}

/// Copy `len` bytes from `src` to a RAM address `dst`. `src` is readable
/// kernel memory, such as a staging buffer or another RAM address.
pub(crate) fn copy_words(dst: u32, src: *const u8, len: usize) {
    let mut offset = 0usize;
    if (dst & 3) == 0 && (src as usize & 3) == 0 {
        let mut d = dst;
        let mut s = src as *const u32;
        let mut words = len / 4;
        while words >= 4 {
            // SAFETY: `s` and `d` are aligned RAM ranges and the loop stays
            // inside the requested length.
            unsafe {
                asm!(
                    "lw t0, 0({s})",
                    "lw t1, 4({s})",
                    "lw t2, 8({s})",
                    "lw t3, 12({s})",
                    "sw t0, 0({d})",
                    "sw t1, 4({d})",
                    "sw t2, 8({d})",
                    "sw t3, 12({d})",
                    s = in(reg) s,
                    d = in(reg) d,
                    out("t0") _,
                    out("t1") _,
                    out("t2") _,
                    out("t3") _,
                    options(nostack)
                );
            }
            s = unsafe { s.add(4) };
            d += 16;
            words -= 4;
        }
        while words > 0 {
            write32(d, read32(s as u32));
            s = unsafe { s.add(1) };
            d += 4;
            words -= 1;
        }
        offset = len - len % 4;
    }
    while offset < len {
        write8(dst + offset as u32, unsafe { *src.add(offset) });
        offset += 1;
    }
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

/// True when `sstatus.SPP` is set (the trap came from supervisor mode).
fn read_sstatus_spp() -> bool {
    let mut value: u32;
    unsafe {
        asm!("csrr {value}, sstatus", value = out(reg) value, options(nomem, nostack));
    }
    value &= 1 << 8;
    value != 0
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

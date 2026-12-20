//! System call numbers and user-side call wrappers.
//!
//! User code executes `ecall` with the number in `a7`, arguments in `a0`, `a1`
//! and `a2`, and receives the result in `a0`.

#![allow(dead_code)]

/// Save the caller and switch to the next runnable process. Returns 0 when
/// the caller runs again.
pub const YIELD: u32 = 0;
/// Mark the process exited with the code in `a0`.
pub const EXIT: u32 = 1;
/// Copy `a1` bytes from the user address in `a0` to the console.
pub const CONSOLE_WRITE: u32 = 2;
/// Submit a draw list at user address `a0` with byte length `a1`.
pub const DRAW_SUBMIT: u32 = 3;
/// Create a window. `a0` packs `(height << 16) | width`, `a1` is the title
/// address and `a2` the title length. Returns the window handle.
pub const WINDOW_CREATE: u32 = 4;
/// Set the title of window `a0` from the user address `a1`, length `a2`.
pub const WINDOW_SET_TITLE: u32 = 5;
/// Composite and present the screen for window `a0`.
pub const WINDOW_PRESENT: u32 = 6;
/// Pop the next event for window `a0`: 0 when none is ready, or a
/// `WINDOW_EVENT_*` value.
pub const WINDOW_GET_EVENT: u32 = 7;

/// The user buffer is not readable or the range overflows.
pub const ERR_BAD_BUFFER: u32 = u32::MAX;
/// The syscall number is unknown.
pub const ERR_BAD_NUMBER: u32 = u32::MAX - 1;
/// The window handle is unknown, closed, or not owned by the caller.
pub const ERR_BAD_WINDOW: u32 = u32::MAX - 2;
/// A window command has bad dimensions, title length, or no free slot.
pub const ERR_BAD_COMMAND: u32 = u32::MAX - 3;

/// No window event is ready.
pub const WINDOW_EVENT_NONE: u32 = 0;
/// The user asked to close the window. The app should exit or destroy it.
pub const WINDOW_EVENT_CLOSE: u32 = 1;
/// Largest title length accepted by the window server, in bytes.
pub const WINDOW_TITLE_MAX: u32 = 31;

#[cfg(target_arch = "riscv32")]
fn call(number: u32, a0: u32, a1: u32, a2: u32) -> u32 {
    let mut result = a0;
    // SAFETY: the kernel preserves all registers except a0 and advances sepc
    // past the ecall instruction.
    unsafe {
        core::arch::asm!(
            "ecall",
            in("a7") number,
            in("a1") a1,
            in("a2") a2,
            inlateout("a0") result,
            options(nostack)
        );
    }
    result
}

/// Write bytes to the console through the kernel. Returns the byte count, or
/// `ERR_BAD_BUFFER` if the buffer is not readable user memory.
#[cfg(target_arch = "riscv32")]
pub fn console_write(bytes: &[u8]) -> u32 {
    call(CONSOLE_WRITE, bytes.as_ptr() as u32, bytes.len() as u32, 0)
}

/// Yield the CPU to the next runnable process.
#[cfg(target_arch = "riscv32")]
pub fn yield_now() -> u32 {
    call(YIELD, 0, 0, 0)
}

/// Exit the current process with `code`. Does not return.
#[cfg(target_arch = "riscv32")]
pub fn exit(code: u32) -> ! {
    let _ = call(EXIT, code, 0, 0);
    loop {
        core::hint::spin_loop();
    }
}

/// Submit a draw list made of 32-bit words. Returns a `draw::status` code, or
/// a syscall error for a bad user buffer or buffer over the kernel limit.
#[cfg(target_arch = "riscv32")]
pub fn draw_submit(words: &[u32]) -> u32 {
    call(
        DRAW_SUBMIT,
        words.as_ptr() as u32,
        (words.len() * 4) as u32,
        0,
    )
}

/// Create a window with a private client surface. Returns the window handle,
/// or a negative syscall error.
#[cfg(target_arch = "riscv32")]
pub fn window_create(width: u16, height: u16, title: &[u8]) -> u32 {
    call(
        WINDOW_CREATE,
        ((height as u32) << 16) | width as u32,
        title.as_ptr() as u32,
        title.len() as u32,
    )
}

/// Set the window title. Returns 0 or a negative syscall error.
#[cfg(target_arch = "riscv32")]
pub fn window_set_title(handle: u32, title: &[u8]) -> u32 {
    call(
        WINDOW_SET_TITLE,
        handle,
        title.as_ptr() as u32,
        title.len() as u32,
    )
}

/// Composite and present the screen. Returns 0 or a negative syscall error.
#[cfg(target_arch = "riscv32")]
pub fn window_present(handle: u32) -> u32 {
    call(WINDOW_PRESENT, handle, 0, 0)
}

/// Pop the next window event: 0, a `WINDOW_EVENT_*` value, or an error.
#[cfg(target_arch = "riscv32")]
pub fn window_get_event(handle: u32) -> u32 {
    call(WINDOW_GET_EVENT, handle, 0, 0)
}

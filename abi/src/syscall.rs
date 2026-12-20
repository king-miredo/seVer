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

/// The user buffer is not readable or the range overflows.
pub const ERR_BAD_BUFFER: u32 = u32::MAX;
/// The syscall number is unknown.
pub const ERR_BAD_NUMBER: u32 = u32::MAX - 1;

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

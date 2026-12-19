//! Minimal runtime for seVer programs.
//!
//! Call `sver_rt::entry!();` in the program crate and define:
//!
//! ```ignore
//! #[unsafe(no_mangle)]
//! pub extern "C" fn sver_main() -> ! { ... }
//! ```
//!
//! The runtime sets up a stack, clears `.bss`, calls `sver_main`, and halts
//! with code 1 and a message on panic.

#![no_std]

/// Size of the program stack in bytes.
pub const STACK_SIZE: usize = 16 * 1024;

/// Pull the runtime into the link. The linker script sets `ENTRY(_start)`.
#[macro_export]
macro_rules! entry {
    () => {
        const _: extern "C" fn() -> ! = $crate::_start;
    };
}

#[cfg(target_arch = "riscv32")]
mod imp {
    use core::arch::naked_asm;

    #[unsafe(link_section = ".bss.stack")]
    static STACK: [u8; super::STACK_SIZE] = [0; super::STACK_SIZE];

    /// Set `sp` to the top of the stack, clear `.bss`, then call `sver_main`.
    /// This must run before any compiler-generated function prologue uses `sp`.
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
            stack_size = const super::STACK_SIZE,
            main = sym sver_main,
        );
    }

    unsafe extern "C" {
        fn sver_main() -> !;
    }

    #[panic_handler]
    fn panic(_info: &core::panic::PanicInfo) -> ! {
        sver_abi::console::write_str("panic\n");
        sver_abi::halt(1)
    }
}

#[cfg(target_arch = "riscv32")]
pub use imp::_start;

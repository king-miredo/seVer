//! seVer virtual machine core.
//!
//! RV32IM interpreter with supervisor and user modes, Sv32 paging, a timer,
//! a text console, a halt device and a 1-bit framebuffer display. The memory
//! map lives in `sver-abi`.

mod bus;
mod cpu;
mod machine;
mod mmu;

pub use bus::{
    Bus, BusError, Console, DEFAULT_DISPLAY_HEIGHT, DEFAULT_DISPLAY_WIDTH, DEFAULT_RAM_SIZE,
    Display,
};
pub use cpu::{Cpu, Privilege, Trap, cause};
pub use machine::{LoadError, Machine, RunResult};
pub use sver_abi::{
    CONSOLE_ADDR, DISPLAY_BASE, DISPLAY_HEIGHT, DISPLAY_PRESENT, DISPLAY_WIDTH, FRAMEBUFFER_BASE,
    HALT_ADDR, RAM_BASE, TIMER_BASE, TIMER_MTIMECMP_HI, TIMER_MTIMECMP_LO, TIMER_MTIME_HI,
    TIMER_MTIME_LO,
};

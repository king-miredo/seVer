//! seVer virtual machine core.
//!
//! RV32IM interpreter with supervisor and user modes, Sv32 paging, a timer,
//! a text console, a halt device and a framebuffer display with a 16-level
//! gray default mode (optional 32-bit color). The memory map lives in
//! `sver-abi`.

mod bus;
mod cpu;
mod engine;
mod files;
mod font;
mod hostnet;
mod machine;
mod mmu;

pub use bus::{
    Bus, BusError, Console, DEFAULT_DISPLAY_HEIGHT, DEFAULT_DISPLAY_WIDTH, Display, DisplayMode,
};
pub use cpu::{Cpu, Privilege, Trap, cause};
pub use files::{DirEntry, FileDecision, FileError, FileGuard, FileKind, FileStat, HostFiles};
pub use font::{glyph_cells, text_cells};
pub use hostnet::{HostNet, NetDecision, NetError, NetGuard, NetStatus};
pub use machine::{DebugEvent, LoadError, Machine, RunResult};
pub use sver_abi::{
    CONSOLE_ADDR, DEFAULT_RAM_SIZE, DISPLAY_BASE, DISPLAY_HEIGHT, DISPLAY_MODE, DISPLAY_MODE_COLOR,
    DISPLAY_MODE_GRAY, DISPLAY_PRESENT, DISPLAY_RAMP, DISPLAY_RAMP_ENTRIES, DISPLAY_SCALE,
    DISPLAY_SIZE_SET, DISPLAY_WIDTH, FRAMEBUFFER_BASE, HALT_ADDR, HOST_BOOT_HEIGHT, HOST_BOOT_MODE,
    HOST_BOOT_MODE_COLOR, HOST_BOOT_MODE_GRAY, HOST_BOOT_MODE_NONE, HOST_BOOT_SCALE,
    HOST_BOOT_WIDTH, HOST_DISPLAY_HEIGHT, HOST_DISPLAY_WIDTH, MAX_RAM_SIZE, RAM_BASE,
    RAM_SIZE_ADDR, TIMER_BASE, TIMER_MTIME_HI, TIMER_MTIME_LO, TIMER_MTIMECMP_HI,
    TIMER_MTIMECMP_LO, WALL_CLOCK_BASE, WALL_CLOCK_MILLIS_HI, WALL_CLOCK_MILLIS_LO,
    WALL_CLOCK_OFFSET_MIN, WALL_CLOCK_REGS_END, WALL_CLOCK_SECONDS_HI, WALL_CLOCK_SECONDS_LO,
};
pub use sver_abi::{app, clip, draw, file, info, input, net, settings, syscall, ui};

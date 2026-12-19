//! seVer virtual machine core.
//!
//! Pass 1: an RV32I interpreter with RAM, a text console and a halt device.

mod bus;
mod cpu;
mod machine;

pub use bus::{Bus, BusError, CONSOLE_ADDR, Console, DEFAULT_RAM_SIZE, HALT_ADDR, RAM_BASE};
pub use cpu::{Cpu, Trap};
pub use machine::{LoadError, Machine, RunResult};

//! Guest CPU busy accounting for the text info API.
//!
//! `cpu.busy_ms` is the host time since boot minus the time the kernel spent
//! in its idle loop (`wfi` with no runnable process). The host millisecond
//! clock is the time base, so fixed clockspeed pacing counts as busy: a
//! process is runnable even while the runner sleeps to hold the rate.

use core::cell::UnsafeCell;

use crate::settings;

struct CpuState {
    boot_ms: u64,
    idle_ms: u64,
    idle: bool,
    idle_since: u64,
}

struct CpuCell(UnsafeCell<CpuState>);

// SAFETY: the kernel has one core. The state is set at boot, in the idle loop
// and in the timer handler with supervisor interrupts disabled.
unsafe impl Sync for CpuCell {}

static CPU: CpuCell = CpuCell(UnsafeCell::new(CpuState {
    boot_ms: 0,
    idle_ms: 0,
    idle: false,
    idle_since: 0,
}));

fn state() -> &'static mut CpuState {
    unsafe { &mut *CPU.0.get() }
}

/// Record the boot time and clear the idle totals.
pub(crate) fn init() {
    let cpu = state();
    cpu.boot_ms = settings::now_millis();
    cpu.idle_ms = 0;
    cpu.idle = false;
    cpu.idle_since = 0;
}

/// Mark the start of an idle span. Called in the idle loop before `wfi`.
pub(crate) fn enter_idle() {
    let cpu = state();
    if !cpu.idle {
        cpu.idle = true;
        cpu.idle_since = settings::now_millis().max(cpu.boot_ms);
    }
}

/// Finish an idle span when a timer trap switches from the idle loop to a
/// runnable process.
pub(crate) fn leave_idle() {
    let cpu = state();
    if cpu.idle {
        let now = settings::now_millis();
        cpu.idle_ms = cpu
            .idle_ms
            .saturating_add(now.saturating_sub(cpu.idle_since));
        cpu.idle = false;
        cpu.idle_since = 0;
    }
}

/// Host milliseconds the guest CPU was not idle since boot.
pub(crate) fn busy_ms() -> u64 {
    let cpu = state();
    let now = settings::now_millis();
    let elapsed = now.saturating_sub(cpu.boot_ms);
    let idle = if cpu.idle {
        cpu.idle_ms
            .saturating_add(now.saturating_sub(cpu.idle_since))
    } else {
        cpu.idle_ms
    };
    elapsed.saturating_sub(idle)
}

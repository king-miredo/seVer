use std::fmt;

use sver_abi::RAM_BASE;

use crate::bus::{Bus, Console, DEFAULT_DISPLAY_HEIGHT, DEFAULT_DISPLAY_WIDTH};
use crate::cpu::{Cpu, Privilege, StepOutcome, Trap, cause};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadError {
    TooLarge { size: usize, ram: usize },
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::TooLarge { size, ram } => {
                write!(f, "program is {size} bytes, but RAM is only {ram} bytes")
            }
        }
    }
}

impl std::error::Error for LoadError {}

/// Why `Machine::run` returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunResult {
    /// A store to the halt register stopped the machine.
    Halted { code: u8, steps: u64 },
    /// A store to the present register made a new frame ready.
    Presented { steps: u64 },
    /// A store to the UI doorbell asked the host to service the UI channel.
    UiWake { steps: u64 },
    /// The CPU ran `wfi` with no interrupt pending and stopped. The host waits
    /// for input or other work and then calls `run` again.
    Idle { steps: u64 },
    /// The step budget for this call ran out.
    StepLimit { steps: u64 },
    /// A debug breakpoint matched the virtual PC before this instruction.
    Breakpoint { pc: u32, steps: u64 },
}

/// A debug trace event from guest execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugEvent {
    /// A user-mode `ecall` entered supervisor mode.
    Syscall {
        satp: u32,
        pc: u32,
        number: u32,
        args: [u32; 4],
    },
    /// An `sret` returned from supervisor mode to user mode.
    SyscallReturn { satp: u32, result: u32 },
}

/// A CPU plus its bus. The CPU resets in supervisor mode at `RAM_BASE`.
pub struct Machine {
    pub cpu: Cpu,
    pub bus: Bus,
    user_steps: u64,
    kernel_steps: u64,
}

impl Machine {
    pub fn new(ram_size: usize) -> Self {
        Self::with_console(ram_size, Box::new(Vec::new()))
    }

    pub fn with_console(ram_size: usize, console: Box<dyn Console>) -> Self {
        Self::with_display(
            ram_size,
            console,
            DEFAULT_DISPLAY_WIDTH,
            DEFAULT_DISPLAY_HEIGHT,
        )
    }

    /// A machine with a framebuffer of `width` x `height` pixels.
    pub fn with_display(
        ram_size: usize,
        console: Box<dyn Console>,
        width: usize,
        height: usize,
    ) -> Self {
        Self {
            cpu: Cpu::new(RAM_BASE),
            bus: Bus::with_display(ram_size, console, width, height),
            user_steps: 0,
            kernel_steps: 0,
        }
    }

    /// Guest instructions run in user mode since boot.
    pub fn user_steps(&self) -> u64 {
        self.user_steps
    }

    /// Guest instructions run in supervisor mode since boot.
    pub fn kernel_steps(&self) -> u64 {
        self.kernel_steps
    }

    /// Load a flat binary image at `RAM_BASE`.
    pub fn load_flat(&mut self, image: &[u8]) -> Result<(), LoadError> {
        let ram = self.bus.ram_size();
        if image.len() > ram {
            return Err(LoadError::TooLarge {
                size: image.len(),
                ram,
            });
        }
        self.bus
            .load(RAM_BASE, image)
            .expect("image fits in RAM after the size check");
        Ok(())
    }

    /// Run with debugger support: stop before a virtual PC in `breakpoints`,
    /// and optionally report user syscalls and their return values.
    ///
    /// Breakpoint checks happen before an instruction executes. A breakpoint
    /// at the current PC returns immediately; step past it with a one-step
    /// call and no breakpoints.
    pub fn run_debug<F>(
        &mut self,
        max_steps: u64,
        breakpoints: &[u32],
        trace_syscalls: bool,
        on_event: &mut F,
    ) -> Result<RunResult, Trap>
    where
        F: FnMut(DebugEvent),
    {
        let mut steps = 0;
        loop {
            if let Some(code) = self.bus.halted() {
                return Ok(RunResult::Halted { code, steps });
            }
            if steps >= max_steps {
                return Ok(RunResult::StepLimit { steps });
            }
            if breakpoints.contains(&self.cpu.pc) {
                return Ok(RunResult::Breakpoint {
                    pc: self.cpu.pc,
                    steps,
                });
            }
            if let Some(code) = self.cpu.pending_interrupt(&self.bus) {
                let trap = Trap {
                    scause: cause::INTERRUPT_BIT | code,
                    pc: self.cpu.pc,
                    tval: 0,
                };
                if !self.cpu.enter_trap(trap, true) {
                    return Err(trap);
                }
                continue;
            }
            let was_supervisor = self.cpu.privilege == Privilege::Supervisor;
            match self.cpu.step(&mut self.bus) {
                Ok(outcome) => {
                    steps += 1;
                    self.bus.tick();
                    if trace_syscalls && was_supervisor && self.cpu.privilege == Privilege::User {
                        on_event(DebugEvent::SyscallReturn {
                            satp: self.cpu.satp(),
                            result: self.cpu.reg(10),
                        });
                    }
                    if self.bus.take_frame() {
                        return Ok(RunResult::Presented { steps });
                    }
                    if self.bus.take_ui_wake() {
                        return Ok(RunResult::UiWake { steps });
                    }
                    if outcome == StepOutcome::Wait {
                        return Ok(RunResult::Idle { steps });
                    }
                }
                Err(exception) => {
                    steps += 1;
                    if trace_syscalls && exception.cause == cause::ECALL_FROM_U {
                        on_event(DebugEvent::Syscall {
                            satp: self.cpu.satp(),
                            pc: self.cpu.pc,
                            number: self.cpu.reg(17),
                            args: [
                                self.cpu.reg(10),
                                self.cpu.reg(11),
                                self.cpu.reg(12),
                                self.cpu.reg(13),
                            ],
                        });
                    }
                    let trap = Trap {
                        scause: exception.cause,
                        pc: self.cpu.pc,
                        tval: exception.tval,
                    };
                    if !self.cpu.enter_trap(trap, false) {
                        return Err(trap);
                    }
                }
            }
        }
    }

    /// Run until a present, a halt, an unhandled trap, or `max_steps`
    /// instructions.
    ///
    /// A trap goes to the guest handler at `stvec`. If `stvec` has no base
    /// address, the trap is unhandled and comes back to the host as `Err`.
    /// `steps` in the result counts the instructions run by this call only.
    pub fn run(&mut self, max_steps: u64) -> Result<RunResult, Trap> {
        let mut steps = 0;
        let mut user_steps = self.user_steps;
        let mut kernel_steps = self.kernel_steps;
        loop {
            if let Some(code) = self.bus.halted() {
                self.user_steps = user_steps;
                self.kernel_steps = kernel_steps;
                return Ok(RunResult::Halted { code, steps });
            }
            if steps >= max_steps {
                self.user_steps = user_steps;
                self.kernel_steps = kernel_steps;
                return Ok(RunResult::StepLimit { steps });
            }
            if let Some(code) = self.cpu.pending_interrupt(&self.bus) {
                let trap = Trap {
                    scause: cause::INTERRUPT_BIT | code,
                    pc: self.cpu.pc,
                    tval: 0,
                };
                if !self.cpu.enter_trap(trap, true) {
                    self.user_steps = user_steps;
                    self.kernel_steps = kernel_steps;
                    return Err(trap);
                }
                continue;
            }
            let in_user = self.cpu.privilege == Privilege::User;
            if in_user {
                user_steps += 1;
            } else {
                kernel_steps += 1;
            }
            match self.cpu.step(&mut self.bus) {
                Ok(outcome) => {
                    steps += 1;
                    self.bus.tick();
                    if self.bus.take_frame() {
                        self.user_steps = user_steps;
                        self.kernel_steps = kernel_steps;
                        return Ok(RunResult::Presented { steps });
                    }
                    if self.bus.take_ui_wake() {
                        self.user_steps = user_steps;
                        self.kernel_steps = kernel_steps;
                        return Ok(RunResult::UiWake { steps });
                    }
                    if outcome == StepOutcome::Wait {
                        self.user_steps = user_steps;
                        self.kernel_steps = kernel_steps;
                        return Ok(RunResult::Idle { steps });
                    }
                }
                Err(exception) => {
                    steps += 1;
                    let trap = Trap {
                        scause: exception.cause,
                        pc: self.cpu.pc,
                        tval: exception.tval,
                    };
                    if !self.cpu.enter_trap(trap, false) {
                        self.user_steps = user_steps;
                        self.kernel_steps = kernel_steps;
                        return Err(trap);
                    }
                }
            }
        }
    }
}

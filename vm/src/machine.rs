use std::fmt;

use sver_abi::RAM_BASE;

use crate::bus::{Bus, Console, DEFAULT_DISPLAY_HEIGHT, DEFAULT_DISPLAY_WIDTH};
use crate::cpu::{Cpu, Trap, cause};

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
    /// The step budget for this call ran out.
    StepLimit { steps: u64 },
}

/// A CPU plus its bus. The CPU resets in supervisor mode at `RAM_BASE`.
pub struct Machine {
    pub cpu: Cpu,
    pub bus: Bus,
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
        }
    }

    /// Load a flat binary image at `RAM_BASE`.
    pub fn load_flat(&mut self, image: &[u8]) -> Result<(), LoadError> {
        let ram = self.bus.ram().len();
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

    /// Run until a present, a halt, an unhandled trap, or `max_steps`
    /// instructions.
    ///
    /// A trap goes to the guest handler at `stvec`. If `stvec` has no base
    /// address, the trap is unhandled and comes back to the host as `Err`.
    /// `steps` in the result counts the instructions run by this call only.
    pub fn run(&mut self, max_steps: u64) -> Result<RunResult, Trap> {
        let mut steps = 0;
        loop {
            if let Some(code) = self.bus.halted() {
                return Ok(RunResult::Halted { code, steps });
            }
            if steps >= max_steps {
                return Ok(RunResult::StepLimit { steps });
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
            match self.cpu.step(&mut self.bus) {
                Ok(()) => {
                    steps += 1;
                    self.bus.tick();
                    if self.bus.take_frame() {
                        return Ok(RunResult::Presented { steps });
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
                        return Err(trap);
                    }
                }
            }
        }
    }
}

use std::fmt;

use crate::bus::{Bus, Console, RAM_BASE};
use crate::cpu::{Cpu, Trap};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunResult {
    Halted { code: u8, steps: u64 },
    StepLimit { steps: u64 },
}

/// A CPU plus its bus. The CPU starts at `RAM_BASE`.
pub struct Machine {
    pub cpu: Cpu,
    pub bus: Bus,
}

impl Machine {
    pub fn new(ram_size: usize) -> Self {
        Self::with_console(ram_size, Box::new(Vec::new()))
    }

    pub fn with_console(ram_size: usize, console: Box<dyn Console>) -> Self {
        Self {
            cpu: Cpu::new(RAM_BASE),
            bus: Bus::with_console(ram_size, console),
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

    /// Run until a halt store, a trap, or `max_steps` instructions.
    pub fn run(&mut self, max_steps: u64) -> Result<RunResult, Trap> {
        let mut steps = 0;
        loop {
            if let Some(code) = self.bus.halted() {
                return Ok(RunResult::Halted { code, steps });
            }
            if steps >= max_steps {
                return Ok(RunResult::StepLimit { steps });
            }
            self.cpu.step(&mut self.bus)?;
            steps += 1;
        }
    }
}

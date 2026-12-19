use std::fmt;

/// RAM starts here and grows up.
pub const RAM_BASE: u32 = 0x8000_0000;
/// Default RAM size: 16 MB.
pub const DEFAULT_RAM_SIZE: usize = 16 * 1024 * 1024;
/// A store to this address writes the low byte to the console.
pub const CONSOLE_ADDR: u32 = 0x1000_0000;
/// A store to this address stops the machine. The low byte is the exit code.
pub const HALT_ADDR: u32 = 0x1000_0004;

/// Where console bytes go. The runner prints them to stdout.
pub trait Console {
    fn put_byte(&mut self, byte: u8);
}

impl Console for Vec<u8> {
    fn put_byte(&mut self, byte: u8) {
        self.push(byte);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusError {
    OutOfRange { addr: u32 },
}

impl fmt::Display for BusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BusError::OutOfRange { addr } => write!(f, "address 0x{addr:08x} is not mapped"),
        }
    }
}

impl std::error::Error for BusError {}

/// Memory and memory-mapped devices. All accesses are little-endian.
pub struct Bus {
    ram: Vec<u8>,
    console: Box<dyn Console>,
    halted: Option<u8>,
}

impl Bus {
    pub fn new(ram_size: usize) -> Self {
        Self::with_console(ram_size, Box::new(Vec::new()))
    }

    pub fn with_console(ram_size: usize, console: Box<dyn Console>) -> Self {
        Self {
            ram: vec![0; ram_size],
            console,
            halted: None,
        }
    }

    pub fn ram(&self) -> &[u8] {
        &self.ram
    }

    pub fn ram_mut(&mut self) -> &mut [u8] {
        &mut self.ram
    }

    /// Exit code set by a store to `HALT_ADDR`, if the machine has halted.
    pub fn halted(&self) -> Option<u8> {
        self.halted
    }

    /// Copy `data` into RAM at `addr`.
    pub fn load(&mut self, addr: u32, data: &[u8]) -> Result<(), BusError> {
        let offset = self.ram_offset(addr, data.len())?;
        self.ram[offset..offset + data.len()].copy_from_slice(data);
        Ok(())
    }

    fn ram_offset(&self, addr: u32, len: usize) -> Result<usize, BusError> {
        if addr < RAM_BASE {
            return Err(BusError::OutOfRange { addr });
        }
        let offset = (addr - RAM_BASE) as usize;
        match offset.checked_add(len) {
            Some(end) if end <= self.ram.len() => Ok(offset),
            _ => Err(BusError::OutOfRange { addr }),
        }
    }

    pub fn read8(&self, addr: u32) -> Result<u8, BusError> {
        if addr == CONSOLE_ADDR || addr == HALT_ADDR {
            return Ok(0);
        }
        let offset = self.ram_offset(addr, 1)?;
        Ok(self.ram[offset])
    }

    pub fn read16(&self, addr: u32) -> Result<u16, BusError> {
        if addr == CONSOLE_ADDR || addr == HALT_ADDR {
            return Ok(0);
        }
        let offset = self.ram_offset(addr, 2)?;
        Ok(u16::from_le_bytes([
            self.ram[offset],
            self.ram[offset + 1],
        ]))
    }

    pub fn read32(&self, addr: u32) -> Result<u32, BusError> {
        if addr == CONSOLE_ADDR || addr == HALT_ADDR {
            return Ok(0);
        }
        let offset = self.ram_offset(addr, 4)?;
        Ok(u32::from_le_bytes([
            self.ram[offset],
            self.ram[offset + 1],
            self.ram[offset + 2],
            self.ram[offset + 3],
        ]))
    }

    pub fn write8(&mut self, addr: u32, value: u8) -> Result<(), BusError> {
        match addr {
            CONSOLE_ADDR => {
                self.console.put_byte(value);
                Ok(())
            }
            HALT_ADDR => {
                self.halted = Some(value);
                Ok(())
            }
            _ => {
                let offset = self.ram_offset(addr, 1)?;
                self.ram[offset] = value;
                Ok(())
            }
        }
    }

    pub fn write16(&mut self, addr: u32, value: u16) -> Result<(), BusError> {
        if addr == CONSOLE_ADDR || addr == HALT_ADDR {
            return self.write8(addr, value as u8);
        }
        let offset = self.ram_offset(addr, 2)?;
        self.ram[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        Ok(())
    }

    pub fn write32(&mut self, addr: u32, value: u32) -> Result<(), BusError> {
        if addr == CONSOLE_ADDR || addr == HALT_ADDR {
            return self.write8(addr, value as u8);
        }
        let offset = self.ram_offset(addr, 4)?;
        self.ram[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        Ok(())
    }
}

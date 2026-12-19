use std::fmt;

use sver_abi::display::{bit_mask, byte_offset, stride};
use sver_abi::{
    CONSOLE_ADDR, DISPLAY_BASE, DISPLAY_HEIGHT, DISPLAY_PRESENT, DISPLAY_WIDTH, FRAMEBUFFER_BASE,
    HALT_ADDR, RAM_BASE, TIMER_BASE, TIMER_MTIMECMP_HI, TIMER_MTIMECMP_LO, TIMER_MTIME_HI,
    TIMER_MTIME_LO,
};

/// Default RAM size: 16 MB.
pub const DEFAULT_RAM_SIZE: usize = 16 * 1024 * 1024;
/// Default framebuffer width in pixels.
pub const DEFAULT_DISPLAY_WIDTH: usize = 640;
/// Default framebuffer height in pixels.
pub const DEFAULT_DISPLAY_HEIGHT: usize = 360;

/// End of the display register block.
const DISPLAY_REGS_END: u32 = DISPLAY_BASE + 12;
/// End of the timer register block.
const TIMER_REGS_END: u32 = TIMER_BASE + 16;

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
    /// No device or RAM is mapped at this address.
    OutOfRange { addr: u32 },
    /// A device is mapped at this address, but not with this access width.
    BadAccess { addr: u32 },
}

impl fmt::Display for BusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BusError::OutOfRange { addr } => write!(f, "address 0x{addr:08x} is not mapped"),
            BusError::BadAccess { addr } => write!(f, "invalid access to 0x{addr:08x}"),
        }
    }
}

impl std::error::Error for BusError {}

/// A 1-bit framebuffer. 1 is white, 0 is black.
#[derive(Debug, Clone)]
pub struct Display {
    width: u32,
    height: u32,
    frame: Vec<u8>,
    presents: u64,
}

impl Display {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width: width as u32,
            height: height as u32,
            frame: vec![0; stride(width) * height],
            presents: 0,
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Bytes per row: `(width + 7) / 8`.
    pub fn stride(&self) -> usize {
        stride(self.width as usize)
    }

    /// The raw framebuffer bytes.
    pub fn frame(&self) -> &[u8] {
        &self.frame
    }

    /// Number of present stores so far.
    pub fn presents(&self) -> u64 {
        self.presents
    }

    /// True when the pixel at `(x, y)` is white. Out-of-bounds pixels are black.
    pub fn pixel(&self, x: usize, y: usize) -> bool {
        if x >= self.width as usize || y >= self.height as usize {
            return false;
        }
        let offset = byte_offset(self.stride(), x, y);
        self.frame[offset] & bit_mask(x) != 0
    }
}

/// A 64-bit step counter and compare value. The timer interrupt is pending
/// while `mtime >= mtimecmp`.
#[derive(Debug, Clone, Copy)]
struct Timer {
    mtime: u64,
    mtimecmp: u64,
}

impl Timer {
    fn new() -> Self {
        Self {
            mtime: 0,
            mtimecmp: u64::MAX,
        }
    }
}

/// Memory and memory-mapped devices. All accesses are little-endian.
///
/// Device rules:
/// - Console: 8-bit access at `CONSOLE_ADDR`.
/// - Halt and present: 32-bit access at their address.
/// - Display width and height: 32-bit read at their address.
/// - Timer registers: 32-bit access at their address. `mtime` is read-only.
/// - Framebuffer and RAM: 8, 16 or 32-bit access at any alignment.
/// - Any other access to a device register, or any access to an unmapped
///   address, is an error.
pub struct Bus {
    ram: Vec<u8>,
    console: Box<dyn Console>,
    halted: Option<u8>,
    display: Display,
    frame_pending: bool,
    timer: Timer,
}

impl Bus {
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

    pub fn with_display(
        ram_size: usize,
        console: Box<dyn Console>,
        width: usize,
        height: usize,
    ) -> Self {
        Self {
            ram: vec![0; ram_size],
            console,
            halted: None,
            display: Display::new(width, height),
            frame_pending: false,
            timer: Timer::new(),
        }
    }

    pub fn ram(&self) -> &[u8] {
        &self.ram
    }

    pub fn ram_mut(&mut self) -> &mut [u8] {
        &mut self.ram
    }

    pub fn display(&self) -> &Display {
        &self.display
    }

    /// Exit code set by a store to `HALT_ADDR`, if the machine has halted.
    pub fn halted(&self) -> Option<u8> {
        self.halted
    }

    /// True once after a store to `DISPLAY_PRESENT`.
    pub fn take_frame(&mut self) -> bool {
        std::mem::take(&mut self.frame_pending)
    }

    /// Advance the timer by one tick. The VM calls this after each instruction.
    pub fn tick(&mut self) {
        self.timer.mtime = self.timer.mtime.wrapping_add(1);
    }

    /// True while the timer interrupt should be pending (`mtime >= mtimecmp`).
    pub fn timer_pending(&self) -> bool {
        self.timer.mtime >= self.timer.mtimecmp
    }

    /// Copy `data` into RAM at `addr`.
    pub fn load(&mut self, addr: u32, data: &[u8]) -> Result<(), BusError> {
        let offset = self.ram_offset(addr, data.len())?;
        self.ram[offset..offset + data.len()].copy_from_slice(data);
        Ok(())
    }

    /// Read a 32-bit word from RAM only. Page table walks use this.
    pub fn read_ram32(&self, addr: u32) -> Result<u32, BusError> {
        let offset = self.ram_offset(addr, 4)?;
        Ok(u32::from_le_bytes([
            self.ram[offset],
            self.ram[offset + 1],
            self.ram[offset + 2],
            self.ram[offset + 3],
        ]))
    }

    /// Write a 32-bit word to RAM only. Page table walks use this.
    pub fn write_ram32(&mut self, addr: u32, value: u32) -> Result<(), BusError> {
        let offset = self.ram_offset(addr, 4)?;
        self.ram[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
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

    fn fb_offset(&self, addr: u32, len: usize) -> Option<usize> {
        if addr < FRAMEBUFFER_BASE {
            return None;
        }
        let offset = (addr - FRAMEBUFFER_BASE) as usize;
        match offset.checked_add(len) {
            Some(end) if end <= self.display.frame.len() => Some(offset),
            _ => None,
        }
    }

    fn in_display_regs(addr: u32) -> bool {
        (DISPLAY_BASE..DISPLAY_REGS_END).contains(&addr)
    }

    fn in_timer_regs(addr: u32) -> bool {
        (TIMER_BASE..TIMER_REGS_END).contains(&addr)
    }

    fn is_device(addr: u32) -> bool {
        addr == CONSOLE_ADDR
            || addr == HALT_ADDR
            || Self::in_display_regs(addr)
            || Self::in_timer_regs(addr)
    }

    pub fn read8(&self, addr: u32) -> Result<u8, BusError> {
        match addr {
            CONSOLE_ADDR => Ok(0),
            HALT_ADDR => Err(BusError::BadAccess { addr }),
            _ if Self::in_display_regs(addr) || Self::in_timer_regs(addr) => {
                Err(BusError::BadAccess { addr })
            }
            _ => {
                if let Some(offset) = self.fb_offset(addr, 1) {
                    return Ok(self.display.frame[offset]);
                }
                let offset = self.ram_offset(addr, 1)?;
                Ok(self.ram[offset])
            }
        }
    }

    pub fn read16(&self, addr: u32) -> Result<u16, BusError> {
        if Self::is_device(addr) {
            return Err(BusError::BadAccess { addr });
        }
        if let Some(offset) = self.fb_offset(addr, 2) {
            return Ok(u16::from_le_bytes([
                self.display.frame[offset],
                self.display.frame[offset + 1],
            ]));
        }
        let offset = self.ram_offset(addr, 2)?;
        Ok(u16::from_le_bytes([
            self.ram[offset],
            self.ram[offset + 1],
        ]))
    }

    pub fn read32(&self, addr: u32) -> Result<u32, BusError> {
        match addr {
            CONSOLE_ADDR => Err(BusError::BadAccess { addr }),
            HALT_ADDR | DISPLAY_PRESENT => Ok(0),
            DISPLAY_WIDTH => Ok(self.display.width),
            DISPLAY_HEIGHT => Ok(self.display.height),
            _ if Self::in_display_regs(addr) => Err(BusError::BadAccess { addr }),
            TIMER_MTIME_LO => Ok(self.timer.mtime as u32),
            TIMER_MTIME_HI => Ok((self.timer.mtime >> 32) as u32),
            TIMER_MTIMECMP_LO => Ok(self.timer.mtimecmp as u32),
            TIMER_MTIMECMP_HI => Ok((self.timer.mtimecmp >> 32) as u32),
            _ if Self::in_timer_regs(addr) => Err(BusError::BadAccess { addr }),
            _ => {
                if let Some(offset) = self.fb_offset(addr, 4) {
                    return Ok(u32::from_le_bytes([
                        self.display.frame[offset],
                        self.display.frame[offset + 1],
                        self.display.frame[offset + 2],
                        self.display.frame[offset + 3],
                    ]));
                }
                let offset = self.ram_offset(addr, 4)?;
                Ok(u32::from_le_bytes([
                    self.ram[offset],
                    self.ram[offset + 1],
                    self.ram[offset + 2],
                    self.ram[offset + 3],
                ]))
            }
        }
    }

    pub fn write8(&mut self, addr: u32, value: u8) -> Result<(), BusError> {
        match addr {
            CONSOLE_ADDR => {
                self.console.put_byte(value);
                Ok(())
            }
            HALT_ADDR => Err(BusError::BadAccess { addr }),
            _ if Self::in_display_regs(addr) || Self::in_timer_regs(addr) => {
                Err(BusError::BadAccess { addr })
            }
            _ => {
                if let Some(offset) = self.fb_offset(addr, 1) {
                    self.display.frame[offset] = value;
                    return Ok(());
                }
                let offset = self.ram_offset(addr, 1)?;
                self.ram[offset] = value;
                Ok(())
            }
        }
    }

    pub fn write16(&mut self, addr: u32, value: u16) -> Result<(), BusError> {
        if Self::is_device(addr) {
            return Err(BusError::BadAccess { addr });
        }
        let bytes = value.to_le_bytes();
        if let Some(offset) = self.fb_offset(addr, 2) {
            self.display.frame[offset..offset + 2].copy_from_slice(&bytes);
            return Ok(());
        }
        let offset = self.ram_offset(addr, 2)?;
        self.ram[offset..offset + 2].copy_from_slice(&bytes);
        Ok(())
    }

    pub fn write32(&mut self, addr: u32, value: u32) -> Result<(), BusError> {
        match addr {
            CONSOLE_ADDR => Err(BusError::BadAccess { addr }),
            HALT_ADDR => {
                self.halted = Some(value as u8);
                Ok(())
            }
            DISPLAY_PRESENT => {
                self.display.presents = self.display.presents.wrapping_add(1);
                self.frame_pending = true;
                Ok(())
            }
            DISPLAY_WIDTH | DISPLAY_HEIGHT => Err(BusError::BadAccess { addr }),
            _ if Self::in_display_regs(addr) => Err(BusError::BadAccess { addr }),
            TIMER_MTIME_LO | TIMER_MTIME_HI => Err(BusError::BadAccess { addr }),
            TIMER_MTIMECMP_LO => {
                self.timer.mtimecmp =
                    (self.timer.mtimecmp & 0xffff_ffff_0000_0000) | u64::from(value);
                Ok(())
            }
            TIMER_MTIMECMP_HI => {
                self.timer.mtimecmp =
                    (self.timer.mtimecmp & 0x0000_0000_ffff_ffff) | (u64::from(value) << 32);
                Ok(())
            }
            _ if Self::in_timer_regs(addr) => Err(BusError::BadAccess { addr }),
            _ => {
                let bytes = value.to_le_bytes();
                if let Some(offset) = self.fb_offset(addr, 4) {
                    self.display.frame[offset..offset + 4].copy_from_slice(&bytes);
                    return Ok(());
                }
                let offset = self.ram_offset(addr, 4)?;
                self.ram[offset..offset + 4].copy_from_slice(&bytes);
                Ok(())
            }
        }
    }
}

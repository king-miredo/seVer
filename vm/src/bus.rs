use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;

use sver_abi::display::{color_byte_offset, color_stride, gray_byte_offset, gray_stride};
use sver_abi::draw::{
    DRAW_GO, DRAW_LIST_ADDR, DRAW_LIST_LEN, DRAW_REGS_END, DRAW_STATUS, MAX_LIST_LEN,
    NO_SURFACE, SURFACE_CMD, SURFACE_CREATE, SURFACE_DESTROY, SURFACE_H, SURFACE_HANDLE,
    SURFACE_W, status as draw_status,
};
use sver_abi::input::{
    INPUT_REGS_END, KEY_EVENT, MOUSE_BUTTONS, MOUSE_X, MOUSE_Y,
};
use sver_abi::{
    CONSOLE_ADDR, DISPLAY_BASE, DISPLAY_HEIGHT, DISPLAY_MODE, DISPLAY_MODE_COLOR,
    DISPLAY_MODE_GRAY, DISPLAY_PRESENT, DISPLAY_RAMP, DISPLAY_RAMP_ENTRIES, DISPLAY_WIDTH,
    FRAMEBUFFER_BASE, HALT_ADDR, MAX_RAM_SIZE, RAM_BASE, TIMER_BASE, TIMER_MTIMECMP_HI,
    TIMER_MTIMECMP_LO, TIMER_MTIME_HI, TIMER_MTIME_LO,
};

use crate::engine::DrawEngine;

/// Default framebuffer width in pixels.
pub const DEFAULT_DISPLAY_WIDTH: usize = 640;
/// Default framebuffer height in pixels.
pub const DEFAULT_DISPLAY_HEIGHT: usize = 360;

/// End of the display register block.
const DISPLAY_REGS_END: u32 = DISPLAY_RAMP + (DISPLAY_RAMP_ENTRIES as u32) * 4;
/// End of the color ramp register block.
const DISPLAY_RAMP_END: u32 = DISPLAY_REGS_END;
/// End of the timer register block.
const TIMER_REGS_END: u32 = TIMER_BASE + 16;

/// Size of one RAM page in bytes. RAM is allocated page by page on first write.
const RAM_PAGE_SIZE: usize = 4096;
/// Keyboard event queue capacity. New events are dropped when the queue is full.
const KEY_QUEUE_CAP: usize = 256;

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

/// Sparse RAM: pages are allocated on first write. Unallocated pages read as 0.
/// The page table has one pointer-sized slot per 4 KiB page, so a 2 GiB RAM
/// machine reserves only a few MiB of host metadata.
struct Ram {
    size: usize,
    pages: Vec<Option<Box<[u8; RAM_PAGE_SIZE]>>>,
}

impl Ram {
    fn new(size: usize) -> Self {
        assert!(
            size <= MAX_RAM_SIZE,
            "RAM size must be at most {MAX_RAM_SIZE} bytes"
        );
        let page_count = size.div_ceil(RAM_PAGE_SIZE);
        Self {
            size,
            pages: vec![None; page_count],
        }
    }

    fn len(&self) -> usize {
        self.size
    }

    fn read8(&self, offset: usize) -> u8 {
        let page = offset / RAM_PAGE_SIZE;
        match &self.pages[page] {
            Some(data) => data[offset % RAM_PAGE_SIZE],
            None => 0,
        }
    }

    fn write8(&mut self, offset: usize, value: u8) {
        let page = offset / RAM_PAGE_SIZE;
        let data = self.pages[page]
            .get_or_insert_with(|| Box::new([0; RAM_PAGE_SIZE]));
        data[offset % RAM_PAGE_SIZE] = value;
    }

    fn read(&self, offset: usize, len: usize) -> u32 {
        let page = offset / RAM_PAGE_SIZE;
        let in_page = offset % RAM_PAGE_SIZE;
        if in_page + len <= RAM_PAGE_SIZE {
            return match &self.pages[page] {
                Some(data) => {
                    let mut bytes = [0u8; 4];
                    bytes[..len].copy_from_slice(&data[in_page..in_page + len]);
                    u32::from_le_bytes(bytes)
                }
                None => 0,
            };
        }
        let mut value = 0u32;
        for i in 0..len {
            value |= u32::from(self.read8(offset + i)) << (8 * i);
        }
        value
    }

    fn write(&mut self, offset: usize, bytes: &[u8]) {
        let page = offset / RAM_PAGE_SIZE;
        let in_page = offset % RAM_PAGE_SIZE;
        if in_page + bytes.len() <= RAM_PAGE_SIZE {
            let data = self.pages[page]
                .get_or_insert_with(|| Box::new([0; RAM_PAGE_SIZE]));
            data[in_page..in_page + bytes.len()].copy_from_slice(bytes);
            return;
        }
        for (i, byte) in bytes.iter().enumerate() {
            self.write8(offset + i, *byte);
        }
    }

    /// Copy a byte range out of RAM. Unallocated pages read as zero.
    fn read_bytes(&self, offset: usize, out: &mut [u8]) {
        let mut written = 0;
        while written < out.len() {
            let position = offset + written;
            let page = position / RAM_PAGE_SIZE;
            let in_page = position % RAM_PAGE_SIZE;
            let take = (out.len() - written).min(RAM_PAGE_SIZE - in_page);
            match &self.pages[page] {
                Some(data) => {
                    out[written..written + take].copy_from_slice(&data[in_page..in_page + take]);
                }
                None => out[written..written + take].fill(0),
            }
            written += take;
        }
    }
}

/// Screen mode. The machine boots in gray mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    /// 16-level gray: 4 bits per pixel, 0 dark to 15 bright.
    Gray,
    /// 32-bit color: one `0x00RRGGBB` word per pixel.
    Color,
}

impl DisplayMode {
    fn from_register(value: u32) -> Option<Self> {
        match value {
            DISPLAY_MODE_GRAY => Some(Self::Gray),
            DISPLAY_MODE_COLOR => Some(Self::Color),
            _ => None,
        }
    }

    fn as_register(self) -> u32 {
        match self {
            Self::Gray => DISPLAY_MODE_GRAY,
            Self::Color => DISPLAY_MODE_COLOR,
        }
    }
}

/// The screen framebuffer, its color ramp and the draw engine surfaces.
#[derive(Debug, Clone)]
pub struct Display {
    width: u32,
    height: u32,
    mode: DisplayMode,
    presents: u64,
    ramp: [u32; DISPLAY_RAMP_ENTRIES],
    engine: DrawEngine,
}

impl Display {
    pub fn new(width: usize, height: usize) -> Self {
        let mut ramp = [0u32; DISPLAY_RAMP_ENTRIES];
        for (index, entry) in ramp.iter_mut().enumerate() {
            let gray = (index * 255 / (DISPLAY_RAMP_ENTRIES - 1)) as u32;
            *entry = gray | (gray << 8) | (gray << 16);
        }
        Self {
            width: width as u32,
            height: height as u32,
            mode: DisplayMode::Gray,
            presents: 0,
            ramp,
            engine: DrawEngine::new(width, height, DisplayMode::Gray),
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn mode(&self) -> DisplayMode {
        self.mode
    }

    /// Switch screen mode. A change clears and reformats every surface.
    pub fn set_mode(&mut self, mode: DisplayMode) {
        if self.mode != mode {
            self.mode = mode;
            self.engine.reformat(mode);
        }
    }

    /// Bytes per row for the active mode.
    pub fn stride(&self) -> usize {
        let width = self.width as usize;
        match self.mode {
            DisplayMode::Gray => gray_stride(width),
            DisplayMode::Color => color_stride(width),
        }
    }

    /// The raw framebuffer bytes.
    pub fn frame(&self) -> &[u8] {
        self.engine.screen_pixels()
    }

    pub(crate) fn frame_mut(&mut self) -> &mut [u8] {
        self.engine.screen_pixels_mut()
    }

    pub(crate) fn create_surface(&mut self, width: u32, height: u32) -> u32 {
        self.engine
            .create_surface(width, height, self.mode)
            .unwrap_or(NO_SURFACE)
    }

    pub(crate) fn destroy_surface(&mut self, handle: u32) -> bool {
        self.engine.destroy_surface(handle)
    }

    pub(crate) fn run_draw_list(&mut self, buffer: &[u8]) -> u32 {
        self.engine.run(buffer, self.mode, &self.ramp)
    }

    /// Number of present stores so far.
    pub fn presents(&self) -> u64 {
        self.presents
    }

    /// The 16-entry color ramp (`0x00RRGGBB` per entry).
    pub fn ramp(&self) -> &[u32; DISPLAY_RAMP_ENTRIES] {
        &self.ramp
    }

    /// Set one color ramp entry. The top 8 bits are ignored.
    pub fn set_ramp(&mut self, index: usize, rgb: u32) {
        self.ramp[index] = rgb & 0x00ff_ffff;
    }

    /// Map a gray value (0–15) to its screen color through the ramp.
    pub fn color_for_gray(&self, level: u8) -> u32 {
        self.ramp[(level & 0x0f) as usize]
    }

    /// The gray value of pixel `(x, y)`. None in color mode or out of bounds.
    pub fn gray_pixel(&self, x: usize, y: usize) -> Option<u8> {
        if self.mode != DisplayMode::Gray || x >= self.width as usize || y >= self.height as usize {
            return None;
        }
        let offset = gray_byte_offset(self.stride(), x, y);
        let byte = self.frame()[offset];
        let value = if x % 2 == 0 { byte & 0x0f } else { byte >> 4 };
        Some(value)
    }

    /// The color of pixel `(x, y)` as `0x00RRGGBB`. None in gray mode or out
    /// of bounds.
    pub fn color_pixel(&self, x: usize, y: usize) -> Option<u32> {
        if self.mode != DisplayMode::Color || x >= self.width as usize || y >= self.height as usize {
            return None;
        }
        let offset = color_byte_offset(self.stride(), x, y);
        let frame = self.frame();
        let word = u32::from_le_bytes([
            frame[offset],
            frame[offset + 1],
            frame[offset + 2],
            frame[offset + 3],
        ]);
        Some(word & 0x00ff_ffff)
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
/// - Display width, height and mode: 32-bit access at their address.
/// - Display ramp: 16 32-bit entries at their addresses.
/// - Timer registers: 32-bit access at their address. `mtime` is read-only.
/// - Framebuffer and RAM: 8, 16 or 32-bit access at any alignment.
/// - Any other access to a device register, or any access to an unmapped
///   address, is an error.
pub struct Bus {
    ram: Ram,
    console: Box<dyn Console>,
    halted: Option<u8>,
    display: Display,
    frame_pending: bool,
    timer: Timer,
    draw_list_addr: u32,
    draw_list_len: u32,
    draw_status: u32,
    surface_w: u32,
    surface_h: u32,
    surface_handle: u32,
    key_events: RefCell<VecDeque<u32>>,
    mouse_x: u32,
    mouse_y: u32,
    mouse_buttons: u32,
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
            ram: Ram::new(ram_size),
            console,
            halted: None,
            display: Display::new(width, height),
            frame_pending: false,
            timer: Timer::new(),
            draw_list_addr: 0,
            draw_list_len: 0,
            draw_status: draw_status::OK,
            surface_w: 0,
            surface_h: 0,
            surface_handle: NO_SURFACE,
            key_events: RefCell::new(VecDeque::new()),
            mouse_x: 0,
            mouse_y: 0,
            mouse_buttons: 0,
        }
    }

    pub fn ram_size(&self) -> usize {
        self.ram.len()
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

    /// Add one keyboard event word to the input queue. Event 0 and events
    /// beyond the queue capacity are dropped.
    pub fn push_key_event(&mut self, event: u32) {
        let mut queue = self.key_events.borrow_mut();
        if event != 0 && queue.len() < KEY_QUEUE_CAP {
            queue.push_back(event);
        }
    }

    /// Set the mouse position and button bits. The position is clamped to the
    /// display and the button mask keeps the low three bits.
    pub fn set_mouse(&mut self, x: u32, y: u32, buttons: u32) {
        self.mouse_x = x.min(self.display.width.saturating_sub(1));
        self.mouse_y = y.min(self.display.height.saturating_sub(1));
        self.mouse_buttons = buttons & 0x7;
    }

    /// Copy `data` into RAM at `addr`.
    pub fn load(&mut self, addr: u32, data: &[u8]) -> Result<(), BusError> {
        let offset = self.ram_offset(addr, data.len())?;
        self.ram.write(offset, data);
        Ok(())
    }

    /// Read a 32-bit word from RAM only. Page table walks use this.
    pub fn read_ram32(&self, addr: u32) -> Result<u32, BusError> {
        let offset = self.ram_offset(addr, 4)?;
        Ok(self.ram.read(offset, 4))
    }

    /// Write a 32-bit word to RAM only. Page table walks use this.
    pub fn write_ram32(&mut self, addr: u32, value: u32) -> Result<(), BusError> {
        let offset = self.ram_offset(addr, 4)?;
        self.ram.write(offset, &value.to_le_bytes());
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
            Some(end) if end <= self.display.frame().len() => Some(offset),
            _ => None,
        }
    }

    fn in_display_regs(addr: u32) -> bool {
        (DISPLAY_BASE..DISPLAY_REGS_END).contains(&addr)
    }

    fn in_timer_regs(addr: u32) -> bool {
        (TIMER_BASE..TIMER_REGS_END).contains(&addr)
    }

    fn in_draw_regs(addr: u32) -> bool {
        (sver_abi::draw::DRAW_BASE..DRAW_REGS_END).contains(&addr)
    }

    fn in_input_regs(addr: u32) -> bool {
        (sver_abi::input::INPUT_BASE..INPUT_REGS_END).contains(&addr)
    }

    fn in_any_device_regs(addr: u32) -> bool {
        Self::in_display_regs(addr)
            || Self::in_timer_regs(addr)
            || Self::in_draw_regs(addr)
            || Self::in_input_regs(addr)
    }

    fn ramp_index(addr: u32) -> Option<usize> {
        if !(DISPLAY_RAMP..DISPLAY_RAMP_END).contains(&addr) {
            return None;
        }
        let offset = addr - DISPLAY_RAMP;
        if offset % 4 != 0 {
            return None;
        }
        Some((offset / 4) as usize)
    }

    fn is_device(addr: u32) -> bool {
        addr == CONSOLE_ADDR || addr == HALT_ADDR || Self::in_any_device_regs(addr)
    }

    pub fn read8(&self, addr: u32) -> Result<u8, BusError> {
        match addr {
            CONSOLE_ADDR => Ok(0),
            HALT_ADDR => Err(BusError::BadAccess { addr }),
            _ if Self::in_any_device_regs(addr) => Err(BusError::BadAccess { addr }),
            _ => {
                if let Some(offset) = self.fb_offset(addr, 1) {
                    return Ok(self.display.frame()[offset]);
                }
                let offset = self.ram_offset(addr, 1)?;
                Ok(self.ram.read8(offset))
            }
        }
    }

    pub fn read16(&self, addr: u32) -> Result<u16, BusError> {
        if Self::is_device(addr) {
            return Err(BusError::BadAccess { addr });
        }
        if let Some(offset) = self.fb_offset(addr, 2) {
            let frame = self.display.frame();
            return Ok(u16::from_le_bytes([frame[offset], frame[offset + 1]]));
        }
        let offset = self.ram_offset(addr, 2)?;
        Ok(self.ram.read(offset, 2) as u16)
    }

    pub fn read32(&self, addr: u32) -> Result<u32, BusError> {
        match addr {
            CONSOLE_ADDR => Err(BusError::BadAccess { addr }),
            HALT_ADDR | DISPLAY_PRESENT | DRAW_GO | SURFACE_CMD => Ok(0),
            DISPLAY_WIDTH => Ok(self.display.width),
            DISPLAY_HEIGHT => Ok(self.display.height),
            DISPLAY_MODE => Ok(self.display.mode.as_register()),
            _ if Self::in_display_regs(addr) => match Self::ramp_index(addr) {
                Some(index) => Ok(self.display.ramp[index]),
                None => Err(BusError::BadAccess { addr }),
            },
            TIMER_MTIME_LO => Ok(self.timer.mtime as u32),
            TIMER_MTIME_HI => Ok((self.timer.mtime >> 32) as u32),
            TIMER_MTIMECMP_LO => Ok(self.timer.mtimecmp as u32),
            TIMER_MTIMECMP_HI => Ok((self.timer.mtimecmp >> 32) as u32),
            _ if Self::in_timer_regs(addr) => Err(BusError::BadAccess { addr }),
            DRAW_LIST_ADDR => Ok(self.draw_list_addr),
            DRAW_LIST_LEN => Ok(self.draw_list_len),
            DRAW_STATUS => Ok(self.draw_status),
            SURFACE_W => Ok(self.surface_w),
            SURFACE_H => Ok(self.surface_h),
            SURFACE_HANDLE => Ok(self.surface_handle),
            _ if Self::in_draw_regs(addr) => Err(BusError::BadAccess { addr }),
            KEY_EVENT => Ok(self.key_events.borrow_mut().pop_front().unwrap_or(0)),
            MOUSE_X => Ok(self.mouse_x),
            MOUSE_Y => Ok(self.mouse_y),
            MOUSE_BUTTONS => Ok(self.mouse_buttons),
            _ if Self::in_input_regs(addr) => Err(BusError::BadAccess { addr }),
            _ => {
                if let Some(offset) = self.fb_offset(addr, 4) {
                    let frame = self.display.frame();
                    return Ok(u32::from_le_bytes([
                        frame[offset],
                        frame[offset + 1],
                        frame[offset + 2],
                        frame[offset + 3],
                    ]));
                }
                let offset = self.ram_offset(addr, 4)?;
                Ok(self.ram.read(offset, 4))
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
            _ if Self::in_any_device_regs(addr) => Err(BusError::BadAccess { addr }),
            _ => {
                if let Some(offset) = self.fb_offset(addr, 1) {
                    self.display.frame_mut()[offset] = value;
                    return Ok(());
                }
                let offset = self.ram_offset(addr, 1)?;
                self.ram.write8(offset, value);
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
            self.display.frame_mut()[offset..offset + 2].copy_from_slice(&bytes);
            return Ok(());
        }
        let offset = self.ram_offset(addr, 2)?;
        self.ram.write(offset, &bytes);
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
            DISPLAY_MODE => match DisplayMode::from_register(value) {
                Some(mode) => {
                    self.display.set_mode(mode);
                    Ok(())
                }
                None => Err(BusError::BadAccess { addr }),
            },
            DISPLAY_WIDTH | DISPLAY_HEIGHT => Err(BusError::BadAccess { addr }),
            _ if Self::in_display_regs(addr) => match Self::ramp_index(addr) {
                Some(index) => {
                    self.display.set_ramp(index, value);
                    Ok(())
                }
                None => Err(BusError::BadAccess { addr }),
            },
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
            DRAW_LIST_ADDR => {
                self.draw_list_addr = value;
                Ok(())
            }
            DRAW_LIST_LEN => {
                self.draw_list_len = value;
                Ok(())
            }
            DRAW_GO => {
                if value != 1 {
                    return Err(BusError::BadAccess { addr });
                }
                self.run_draw_list();
                Ok(())
            }
            DRAW_STATUS => Err(BusError::BadAccess { addr }),
            SURFACE_W => {
                self.surface_w = value;
                Ok(())
            }
            SURFACE_H => {
                self.surface_h = value;
                Ok(())
            }
            SURFACE_HANDLE => {
                self.surface_handle = value;
                Ok(())
            }
            SURFACE_CMD => match value {
                SURFACE_CREATE => {
                    self.surface_handle = self.display.create_surface(self.surface_w, self.surface_h);
                    self.draw_status = if self.surface_handle == NO_SURFACE {
                        draw_status::BAD_COMMAND
                    } else {
                        draw_status::OK
                    };
                    Ok(())
                }
                SURFACE_DESTROY => {
                    let handle = self.surface_handle;
                    let destroyed = self.display.destroy_surface(handle);
                    self.surface_handle = NO_SURFACE;
                    self.draw_status = if destroyed {
                        draw_status::OK
                    } else {
                        draw_status::BAD_SURFACE
                    };
                    Ok(())
                }
                _ => Err(BusError::BadAccess { addr }),
            },
            _ if Self::in_draw_regs(addr) => Err(BusError::BadAccess { addr }),
            KEY_EVENT | MOUSE_X | MOUSE_Y | MOUSE_BUTTONS => Err(BusError::BadAccess { addr }),
            _ if Self::in_input_regs(addr) => Err(BusError::BadAccess { addr }),
            _ => {
                let bytes = value.to_le_bytes();
                if let Some(offset) = self.fb_offset(addr, 4) {
                    self.display.frame_mut()[offset..offset + 4].copy_from_slice(&bytes);
                    return Ok(());
                }
                let offset = self.ram_offset(addr, 4)?;
                self.ram.write(offset, &bytes);
                Ok(())
            }
        }
    }

    /// Snapshot the list buffer from RAM and run it on the draw engine.
    fn run_draw_list(&mut self) {
        let length = self.draw_list_len as usize;
        let status = if self.draw_list_addr % 4 != 0
            || length == 0
            || length % 4 != 0
            || length > MAX_LIST_LEN
        {
            draw_status::BAD_BUFFER
        } else {
            let start = u64::from(self.draw_list_addr);
            let end = start + length as u64;
            let ram_start = u64::from(RAM_BASE);
            let ram_end = ram_start + self.ram.len() as u64;
            if start < ram_start || end > ram_end {
                draw_status::BAD_BUFFER
            } else {
                let offset = (self.draw_list_addr - RAM_BASE) as usize;
                let mut buffer = vec![0u8; length];
                self.ram.read_bytes(offset, &mut buffer);
                self.display.run_draw_list(&buffer)
            }
        };
        self.draw_status = status;
    }
}

//! The contract between seVer programs and the virtual machine.
//!
//! This crate is `no_std`. Both the VM and programs use these addresses, so the
//! memory map has one source of truth.

#![no_std]

/// RAM starts here. A flat program image is loaded at this address and the
/// program counter starts here.
pub const RAM_BASE: u32 = 0x8000_0000;
/// 8-bit store: write one byte to stdout. 8-bit load: returns 0.
pub const CONSOLE_ADDR: u32 = 0x1000_0000;
/// 32-bit store: stop the machine. The low byte is the exit code.
pub const HALT_ADDR: u32 = 0x1000_0004;
/// Display registers start here. Each register is one 32-bit word.
pub const DISPLAY_BASE: u32 = 0x1000_0100;
/// Read-only: framebuffer width in pixels.
pub const DISPLAY_WIDTH: u32 = DISPLAY_BASE;
/// Read-only: framebuffer height in pixels.
pub const DISPLAY_HEIGHT: u32 = DISPLAY_BASE + 4;
/// Write-only: a store asks the runner to show the current frame.
pub const DISPLAY_PRESENT: u32 = DISPLAY_BASE + 8;
/// 1-bit framebuffer. Pixel `(x, y)` is bit `x % 8` of the byte at
/// `y * stride + x / 8`, where `stride = (width + 7) / 8`. 1 is white.
pub const FRAMEBUFFER_BASE: u32 = 0x2000_0000;
/// Timer registers start here. One 32-bit word each, supervisor only.
pub const TIMER_BASE: u32 = 0x1000_0200;
/// Read-only low 32 bits of the timer counter.
pub const TIMER_MTIME_LO: u32 = TIMER_BASE;
/// Read-only high 32 bits of the timer counter.
pub const TIMER_MTIME_HI: u32 = TIMER_BASE + 4;
/// Read/write low 32 bits of the compare value.
pub const TIMER_MTIMECMP_LO: u32 = TIMER_BASE + 8;
/// Read/write high 32 bits of the compare value.
pub const TIMER_MTIMECMP_HI: u32 = TIMER_BASE + 12;

/// Stop the machine with an exit code.
pub fn halt(code: u8) -> ! {
    unsafe {
        core::ptr::write_volatile(HALT_ADDR as *mut u32, code as u32);
    }
    loop {}
}

pub mod console {
    use super::CONSOLE_ADDR;

    /// Write one byte to the console.
    pub fn put_byte(byte: u8) {
        unsafe {
            core::ptr::write_volatile(CONSOLE_ADDR as *mut u8, byte);
        }
    }

    /// Write every byte of `text` to the console.
    pub fn write_str(text: &str) {
        for byte in text.bytes() {
            put_byte(byte);
        }
    }
}

pub mod display {
    use super::{DISPLAY_HEIGHT, DISPLAY_PRESENT, DISPLAY_WIDTH, FRAMEBUFFER_BASE};

    /// Bytes per row for a framebuffer of `width` pixels.
    pub const fn stride(width: usize) -> usize {
        (width + 7) / 8
    }

    /// Byte offset of pixel `(x, y)` in the framebuffer.
    pub const fn byte_offset(stride: usize, x: usize, y: usize) -> usize {
        y * stride + x / 8
    }

    /// Bit mask of pixel `(x, y)` inside its byte.
    pub const fn bit_mask(x: usize) -> u8 {
        1 << (x % 8)
    }

    /// The display size and a handle to its 1-bit framebuffer.
    #[derive(Debug, Clone, Copy)]
    pub struct Frame {
        width: usize,
        height: usize,
        stride: usize,
    }

    impl Frame {
        /// Read the display size from the VM.
        pub fn new() -> Self {
            let width = unsafe { core::ptr::read_volatile(DISPLAY_WIDTH as *const u32) } as usize;
            let height =
                unsafe { core::ptr::read_volatile(DISPLAY_HEIGHT as *const u32) } as usize;
            Self {
                width,
                height,
                stride: stride(width),
            }
        }

        pub fn width(&self) -> usize {
            self.width
        }

        pub fn height(&self) -> usize {
            self.height
        }

        pub fn stride(&self) -> usize {
            self.stride
        }

        /// Set every pixel to black.
        pub fn clear(&self) {
            let base = FRAMEBUFFER_BASE as *mut u8;
            let len = self.stride * self.height;
            let mut i = 0;
            while i < len {
                unsafe {
                    core::ptr::write_volatile(base.add(i), 0);
                }
                i += 1;
            }
        }

        /// Set one pixel. Out-of-bounds coordinates are ignored.
        pub fn set_pixel(&self, x: usize, y: usize, white: bool) {
            if x >= self.width || y >= self.height {
                return;
            }
            let ptr = FRAMEBUFFER_BASE as *mut u8;
            let offset = byte_offset(self.stride, x, y);
            let mask = bit_mask(x);
            unsafe {
                let old = core::ptr::read_volatile(ptr.add(offset));
                let new = if white { old | mask } else { old & !mask };
                core::ptr::write_volatile(ptr.add(offset), new);
            }
        }

        /// Ask the runner to show the current framebuffer.
        pub fn present(&self) {
            unsafe {
                core::ptr::write_volatile(DISPLAY_PRESENT as *mut u32, 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::display::{bit_mask, byte_offset, stride};

    #[test]
    fn stride_rounds_up_to_whole_bytes() {
        assert_eq!(stride(0), 0);
        assert_eq!(stride(1), 1);
        assert_eq!(stride(8), 1);
        assert_eq!(stride(9), 2);
        assert_eq!(stride(17), 3);
        assert_eq!(stride(640), 80);
    }

    #[test]
    fn pixel_position_in_framebuffer() {
        let s = stride(17);
        assert_eq!(byte_offset(s, 0, 0), 0);
        assert_eq!(byte_offset(s, 8, 0), 1);
        assert_eq!(byte_offset(s, 16, 0), 2);
        assert_eq!(byte_offset(s, 0, 1), 3);
        assert_eq!(bit_mask(0), 0b0000_0001);
        assert_eq!(bit_mask(7), 0b1000_0000);
    }
}

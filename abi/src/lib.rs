//! The contract between seVer programs and the virtual machine.
//!
//! This crate is `no_std`. Both the VM and programs use these addresses, so the
//! memory map has one source of truth.

#![no_std]

/// Device window: `0x0000_0000`–`0x3FFF_FFFF` (1 GB). Supervisor-only, the
/// same in every address space.
pub const DEVICE_WINDOW_BASE: u32 = 0x0000_0000;
/// Size of the device window in bytes: 1 GB.
pub const DEVICE_WINDOW_SIZE: u32 = 0x4000_0000;
/// User space: `0x4000_0000`–`0x7FFF_FFFF` (1 GB). Private per process.
pub const USER_SPACE_BASE: u32 = 0x4000_0000;
/// Size of user space in bytes: 1 GB.
pub const USER_SPACE_SIZE: u32 = 0x4000_0000;
/// User image area: `0x4000_0000`–`0x40FF_FFFF` (16 MiB). Holds the ELF
/// image, BSS and stack.
pub const USER_IMAGE_SIZE: u32 = 16 * 1024 * 1024;
/// User heap base: `0x4100_0000`, right after the image area.
pub const USER_HEAP_BASE: u32 = USER_SPACE_BASE + USER_IMAGE_SIZE;
/// Largest heap size in bytes: 1008 MiB, the rest of user space.
pub const USER_HEAP_MAX_SIZE: u32 = USER_SPACE_SIZE - USER_IMAGE_SIZE;
/// Kernel area: `0x8000_0000`–`0xFFFF_FFFF` (2 GB). Identity map of RAM.
pub const KERNEL_BASE: u32 = 0x8000_0000;
/// Size of the kernel area in bytes: 2 GB.
pub const KERNEL_SIZE: u32 = 0x8000_0000;
/// RAM starts here. A flat program image is loaded at this address and the
/// program counter starts here.
pub const RAM_BASE: u32 = KERNEL_BASE;

/// Size of one page table superpage in bytes: 4 MiB.
pub const SUPERPAGE_SIZE: u32 = 4 * 1024 * 1024;
/// Number of entries in a Sv32 root page table.
pub const ROOT_ENTRY_COUNT: usize = 1024;
/// Root entries that map the device window.
pub const DEVICE_ROOT_ENTRIES: core::ops::Range<usize> = 0..256;
/// Root entries that map user space.
pub const USER_ROOT_ENTRIES: core::ops::Range<usize> = 256..512;
/// Root entries that map the kernel area.
pub const KERNEL_ROOT_ENTRIES: core::ops::Range<usize> = 512..1024;

/// Default RAM size: 16 MiB.
pub const DEFAULT_RAM_SIZE: usize = 16 * 1024 * 1024;
/// Target RAM size: 1 GiB.
pub const TARGET_RAM_SIZE: usize = 1024 * 1024 * 1024;
/// Hard maximum RAM size: 2 GiB (the 32-bit address limit).
pub const MAX_RAM_SIZE: usize = 2 * 1024 * 1024 * 1024;

/// 8-bit store: write one byte to stdout. 8-bit load: returns 0.
pub const CONSOLE_ADDR: u32 = 0x1000_0000;
/// 32-bit store: stop the machine. The low byte is the exit code.
pub const HALT_ADDR: u32 = 0x1000_0004;
/// Read-only: configured RAM size in bytes. 32-bit load, supervisor only.
pub const RAM_SIZE_ADDR: u32 = 0x1000_0008;
/// Display registers start here. Each register is one 32-bit word.
pub const DISPLAY_BASE: u32 = 0x1000_0100;
/// Read-only: framebuffer width in pixels.
pub const DISPLAY_WIDTH: u32 = DISPLAY_BASE;
/// Read-only: framebuffer height in pixels.
pub const DISPLAY_HEIGHT: u32 = DISPLAY_BASE + 4;
/// Write-only: a store asks the runner to show the current frame.
pub const DISPLAY_PRESENT: u32 = DISPLAY_BASE + 8;
/// Read/write: screen mode. Use `DISPLAY_MODE_GRAY` or `DISPLAY_MODE_COLOR`.
/// A mode change converts the framebuffer and all surfaces to the new format
/// and keeps their content.
pub const DISPLAY_MODE: u32 = DISPLAY_BASE + 12;
/// Read/write: 16-entry color ramp, one 32-bit `0x00RRGGBB` word per entry.
/// The ramp maps gray values 0–15 to screen colors.
pub const DISPLAY_RAMP: u32 = DISPLAY_BASE + 16;
/// Number of entries in the color ramp.
pub const DISPLAY_RAMP_ENTRIES: usize = 16;
/// Write-only: resize the screen. Pack `(height << 16) | width` in the store.
/// Both sides must be 1 to `DISPLAY_MAX_SIDE`; other values fault. App
/// surfaces and handles stay valid; the screen content is cleared. A read
/// returns 0.
pub const DISPLAY_SIZE_SET: u32 = DISPLAY_BASE + 80;
/// Read/write: host pixel scale in use, 1 to `DISPLAY_MAX_SCALE`. The kernel
/// writes it; the runner sizes and scales its window from it.
pub const DISPLAY_SCALE: u32 = DISPLAY_BASE + 84;
/// End of the display register block.
pub const DISPLAY_REGS_END: u32 = DISPLAY_BASE + 88;
/// Largest framebuffer side accepted by the display, in pixels.
pub const DISPLAY_MAX_SIDE: u32 = 8192;
/// Largest host pixel scale.
pub const DISPLAY_MAX_SCALE: u32 = 8;
/// 16-level gray screen mode: 4 bits per pixel.
pub const DISPLAY_MODE_GRAY: u32 = 0;
/// 32-bit full color screen mode.
pub const DISPLAY_MODE_COLOR: u32 = 1;
/// Framebuffer in the active screen mode. In gray mode it is 4 bits per pixel
/// (two pixels per byte, low nibble first); in color mode it is one 32-bit
/// `0x00RRGGBB` word per pixel. Rows are in order.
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
/// Wall-clock registers start here. Read-only, supervisor only.
pub const WALL_CLOCK_BASE: u32 = 0x1000_0600;
/// Read-only low 32 bits of seconds since 1970.
pub const WALL_CLOCK_SECONDS_LO: u32 = WALL_CLOCK_BASE;
/// Read-only high 32 bits of seconds since 1970.
pub const WALL_CLOCK_SECONDS_HI: u32 = WALL_CLOCK_BASE + 4;
/// Read-only signed local UTC offset in minutes.
pub const WALL_CLOCK_OFFSET_MIN: u32 = WALL_CLOCK_BASE + 8;
/// Read-only low 32 bits of the monotonic host millisecond count.
pub const WALL_CLOCK_MILLIS_LO: u32 = WALL_CLOCK_BASE + 12;
/// Read-only high 32 bits of the monotonic host millisecond count.
pub const WALL_CLOCK_MILLIS_HI: u32 = WALL_CLOCK_BASE + 16;
/// End of the wall-clock register block.
pub const WALL_CLOCK_REGS_END: u32 = WALL_CLOCK_BASE + 20;

/// Host display info registers start here. Read-only, supervisor only, 32-bit
/// access only. The runner fills them before the first instruction.
pub const HOST_BASE: u32 = 0x1000_0800;
/// Usable host screen width in host physical pixels, or 0 when unknown.
pub const HOST_DISPLAY_WIDTH: u32 = HOST_BASE;
/// Usable host screen height in host physical pixels, or 0 when unknown.
pub const HOST_DISPLAY_HEIGHT: u32 = HOST_BASE + 4;
/// Command-line screen width override, or 0 when not given.
pub const HOST_BOOT_WIDTH: u32 = HOST_BASE + 8;
/// Command-line screen height override, or 0 when not given.
pub const HOST_BOOT_HEIGHT: u32 = HOST_BASE + 12;
/// Command-line pixel scale override, or 0 when not given.
pub const HOST_BOOT_SCALE: u32 = HOST_BASE + 16;
/// Command-line screen mode override: 0 none, 1 gray, 2 color.
pub const HOST_BOOT_MODE: u32 = HOST_BASE + 20;
/// No command-line screen mode override.
pub const HOST_BOOT_MODE_NONE: u32 = 0;
/// Command-line gray mode override.
pub const HOST_BOOT_MODE_GRAY: u32 = 1;
/// Command-line color mode override.
pub const HOST_BOOT_MODE_COLOR: u32 = 2;
/// End of the host display info register block.
pub const HOST_REGS_END: u32 = HOST_BASE + 24;

/// Stop the machine with an exit code.
pub fn halt(code: u8) -> ! {
    unsafe {
        core::ptr::write_volatile(HALT_ADDR as *mut u32, code as u32);
    }
    loop {}
}

pub mod app;
pub mod clip;
pub mod draw;
pub mod file;
pub mod info;
pub mod input;
pub mod net;
pub mod settings;
pub mod syscall;
pub mod ui;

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
    use super::{
        DISPLAY_HEIGHT, DISPLAY_MODE, DISPLAY_MODE_COLOR, DISPLAY_MODE_GRAY, DISPLAY_PRESENT,
        DISPLAY_WIDTH, FRAMEBUFFER_BASE,
    };

    /// Bytes per row for a 4-bit gray framebuffer of `width` pixels.
    pub const fn gray_stride(width: usize) -> usize {
        (width + 1) / 2
    }

    /// Byte offset of pixel `(x, y)` in a 4-bit gray framebuffer.
    pub const fn gray_byte_offset(stride: usize, x: usize, y: usize) -> usize {
        y * stride + x / 2
    }

    /// Bytes per row for a 32-bit color framebuffer of `width` pixels.
    pub const fn color_stride(width: usize) -> usize {
        width * 4
    }

    /// Byte offset of pixel `(x, y)` in a 32-bit color framebuffer.
    pub const fn color_byte_offset(stride: usize, x: usize, y: usize) -> usize {
        y * stride + x * 4
    }

    /// The display size, mode and a handle to its framebuffer.
    #[derive(Debug, Clone, Copy)]
    pub struct Frame {
        width: usize,
        height: usize,
        mode: u32,
        stride: usize,
    }

    impl Frame {
        /// Read the display size and mode from the VM.
        pub fn new() -> Self {
            let width = unsafe { core::ptr::read_volatile(DISPLAY_WIDTH as *const u32) } as usize;
            let height = unsafe { core::ptr::read_volatile(DISPLAY_HEIGHT as *const u32) } as usize;
            let mode = unsafe { core::ptr::read_volatile(DISPLAY_MODE as *const u32) };
            let stride = if mode == DISPLAY_MODE_COLOR {
                color_stride(width)
            } else {
                gray_stride(width)
            };
            Self {
                width,
                height,
                mode,
                stride,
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

        /// The screen mode: `DISPLAY_MODE_GRAY` or `DISPLAY_MODE_COLOR`.
        pub fn mode(&self) -> u32 {
            self.mode
        }

        /// Set every pixel to zero (dark in gray mode, black in color mode).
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

        /// Set one gray-mode pixel to `level` (0 dark to 15 bright).
        /// Out-of-bounds coordinates and color-mode displays are ignored.
        pub fn set_gray(&self, x: usize, y: usize, level: u8) {
            if self.mode != DISPLAY_MODE_GRAY || x >= self.width || y >= self.height {
                return;
            }
            let ptr = FRAMEBUFFER_BASE as *mut u8;
            let offset = gray_byte_offset(self.stride, x, y);
            let shift = (x & 1) * 4;
            let value = u8::from(level & 0x0f) << shift;
            unsafe {
                let old = core::ptr::read_volatile(ptr.add(offset));
                let new = (old & !(0x0f << shift)) | value;
                core::ptr::write_volatile(ptr.add(offset), new);
            }
        }

        /// Set one color-mode pixel to `rgb` (`0x00RRGGBB`).
        /// Out-of-bounds coordinates and gray-mode displays are ignored.
        pub fn set_color(&self, x: usize, y: usize, rgb: u32) {
            if self.mode != DISPLAY_MODE_COLOR || x >= self.width || y >= self.height {
                return;
            }
            let ptr = FRAMEBUFFER_BASE as *mut u8;
            let offset = color_byte_offset(self.stride, x, y);
            unsafe {
                core::ptr::write_volatile(ptr.add(offset) as *mut u32, rgb & 0x00ff_ffff);
            }
        }

        /// Ask the runner to show the current framebuffer.
        pub fn present(&self) {
            unsafe {
                core::ptr::write_volatile(DISPLAY_PRESENT as *mut u32, 1);
            }
        }

        /// Pack a size for `DISPLAY_SIZE_SET` and `DISPLAY_GET_SIZE`:
        /// `(height << 16) | width`.
        pub const fn pack_size(width: u32, height: u32) -> u32 {
            ((height & 0xffff) << 16) | (width & 0xffff)
        }

        /// Unpack a size word into `(width, height)`.
        pub const fn unpack_size(packed: u32) -> (u32, u32) {
            (packed & 0xffff, packed >> 16)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::display::{color_byte_offset, color_stride, gray_byte_offset, gray_stride};
    use super::*;

    #[test]
    fn memory_map_regions_fit_together() {
        assert_eq!(DEVICE_WINDOW_BASE, 0);
        assert_eq!(DEVICE_WINDOW_BASE + DEVICE_WINDOW_SIZE, USER_SPACE_BASE);
        assert_eq!(USER_SPACE_BASE + USER_SPACE_SIZE, KERNEL_BASE);
        assert_eq!(RAM_BASE, KERNEL_BASE);
        assert_eq!(KERNEL_SIZE, 2 * 1024 * 1024 * 1024);
        assert!(DEFAULT_RAM_SIZE <= TARGET_RAM_SIZE);
        assert!(TARGET_RAM_SIZE <= MAX_RAM_SIZE);
        assert_eq!(MAX_RAM_SIZE, KERNEL_SIZE as usize);
    }

    #[test]
    fn user_image_and_heap_fit_user_space() {
        assert_eq!(USER_IMAGE_SIZE, 16 * 1024 * 1024);
        assert_eq!(USER_HEAP_BASE, 0x4100_0000);
        assert_eq!(USER_HEAP_MAX_SIZE, 1008 * 1024 * 1024);
        assert_eq!(
            USER_HEAP_BASE + USER_HEAP_MAX_SIZE,
            USER_SPACE_BASE + USER_SPACE_SIZE
        );
        assert_eq!(USER_IMAGE_SIZE % SUPERPAGE_SIZE, 0);
        assert_eq!(USER_HEAP_BASE % SUPERPAGE_SIZE, 0);
    }

    #[test]
    fn root_entries_match_the_three_regions() {
        assert_eq!(
            DEVICE_ROOT_ENTRIES.end * SUPERPAGE_SIZE as usize,
            DEVICE_WINDOW_SIZE as usize
        );
        assert_eq!(USER_ROOT_ENTRIES.start, DEVICE_ROOT_ENTRIES.end);
        assert_eq!(
            USER_ROOT_ENTRIES.start * SUPERPAGE_SIZE as usize,
            USER_SPACE_BASE as usize
        );
        assert_eq!(KERNEL_ROOT_ENTRIES.start, USER_ROOT_ENTRIES.end);
        assert_eq!(
            KERNEL_ROOT_ENTRIES.start * SUPERPAGE_SIZE as usize,
            KERNEL_BASE as usize
        );
        assert_eq!(KERNEL_ROOT_ENTRIES.end, ROOT_ENTRY_COUNT);
        assert_eq!(
            (KERNEL_ROOT_ENTRIES.end - KERNEL_ROOT_ENTRIES.start) * SUPERPAGE_SIZE as usize,
            KERNEL_SIZE as usize
        );
        // User space covers 1 GB: 256 superpages.
        assert_eq!(USER_ROOT_ENTRIES.len(), 256);
    }

    #[test]
    fn display_registers_do_not_overlap() {
        let ramp_end = DISPLAY_RAMP + (DISPLAY_RAMP_ENTRIES as u32) * 4;
        assert_eq!(DISPLAY_MODE, DISPLAY_BASE + 12);
        assert_eq!(DISPLAY_RAMP, DISPLAY_MODE + 4);
        assert!(ramp_end <= DISPLAY_SIZE_SET);
        assert_eq!(DISPLAY_SIZE_SET, DISPLAY_BASE + 80);
        assert_eq!(DISPLAY_SCALE, DISPLAY_SIZE_SET + 4);
        assert_eq!(DISPLAY_REGS_END, DISPLAY_SCALE + 4);
        assert!(DISPLAY_REGS_END <= TIMER_BASE);
        assert_eq!(HOST_DISPLAY_WIDTH, HOST_BASE);
        assert_eq!(HOST_BOOT_SCALE, HOST_BASE + 16);
        assert_eq!(HOST_BOOT_MODE, HOST_BASE + 20);
        assert_eq!(HOST_REGS_END, HOST_BASE + 24);
        assert!(ui::UI_REGS_END <= HOST_BASE);
        assert_ne!(DISPLAY_MODE_GRAY, DISPLAY_MODE_COLOR);
        let timer_end = TIMER_BASE + 16;
        assert!(timer_end <= draw::DRAW_BASE);
        assert!(draw::DRAW_REGS_END <= input::INPUT_BASE);
        assert!(input::INPUT_REGS_END <= file::FILE_BASE);
        assert_eq!(file::FILE_AVAILABLE, file::FILE_BASE + 28);
        assert_eq!(file::FILE_APP, 0x1000_0520);
        assert_eq!(file::FILE_REGS_END, file::FILE_BASE + 36);
        assert!(file::FILE_REGS_END <= WALL_CLOCK_BASE);
        assert!(HOST_REGS_END <= net::NET_BASE);
        assert_eq!(net::NET_APP, 0x1000_091c);
        assert_eq!(net::NET_REGS_END, net::NET_BASE + 32);
        assert!(net::NET_REGS_END <= DEVICE_WINDOW_SIZE);
        assert_eq!(WALL_CLOCK_SECONDS_HI, WALL_CLOCK_BASE + 4);
        assert_eq!(WALL_CLOCK_OFFSET_MIN, WALL_CLOCK_BASE + 8);
        assert_eq!(WALL_CLOCK_MILLIS_LO, WALL_CLOCK_BASE + 12);
        assert_eq!(WALL_CLOCK_MILLIS_HI, WALL_CLOCK_BASE + 16);
        assert_eq!(WALL_CLOCK_REGS_END, WALL_CLOCK_BASE + 20);
        assert_eq!(RAM_SIZE_ADDR, 0x1000_0008);
        assert!(RAM_SIZE_ADDR < DISPLAY_BASE);
    }

    #[test]
    fn gray_stride_rounds_up_to_whole_bytes() {
        assert_eq!(gray_stride(0), 0);
        assert_eq!(gray_stride(1), 1);
        assert_eq!(gray_stride(2), 1);
        assert_eq!(gray_stride(3), 2);
        assert_eq!(gray_stride(17), 9);
        assert_eq!(gray_stride(640), 320);
    }

    #[test]
    fn gray_pixel_position_in_framebuffer() {
        let s = gray_stride(17);
        assert_eq!(gray_byte_offset(s, 0, 0), 0);
        assert_eq!(gray_byte_offset(s, 1, 0), 0);
        assert_eq!(gray_byte_offset(s, 2, 0), 1);
        assert_eq!(gray_byte_offset(s, 16, 0), 8);
        assert_eq!(gray_byte_offset(s, 0, 1), 9);
    }

    #[test]
    fn color_stride_and_offsets_are_words() {
        let s = color_stride(17);
        assert_eq!(s, 68);
        assert_eq!(color_byte_offset(s, 0, 0), 0);
        assert_eq!(color_byte_offset(s, 1, 0), 4);
        assert_eq!(color_byte_offset(s, 16, 0), 64);
        assert_eq!(color_byte_offset(s, 0, 1), 68);
    }

    #[test]
    fn syscall_numbers_and_errors_are_distinct() {
        use super::syscall::*;
        assert_eq!(YIELD, 0);
        assert_eq!(EXIT, 1);
        assert_eq!(CONSOLE_WRITE, 2);
        assert_eq!(DRAW_SUBMIT, 3);
        assert_eq!(WINDOW_CREATE, 4);
        assert_eq!(WINDOW_SET_TITLE, 5);
        assert_eq!(WINDOW_PRESENT, 6);
        assert_eq!(WINDOW_GET_EVENT, 7);
        assert_eq!(MENUBAR_SET, 31);
        assert_eq!(WINDOW_WAIT_EVENT, 32);
        assert_eq!(CONTROL_SET_CHECKED, 33);
        assert_eq!(CONTROL_GET_CHECKED, 34);
        assert_eq!(CONTROL_SET_GROUP, 35);
        assert_eq!(APP_WAIT, 36);
        assert_eq!(DISPLAY_GET_SIZE, 37);
        assert_eq!(DISPLAY_GET_SCALE, 38);
        assert_eq!(DISPLAY_SET_GEOMETRY, 39);
        assert_eq!(CLOCK_MILLIS, 40);
        assert_eq!(INFO_TEXT, 41);
        assert_eq!(FRAME_MS, 44);
        assert_eq!(FILE_DIALOG, 45);
        assert_eq!(FILE_DIALOG_PATH, 46);
        assert_eq!(WINDOW_GET_SIZE, 52);
        assert_eq!(CONTROL_FOCUS, 53);
        assert_eq!(TERMINAL_WRITE, 54);
        assert_eq!(TERMINAL_READ, 55);
        assert_eq!(NET_OPEN, 56);
        assert_eq!(NET_STATE, 57);
        assert_eq!(NET_SEND, 58);
        assert_eq!(NET_RECV, 59);
        assert_eq!(NET_CLOSE, 60);
        assert_eq!(MEM_GET_SIZE, 61);
        assert_eq!(MEM_SET_SIZE, 62);
        assert_eq!(DISPLAY_PREVIEW, 63);
        assert_eq!(DISPLAY_SET_FULLSCREEN, 64);
        assert_eq!(TLS_OPEN, 66);
        assert_eq!(WINDOW_EVENT_RESIZE, 11);
        assert_eq!(WINDOW_EVENT_INPUT, 12);
        assert_eq!(WINDOW_EVENT_WHEEL, 13);
        assert_eq!(FILE_OPEN, 8);
        assert_eq!(FILE_READ, 9);
        assert_eq!(FILE_WRITE, 10);
        assert_eq!(FILE_CLOSE, 11);
        assert_eq!(FILE_STAT, 12);
        assert_eq!(FILE_LIST, 13);
        assert_eq!(FILE_CREATE, 14);
        assert_eq!(FILE_DELETE, 15);
        assert_eq!(FILE_MKDIR, 65);
        assert_eq!(APP_LAUNCH, 16);
        assert_eq!(APP_ARG, 17);
        assert_eq!(CONTROL_SET, 18);
        assert_eq!(CONTROL_REMOVE, 19);
        assert_eq!(CONTROL_GET_TEXT, 20);
        assert_eq!(CONTROL_SET_TEXT, 21);
        assert_eq!(CONTROL_LIST_CLEAR, 22);
        assert_eq!(CONTROL_LIST_ADD, 23);
        assert_eq!(CONTROL_SCROLL_SET, 24);
        assert_eq!(CONTROL_SCROLL_GET, 25);
        assert_eq!(DIALOG_REQUEST, 26);
        assert_eq!(DISPLAY_GET_MODE, 27);
        assert_eq!(DISPLAY_SET_MODE, 28);
        assert_eq!(DISPLAY_SET_RAMP, 29);
        assert_eq!(DISPLAY_PREVIEW_RAMP, 30);
        assert_eq!(DIALOG_ALERT, 1);
        assert_eq!(DIALOG_CONFIRM, 2);
        assert_eq!(DIALOG_BUTTON_OK, 1);
        assert_eq!(DIALOG_BUTTON_YES, 2);
        assert_eq!(DIALOG_BUTTON_NO, 4);
        assert_eq!(DIALOG_BUTTON_CANCEL, 8);
        assert_eq!(ERR_BAD_BUFFER, u32::MAX);
        assert_eq!(ERR_BAD_NUMBER, u32::MAX - 1);
        assert_eq!(ERR_BAD_WINDOW, u32::MAX - 2);
        assert_eq!(ERR_BAD_COMMAND, u32::MAX - 3);
        assert_eq!(ERR_BAD_FD, u32::MAX - 4);
        assert_eq!(ERR_BAD_PATH, u32::MAX - 5);
        assert_eq!(ERR_NOT_FOUND, u32::MAX - 6);
        assert_eq!(ERR_TOO_SMALL, u32::MAX - 7);
        assert_eq!(ERR_IO, u32::MAX - 8);
        assert_eq!(ERR_NO_SPACE, u32::MAX - 9);
        assert_eq!(ERR_NO_FIT, u32::MAX - 10);
        assert_eq!(ERR_DENIED, u32::MAX - 11);
        assert_eq!(ERR_DENIED, 0xFFFF_FFF4);
        assert!(is_error(ERR_BAD_BUFFER));
        assert!(is_error(ERR_NO_SPACE));
        assert!(is_error(ERR_NO_FIT));
        assert!(is_error(ERR_DENIED));
        assert!(!is_error(ERR_DENIED - 1));
        assert!(!is_error(0));
        assert!(!is_error(crate::file::FILE_IO_MAX as u32));
        assert_eq!(WINDOW_EVENT_NONE, 0);
        assert_eq!(WINDOW_EVENT_CLOSE, 1);
        assert_eq!(WINDOW_EVENT_KEY, 2);
        assert_eq!(WINDOW_EVENT_MOUSE, 3);
        assert_eq!(WINDOW_EVENT_PRESS, 4);
        assert_eq!(WINDOW_EVENT_CHANGE, 5);
        assert_eq!(WINDOW_EVENT_SELECT, 6);
        assert_eq!(WINDOW_EVENT_SCROLL, 7);
        assert_eq!(WINDOW_EVENT_DIALOG, 8);
        assert_eq!(WINDOW_EVENT_BYTES, 16);
        assert_eq!(WINDOW_TITLE_MAX, 31);
    }

    #[test]
    fn file_list_records_are_word_aligned() {
        use super::file::*;
        assert_eq!(FILE_STAT_BYTES, 8);
        assert_eq!(list_entry_bytes(0), 12);
        assert_eq!(list_entry_bytes(1), 16);
        assert_eq!(list_entry_bytes(4), 16);
        assert_eq!(list_entry_bytes(5), 20);
        assert_eq!(read_u32_le(&[1, 2, 3, 4], 0), Some(0x0403_0201));
        assert_eq!(read_u32_le(&[1, 2, 3], 0), None);
        assert_eq!(read_u32_le(&[1, 2, 3, 4], 4), None);
    }
}

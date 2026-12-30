//! Draw engine register map, surface commands and draw list format.
//!
//! All registers are 32-bit words in the device window. The draw engine reads
//! a list from guest RAM at a contiguous physical address. All list words and
//! offsets are little-endian; offsets are byte offsets from the start of the
//! list buffer.

/// Draw engine registers start here.
pub const DRAW_BASE: u32 = 0x1000_0300;
/// Read/write: guest physical address of the list buffer in RAM.
pub const DRAW_LIST_ADDR: u32 = DRAW_BASE;
/// Read/write: list length in bytes (a multiple of 4, at most 4 MiB).
pub const DRAW_LIST_LEN: u32 = DRAW_BASE + 4;
/// Write-only: write 1 to run the list synchronously. A read returns 0.
pub const DRAW_GO: u32 = DRAW_BASE + 8;
/// Read-only: result of the last draw run or surface command. See [`status`].
pub const DRAW_STATUS: u32 = DRAW_BASE + 12;
/// Write-only: write 1 to create a surface, 2 to destroy one. A read returns 0.
pub const SURFACE_CMD: u32 = DRAW_BASE + 16;
/// Read/write: width of the surface to create.
pub const SURFACE_W: u32 = DRAW_BASE + 20;
/// Read/write: height of the surface to create.
pub const SURFACE_H: u32 = DRAW_BASE + 24;
/// Read/write: handle input for destroy, or handle output for create.
pub const SURFACE_HANDLE: u32 = DRAW_BASE + 28;
/// End of the draw engine register block.
pub const DRAW_REGS_END: u32 = DRAW_BASE + 32;

/// The screen surface is always handle 0.
pub const SCREEN_SURFACE: u32 = 0;
/// Returned in `SURFACE_HANDLE` when a surface command fails.
pub const NO_SURFACE: u32 = 0xffff_ffff;
/// `SURFACE_CMD` value: create a surface with the current `SURFACE_W` and `SURFACE_H`.
pub const SURFACE_CREATE: u32 = 1;
/// `SURFACE_CMD` value: destroy the surface named by `SURFACE_HANDLE`.
pub const SURFACE_DESTROY: u32 = 2;
/// Maximum number of surfaces, including the screen.
pub const MAX_SURFACES: usize = 128;
/// Largest allowed width or height of a created surface.
pub const MAX_SURFACE_SIDE: u32 = 8192;
/// Maximum draw list buffer length in bytes: 4 MiB.
pub const MAX_LIST_LEN: usize = 4 * 1024 * 1024;
/// Maximum number of clip rectangles in one draw list.
pub const MAX_CLIPS: usize = 64;
/// Largest allowed integer scale for text and image ops.
pub const MAX_SCALE: u32 = 16;

/// First word of a draw list: ASCII `SVDL` in little-endian order.
pub const LIST_MAGIC: u32 = 0x4c44_5653;
/// Current draw list version.
pub const LIST_VERSION: u32 = 1;

/// Draw list header: `[magic, version, target surface handle, clip count]`.
pub const HEADER_WORDS: usize = 4;
/// One clip rectangle is four words: `x, y, w, h` (x and y signed).
pub const CLIP_WORDS: usize = 4;
/// Each op starts with `[opcode, total words in this op]`.
pub const OP_HEADER_WORDS: usize = 2;

/// Result codes stored in `DRAW_STATUS`.
pub mod status {
    /// Completed with no error.
    pub const OK: u32 = 0;
    /// List address, length or alignment is bad, or the list is outside RAM.
    pub const BAD_BUFFER: u32 = 1;
    /// Bad magic, version, clip count or header.
    pub const BAD_HEADER: u32 = 2;
    /// Unknown opcode, wrong op size, or missing END.
    pub const BAD_OP: u32 = 3;
    /// Bad offset, length, color, scale, format or UTF-8 field.
    pub const BAD_DATA: u32 = 4;
    /// Unknown, freed or non-applicable surface handle.
    pub const BAD_SURFACE: u32 = 5;
    /// Bad surface command, dimensions, or no free surface slot.
    pub const BAD_COMMAND: u32 = 6;
}

/// Opcodes and the exact number of words in each op (including its 2-word header).
pub mod op {
    pub const FILL: u32 = 1;
    pub const COPY: u32 = 2;
    pub const MASK_BLIT: u32 = 3;
    pub const TEXT: u32 = 4;
    pub const LINE: u32 = 5;
    pub const IMAGE_BLIT: u32 = 6;
    pub const END: u32 = 7;
    pub const INVERT: u32 = 8;

    pub const FILL_WORDS: u32 = 7;
    pub const COPY_WORDS: u32 = 9;
    pub const MASK_BLIT_WORDS: u32 = 9;
    pub const TEXT_WORDS: u32 = 8;
    pub const LINE_WORDS: u32 = 7;
    pub const IMAGE_BLIT_WORDS: u32 = 9;
    pub const END_WORDS: u32 = 2;
    pub const INVERT_WORDS: u32 = 6;
}

/// Source bitmap formats for `IMAGE_BLIT`.
pub mod image_format {
    /// 4 bits per pixel, two pixels per byte, low nibble first.
    pub const GRAY4: u32 = 0;
    /// One 32-bit `0x00RRGGBB` word per pixel.
    pub const RGB32: u32 = 1;
}

/// High bit set in a color word means a direct `0x00RRGGBB` color.
pub const COLOR_RGB_BIT: u32 = 0x8000_0000;

/// A ramp-level color (0 dark to 15 bright).
pub const fn gray(level: u8) -> u32 {
    (level & 0x0f) as u32
}

/// A direct RGB color (`0x00RRGGBB`).
pub const fn rgb(red: u8, green: u8, blue: u8) -> u32 {
    COLOR_RGB_BIT | (((red as u32) << 16) | ((green as u32) << 8) | blue as u32)
}

/// Create a surface with the active screen mode format. Returns its handle,
/// or `NO_SURFACE` on failure. Read `DRAW_STATUS` for the result code.
pub fn create_surface(width: u32, height: u32) -> u32 {
    unsafe {
        core::ptr::write_volatile(SURFACE_W as *mut u32, width);
        core::ptr::write_volatile(SURFACE_H as *mut u32, height);
        core::ptr::write_volatile(SURFACE_CMD as *mut u32, SURFACE_CREATE);
        core::ptr::read_volatile(SURFACE_HANDLE as *const u32)
    }
}

/// Destroy a surface. Returns the `DRAW_STATUS` result code. On success,
/// `SURFACE_HANDLE` reads `NO_SURFACE`.
pub fn destroy_surface(handle: u32) -> u32 {
    unsafe {
        core::ptr::write_volatile(SURFACE_HANDLE as *mut u32, handle);
        core::ptr::write_volatile(SURFACE_CMD as *mut u32, SURFACE_DESTROY);
        core::ptr::read_volatile(DRAW_STATUS as *const u32)
    }
}

/// Submit a draw list at `list`. `list` must be 4-byte aligned and stay in RAM.
/// Returns the `DRAW_STATUS` result code.
pub fn submit(list: &[u32]) -> u32 {
    unsafe {
        core::ptr::write_volatile(DRAW_LIST_ADDR as *mut u32, list.as_ptr() as u32);
        core::ptr::write_volatile(DRAW_LIST_LEN as *mut u32, (list.len() * 4) as u32);
        core::ptr::write_volatile(DRAW_GO as *mut u32, 1);
        core::ptr::read_volatile(DRAW_STATUS as *const u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_block_is_word_aligned_and_ordered() {
        assert_eq!(DRAW_ADDR_CHECK, DRAW_LIST_ADDR);
        assert_eq!(DRAW_LIST_LEN, DRAW_BASE + 4);
        assert_eq!(DRAW_GO, DRAW_BASE + 8);
        assert_eq!(DRAW_STATUS, DRAW_BASE + 12);
        assert_eq!(SURFACE_CMD, DRAW_BASE + 16);
        assert_eq!(SURFACE_W, DRAW_BASE + 20);
        assert_eq!(SURFACE_H, DRAW_BASE + 24);
        assert_eq!(SURFACE_HANDLE, DRAW_BASE + 28);
        assert_eq!(DRAW_REGS_END, DRAW_BASE + 32);
    }

    const DRAW_ADDR_CHECK: u32 = DRAW_BASE;

    #[test]
    fn op_sizes_match_their_fields() {
        assert_eq!(op::FILL_WORDS, 2 + 5);
        assert_eq!(op::COPY_WORDS, 2 + 7);
        assert_eq!(op::MASK_BLIT_WORDS, 2 + 7);
        assert_eq!(op::TEXT_WORDS, 2 + 6);
        assert_eq!(op::LINE_WORDS, 2 + 5);
        assert_eq!(op::IMAGE_BLIT_WORDS, 2 + 7);
        assert_eq!(op::END_WORDS, 2);
        assert_eq!(op::INVERT_WORDS, 2 + 4);
        assert_eq!(LIST_MAGIC.to_le_bytes(), *b"SVDL");
    }

    #[test]
    fn color_words_encode_levels_and_rgb() {
        assert_eq!(gray(0), 0);
        assert_eq!(gray(15), 15);
        assert_eq!(rgb(0x12, 0x34, 0x56), 0x8012_3456);
        assert_eq!(gray(0xff), 15);
    }
}

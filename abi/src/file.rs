//! Host file bridge registers, file API constants and helpers.
//!
//! The host file bridge lives in the device window. Guest code uses the file
//! syscalls in [`crate::syscall`]; the kernel talks to the bridge registers.
//! All registers are 32-bit words. Paths and data buffers are guest RAM
//! addresses. Paths are relative to the volume root, use `/` separators, and
//! may not contain empty parts, `.` or `..`.

/// Host file bridge registers start here.
pub const FILE_BASE: u32 = 0x1000_0500;
/// Write-only: file operation code. See [`op`].
pub const FILE_OP: u32 = FILE_BASE;
/// Write-only: operation argument 0.
pub const FILE_ARG0: u32 = FILE_BASE + 4;
/// Write-only: operation argument 1.
pub const FILE_ARG1: u32 = FILE_BASE + 8;
/// Write-only: operation argument 2.
pub const FILE_ARG2: u32 = FILE_BASE + 12;
/// Write-only: operation argument 3.
pub const FILE_ARG3: u32 = FILE_BASE + 16;
/// Write-only: store 1 to run the operation.
pub const FILE_GO: u32 = FILE_BASE + 20;
/// Read-only: result of the last operation (value or `ERR_*`).
pub const FILE_RESULT: u32 = FILE_BASE + 24;
/// Read-only: 1 when the host provides a folder, 0 otherwise.
pub const FILE_AVAILABLE: u32 = FILE_BASE + 28;
/// Write-only: app table index of the app that runs the next file operation,
/// or `NO_APP` for kernel operations (supervisor only).
pub const FILE_APP: u32 = FILE_BASE + 32;
/// End of the host file bridge register block.
pub const FILE_REGS_END: u32 = FILE_BASE + 36;

/// Host file bridge operation codes.
pub mod op {
    pub const OPEN: u32 = 1;
    pub const READ: u32 = 2;
    pub const WRITE: u32 = 3;
    pub const CLOSE: u32 = 4;
    pub const STAT: u32 = 5;
    pub const LIST: u32 = 6;
    pub const CREATE: u32 = 7;
    pub const DELETE: u32 = 8;
    pub const MKDIR: u32 = 9;
}

/// Open modes for `file_open`.
pub mod open_mode {
    /// Open an existing file for reading.
    pub const READ: u32 = 0;
    /// Open an existing file for writing. It does not truncate the file.
    pub const WRITE: u32 = 1;
}

/// Entry kinds in stat data and list records.
pub mod kind {
    pub const FILE: u32 = 1;
    pub const DIR: u32 = 2;
}

/// Maximum number of open files in the host file bridge.
pub const FILE_MAX_OPEN: usize = 32;
/// Maximum bytes per read, write or list call.
pub const FILE_IO_MAX: usize = 4096;
/// Maximum path length in bytes (excluding any NUL).
pub const FILE_PATH_MAX: usize = 255;
/// Size of the stat result in bytes: kind (`u32`), size (`u32`).
pub const FILE_STAT_BYTES: usize = 8;
/// List record header: name length (`u32`), kind (`u32`), size (`u32`).
pub const FILE_LIST_HEADER_BYTES: usize = 12;

/// Bytes used by one list record: header, name bytes, and zero padding to a
/// 4-byte boundary.
pub const fn list_entry_bytes(name_len: usize) -> usize {
    FILE_LIST_HEADER_BYTES + (name_len + 3) / 4 * 4
}

/// Read a little-endian `u32` from `bytes` at `offset`, or `None` if the
/// range is out of bounds.
pub fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    if end > bytes.len() {
        return None;
    }
    Some(u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ]))
}

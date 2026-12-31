//! Kernel file syscalls backed by the VM host file bridge.
//!
//! Each process has a small table of file descriptors that maps local numbers
//! to host bridge handles. Paths and data go through static kernel staging
//! buffers at known RAM addresses. User buffers are checked before any copy.

use core::cell::UnsafeCell;

use sver_abi::file::{
    self, FILE_APP, FILE_ARG0, FILE_ARG1, FILE_ARG2, FILE_ARG3, FILE_AVAILABLE, FILE_GO, FILE_OP,
    FILE_RESULT,
};
use sver_abi::syscall::{
    ERR_BAD_BUFFER, ERR_BAD_COMMAND, ERR_BAD_FD, ERR_BAD_PATH, ERR_IO, ERR_NO_SPACE, is_error,
};

use crate::{
    STATE, copy_bytes_to_user, copy_user_bytes, read32, user_range_readable, user_range_writable,
    write32,
};

/// File descriptors per process. Each entry holds a host bridge handle; 0
/// means the slot is free.
pub const MAX_FDS: usize = 16;

#[repr(align(4))]
struct Staging<const N: usize>([u8; N]);

struct StagingCell<const N: usize>(UnsafeCell<Staging<N>>);

// SAFETY: the kernel has one core. File syscalls run with supervisor
// interrupts disabled and use the staging buffers one at a time.
unsafe impl<const N: usize> Sync for StagingCell<N> {}

static PATH: StagingCell<{ file::FILE_PATH_MAX }> =
    StagingCell(UnsafeCell::new(Staging([0; file::FILE_PATH_MAX])));
static DATA: StagingCell<{ file::FILE_IO_MAX }> =
    StagingCell(UnsafeCell::new(Staging([0; file::FILE_IO_MAX])));

fn path_ptr() -> *mut u8 {
    PATH.0.get().cast::<u8>()
}

fn data_ptr() -> *mut u8 {
    DATA.0.get().cast::<u8>()
}

/// True when the host provides a file folder.
pub fn available() -> bool {
    read32(FILE_AVAILABLE) == 1
}

/// App table index for kernel file operations, which have no app identity.
const NO_APP: u32 = sver_abi::ui::NO_APP;

/// App table index of the app that process `owner` runs, or `NO_APP`.
fn app_of(owner: usize) -> u32 {
    crate::apps::app_index_for_process(owner)
}

fn bridge(app: u32, op: u32, arg0: u32, arg1: u32, arg2: u32, arg3: u32) -> u32 {
    write32(FILE_APP, app);
    write32(FILE_ARG0, arg0);
    write32(FILE_ARG1, arg1);
    write32(FILE_ARG2, arg2);
    write32(FILE_ARG3, arg3);
    write32(FILE_OP, op);
    write32(FILE_GO, 1);
    read32(FILE_RESULT)
}

/// Copy a kernel path into the path staging buffer.
fn stage_kernel_path(path: &[u8]) -> Result<u32, u32> {
    if path.len() > file::FILE_PATH_MAX {
        return Err(ERR_BAD_PATH);
    }
    let dst = path_ptr();
    for (index, &byte) in path.iter().enumerate() {
        unsafe {
            core::ptr::write_volatile(dst.add(index), byte);
        }
    }
    Ok(path.len() as u32)
}

fn read_data_byte(offset: usize) -> u8 {
    unsafe { core::ptr::read_volatile(data_ptr().add(offset)) }
}

/// Read a kernel-visible path's stat record. Returns 0 or an `ERR_*` code.
pub(crate) fn kernel_stat(path: &[u8], kind: &mut u32, size: &mut u32) -> u32 {
    let len = match stage_kernel_path(path) {
        Ok(len) => len,
        Err(error) => return error,
    };
    let result = bridge(
        NO_APP,
        file::op::STAT,
        path_ptr() as u32,
        len,
        data_ptr() as u32,
        0,
    );
    if is_error(result) {
        return result;
    }
    if result != file::FILE_STAT_BYTES as u32 {
        return ERR_IO;
    }
    let mut bytes = [0u8; 8];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = read_data_byte(index);
    }
    *kind = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    *size = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    0
}

/// Open a kernel-visible file for reading. Returns a host handle or `ERR_*`.
pub(crate) fn kernel_open(path: &[u8]) -> u32 {
    let len = match stage_kernel_path(path) {
        Ok(len) => len,
        Err(error) => return error,
    };
    let result = bridge(
        NO_APP,
        file::op::OPEN,
        path_ptr() as u32,
        len,
        file::open_mode::READ,
        0,
    );
    if is_error(result) {
        return result;
    }
    if result == 0 {
        return ERR_IO;
    }
    result
}

/// Read up to `max` bytes from a kernel file handle into the data staging
/// buffer. Returns a slice of the staged bytes, or an `ERR_*` code. The
/// slice is valid until the next bridge call.
pub(crate) fn kernel_read_stage(handle: u32, max: usize) -> Result<&'static [u8], u32> {
    let count = max.min(file::FILE_IO_MAX) as u32;
    if count == 0 {
        return Ok(&[]);
    }
    let result = bridge(NO_APP, file::op::READ, handle, data_ptr() as u32, count, 0);
    if is_error(result) {
        return Err(result);
    }
    let n = result.min(count) as usize;
    // SAFETY: the staging buffer is kernel RAM and is not written until the
    // next bridge call.
    Ok(unsafe { core::slice::from_raw_parts(data_ptr() as *const u8, n) })
}

/// Read up to `out.len()` bytes from a kernel file handle. Returns the byte
/// count or an `ERR_*` code.
pub(crate) fn kernel_read(handle: u32, out: &mut [u8]) -> u32 {
    let slice = match kernel_read_stage(handle, out.len()) {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    crate::copy_words(out.as_mut_ptr() as u32, data_ptr(), slice.len());
    slice.len() as u32
}

/// Close a kernel file handle.
pub(crate) fn kernel_close(handle: u32) -> u32 {
    let result = bridge(NO_APP, file::op::CLOSE, handle, 0, 0, 0);
    if is_error(result) { result } else { 0 }
}

/// List a kernel-visible folder into `out`. Returns the byte count or `ERR_*`.
pub(crate) fn kernel_list(path: &[u8], out: &mut [u8]) -> u32 {
    let len = match stage_kernel_path(path) {
        Ok(len) => len,
        Err(error) => return error,
    };
    let count = out.len().min(file::FILE_IO_MAX) as u32;
    let result = bridge(
        NO_APP,
        file::op::LIST,
        path_ptr() as u32,
        len,
        data_ptr() as u32,
        count,
    );
    if is_error(result) {
        return result;
    }
    let n = result.min(count) as usize;
    crate::copy_words(out.as_mut_ptr() as u32, data_ptr(), n);
    n as u32
}

/// Copy a path from user memory into the path staging buffer.
fn stage_path(root_pa: u32, user_ptr: u32, len: u32) -> Result<u32, u32> {
    if len as usize > file::FILE_PATH_MAX {
        return Err(ERR_BAD_PATH);
    }
    if len > 0 && !copy_user_bytes(root_pa, user_ptr, len, path_ptr()) {
        return Err(ERR_BAD_BUFFER);
    }
    Ok(len)
}

fn lookup(owner: usize, fd: u32) -> Option<u32> {
    let state = unsafe { &*STATE.0.get() };
    let handle = *state.processes[owner].fds.get(fd as usize)?;
    (handle != 0).then_some(handle)
}

fn set_fd(owner: usize, index: usize, handle: u32) {
    let state = unsafe { &mut *STATE.0.get() };
    state.processes[owner].fds[index] = handle;
}

pub fn open(owner: usize, root_pa: u32, user_ptr: u32, len: u32, mode: u32) -> u32 {
    if mode != file::open_mode::READ && mode != file::open_mode::WRITE {
        return ERR_BAD_COMMAND;
    }
    let len = match stage_path(root_pa, user_ptr, len) {
        Ok(len) => len,
        Err(error) => return error,
    };
    let slot = {
        let state = unsafe { &*STATE.0.get() };
        match state.processes[owner].fds.iter().position(|&h| h == 0) {
            Some(index) => index,
            None => return ERR_NO_SPACE,
        }
    };
    let result = bridge(
        app_of(owner),
        file::op::OPEN,
        path_ptr() as u32,
        len,
        mode,
        0,
    );
    if is_error(result) {
        return result;
    }
    if result == 0 {
        return ERR_IO;
    }
    set_fd(owner, slot, result);
    slot as u32
}

pub fn read(owner: usize, root_pa: u32, fd: u32, user_ptr: u32, len: u32) -> u32 {
    let handle = match lookup(owner, fd) {
        Some(handle) => handle,
        None => return ERR_BAD_FD,
    };
    let count = (len as usize).min(file::FILE_IO_MAX) as u32;
    if count == 0 {
        return 0;
    }
    if !user_range_writable(root_pa, user_ptr, count) {
        return ERR_BAD_BUFFER;
    }
    let result = bridge(
        app_of(owner),
        file::op::READ,
        handle,
        data_ptr() as u32,
        count,
        0,
    );
    if is_error(result) {
        return result;
    }
    let result = result.min(count);
    if result > 0 && !copy_bytes_to_user(root_pa, data_ptr(), user_ptr, result) {
        return ERR_BAD_BUFFER;
    }
    result
}

pub fn write(owner: usize, root_pa: u32, fd: u32, user_ptr: u32, len: u32) -> u32 {
    let handle = match lookup(owner, fd) {
        Some(handle) => handle,
        None => return ERR_BAD_FD,
    };
    let count = (len as usize).min(file::FILE_IO_MAX) as u32;
    if count == 0 {
        return 0;
    }
    if !user_range_readable(root_pa, user_ptr, count) {
        return ERR_BAD_BUFFER;
    }
    if !copy_user_bytes(root_pa, user_ptr, count, data_ptr()) {
        return ERR_BAD_BUFFER;
    }
    let result = bridge(
        app_of(owner),
        file::op::WRITE,
        handle,
        data_ptr() as u32,
        count,
        0,
    );
    if is_error(result) {
        return result;
    }
    result.min(count)
}

pub fn close(owner: usize, fd: u32) -> u32 {
    let handle = match lookup(owner, fd) {
        Some(handle) => handle,
        None => return ERR_BAD_FD,
    };
    let result = bridge(app_of(owner), file::op::CLOSE, handle, 0, 0, 0);
    set_fd(owner, fd as usize, 0);
    if is_error(result) { result } else { 0 }
}

/// Close every open file of a process, for example when it exits.
pub fn close_owned_by(owner: usize) {
    for fd in 0..MAX_FDS as u32 {
        if lookup(owner, fd).is_some() {
            let _ = close(owner, fd);
        }
    }
}

pub fn stat(owner: usize, root_pa: u32, user_ptr: u32, len: u32, out_ptr: u32) -> u32 {
    let len = match stage_path(root_pa, user_ptr, len) {
        Ok(len) => len,
        Err(error) => return error,
    };
    if !user_range_writable(root_pa, out_ptr, file::FILE_STAT_BYTES as u32) {
        return ERR_BAD_BUFFER;
    }
    let result = bridge(
        app_of(owner),
        file::op::STAT,
        path_ptr() as u32,
        len,
        data_ptr() as u32,
        0,
    );
    if is_error(result) {
        return result;
    }
    if result != file::FILE_STAT_BYTES as u32 {
        return ERR_IO;
    }
    if !copy_bytes_to_user(
        root_pa,
        data_ptr(),
        out_ptr,
        file::FILE_STAT_BYTES as u32,
    ) {
        return ERR_BAD_BUFFER;
    }
    0
}

pub fn list(
    owner: usize,
    root_pa: u32,
    user_ptr: u32,
    len: u32,
    out_ptr: u32,
    out_len: u32,
) -> u32 {
    let len = match stage_path(root_pa, user_ptr, len) {
        Ok(len) => len,
        Err(error) => return error,
    };
    let count = (out_len as usize).min(file::FILE_IO_MAX) as u32;
    if count > 0 && !user_range_writable(root_pa, out_ptr, count) {
        return ERR_BAD_BUFFER;
    }
    let result = bridge(
        app_of(owner),
        file::op::LIST,
        path_ptr() as u32,
        len,
        data_ptr() as u32,
        count,
    );
    if is_error(result) {
        return result;
    }
    let result = result.min(count);
    if result > 0 && !copy_bytes_to_user(root_pa, data_ptr(), out_ptr, result) {
        return ERR_BAD_BUFFER;
    }
    result
}

pub fn create(owner: usize, root_pa: u32, user_ptr: u32, len: u32) -> u32 {
    let len = match stage_path(root_pa, user_ptr, len) {
        Ok(len) => len,
        Err(error) => return error,
    };
    let result = bridge(
        app_of(owner),
        file::op::CREATE,
        path_ptr() as u32,
        len,
        0,
        0,
    );
    if is_error(result) { result } else { 0 }
}

pub fn delete(owner: usize, root_pa: u32, user_ptr: u32, len: u32) -> u32 {
    let len = match stage_path(root_pa, user_ptr, len) {
        Ok(len) => len,
        Err(error) => return error,
    };
    let result = bridge(
        app_of(owner),
        file::op::DELETE,
        path_ptr() as u32,
        len,
        0,
        0,
    );
    if is_error(result) { result } else { 0 }
}

pub fn mkdir(owner: usize, root_pa: u32, user_ptr: u32, len: u32) -> u32 {
    let len = match stage_path(root_pa, user_ptr, len) {
        Ok(len) => len,
        Err(error) => return error,
    };
    let result = bridge(
        app_of(owner),
        file::op::MKDIR,
        path_ptr() as u32,
        len,
        0,
        0,
    );
    if is_error(result) { result } else { 0 }
}

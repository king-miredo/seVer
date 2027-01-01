//! Kernel TCP socket syscalls backed by the VM host network bridge.
//!
//! Each process has a small table of socket descriptors that maps local
//! numbers (1 or more) to host bridge handles. The host name and data go
//! through static kernel staging buffers at known RAM addresses. User buffers
//! are checked before any copy. Calls return at once; the host moves bytes in
//! the background.

use core::cell::UnsafeCell;

use sver_abi::net::{
    self, NET_APP, NET_ARG0, NET_ARG1, NET_ARG2, NET_ARG3, NET_GO, NET_OP, NET_RESULT,
};
use sver_abi::syscall::{
    ERR_BAD_BUFFER, ERR_BAD_COMMAND, ERR_BAD_FD, ERR_NO_SPACE, is_error,
};

use crate::{
    STATE, copy_bytes_to_user, copy_user_bytes, read32, user_range_readable, user_range_writable,
    write32,
};

/// Socket descriptors per process. One entry holds a host bridge handle; 0
/// means the slot is free.
pub const MAX_SOCKETS: usize = 8;

#[repr(align(4))]
struct Staging<const N: usize>([u8; N]);

struct StagingCell<const N: usize>(UnsafeCell<Staging<N>>);

// SAFETY: the kernel has one core. Network syscalls run with supervisor
// interrupts disabled and use the staging buffers one at a time.
unsafe impl<const N: usize> Sync for StagingCell<N> {}

static HOST: StagingCell<{ net::NET_HOST_MAX }> =
    StagingCell(UnsafeCell::new(Staging([0; net::NET_HOST_MAX])));
static DATA: StagingCell<{ net::NET_IO_MAX }> =
    StagingCell(UnsafeCell::new(Staging([0; net::NET_IO_MAX])));

fn host_ptr() -> *mut u8 {
    HOST.0.get().cast::<u8>()
}

fn data_ptr() -> *mut u8 {
    DATA.0.get().cast::<u8>()
}

/// App table index of the app that process `owner` runs, or `NO_APP`.
fn app_of(owner: usize) -> u32 {
    crate::apps::app_index_for_process(owner)
}

fn bridge(app: u32, op: u32, arg0: u32, arg1: u32, arg2: u32, arg3: u32) -> u32 {
    write32(NET_APP, app);
    write32(NET_ARG0, arg0);
    write32(NET_ARG1, arg1);
    write32(NET_ARG2, arg2);
    write32(NET_ARG3, arg3);
    write32(NET_OP, op);
    write32(NET_GO, 1);
    read32(NET_RESULT)
}

fn lookup(owner: usize, fd: u32) -> Option<(usize, u32)> {
    if fd == 0 || fd as usize > MAX_SOCKETS {
        return None;
    }
    let index = fd as usize - 1;
    let state = unsafe { &*STATE.0.get() };
    let handle = state.processes[owner].sockets[index];
    (handle != 0).then_some((index, handle))
}

fn set_socket(owner: usize, index: usize, handle: u32) {
    let state = unsafe { &mut *STATE.0.get() };
    state.processes[owner].sockets[index] = handle;
}

pub fn open(owner: usize, root_pa: u32, host_ptr_user: u32, host_len: u32, port: u32) -> u32 {
    open_kind(owner, root_pa, host_ptr_user, host_len, port, net::op::OPEN)
}

pub fn open_tls(owner: usize, root_pa: u32, host_ptr_user: u32, host_len: u32, port: u32) -> u32 {
    open_kind(owner, root_pa, host_ptr_user, host_len, port, net::op::TLS_OPEN)
}

fn open_kind(
    owner: usize,
    root_pa: u32,
    host_ptr_user: u32,
    host_len: u32,
    port: u32,
    op: u32,
) -> u32 {
    if host_len == 0 || host_len as usize > net::NET_HOST_MAX || !net::valid_port(port) {
        return ERR_BAD_COMMAND;
    }
    if !copy_user_bytes(root_pa, host_ptr_user, host_len, host_ptr()) {
        return ERR_BAD_BUFFER;
    }
    let slot = {
        let state = unsafe { &*STATE.0.get() };
        match state.processes[owner]
            .sockets
            .iter()
            .position(|&handle| handle == 0)
        {
            Some(index) => index,
            None => return ERR_NO_SPACE,
        }
    };
    let result = bridge(
        app_of(owner),
        op,
        host_ptr() as u32,
        host_len,
        port,
        0,
    );
    if is_error(result) {
        return result;
    }
    if result == 0 {
        // The host waits for the user's permission answer. The app retries.
        return 0;
    }
    set_socket(owner, slot, result);
    (slot + 1) as u32
}

pub fn state(owner: usize, fd: u32) -> u32 {
    let (_, handle) = match lookup(owner, fd) {
        Some(entry) => entry,
        None => return ERR_BAD_FD,
    };
    bridge(app_of(owner), net::op::STATE, handle, 0, 0, 0)
}

pub fn send(owner: usize, root_pa: u32, fd: u32, user_ptr: u32, len: u32) -> u32 {
    let (_, handle) = match lookup(owner, fd) {
        Some(entry) => entry,
        None => return ERR_BAD_FD,
    };
    let count = (len as usize).min(net::NET_IO_MAX) as u32;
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
        net::op::SEND,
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

pub fn recv(owner: usize, root_pa: u32, fd: u32, user_ptr: u32, len: u32) -> u32 {
    let (_, handle) = match lookup(owner, fd) {
        Some(entry) => entry,
        None => return ERR_BAD_FD,
    };
    let count = (len as usize).min(net::NET_IO_MAX) as u32;
    if count == 0 {
        return 0;
    }
    if !user_range_writable(root_pa, user_ptr, count) {
        return ERR_BAD_BUFFER;
    }
    let result = bridge(
        app_of(owner),
        net::op::RECV,
        handle,
        data_ptr() as u32,
        count,
        0,
    );
    if is_error(result) {
        return result;
    }
    let count = result.min(count);
    if count > 0 && !copy_bytes_to_user(root_pa, data_ptr(), user_ptr, count) {
        return ERR_BAD_BUFFER;
    }
    count
}

pub fn close(owner: usize, fd: u32) -> u32 {
    let (index, handle) = match lookup(owner, fd) {
        Some(entry) => entry,
        None => return ERR_BAD_FD,
    };
    let result = bridge(app_of(owner), net::op::CLOSE, handle, 0, 0, 0);
    set_socket(owner, index, 0);
    if is_error(result) { result } else { 0 }
}

/// Close every open socket of a process, for example when it exits.
pub fn close_owned_by(owner: usize) {
    for fd in 1..=MAX_SOCKETS as u32 {
        if lookup(owner, fd).is_some() {
            let _ = close(owner, fd);
        }
    }
}

//! Host network bridge registers, TCP socket constants and helpers.
//!
//! The host network bridge lives in the device window after the host display
//! registers. Guest code uses the socket syscalls in [`crate::syscall`]; the
//! kernel talks to the bridge registers. The bridge carries plain TCP streams
//! and TLS streams: the host resolves host names, opens the TCP connection and,
//! for TLS, does the handshake, certificate check and SNI. All registers are
//! 32-bit words and supervisor only.

/// Host network bridge registers start here.
pub const NET_BASE: u32 = 0x1000_0900;
/// Write-only: network operation code. See [`op`].
pub const NET_OP: u32 = NET_BASE;
/// Write-only: operation argument 0.
pub const NET_ARG0: u32 = NET_BASE + 4;
/// Write-only: operation argument 1.
pub const NET_ARG1: u32 = NET_BASE + 8;
/// Write-only: operation argument 2.
pub const NET_ARG2: u32 = NET_BASE + 12;
/// Write-only: operation argument 3.
pub const NET_ARG3: u32 = NET_BASE + 16;
/// Write-only: store 1 to run the operation.
pub const NET_GO: u32 = NET_BASE + 20;
/// Read-only: result of the last operation (value or `ERR_*`).
pub const NET_RESULT: u32 = NET_BASE + 24;
/// Write-only: app table index of the app that runs the next network
/// operation, or `NO_APP` for kernel operations (supervisor only).
pub const NET_APP: u32 = NET_BASE + 28;
/// End of the host network bridge register block.
pub const NET_REGS_END: u32 = NET_BASE + 32;

/// Host network bridge operation codes.
pub mod op {
    /// Start a TCP connection. `arg0` is the host address in guest RAM,
    /// `arg1` the host byte length, `arg2` the port. Returns a host handle
    /// (1 or more), 0 when the host waits for the user's permission answer,
    /// or `ERR_*`.
    pub const OPEN: u32 = 1;
    /// Read the state of a connection. `arg0` is the host handle. Returns a
    /// mask of the `state` bits or `ERR_*`.
    pub const STATE: u32 = 2;
    /// Queue bytes for sending. `arg0` is the handle, `arg1` the data
    /// address, `arg2` the byte count. Returns the byte count accepted (0
    /// when the send buffer is full) or `ERR_*`.
    pub const SEND: u32 = 3;
    /// Take received bytes. `arg0` is the handle, `arg1` the buffer address,
    /// `arg2` the byte count. Returns the byte count written (0 when none is
    /// ready) or `ERR_*`.
    pub const RECV: u32 = 4;
    /// Close a connection and free its handle. `arg0` is the handle.
    pub const CLOSE: u32 = 5;
    /// Start a TLS connection over TCP. Arguments and return values are the
    /// same as [`OPEN`]; the host does the TLS handshake and the guest keeps
    /// the same plain stream calls. The handle shares the connection pool
    /// with [`OPEN`].
    pub const TLS_OPEN: u32 = 6;
}

/// State flags returned by `net_state` and the bridge `STATE` operation.
pub mod state {
    /// The host is still resolving the name or connecting.
    pub const CONNECTING: u32 = 1 << 0;
    /// The connection is open for sending and receiving.
    pub const OPEN: u32 = 1 << 1;
    /// The peer closed its side. Buffered bytes may still be present.
    pub const EOF: u32 = 1 << 2;
    /// The name lookup, connect or connection failed.
    pub const ERROR: u32 = 1 << 3;
    /// Received bytes are buffered, or the connection has ended.
    pub const READABLE: u32 = 1 << 4;
    /// The connection is open and the send buffer has room.
    pub const WRITABLE: u32 = 1 << 5;
}

/// Largest host name or address accepted, in bytes.
pub const NET_HOST_MAX: usize = 255;
/// Largest byte count in one send or receive call.
pub const NET_IO_MAX: usize = 4096;
/// Largest number of open connections in the host bridge.
pub const NET_MAX_OPEN: usize = 16;
/// Bytes the host buffers for each direction of a connection.
pub const NET_BUFFER: usize = 64 * 1024;
/// Smallest valid TCP port.
pub const NET_PORT_MIN: u32 = 1;
/// Largest valid TCP port.
pub const NET_PORT_MAX: u32 = 65535;

/// True for a valid TCP port.
pub const fn valid_port(port: u32) -> bool {
    port >= NET_PORT_MIN && port <= NET_PORT_MAX
}

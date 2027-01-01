//! Host network backend trait used by the VM network bridge.
//!
//! The VM owns the bridge registers and copies data between guest RAM and the
//! backend. A backend maps the operations to host TCP sockets. Calls return
//! at once; the backend moves bytes in the background and buffers them per
//! connection.

/// State of a host network connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetStatus {
    /// The host is still resolving the name or connecting.
    pub connecting: bool,
    /// The connection is open for sending and receiving.
    pub open: bool,
    /// The peer closed its side. Buffered bytes may still be present.
    pub eof: bool,
    /// The connection or the connect failed.
    pub error: bool,
    /// Received bytes are buffered, or the connection has ended.
    pub readable: bool,
    /// The connection is open and the send buffer has room.
    pub writable: bool,
}

/// Errors a host network backend can return. The bridge maps them to `ERR_*`
/// syscall error values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetError {
    BadHost,
    BadPort,
    Io,
    NoSpace,
    BadHandle,
}

/// Socket operations implemented by a host backend.
pub trait HostNet {
    /// Start a TCP connection to `host:port`. Returns a host handle (1 or
    /// more).
    fn open(&mut self, host: &str, port: u16) -> Result<u32, NetError>;
    /// Start a TLS connection over TCP to `host:port`. The host does the
    /// handshake, certificate check and SNI. Returns a host handle (1 or
    /// more) from the same pool as [`HostNet::open`].
    fn open_tls(&mut self, host: &str, port: u16) -> Result<u32, NetError>;
    /// Current state of a connection.
    fn state(&mut self, handle: u32) -> Result<NetStatus, NetError>;
    /// Queue up to `data.len()` bytes. Returns the count accepted (0 when the
    /// send buffer is full).
    fn send(&mut self, handle: u32, data: &[u8]) -> Result<usize, NetError>;
    /// Take buffered bytes into `buf`. Returns the count (0 when none).
    fn recv(&mut self, handle: u32, buf: &mut [u8]) -> Result<usize, NetError>;
    /// Close a connection and free its handle.
    fn close(&mut self, handle: u32) -> Result<(), NetError>;
}

/// Result of the host network permission check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetDecision {
    /// The operation may run.
    Allow,
    /// The app is denied, or the global network switch is off.
    Deny,
    /// The host must ask the user first.
    Ask,
}

/// Permission check for new host network connections. The host bridge calls
/// it before `net_open`. `answers` holds the current `permissions` file
/// bytes and `settings` the current `settings` file bytes.
pub trait NetGuard {
    fn check_network(
        &mut self,
        app_id: &[u8],
        requested: u32,
        answers: &[u8],
        settings: &[u8],
    ) -> NetDecision;
}

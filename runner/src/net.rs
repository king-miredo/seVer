//! Host TCP and TLS backend for the VM network bridge.
//!
//! Each connection runs on its own helper thread. The thread resolves the
//! host name, connects, and moves bytes between the socket and two buffers.
//! For TLS it also runs the rustls handshake and the record loop; the guest
//! sees the same plain stream and the same socket calls. Guest-facing calls
//! lock a small state record and return at once, so a slow name lookup,
//! connect or page load never blocks the runner or the UI.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore};
use sver_vm::net::{NET_BUFFER, NET_HOST_MAX, NET_MAX_OPEN, valid_port};
use sver_vm::{HostNet, NetError, NetStatus};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const IO_TIMEOUT: Duration = Duration::from_millis(50);

#[cfg(all(feature = "tls-aws-lc-rs", feature = "tls-pure"))]
compile_error!("select only one TLS provider feature: tls-aws-lc-rs or tls-pure");
#[cfg(not(any(feature = "tls-aws-lc-rs", feature = "tls-pure")))]
compile_error!("select one TLS provider feature: tls-aws-lc-rs (default) or tls-pure");

/// Crypto provider chosen at build time. This function and
/// [`tls_protocol_versions`] hold the whole provider choice.
fn tls_provider() -> Arc<rustls::crypto::CryptoProvider> {
    #[cfg(feature = "tls-aws-lc-rs")]
    {
        Arc::new(rustls::crypto::aws_lc_rs::default_provider())
    }
    #[cfg(feature = "tls-pure")]
    {
        Arc::new(rustls_pure::provider())
    }
}

/// Protocol versions for the selected provider. The pure provider is TLS 1.3
/// only; the default provider allows TLS 1.2 and 1.3.
#[cfg(feature = "tls-aws-lc-rs")]
static TLS_PROTOCOL_VERSIONS: &[&rustls::SupportedProtocolVersion] =
    &[&rustls::version::TLS13, &rustls::version::TLS12];
#[cfg(feature = "tls-pure")]
static TLS_PROTOCOL_VERSIONS: &[&rustls::SupportedProtocolVersion] = &[&rustls::version::TLS13];

fn tls_protocol_versions() -> &'static [&'static rustls::SupportedProtocolVersion] {
    TLS_PROTOCOL_VERSIONS
}

fn build_client_config(roots: RootCertStore) -> ClientConfig {
    let mut config = ClientConfig::builder_with_provider(tls_provider())
        .with_protocol_versions(tls_protocol_versions())
        .expect("TLS provider supports the selected protocol versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config
}

/// Production TLS client config: webpki roots, HTTP/1.1 ALPN, no client
/// certificate and no CA override.
fn tls_client_config() -> ClientConfig {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    build_client_config(roots)
}

struct Conn {
    connecting: bool,
    open: bool,
    eof: bool,
    error: bool,
    closed: bool,
    rx: VecDeque<u8>,
    tx: VecDeque<u8>,
}

impl Conn {
    fn new() -> Self {
        Conn {
            connecting: true,
            open: false,
            eof: false,
            error: false,
            closed: false,
            rx: VecDeque::new(),
            tx: VecDeque::new(),
        }
    }
}

type Shared = Arc<Mutex<Conn>>;

/// TCP and TLS connections serviced by host threads. Handles are 1 to
/// `NET_MAX_OPEN`; plain and TLS connections share the pool.
pub struct TcpNet {
    conns: HashMap<u32, Shared>,
    tls: Arc<ClientConfig>,
}

impl Default for TcpNet {
    fn default() -> Self {
        TcpNet {
            conns: HashMap::new(),
            tls: Arc::new(tls_client_config()),
        }
    }
}

impl TcpNet {
    pub fn new() -> Self {
        TcpNet::default()
    }

    fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Conn> {
        shared.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn free_handle(&self) -> Result<u32, NetError> {
        (1..=NET_MAX_OPEN as u32)
            .find(|handle| !self.conns.contains_key(handle))
            .ok_or(NetError::NoSpace)
    }

    /// Record a connection only after its worker thread started. A failed
    /// start must not keep the handle slot.
    fn register<T>(
        &mut self,
        handle: u32,
        shared: Shared,
        spawned: std::io::Result<T>,
    ) -> Result<u32, NetError> {
        spawned.map_err(|_| NetError::Io)?;
        self.conns.insert(handle, shared);
        Ok(handle)
    }
}

impl Drop for TcpNet {
    fn drop(&mut self) {
        // Tell every worker to stop and close its socket. The workers are
        // detached, so a connect in progress ends at its timeout.
        for shared in self.conns.values() {
            let mut conn = TcpNet::lock(shared);
            conn.closed = true;
        }
    }
}

fn connect(host: &str, port: u16) -> Option<TcpStream> {
    let addrs: Vec<SocketAddr> = (host, port).to_socket_addrs().ok()?.collect();
    for addr in addrs {
        if let Ok(stream) = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            return Some(stream);
        }
    }
    None
}

fn is_timeout(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

fn is_timeout_or_interrupted(error: &std::io::Error) -> bool {
    is_timeout(error) || error.kind() == std::io::ErrorKind::Interrupted
}

fn check_host(host: &str, port: u16) -> Result<(), NetError> {
    if host.is_empty() || host.len() > NET_HOST_MAX || host.contains('\0') {
        return Err(NetError::BadHost);
    }
    if !valid_port(u32::from(port)) {
        return Err(NetError::BadPort);
    }
    Ok(())
}

/// Connect before `deadline` (connect plus handshake share one timeout).
fn connect_before(host: &str, port: u16, deadline: Instant) -> Option<TcpStream> {
    let addrs: Vec<SocketAddr> = (host, port).to_socket_addrs().ok()?.collect();
    for addr in addrs {
        let left = deadline.checked_duration_since(Instant::now())?;
        if left.is_zero() {
            return None;
        }
        if let Ok(stream) = TcpStream::connect_timeout(&addr, left) {
            return Some(stream);
        }
        if Instant::now() >= deadline {
            return None;
        }
    }
    None
}

fn fail_tls(shared: &Shared) {
    let mut conn = TcpNet::lock(shared);
    conn.connecting = false;
    conn.open = false;
    conn.error = true;
}

/// Run the client TLS handshake without exposing plaintext. Handshake bytes
/// are flushed before this returns true. The deadline covers connect plus
/// handshake.
fn tls_handshake(
    tls: &mut ClientConnection,
    stream: &mut TcpStream,
    shared: &Shared,
    deadline: Instant,
) -> bool {
    loop {
        if TcpNet::lock(shared).closed || Instant::now() >= deadline {
            return false;
        }
        let mut progress = false;
        while tls.wants_write() {
            match tls.write_tls(stream) {
                Ok(0) => break,
                Ok(_) => progress = true,
                Err(error) if is_timeout_or_interrupted(&error) => break,
                Err(_) => return false,
            }
        }
        if !tls.is_handshaking() {
            break;
        }
        match tls.read_tls(stream) {
            Ok(0) => return false,
            Ok(_) => {
                progress = true;
                if tls.process_new_packets().is_err() {
                    return false;
                }
            }
            Err(error) if is_timeout_or_interrupted(&error) => {}
            Err(_) => return false,
        }
        if !progress {
            thread::sleep(Duration::from_millis(5));
        }
    }
    while tls.wants_write() {
        if Instant::now() >= deadline {
            return false;
        }
        match tls.write_tls(stream) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) if is_timeout_or_interrupted(&error) => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(_) => return false,
        }
    }
    true
}

/// TLS worker: connect, handshake, then move plaintext between the guest
/// buffers and the TLS stream. Certificate or protocol failures set `ERROR`
/// before any guest plaintext is delivered.
fn tls_worker(
    shared: Shared,
    config: Arc<ClientConfig>,
    host: String,
    port: u16,
    server_name: ServerName<'static>,
) {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let mut stream = match connect_before(&host, port, deadline) {
        Some(stream) => stream,
        None => {
            fail_tls(&shared);
            return;
        }
    };
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let mut tls = match ClientConnection::new(config, server_name) {
        Ok(tls) => tls,
        Err(_) => {
            fail_tls(&shared);
            let _ = stream.shutdown(Shutdown::Both);
            return;
        }
    };
    if !tls_handshake(&mut tls, &mut stream, &shared, deadline) {
        fail_tls(&shared);
        let _ = stream.shutdown(Shutdown::Both);
        return;
    }
    {
        let mut conn = TcpNet::lock(&shared);
        if conn.closed {
            let _ = stream.shutdown(Shutdown::Both);
            return;
        }
        conn.connecting = false;
        conn.open = true;
    }
    let mut pending: Vec<u8> = Vec::new();
    let mut buffer = [0u8; 8192];
    let mut tcp_eof = false;
    loop {
        let (room, closed) = {
            let mut conn = TcpNet::lock(&shared);
            if conn.closed {
                (0, true)
            } else {
                if pending.is_empty() && !conn.tx.is_empty() {
                    let take = conn.tx.len().min(16 * 1024);
                    pending.extend(conn.tx.drain(..take));
                }
                (NET_BUFFER.saturating_sub(conn.rx.len()), false)
            }
        };
        if closed {
            let _ = tls.send_close_notify();
            while tls.wants_write() {
                match tls.write_tls(&mut stream) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            let _ = stream.shutdown(Shutdown::Both);
            return;
        }
        let mut progress = false;
        if !pending.is_empty() {
            match tls.writer().write(&pending) {
                Ok(0) => {}
                Ok(count) => {
                    pending.drain(..count);
                    progress = true;
                }
                Err(_) => {
                    fail_tls(&shared);
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
            }
        }
        while tls.wants_write() {
            match tls.write_tls(&mut stream) {
                Ok(0) => break,
                Ok(_) => progress = true,
                Err(error) if is_timeout_or_interrupted(&error) => break,
                Err(_) => {
                    fail_tls(&shared);
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
            }
        }
        if room > 0 && !tcp_eof {
            match tls.read_tls(&mut stream) {
                Ok(0) => tcp_eof = true,
                Ok(_) => {
                    progress = true;
                    if tls.process_new_packets().is_err() {
                        fail_tls(&shared);
                        let _ = stream.shutdown(Shutdown::Both);
                        return;
                    }
                }
                Err(error) if is_timeout_or_interrupted(&error) => {}
                Err(_) => {
                    fail_tls(&shared);
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
            }
        }
        let mut peer_closed = false;
        let mut rx_full = false;
        loop {
            let room = {
                let conn = TcpNet::lock(&shared);
                NET_BUFFER.saturating_sub(conn.rx.len())
            };
            if room == 0 {
                rx_full = true;
                break;
            }
            let take = room.min(buffer.len());
            match tls.reader().read(&mut buffer[..take]) {
                Ok(0) => {
                    peer_closed = true;
                    break;
                }
                Ok(count) => {
                    progress = true;
                    let mut conn = TcpNet::lock(&shared);
                    conn.rx.extend(&buffer[..count]);
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                    peer_closed = true;
                    break;
                }
                Err(_) => {
                    fail_tls(&shared);
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
            }
        }
        if (peer_closed || tcp_eof) && !rx_full {
            let _ = tls.send_close_notify();
            while tls.wants_write() {
                match tls.write_tls(&mut stream) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            let mut conn = TcpNet::lock(&shared);
            conn.eof = true;
            conn.open = false;
            let _ = stream.shutdown(Shutdown::Both);
            return;
        }
        if !progress {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn worker(shared: Shared, host: String, port: u16) {
    let stream = match connect(&host, port) {
        Some(stream) => stream,
        None => {
            let mut conn = TcpNet::lock(&shared);
            conn.connecting = false;
            conn.error = true;
            return;
        }
    };
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    {
        let mut conn = TcpNet::lock(&shared);
        if conn.closed {
            let _ = stream.shutdown(Shutdown::Both);
            return;
        }
        conn.connecting = false;
        conn.open = true;
    }
    let mut pending: Vec<u8> = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let room = {
            let mut conn = TcpNet::lock(&shared);
            if conn.closed {
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
            if pending.is_empty() && !conn.tx.is_empty() {
                let take = conn.tx.len().min(16 * 1024);
                pending.extend(conn.tx.drain(..take));
            }
            NET_BUFFER - conn.rx.len()
        };
        if !pending.is_empty() {
            match (&stream).write(&pending) {
                Ok(0) => {
                    let mut conn = TcpNet::lock(&shared);
                    conn.open = false;
                    conn.error = true;
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
                Ok(count) => {
                    pending.drain(..count);
                }
                Err(error)
                    if is_timeout(&error) || error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => {
                    let mut conn = TcpNet::lock(&shared);
                    conn.open = false;
                    conn.error = true;
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
            }
        }
        if room > 0 {
            let take = room.min(buffer.len());
            match (&stream).read(&mut buffer[..take]) {
                Ok(0) => {
                    let mut conn = TcpNet::lock(&shared);
                    conn.eof = true;
                    conn.open = false;
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
                Ok(count) => {
                    let mut conn = TcpNet::lock(&shared);
                    for &byte in &buffer[..count] {
                        conn.rx.push_back(byte);
                    }
                }
                Err(error)
                    if is_timeout(&error) || error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => {
                    let mut conn = TcpNet::lock(&shared);
                    conn.open = false;
                    conn.error = true;
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
            }
        } else {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl HostNet for TcpNet {
    fn open(&mut self, host: &str, port: u16) -> Result<u32, NetError> {
        check_host(host, port)?;
        let handle = self.free_handle()?;
        let shared: Shared = Arc::new(Mutex::new(Conn::new()));
        let host = host.to_string();
        let worker_shared = Arc::clone(&shared);
        let spawned = thread::Builder::new()
            .name(format!("net-{handle}"))
            .spawn(move || worker(worker_shared, host, port));
        self.register(handle, shared, spawned)
    }

    fn open_tls(&mut self, host: &str, port: u16) -> Result<u32, NetError> {
        check_host(host, port)?;
        let server_name = ServerName::try_from(host.to_string()).map_err(|_| NetError::BadHost)?;
        let handle = self.free_handle()?;
        let shared: Shared = Arc::new(Mutex::new(Conn::new()));
        let host = host.to_string();
        let worker_shared = Arc::clone(&shared);
        let config = Arc::clone(&self.tls);
        let spawned = thread::Builder::new()
            .name(format!("tls-{handle}"))
            .spawn(move || tls_worker(worker_shared, config, host, port, server_name));
        self.register(handle, shared, spawned)
    }

    fn state(&mut self, handle: u32) -> Result<NetStatus, NetError> {
        let shared = self.conns.get(&handle).ok_or(NetError::BadHandle)?;
        let conn = Self::lock(shared);
        if conn.closed {
            return Err(NetError::BadHandle);
        }
        let writable = conn.open && !conn.eof && !conn.error && conn.tx.len() < NET_BUFFER;
        Ok(NetStatus {
            connecting: conn.connecting,
            open: conn.open,
            eof: conn.eof,
            error: conn.error,
            readable: !conn.rx.is_empty() || conn.eof || conn.error,
            writable,
        })
    }

    fn send(&mut self, handle: u32, data: &[u8]) -> Result<usize, NetError> {
        let shared = self.conns.get(&handle).ok_or(NetError::BadHandle)?;
        let mut conn = Self::lock(shared);
        if conn.closed {
            return Err(NetError::BadHandle);
        }
        if conn.error || conn.eof {
            return Err(NetError::Io);
        }
        if !conn.open {
            return Ok(0);
        }
        let room = NET_BUFFER.saturating_sub(conn.tx.len());
        let count = data.len().min(room);
        conn.tx.extend(&data[..count]);
        Ok(count)
    }

    fn recv(&mut self, handle: u32, buf: &mut [u8]) -> Result<usize, NetError> {
        let shared = self.conns.get(&handle).ok_or(NetError::BadHandle)?;
        let mut conn = Self::lock(shared);
        if conn.closed {
            return Err(NetError::BadHandle);
        }
        let count = buf.len().min(conn.rx.len());
        for slot in buf.iter_mut().take(count) {
            *slot = conn.rx.pop_front().unwrap_or(0);
        }
        if count == 0 && conn.error {
            return Err(NetError::Io);
        }
        Ok(count)
    }

    fn close(&mut self, handle: u32) -> Result<(), NetError> {
        let shared = self.conns.remove(&handle).ok_or(NetError::BadHandle)?;
        let mut conn = Self::lock(&shared);
        conn.closed = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn echo_round_trip_uses_background_thread() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 16];
            let count = stream.read(&mut buffer).unwrap();
            stream.write_all(&buffer[..count]).unwrap();
            stream.flush().unwrap();
            thread::sleep(Duration::from_millis(100));
        });
        let mut net = TcpNet::new();
        let handle = net.open("127.0.0.1", port).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let status = net.state(handle).unwrap();
            if status.open {
                break;
            }
            assert!(!status.error, "connect failed");
            assert!(std::time::Instant::now() < deadline, "connect timeout");
            thread::sleep(Duration::from_millis(10));
        }
        let sent = net.send(handle, b"ping").unwrap();
        assert_eq!(sent, 4);
        let mut buffer = [0u8; 8];
        let mut got = 0;
        while got == 0 {
            assert!(std::time::Instant::now() < deadline, "echo timeout");
            got = net.recv(handle, &mut buffer).unwrap();
            if got == 0 {
                thread::sleep(Duration::from_millis(10));
            }
        }
        assert_eq!(&buffer[..got], b"ping");
        net.close(handle).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn slow_reader_gets_every_byte_when_buffer_is_full() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let sent: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let expected = sent.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(&sent).unwrap();
            stream.flush().unwrap();
            thread::sleep(Duration::from_millis(100));
        });
        let mut net = TcpNet::new();
        let handle = net.open("127.0.0.1", port).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let status = net.state(handle).unwrap();
            if status.open {
                break;
            }
            assert!(!status.error, "connect failed");
            assert!(std::time::Instant::now() < deadline, "connect timeout");
            thread::sleep(Duration::from_millis(10));
        }
        // Fill the receive buffer while the app is busy, then read in small
        // pieces, as Archaic does while it decodes a picture.
        thread::sleep(Duration::from_millis(200));
        let mut got: Vec<u8> = Vec::new();
        let mut buffer = [0u8; 4096];
        let mut eof = false;
        while !eof {
            assert!(std::time::Instant::now() < deadline, "read timeout");
            let count = net.recv(handle, &mut buffer).unwrap();
            if count > 0 {
                got.extend_from_slice(&buffer[..count]);
                thread::sleep(Duration::from_millis(2));
            } else if net.state(handle).unwrap().eof {
                eof = true;
            } else {
                thread::sleep(Duration::from_millis(5));
            }
        }
        assert_eq!(got.len(), expected.len());
        assert!(got == expected, "received bytes differ from sent bytes");
        net.close(handle).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn connect_failure_sets_error_and_bad_handles_are_rejected() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let mut net = TcpNet::new();
        let handle = net.open("127.0.0.1", port).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let status = net.state(handle).unwrap();
            if status.error {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "error timeout");
            thread::sleep(Duration::from_millis(10));
        }
        assert!(matches!(net.recv(handle, &mut [0u8; 4]), Err(NetError::Io)));
        net.close(handle).unwrap();
        assert!(matches!(net.state(handle), Err(NetError::BadHandle)));
        assert!(matches!(net.open("127.0.0.1", 0), Err(NetError::BadPort)));
        assert!(matches!(net.close(99), Err(NetError::BadHandle)));
    }

    #[test]
    fn failed_worker_start_does_not_keep_the_handle_slot() {
        let mut net = TcpNet::new();
        let shared: Shared = Arc::new(Mutex::new(Conn::new()));
        let failed = net.register(1, shared, Err::<(), _>(std::io::Error::other("no thread")));
        assert!(matches!(failed, Err(NetError::Io)));
        assert!(!net.conns.contains_key(&1));
        // The same slot is free for the next start.
        let shared: Shared = Arc::new(Mutex::new(Conn::new()));
        let handle = net.register(1, shared, Ok(()));
        assert_eq!(handle, Ok(1));
        assert!(net.conns.contains_key(&1));
    }

    #[test]
    fn drop_closes_worker_sockets() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut buffer = [0u8; 8];
            let count = stream.read(&mut buffer).unwrap();
            assert_eq!(count, 0, "worker socket was not closed on drop");
        });
        let mut net = TcpNet::new();
        let handle = net.open("127.0.0.1", port).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let status = net.state(handle).unwrap();
            if status.open {
                break;
            }
            assert!(!status.error, "connect failed");
            assert!(std::time::Instant::now() < deadline, "connect timeout");
            thread::sleep(Duration::from_millis(10));
        }
        // Drop without close: the worker must still shut its socket down.
        drop(net);
        server.join().unwrap();
    }

    const TEST_ROOT: &[u8] = include_bytes!("../tests/data/tls/root.der");
    const TEST_LEAF: &[u8] = include_bytes!("../tests/data/tls/leaf.der");
    const TEST_LEAF_KEY: &[u8] = include_bytes!("../tests/data/tls/leaf-key.der");
    const TEST_UNTRUSTED_LEAF: &[u8] = include_bytes!("../tests/data/tls/untrusted-leaf.der");
    const TEST_UNTRUSTED_KEY: &[u8] = include_bytes!("../tests/data/tls/untrusted-leaf-key.der");

    /// Client that trusts only the fixed test root. Production code never
    /// uses this path.
    fn test_net() -> TcpNet {
        let mut roots = RootCertStore::empty();
        roots
            .add(rustls::pki_types::CertificateDer::from(TEST_ROOT.to_vec()))
            .unwrap();
        TcpNet {
            conns: HashMap::new(),
            tls: Arc::new(build_client_config(roots)),
        }
    }

    fn test_server_config(
        cert: &[u8],
        key: &[u8],
        versions: &[&'static rustls::SupportedProtocolVersion],
    ) -> Arc<rustls::ServerConfig> {
        use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
        let certs = vec![CertificateDer::from(cert.to_vec())];
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.to_vec()));
        let mut config = rustls::ServerConfig::builder_with_provider(tls_provider())
            .with_protocol_versions(versions)
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .unwrap();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Arc::new(config)
    }

    fn tls_test_server(
        config: Arc<rustls::ServerConfig>,
        reply: &'static [u8],
    ) -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let conn = rustls::ServerConnection::new(config).unwrap();
            let mut stream = rustls::StreamOwned::new(conn, stream);
            let mut buffer = [0u8; 256];
            if stream.read(&mut buffer).unwrap_or(0) > 0 {
                stream.write_all(reply).unwrap();
                stream.flush().unwrap();
            }
            stream.conn.send_close_notify();
            let _ = stream.flush();
        });
        (port, server)
    }

    fn wait_for_open(net: &mut TcpNet, handle: u32) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let status = net.state(handle).unwrap();
            if status.open {
                break;
            }
            assert!(!status.error, "TLS connection failed");
            assert!(Instant::now() < deadline, "TLS open timeout");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_for_error(net: &mut TcpNet, handle: u32) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let status = net.state(handle).unwrap();
            if status.error {
                break;
            }
            assert!(Instant::now() < deadline, "TLS error timeout");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn recv_until_eof(net: &mut TcpNet, handle: u32) -> Vec<u8> {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut got = Vec::new();
        let mut buffer = [0u8; 1024];
        loop {
            match net.recv(handle, &mut buffer) {
                Ok(count) if count > 0 => got.extend_from_slice(&buffer[..count]),
                Ok(_) => {
                    if net.state(handle).unwrap().eof {
                        return got;
                    }
                    assert!(Instant::now() < deadline, "TLS recv timeout");
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("TLS recv failed: {error:?}"),
            }
        }
    }

    #[test]
    fn tls_round_trip_uses_background_thread() {
        let config = test_server_config(TEST_LEAF, TEST_LEAF_KEY, &[&rustls::version::TLS13]);
        let (port, server) = tls_test_server(config, b"HTTP/1.1 200 OK\r\n\r\n");
        let mut net = test_net();
        let handle = net.open_tls("localhost", port).unwrap();
        wait_for_open(&mut net, handle);
        let request = b"HEAD / HTTP/1.1\r\n\r\n";
        assert_eq!(net.send(handle, request).unwrap(), request.len());
        let got = recv_until_eof(&mut net, handle);
        assert!(got.starts_with(b"HTTP/1.1 200 OK"));
        net.close(handle).unwrap();
        server.join().unwrap();
    }

    #[cfg(feature = "tls-aws-lc-rs")]
    #[test]
    fn tls_12_works_on_the_default_provider() {
        let config = test_server_config(TEST_LEAF, TEST_LEAF_KEY, &[&rustls::version::TLS12]);
        let (port, server) = tls_test_server(config, b"ok");
        let mut net = test_net();
        let handle = net.open_tls("localhost", port).unwrap();
        wait_for_open(&mut net, handle);
        assert_eq!(net.send(handle, b"ping").unwrap(), 4);
        assert_eq!(recv_until_eof(&mut net, handle), b"ok");
        net.close(handle).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn tls_rejects_wrong_hostname() {
        let config = test_server_config(TEST_LEAF, TEST_LEAF_KEY, &[&rustls::version::TLS13]);
        let (port, server) = tls_test_server(config, b"never");
        let mut net = test_net();
        // The leaf is valid for localhost only.
        let handle = net.open_tls("127.0.0.1", port).unwrap();
        wait_for_error(&mut net, handle);
        assert_eq!(net.recv(handle, &mut [0u8; 8]), Err(NetError::Io));
        net.close(handle).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn tls_rejects_untrusted_certificate() {
        let config = test_server_config(
            TEST_UNTRUSTED_LEAF,
            TEST_UNTRUSTED_KEY,
            &[&rustls::version::TLS13],
        );
        let (port, server) = tls_test_server(config, b"never");
        let mut net = test_net();
        let handle = net.open_tls("localhost", port).unwrap();
        wait_for_error(&mut net, handle);
        assert_eq!(net.recv(handle, &mut [0u8; 8]), Err(NetError::Io));
        net.close(handle).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn tls_rejects_plaintext_server_and_refused_port() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let plain_port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
            thread::sleep(Duration::from_millis(100));
        });
        let mut net = test_net();
        let handle = net.open_tls("localhost", plain_port).unwrap();
        wait_for_error(&mut net, handle);
        net.close(handle).unwrap();
        server.join().unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let refused_port = listener.local_addr().unwrap().port();
        drop(listener);
        let handle = net.open_tls("localhost", refused_port).unwrap();
        wait_for_error(&mut net, handle);
        net.close(handle).unwrap();
    }

    #[test]
    fn tls_rejects_bad_names_and_ports() {
        let mut net = test_net();
        assert!(matches!(net.open_tls("", 443), Err(NetError::BadHost)));
        assert!(matches!(
            net.open_tls("bad name", 443),
            Err(NetError::BadHost)
        ));
        assert!(matches!(
            net.open_tls("localhost", 0),
            Err(NetError::BadPort)
        ));
    }

    #[test]
    fn tls_and_plain_open_share_the_handle_pool() {
        let mut net = test_net();
        for handle in 1..=NET_MAX_OPEN as u32 {
            net.conns.insert(handle, Arc::new(Mutex::new(Conn::new())));
        }
        assert!(matches!(net.open("localhost", 80), Err(NetError::NoSpace)));
        assert!(matches!(
            net.open_tls("localhost", 443),
            Err(NetError::NoSpace)
        ));
    }

    #[test]
    fn public_https_host_when_enabled() {
        if std::env::var_os("SVER_TLS_PUBLIC_TEST").is_none() {
            return;
        }
        let mut net = TcpNet::new();
        let handle = net.open_tls("example.com", 443).unwrap();
        wait_for_open(&mut net, handle);
        let request = b"HEAD / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n";
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut offset = 0;
        while offset < request.len() {
            assert!(Instant::now() < deadline, "TLS public send timeout");
            match net.send(handle, &request[offset..]) {
                Ok(count) if count > 0 => offset += count,
                Ok(_) => thread::sleep(Duration::from_millis(10)),
                Err(error) => panic!("TLS public send failed: {error:?}"),
            }
        }
        let got = recv_until_eof(&mut net, handle);
        assert!(
            got.starts_with(b"HTTP/1.1 "),
            "unexpected response: {:?}",
            String::from_utf8_lossy(&got[..got.len().min(80)])
        );
        net.close(handle).unwrap();
    }
}

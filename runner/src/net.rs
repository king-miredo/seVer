//! Host TCP backend for the VM network bridge.
//!
//! Each connection runs on its own helper thread. The thread resolves the
//! host name, connects, and moves bytes between the socket and two buffers.
//! Guest-facing calls lock a small state record and return at once, so a slow
//! name lookup, connect or page load never blocks the runner or the UI.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use sver_vm::net::{NET_BUFFER, NET_HOST_MAX, NET_MAX_OPEN, valid_port};
use sver_vm::{HostNet, NetError, NetStatus};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const IO_TIMEOUT: Duration = Duration::from_millis(50);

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

/// TCP connections serviced by host threads. Handles are 1 to
/// `NET_MAX_OPEN`.
#[derive(Default)]
pub struct TcpNet {
    conns: HashMap<u32, Shared>,
}

impl TcpNet {
    pub fn new() -> Self {
        TcpNet::default()
    }

    fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Conn> {
        shared.lock().unwrap_or_else(|error| error.into_inner())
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
        if host.is_empty() || host.len() > NET_HOST_MAX || host.contains('\0') {
            return Err(NetError::BadHost);
        }
        if !valid_port(u32::from(port)) {
            return Err(NetError::BadPort);
        }
        let handle = (1..=NET_MAX_OPEN as u32)
            .find(|handle| !self.conns.contains_key(handle))
            .ok_or(NetError::NoSpace)?;
        let shared: Shared = Arc::new(Mutex::new(Conn::new()));
        let host = host.to_string();
        let worker_shared = Arc::clone(&shared);
        let spawned = thread::Builder::new()
            .name(format!("net-{handle}"))
            .spawn(move || worker(worker_shared, host, port));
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
}

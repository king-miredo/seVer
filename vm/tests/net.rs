use std::cell::{Cell, RefCell};
use std::rc::Rc;

use sver_abi::RAM_BASE;
use sver_abi::net::{
    self, NET_APP, NET_ARG0, NET_ARG1, NET_ARG2, NET_ARG3, NET_GO, NET_OP, NET_RESULT,
};
use sver_abi::syscall::{
    ERR_BAD_BUFFER, ERR_BAD_COMMAND, ERR_BAD_FD, ERR_DENIED, ERR_IO, ERR_NO_SPACE,
};
use sver_abi::ui::{
    APP_ENTRY_ID_OFFSET, APP_ENTRY_PERM_OFFSET, APP_TABLE_HEADER_BYTES, NO_APP, UI_APP_TABLE,
};
use sver_vm::{Bus, HostNet, NetDecision, NetError, NetGuard, NetStatus};

const RAM_SIZE: usize = 64 * 1024;

struct NetState {
    opens: Vec<(String, u16)>,
    tls_opens: Vec<(String, u16)>,
    sent: Vec<u8>,
    rx: Vec<u8>,
    closed: bool,
    status: NetStatus,
}

struct FakeNet {
    state: Rc<RefCell<NetState>>,
}

impl FakeNet {
    fn new() -> (Self, Rc<RefCell<NetState>>) {
        let state = Rc::new(RefCell::new(NetState {
            opens: Vec::new(),
            tls_opens: Vec::new(),
            sent: Vec::new(),
            rx: Vec::new(),
            closed: false,
            status: NetStatus {
                connecting: false,
                open: true,
                eof: false,
                error: false,
                readable: false,
                writable: true,
            },
        }));
        (
            FakeNet {
                state: Rc::clone(&state),
            },
            state,
        )
    }
}

impl HostNet for FakeNet {
    fn open(&mut self, host: &str, port: u16) -> Result<u32, NetError> {
        self.state.borrow_mut().opens.push((host.to_string(), port));
        Ok(7)
    }

    fn open_tls(&mut self, host: &str, port: u16) -> Result<u32, NetError> {
        self.state
            .borrow_mut()
            .tls_opens
            .push((host.to_string(), port));
        Ok(7)
    }

    fn state(&mut self, handle: u32) -> Result<NetStatus, NetError> {
        if handle != 7 {
            return Err(NetError::BadHandle);
        }
        Ok(self.state.borrow().status)
    }

    fn send(&mut self, handle: u32, data: &[u8]) -> Result<usize, NetError> {
        if self.state.borrow().closed {
            return Err(NetError::BadHandle);
        }
        if handle != 7 {
            return Err(NetError::BadHandle);
        }
        self.state.borrow_mut().sent.extend_from_slice(data);
        Ok(data.len())
    }

    fn recv(&mut self, handle: u32, buf: &mut [u8]) -> Result<usize, NetError> {
        if handle != 7 {
            return Err(NetError::BadHandle);
        }
        let mut state = self.state.borrow_mut();
        let count = buf.len().min(state.rx.len());
        buf[..count].copy_from_slice(&state.rx[..count]);
        state.rx.drain(..count);
        Ok(count)
    }

    fn close(&mut self, handle: u32) -> Result<(), NetError> {
        if handle != 7 || self.state.borrow().closed {
            return Err(NetError::BadHandle);
        }
        self.state.borrow_mut().closed = true;
        Ok(())
    }
}

struct FailingNet(NetError);

impl HostNet for FailingNet {
    fn open(&mut self, _host: &str, _port: u16) -> Result<u32, NetError> {
        Err(self.0)
    }

    fn open_tls(&mut self, _host: &str, _port: u16) -> Result<u32, NetError> {
        Err(self.0)
    }

    fn state(&mut self, _handle: u32) -> Result<NetStatus, NetError> {
        Err(self.0)
    }

    fn send(&mut self, _handle: u32, _data: &[u8]) -> Result<usize, NetError> {
        Err(self.0)
    }

    fn recv(&mut self, _handle: u32, _buf: &mut [u8]) -> Result<usize, NetError> {
        Err(self.0)
    }

    fn close(&mut self, _handle: u32) -> Result<(), NetError> {
        Err(self.0)
    }
}

struct RecordingNetGuard {
    decision: Rc<Cell<NetDecision>>,
    calls: Rc<RefCell<Vec<(Vec<u8>, u32, String, String)>>>,
}

impl NetGuard for RecordingNetGuard {
    fn check_network(
        &mut self,
        app_id: &[u8],
        requested: u32,
        answers: &[u8],
        settings: &[u8],
    ) -> NetDecision {
        self.calls.borrow_mut().push((
            app_id.to_vec(),
            requested,
            String::from_utf8_lossy(answers).into_owned(),
            String::from_utf8_lossy(settings).into_owned(),
        ));
        self.decision.get()
    }
}

fn op(bus: &mut Bus, op: u32, args: [u32; 4]) -> u32 {
    bus.write32(NET_ARG0, args[0]).unwrap();
    bus.write32(NET_ARG1, args[1]).unwrap();
    bus.write32(NET_ARG2, args[2]).unwrap();
    bus.write32(NET_ARG3, args[3]).unwrap();
    bus.write32(NET_OP, op).unwrap();
    bus.write32(NET_GO, 1).unwrap();
    bus.read32(NET_RESULT).unwrap()
}

fn ram(bus: &mut Bus, addr: u32, bytes: &[u8]) {
    bus.load(addr, bytes).unwrap();
}

fn read_ram(bus: &Bus, addr: u32, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| bus.read8(addr + i as u32).unwrap())
        .collect()
}

fn status(open: bool) -> NetStatus {
    NetStatus {
        connecting: false,
        open,
        eof: false,
        error: false,
        readable: false,
        writable: open,
    }
}

#[test]
fn bridge_without_backend_returns_io() {
    let mut bus = Bus::with_display(RAM_SIZE, Box::new(Vec::new()), 640, 360);
    let addr = RAM_BASE + 0x1000;
    ram(&mut bus, addr, b"127.0.0.1");
    assert_eq!(op(&mut bus, net::op::OPEN, [addr, 9, 80, 0]), ERR_IO);
    assert_eq!(op(&mut bus, net::op::TLS_OPEN, [addr, 9, 443, 0]), ERR_IO);
}

#[test]
fn bridge_tls_open_uses_the_same_socket_calls() {
    let mut bus = Bus::with_display(RAM_SIZE, Box::new(Vec::new()), 640, 360);
    let (net, state) = FakeNet::new();
    bus.set_host_net(Box::new(net));
    let host_addr = RAM_BASE + 0x1000;
    let data_addr = RAM_BASE + 0x1200;
    let recv_addr = RAM_BASE + 0x1400;
    ram(&mut bus, host_addr, b"example.com");

    // Bad host length, port and memory fail the same way as plain open.
    assert_eq!(
        op(&mut bus, net::op::TLS_OPEN, [host_addr, 0, 443, 0]),
        ERR_BAD_COMMAND
    );
    assert_eq!(
        op(&mut bus, net::op::TLS_OPEN, [host_addr, 11, 0, 0]),
        ERR_BAD_COMMAND
    );
    assert_eq!(
        op(&mut bus, net::op::TLS_OPEN, [RAM_SIZE as u32, 5, 443, 0]),
        ERR_BAD_BUFFER
    );

    // TLS open reaches the backend TLS path and uses the shared handle.
    assert_eq!(op(&mut bus, net::op::TLS_OPEN, [host_addr, 11, 443, 0]), 7);
    assert_eq!(
        state.borrow().tls_opens,
        vec![("example.com".to_string(), 443)]
    );
    assert!(state.borrow().opens.is_empty());
    assert_eq!(
        op(&mut bus, net::op::STATE, [7, 0, 0, 0]),
        net::state::OPEN | net::state::WRITABLE
    );
    let request = b"HEAD / HTTP/1.1\r\n\r\n";
    ram(&mut bus, data_addr, request);
    assert_eq!(
        op(
            &mut bus,
            net::op::SEND,
            [7, data_addr, request.len() as u32, 0]
        ),
        request.len() as u32
    );
    assert_eq!(&state.borrow().sent, request);
    state.borrow_mut().rx = b"HTTP/1.1 200 OK".to_vec();
    assert_eq!(op(&mut bus, net::op::RECV, [7, recv_addr, 32, 0]), 15);
    assert_eq!(read_ram(&bus, recv_addr, 15), b"HTTP/1.1 200 OK");
    assert_eq!(op(&mut bus, net::op::CLOSE, [7, 0, 0, 0]), 0);
    assert!(state.borrow().closed);
    assert_eq!(op(&mut bus, net::op::CLOSE, [7, 0, 0, 0]), ERR_BAD_FD);
}

#[test]
fn bridge_runs_network_operations_in_guest_memory() {
    let mut bus = Bus::with_display(RAM_SIZE, Box::new(Vec::new()), 640, 360);
    let (net, state) = FakeNet::new();
    bus.set_host_net(Box::new(net));
    let host_addr = RAM_BASE + 0x1000;
    let data_addr = RAM_BASE + 0x1200;
    let recv_addr = RAM_BASE + 0x1400;
    ram(&mut bus, host_addr, b"example.com");

    // Bad host length, port, UTF-8 and memory give the matching errors.
    assert_eq!(
        op(&mut bus, net::op::OPEN, [host_addr, 0, 80, 0]),
        ERR_BAD_COMMAND
    );
    assert_eq!(
        op(&mut bus, net::op::OPEN, [host_addr, 11, 0, 0]),
        ERR_BAD_COMMAND
    );
    assert_eq!(
        op(&mut bus, net::op::OPEN, [host_addr, 11, 65536, 0]),
        ERR_BAD_COMMAND
    );
    assert_eq!(
        op(&mut bus, net::op::OPEN, [RAM_SIZE as u32, 5, 80, 0]),
        ERR_BAD_BUFFER
    );
    ram(&mut bus, data_addr, b"bad\xff");
    assert_eq!(
        op(&mut bus, net::op::OPEN, [data_addr, 4, 80, 0]),
        ERR_BAD_COMMAND
    );

    // Open with no app identity skips the guard.
    assert_eq!(op(&mut bus, net::op::OPEN, [host_addr, 11, 8080, 0]), 7);
    assert_eq!(
        state.borrow().opens,
        vec![("example.com".to_string(), 8080)]
    );

    // State bits map to the ABI flag mask.
    state.borrow_mut().status = NetStatus {
        connecting: true,
        open: true,
        eof: true,
        error: true,
        readable: true,
        writable: true,
    };
    assert_eq!(op(&mut bus, net::op::STATE, [7, 0, 0, 0]), 63);
    state.borrow_mut().status = status(true);
    assert_eq!(
        op(&mut bus, net::op::STATE, [7, 0, 0, 0]),
        net::state::OPEN | net::state::WRITABLE
    );
    assert_eq!(op(&mut bus, net::op::STATE, [9, 0, 0, 0]), ERR_BAD_FD);

    // Send copies guest bytes to the backend.
    ram(&mut bus, data_addr, b"GET / HTTP/1.0\r\n\r\n");
    assert_eq!(op(&mut bus, net::op::SEND, [7, data_addr, 18, 0]), 18);
    assert_eq!(&state.borrow().sent, b"GET / HTTP/1.0\r\n\r\n");
    assert_eq!(
        op(&mut bus, net::op::SEND, [7, RAM_SIZE as u32, 4, 0]),
        ERR_BAD_BUFFER
    );
    assert_eq!(
        op(
            &mut bus,
            net::op::SEND,
            [7, data_addr, (net::NET_IO_MAX + 1) as u32, 0]
        ),
        ERR_BAD_COMMAND
    );

    // Recv copies backend bytes into guest memory.
    state.borrow_mut().rx = b"hello".to_vec();
    assert_eq!(op(&mut bus, net::op::RECV, [7, recv_addr, 8, 0]), 5);
    assert_eq!(read_ram(&bus, recv_addr, 5), b"hello");
    assert_eq!(op(&mut bus, net::op::RECV, [7, recv_addr, 8, 0]), 0);
    assert_eq!(
        op(&mut bus, net::op::RECV, [7, RAM_SIZE as u32, 8, 0]),
        ERR_BAD_BUFFER
    );
    assert_eq!(
        op(
            &mut bus,
            net::op::RECV,
            [7, recv_addr, (net::NET_IO_MAX + 1) as u32, 0]
        ),
        ERR_BAD_COMMAND
    );

    // Close frees the handle.
    assert_eq!(op(&mut bus, net::op::CLOSE, [7, 0, 0, 0]), 0);
    assert!(state.borrow().closed);
    assert_eq!(op(&mut bus, net::op::CLOSE, [7, 0, 0, 0]), ERR_BAD_FD);
    assert_eq!(op(&mut bus, 99, [0, 0, 0, 0]), ERR_BAD_COMMAND);

    // Unknown handles map to ERR_BAD_FD.
    let mut bus2 = Bus::with_display(RAM_SIZE, Box::new(Vec::new()), 640, 360);
    let (net, _) = FakeNet::new();
    bus2.set_host_net(Box::new(net));
    assert_eq!(
        op(&mut bus2, net::op::SEND, [8, data_addr, 1, 0]),
        ERR_BAD_FD
    );
    assert_eq!(
        op(&mut bus2, net::op::RECV, [8, recv_addr, 1, 0]),
        ERR_BAD_FD
    );
    assert_eq!(op(&mut bus2, net::op::CLOSE, [8, 0, 0, 0]), ERR_BAD_FD);
}

#[test]
fn backend_errors_map_to_syscall_errors() {
    let cases = [
        (NetError::BadHost, ERR_BAD_COMMAND),
        (NetError::BadPort, ERR_BAD_COMMAND),
        (NetError::Io, ERR_IO),
        (NetError::NoSpace, ERR_NO_SPACE),
        (NetError::BadHandle, ERR_BAD_FD),
    ];
    let host_addr = RAM_BASE + 0x1000;
    for (error, expected) in cases {
        let mut bus = Bus::with_display(RAM_SIZE, Box::new(Vec::new()), 640, 360);
        bus.set_host_net(Box::new(FailingNet(error)));
        ram(&mut bus, host_addr, b"host");
        assert_eq!(op(&mut bus, net::op::OPEN, [host_addr, 4, 80, 0]), expected);
        assert_eq!(
            op(&mut bus, net::op::TLS_OPEN, [host_addr, 4, 443, 0]),
            expected
        );
        assert_eq!(op(&mut bus, net::op::STATE, [1, 0, 0, 0]), expected);
        assert_eq!(op(&mut bus, net::op::SEND, [1, host_addr, 4, 0]), expected);
        assert_eq!(op(&mut bus, net::op::RECV, [1, host_addr, 4, 0]), expected);
        assert_eq!(op(&mut bus, net::op::CLOSE, [1, 0, 0, 0]), expected);
    }
}

#[test]
fn bridge_checks_permission_and_stores_a_pending_ask() {
    let mut bus = Bus::with_display(RAM_SIZE, Box::new(Vec::new()), 640, 360);
    let (net, state) = FakeNet::new();
    bus.set_host_net(Box::new(net));
    let host_addr = RAM_BASE + 0x1000;
    let table_addr = RAM_BASE + 0x2000;
    ram(&mut bus, host_addr, b"example.com");
    ram(&mut bus, table_addr, &1u32.to_le_bytes());
    let entry = table_addr + APP_TABLE_HEADER_BYTES;
    ram(&mut bus, entry, &4u32.to_le_bytes());
    ram(&mut bus, entry + 4, &4u32.to_le_bytes());
    ram(&mut bus, entry + APP_ENTRY_ID_OFFSET, b"demo");
    ram(&mut bus, entry + APP_ENTRY_PERM_OFFSET, &8u32.to_le_bytes());
    bus.write32(UI_APP_TABLE, table_addr).unwrap();

    let decision = Rc::new(Cell::new(NetDecision::Ask));
    let calls = Rc::new(RefCell::new(Vec::new()));
    bus.set_net_guard(Box::new(RecordingNetGuard {
        decision: Rc::clone(&decision),
        calls: Rc::clone(&calls),
    }));

    // Kernel operations skip the guard.
    bus.write32(NET_APP, NO_APP).unwrap();
    assert_eq!(op(&mut bus, net::op::OPEN, [host_addr, 11, 80, 0]), 7);
    assert!(calls.borrow().is_empty());

    // An app open that needs an answer returns 0 and sets the pending ask.
    bus.write32(NET_APP, 0).unwrap();
    assert_eq!(op(&mut bus, net::op::OPEN, [host_addr, 11, 80, 0]), 0);
    assert_eq!(bus.net_ask(), Some((b"demo".to_vec(), 8)));
    {
        let calls = calls.borrow();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, b"demo");
        assert_eq!(calls[0].1, 8);
        assert_eq!(calls[0].2, "");
        assert_eq!(calls[0].3, "");
    }

    // Clear the ask, then an Allow lets the retry open a connection.
    bus.clear_net_ask();
    assert!(bus.net_ask().is_none());
    decision.set(NetDecision::Allow);
    assert_eq!(op(&mut bus, net::op::OPEN, [host_addr, 11, 443, 0]), 7);
    assert_eq!(state.borrow().opens.len(), 2);
    assert_eq!(bus.net_ask(), None);

    // A Deny returns ERR_DENIED.
    decision.set(NetDecision::Deny);
    assert_eq!(
        op(&mut bus, net::op::OPEN, [host_addr, 11, 80, 0]),
        ERR_DENIED
    );
    assert_eq!(bus.net_ask(), None);

    // State, send, recv and close do not check the guard again.
    let before = calls.borrow().len();
    assert_eq!(
        op(&mut bus, net::op::STATE, [7, 0, 0, 0]),
        net::state::OPEN | net::state::WRITABLE
    );
    assert_eq!(calls.borrow().len(), before);

    // TLS open runs the same guard: ask, then allow on retry.
    bus.clear_net_ask();
    decision.set(NetDecision::Ask);
    assert_eq!(op(&mut bus, net::op::TLS_OPEN, [host_addr, 11, 443, 0]), 0);
    assert_eq!(bus.net_ask(), Some((b"demo".to_vec(), 8)));
    assert_eq!(calls.borrow().len(), before + 1);
    bus.clear_net_ask();
    decision.set(NetDecision::Allow);
    assert_eq!(op(&mut bus, net::op::TLS_OPEN, [host_addr, 11, 443, 0]), 7);
    assert_eq!(state.borrow().tls_opens.len(), 1);
    assert_eq!(calls.borrow().len(), before + 2);
    decision.set(NetDecision::Deny);
    assert_eq!(
        op(&mut bus, net::op::TLS_OPEN, [host_addr, 11, 443, 0]),
        ERR_DENIED
    );
    assert_eq!(calls.borrow().len(), before + 3);
}

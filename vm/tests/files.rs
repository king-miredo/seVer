use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use sver_abi::RAM_BASE;
use sver_abi::file::{
    self, FILE_APP, FILE_ARG0, FILE_ARG1, FILE_ARG2, FILE_ARG3, FILE_AVAILABLE, FILE_GO, FILE_OP,
    FILE_RESULT,
};
use sver_abi::syscall::{
    ERR_BAD_BUFFER, ERR_BAD_COMMAND, ERR_BAD_FD, ERR_BAD_PATH, ERR_DENIED, ERR_IO, ERR_NOT_FOUND,
    ERR_TOO_SMALL,
};
use sver_abi::ui::{
    APP_ENTRY_ID_OFFSET, APP_ENTRY_PERM_OFFSET, APP_TABLE_HEADER_BYTES, NO_APP, UI_APP_TABLE,
};
use sver_vm::{Bus, DirEntry, FileDecision, FileError, FileGuard, FileKind, FileStat, HostFiles};

const RAM_SIZE: usize = 64 * 1024;

struct FakeOpen {
    name: String,
    write: bool,
    offset: usize,
}

struct FakeFiles {
    files: BTreeMap<String, Vec<u8>>,
    dirs: Vec<String>,
    open: Vec<Option<FakeOpen>>,
}

impl FakeFiles {
    fn new() -> Self {
        Self {
            files: BTreeMap::new(),
            dirs: Vec::new(),
            open: Vec::new(),
        }
    }

    fn index(handle: u32) -> Result<usize, FileError> {
        let index = handle.checked_sub(1).ok_or(FileError::BadFd)? as usize;
        Ok(index)
    }
}

impl HostFiles for FakeFiles {
    fn open(&mut self, path: &str, write: bool) -> Result<u32, FileError> {
        if !self.files.contains_key(path) {
            return Err(FileError::NotFound);
        }
        let index = match self.open.iter().position(Option::is_none) {
            Some(index) => {
                self.open[index] = Some(FakeOpen {
                    name: path.to_string(),
                    write,
                    offset: 0,
                });
                index
            }
            None => {
                self.open.push(Some(FakeOpen {
                    name: path.to_string(),
                    write,
                    offset: 0,
                }));
                self.open.len() - 1
            }
        };
        Ok(index as u32 + 1)
    }

    fn read(&mut self, handle: u32, buf: &mut [u8]) -> Result<usize, FileError> {
        let index = Self::index(handle)?;
        let open = self
            .open
            .get(index)
            .and_then(Option::as_ref)
            .ok_or(FileError::BadFd)?;
        if open.write {
            return Err(FileError::Io);
        }
        let name = open.name.clone();
        let offset = open.offset;
        let data = self.files.get(&name).ok_or(FileError::BadFd)?;
        let count = (data.len() - offset).min(buf.len());
        buf[..count].copy_from_slice(&data[offset..offset + count]);
        self.open[index].as_mut().unwrap().offset = offset + count;
        Ok(count)
    }

    fn write(&mut self, handle: u32, data: &[u8]) -> Result<usize, FileError> {
        let index = Self::index(handle)?;
        let open = self
            .open
            .get(index)
            .and_then(Option::as_ref)
            .ok_or(FileError::BadFd)?;
        if !open.write {
            return Err(FileError::Io);
        }
        let name = open.name.clone();
        let offset = open.offset;
        let file = self.files.get_mut(&name).ok_or(FileError::BadFd)?;
        if offset > file.len() {
            file.resize(offset, 0);
        }
        let end = offset + data.len();
        if end > file.len() {
            file.resize(end, 0);
        }
        file[offset..end].copy_from_slice(data);
        self.open[index].as_mut().unwrap().offset = end;
        Ok(data.len())
    }

    fn close(&mut self, handle: u32) -> Result<(), FileError> {
        let index = handle.checked_sub(1).ok_or(FileError::BadFd)? as usize;
        let slot = self.open.get_mut(index).ok_or(FileError::BadFd)?;
        if slot.take().is_none() {
            return Err(FileError::BadFd);
        }
        Ok(())
    }

    fn create(&mut self, path: &str) -> Result<(), FileError> {
        self.files.insert(path.to_string(), Vec::new());
        Ok(())
    }

    fn delete(&mut self, path: &str) -> Result<(), FileError> {
        self.files
            .remove(path)
            .map(|_| ())
            .ok_or(FileError::NotFound)
    }

    fn mkdir(&mut self, path: &str) -> Result<(), FileError> {
        if self.files.contains_key(path) || self.dirs.iter().any(|dir| dir == path) {
            return Err(FileError::Io);
        }
        self.dirs.push(path.to_string());
        Ok(())
    }

    fn stat(&mut self, path: &str) -> Result<FileStat, FileError> {
        let data = self.files.get(path).ok_or(FileError::NotFound)?;
        Ok(FileStat {
            kind: FileKind::File,
            size: data.len() as u32,
        })
    }

    fn list(&mut self, path: &str) -> Result<Vec<DirEntry>, FileError> {
        if !path.is_empty() {
            return Err(FileError::NotFound);
        }
        Ok(self
            .files
            .iter()
            .map(|(name, data)| DirEntry {
                name: name.clone(),
                kind: FileKind::File,
                size: data.len() as u32,
            })
            .collect())
    }
}

fn op(bus: &mut Bus, op: u32, args: [u32; 4]) -> u32 {
    bus.write32(FILE_ARG0, args[0]).unwrap();
    bus.write32(FILE_ARG1, args[1]).unwrap();
    bus.write32(FILE_ARG2, args[2]).unwrap();
    bus.write32(FILE_ARG3, args[3]).unwrap();
    bus.write32(FILE_OP, op).unwrap();
    bus.write32(FILE_GO, 1).unwrap();
    bus.read32(FILE_RESULT).unwrap()
}

fn ram(bus: &mut Bus, addr: u32, bytes: &[u8]) {
    bus.load(addr, bytes).unwrap();
}

fn read_ram(bus: &Bus, addr: u32, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| bus.read8(addr + i as u32).unwrap())
        .collect()
}

#[test]
fn bridge_without_backend_reports_unavailable_and_io() {
    let mut bus = Bus::with_display(RAM_SIZE, Box::new(Vec::new()), 640, 360);
    assert_eq!(bus.read32(FILE_AVAILABLE).unwrap(), 0);
    assert!(!bus.has_host_files());
    let addr = RAM_BASE + 0x1000;
    ram(&mut bus, addr, b"note.txt");
    assert_eq!(
        op(
            &mut bus,
            file::op::OPEN,
            [addr, 8, file::open_mode::READ, 0]
        ),
        ERR_IO
    );
}

#[test]
fn bridge_runs_file_operations_in_guest_memory() {
    let mut bus = Bus::with_display(RAM_SIZE, Box::new(Vec::new()), 640, 360);
    bus.set_host_files(Box::new(FakeFiles::new()));
    assert_eq!(bus.read32(FILE_AVAILABLE).unwrap(), 1);

    let path_addr = RAM_BASE + 0x1000;
    let data_addr = RAM_BASE + 0x1200;
    let read_addr = RAM_BASE + 0x1400;
    let stat_addr = RAM_BASE + 0x1500;
    let list_addr = RAM_BASE + 0x1600;
    ram(&mut bus, path_addr, b"note.txt");

    assert_eq!(op(&mut bus, file::op::CREATE, [path_addr, 8, 0, 0]), 0);
    let handle = op(
        &mut bus,
        file::op::OPEN,
        [path_addr, 8, file::open_mode::WRITE, 0],
    );
    assert_eq!(handle, 1);
    ram(&mut bus, data_addr, b"hello");
    assert_eq!(op(&mut bus, file::op::WRITE, [handle, data_addr, 5, 0]), 5);
    assert_eq!(op(&mut bus, file::op::CLOSE, [handle, 0, 0, 0]), 0);

    let handle = op(
        &mut bus,
        file::op::OPEN,
        [path_addr, 8, file::open_mode::READ, 0],
    );
    assert_eq!(handle, 1);
    assert_eq!(op(&mut bus, file::op::READ, [handle, read_addr, 16, 0]), 5);
    assert_eq!(read_ram(&bus, read_addr, 5), b"hello");
    assert_eq!(op(&mut bus, file::op::READ, [handle, read_addr, 16, 0]), 0);
    assert_eq!(op(&mut bus, file::op::CLOSE, [handle, 0, 0, 0]), 0);
    assert_eq!(
        op(&mut bus, file::op::READ, [handle, read_addr, 16, 0]),
        ERR_BAD_FD
    );

    assert_eq!(
        op(&mut bus, file::op::STAT, [path_addr, 8, stat_addr, 0]),
        8
    );
    let stat = read_ram(&bus, stat_addr, file::FILE_STAT_BYTES);
    assert_eq!(file::read_u32_le(&stat, 0), Some(file::kind::FILE));
    assert_eq!(file::read_u32_le(&stat, 4), Some(5));

    let list_len = op(&mut bus, file::op::LIST, [path_addr, 0, list_addr, 256]);
    assert_eq!(list_len, file::list_entry_bytes(8) as u32);
    let list = read_ram(&bus, list_addr, list_len as usize);
    assert_eq!(file::read_u32_le(&list, 0), Some(8));
    assert_eq!(file::read_u32_le(&list, 4), Some(file::kind::FILE));
    assert_eq!(file::read_u32_le(&list, 8), Some(5));
    assert_eq!(&list[12..20], b"note.txt");
    assert_eq!(
        op(&mut bus, file::op::LIST, [path_addr, 0, list_addr, 4]),
        ERR_TOO_SMALL
    );

    assert_eq!(op(&mut bus, file::op::DELETE, [path_addr, 8, 0, 0]), 0);
    assert_eq!(
        op(
            &mut bus,
            file::op::OPEN,
            [path_addr, 8, file::open_mode::READ, 0]
        ),
        ERR_NOT_FOUND
    );

    ram(&mut bus, path_addr, b"made");
    assert_eq!(op(&mut bus, file::op::MKDIR, [path_addr, 4, 0, 0]), 0);
    assert_eq!(op(&mut bus, file::op::MKDIR, [path_addr, 4, 0, 0]), ERR_IO);
}

struct RecordingGuard {
    deny: bool,
    ask: Rc<Cell<bool>>,
    calls: Rc<RefCell<Vec<(Vec<u8>, u32, bool, String)>>>,
}

impl FileGuard for RecordingGuard {
    fn check_file(
        &mut self,
        app_id: &[u8],
        requested: u32,
        write: bool,
        path: &str,
        answers: &[u8],
    ) -> FileDecision {
        self.calls.borrow_mut().push((
            app_id.to_vec(),
            requested,
            write,
            format!("{path} [{}]", String::from_utf8_lossy(answers)),
        ));
        if self.deny {
            FileDecision::Deny
        } else if self.ask.get() {
            FileDecision::Ask
        } else {
            FileDecision::Allow
        }
    }
}

#[test]
fn bridge_checks_file_operations_for_the_app_in_file_app() {
    let mut bus = Bus::with_display(RAM_SIZE, Box::new(Vec::new()), 640, 360);
    bus.set_host_files(Box::new(FakeFiles::new()));
    let path_addr = RAM_BASE + 0x1000;
    let table_addr = RAM_BASE + 0x2000;
    ram(&mut bus, path_addr, b"note.txt");
    assert_eq!(op(&mut bus, file::op::CREATE, [path_addr, 8, 0, 0]), 0);

    ram(&mut bus, table_addr, &1u32.to_le_bytes());
    let entry = table_addr + APP_TABLE_HEADER_BYTES;
    ram(&mut bus, entry, &4u32.to_le_bytes());
    ram(&mut bus, entry + 4, &4u32.to_le_bytes());
    ram(&mut bus, entry + APP_ENTRY_ID_OFFSET, b"demo");
    ram(&mut bus, entry + APP_ENTRY_PERM_OFFSET, &5u32.to_le_bytes());
    bus.write32(UI_APP_TABLE, table_addr).unwrap();

    let calls = Rc::new(RefCell::new(Vec::new()));
    bus.set_file_guard(Box::new(RecordingGuard {
        deny: true,
        ask: Rc::new(Cell::new(false)),
        calls: Rc::clone(&calls),
    }));

    // Kernel operations pass without a guard call.
    assert_eq!(
        op(
            &mut bus,
            file::op::OPEN,
            [path_addr, 8, file::open_mode::READ, 0]
        ),
        1
    );
    assert!(calls.borrow().is_empty());
    assert_eq!(op(&mut bus, file::op::CLOSE, [1, 0, 0, 0]), 0);

    // An app operation is checked with the app id and requested bits.
    bus.write32(FILE_APP, 0).unwrap();
    assert_eq!(
        op(
            &mut bus,
            file::op::OPEN,
            [path_addr, 8, file::open_mode::READ, 0]
        ),
        ERR_DENIED
    );
    assert_eq!(
        op(
            &mut bus,
            file::op::OPEN,
            [path_addr, 8, file::open_mode::WRITE, 0]
        ),
        ERR_DENIED
    );
    assert_eq!(
        op(
            &mut bus,
            file::op::STAT,
            [path_addr, 8, RAM_BASE + 0x1800, 0]
        ),
        ERR_DENIED
    );
    assert_eq!(
        op(
            &mut bus,
            file::op::LIST,
            [path_addr, 0, RAM_BASE + 0x1900, 64]
        ),
        ERR_DENIED
    );
    assert_eq!(
        op(&mut bus, file::op::CREATE, [path_addr, 8, 0, 0]),
        ERR_DENIED
    );
    assert_eq!(
        op(&mut bus, file::op::DELETE, [path_addr, 8, 0, 0]),
        ERR_DENIED
    );
    {
        let calls = calls.borrow();
        assert_eq!(calls.len(), 6);
        assert_eq!(
            calls[0],
            (b"demo".to_vec(), 5, false, "note.txt []".to_string())
        );
        assert_eq!(
            calls[1],
            (b"demo".to_vec(), 5, true, "note.txt []".to_string())
        );
        assert_eq!(
            calls[4],
            (b"demo".to_vec(), 5, true, "note.txt []".to_string())
        );
    }

    // NO_APP and an unknown app index pass.
    bus.write32(FILE_APP, NO_APP).unwrap();
    assert_eq!(
        op(
            &mut bus,
            file::op::OPEN,
            [path_addr, 8, file::open_mode::READ, 0]
        ),
        1
    );
    assert_eq!(op(&mut bus, file::op::CLOSE, [1, 0, 0, 0]), 0);
    bus.write32(FILE_APP, 7).unwrap();
    assert_eq!(
        op(
            &mut bus,
            file::op::OPEN,
            [path_addr, 8, file::open_mode::READ, 0]
        ),
        1
    );
    assert_eq!(op(&mut bus, file::op::CLOSE, [1, 0, 0, 0]), 0);
    assert!(bus.read32(FILE_APP).is_err());
}

#[test]
fn bridge_waits_for_answers_on_ask_and_runs_the_operation_again() {
    let mut bus = Bus::with_display(RAM_SIZE, Box::new(Vec::new()), 640, 360);
    bus.set_host_files(Box::new(FakeFiles::new()));
    let path_addr = RAM_BASE + 0x1000;
    let table_addr = RAM_BASE + 0x2000;
    ram(&mut bus, path_addr, b"note.txt");
    assert_eq!(op(&mut bus, file::op::CREATE, [path_addr, 8, 0, 0]), 0);

    ram(&mut bus, table_addr, &1u32.to_le_bytes());
    let entry = table_addr + APP_TABLE_HEADER_BYTES;
    ram(&mut bus, entry, &4u32.to_le_bytes());
    ram(&mut bus, entry + 4, &4u32.to_le_bytes());
    ram(&mut bus, entry + APP_ENTRY_ID_OFFSET, b"demo");
    ram(&mut bus, entry + APP_ENTRY_PERM_OFFSET, &4u32.to_le_bytes());
    bus.write32(UI_APP_TABLE, table_addr).unwrap();
    let ask = Rc::new(Cell::new(true));
    bus.set_file_guard(Box::new(RecordingGuard {
        deny: false,
        ask: Rc::clone(&ask),
        calls: Rc::new(RefCell::new(Vec::new())),
    }));
    bus.write32(FILE_APP, 0).unwrap();

    // The operation waits and stores the app id and requested bits.
    assert_eq!(
        op(
            &mut bus,
            file::op::OPEN,
            [path_addr, 8, file::open_mode::READ, 0]
        ),
        0
    );
    assert_eq!(bus.file_ask(), Some((b"demo".to_vec(), 4)));
    assert_eq!(bus.read32(FILE_RESULT).unwrap(), 0);

    // Retry runs the same operation again, now allowed.
    ask.set(false);
    bus.retry_file_op();
    assert_eq!(bus.file_ask(), None);
    assert_eq!(bus.read32(FILE_RESULT).unwrap(), 1);
    assert_eq!(op(&mut bus, file::op::CLOSE, [1, 0, 0, 0]), 0);

    // Deny refuses the operation without running it.
    ask.set(true);
    assert_eq!(op(&mut bus, file::op::DELETE, [path_addr, 8, 0, 0]), 0);
    assert_eq!(bus.file_ask(), Some((b"demo".to_vec(), 4)));
    bus.deny_file_op();
    assert_eq!(bus.file_ask(), None);
    assert_eq!(bus.read32(FILE_RESULT).unwrap(), ERR_DENIED);
    ask.set(false);
    assert_eq!(
        op(
            &mut bus,
            file::op::OPEN,
            [path_addr, 8, file::open_mode::READ, 0]
        ),
        1
    );
    assert_eq!(op(&mut bus, file::op::CLOSE, [1, 0, 0, 0]), 0);
}

#[test]
fn bridge_allows_checked_operations_when_the_guard_accepts() {
    let mut bus = Bus::with_display(RAM_SIZE, Box::new(Vec::new()), 640, 360);
    bus.set_host_files(Box::new(FakeFiles::new()));
    let path_addr = RAM_BASE + 0x1000;
    let table_addr = RAM_BASE + 0x2000;
    ram(&mut bus, path_addr, b"note.txt");
    ram(&mut bus, table_addr, &1u32.to_le_bytes());
    let entry = table_addr + APP_TABLE_HEADER_BYTES;
    ram(&mut bus, entry, &4u32.to_le_bytes());
    ram(&mut bus, entry + 4, &4u32.to_le_bytes());
    ram(&mut bus, entry + APP_ENTRY_ID_OFFSET, b"demo");
    bus.write32(UI_APP_TABLE, table_addr).unwrap();
    bus.set_file_guard(Box::new(RecordingGuard {
        deny: false,
        ask: Rc::new(Cell::new(false)),
        calls: Rc::new(RefCell::new(Vec::new())),
    }));
    bus.write32(FILE_APP, 0).unwrap();
    assert_eq!(op(&mut bus, file::op::CREATE, [path_addr, 8, 0, 0]), 0);
    assert_eq!(
        op(
            &mut bus,
            file::op::OPEN,
            [path_addr, 8, file::open_mode::WRITE, 0]
        ),
        1
    );
    assert_eq!(op(&mut bus, file::op::CLOSE, [1, 0, 0, 0]), 0);
    assert_eq!(op(&mut bus, file::op::DELETE, [path_addr, 8, 0, 0]), 0);
}

struct HidingGuard;

impl FileGuard for HidingGuard {
    fn check_file(
        &mut self,
        _app_id: &[u8],
        _requested: u32,
        _write: bool,
        _path: &str,
        _answers: &[u8],
    ) -> FileDecision {
        FileDecision::Allow
    }

    fn visible(&mut self, _app_id: &[u8], path: &str) -> bool {
        path != "permissions"
    }
}

#[test]
fn bridge_hides_listed_entries_the_guard_does_not_show() {
    let mut bus = Bus::with_display(RAM_SIZE, Box::new(Vec::new()), 640, 360);
    let mut files = FakeFiles::new();
    files
        .files
        .insert("permissions".to_string(), b"demo=files\n".to_vec());
    files
        .files
        .insert("notes.txt".to_string(), b"hello".to_vec());
    bus.set_host_files(Box::new(files));
    let path_addr = RAM_BASE + 0x1000;
    let list_addr = RAM_BASE + 0x1800;
    let table_addr = RAM_BASE + 0x2000;

    ram(&mut bus, table_addr, &1u32.to_le_bytes());
    let entry = table_addr + APP_TABLE_HEADER_BYTES;
    ram(&mut bus, entry, &4u32.to_le_bytes());
    ram(&mut bus, entry + 4, &4u32.to_le_bytes());
    ram(&mut bus, entry + APP_ENTRY_ID_OFFSET, b"demo");
    bus.write32(UI_APP_TABLE, table_addr).unwrap();
    bus.set_file_guard(Box::new(HidingGuard));

    // The kernel root list shows every entry.
    let len = op(&mut bus, file::op::LIST, [path_addr, 0, list_addr, 256]);
    let list = read_ram(&bus, list_addr, len as usize);
    assert_eq!(
        len,
        (file::list_entry_bytes(11) + file::list_entry_bytes(9)) as u32
    );
    assert!(list.windows(11).any(|window| window == b"permissions"));
    assert!(list.windows(9).any(|window| window == b"notes.txt"));

    // An app list drops the hidden entry.
    bus.write32(FILE_APP, 0).unwrap();
    let len = op(&mut bus, file::op::LIST, [path_addr, 0, list_addr, 256]);
    assert_eq!(len, file::list_entry_bytes(9) as u32);
    let list = read_ram(&bus, list_addr, len as usize);
    assert!(!(list.windows(11).any(|window| window == b"permissions")));
    assert!(list.windows(9).any(|window| window == b"notes.txt"));
}

#[test]
fn bridge_checks_paths_buffers_and_commands() {
    let mut bus = Bus::with_display(RAM_SIZE, Box::new(Vec::new()), 640, 360);
    bus.set_host_files(Box::new(FakeFiles::new()));
    let path_addr = RAM_BASE + 0x1000;
    let data_addr = RAM_BASE + 0x1200;

    ram(&mut bus, path_addr, &[0xff, 0xfe]);
    assert_eq!(
        op(
            &mut bus,
            file::op::OPEN,
            [path_addr, 2, file::open_mode::READ, 0]
        ),
        ERR_BAD_PATH
    );
    ram(&mut bus, path_addr, b"note.txt");
    assert_eq!(
        op(
            &mut bus,
            file::op::OPEN,
            [RAM_BASE + RAM_SIZE as u32, 8, 0, 0]
        ),
        ERR_BAD_BUFFER
    );
    assert_eq!(
        op(&mut bus, file::op::OPEN, [path_addr, 8, 7, 0]),
        ERR_BAD_COMMAND
    );
    assert_eq!(op(&mut bus, 99, [0, 0, 0, 0]), ERR_BAD_COMMAND);
    assert_eq!(
        op(
            &mut bus,
            file::op::WRITE,
            [1, data_addr, file::FILE_IO_MAX as u32 + 1, 0]
        ),
        ERR_BAD_COMMAND
    );
    assert!(bus.write32(FILE_RESULT, 1).is_err());
    assert!(bus.read32(FILE_OP).is_err());
    assert!(bus.write32(FILE_GO, 2).is_err());
}

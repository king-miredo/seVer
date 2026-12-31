//! Host file backend trait used by the VM file bridge.
//!
//! The VM owns the bridge registers and copies data between guest RAM and the
//! backend. A backend maps the file API to one host folder (or, later, a disk
//! image). Paths are already checked as UTF-8 by the bridge; the backend checks
//! path safety and returns [`FileError`] values.

/// File kinds in stat data and directory lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    File,
    Dir,
}

/// File metadata returned by [`HostFiles::stat`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStat {
    pub kind: FileKind,
    pub size: u32,
}

/// One directory entry returned by [`HostFiles::list`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub kind: FileKind,
    pub size: u32,
}

/// Errors a host file backend can return. The bridge maps them to `ERR_*`
/// syscall error values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileError {
    BadPath,
    NotFound,
    TooSmall,
    Io,
    NoSpace,
    BadFd,
}

/// File operations implemented by a host backend.
pub trait HostFiles {
    /// Open an existing file. `write` false opens for reading; true opens for
    /// writing without truncating. Returns a backend handle (1 or more).
    fn open(&mut self, path: &str, write: bool) -> Result<u32, FileError>;
    /// Read up to `buf.len()` bytes from a handle into `buf`. Returns the byte
    /// count (0 at end of file).
    fn read(&mut self, handle: u32, buf: &mut [u8]) -> Result<usize, FileError>;
    /// Write bytes from `data` to a handle. Returns the byte count.
    fn write(&mut self, handle: u32, data: &[u8]) -> Result<usize, FileError>;
    /// Close a handle.
    fn close(&mut self, handle: u32) -> Result<(), FileError>;
    /// Create a new file or truncate an existing file to zero bytes.
    fn create(&mut self, path: &str) -> Result<(), FileError>;
    /// Delete a file. Directories cannot be deleted.
    fn delete(&mut self, path: &str) -> Result<(), FileError>;
    /// Create a new directory. It fails when the path already exists or the
    /// parent folder is missing.
    fn mkdir(&mut self, path: &str) -> Result<(), FileError>;
    /// Return file metadata for `path`.
    fn stat(&mut self, path: &str) -> Result<FileStat, FileError>;
    /// List one directory. An empty path means the volume root. Entries are
    /// sorted by name and include only regular files and directories.
    fn list(&mut self, path: &str) -> Result<Vec<DirEntry>, FileError>;
}

/// Result of a host file guard check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileDecision {
    /// The operation may run.
    Allow,
    /// The app does not hold the needed capability; the result is `ERR_DENIED`.
    Deny,
    /// The host must ask the user first, then retry or deny the operation.
    Ask,
}

/// Permission check for path-based host file operations. The host bridge
/// calls it before an open, stat, list, create, delete or mkdir operation. It
/// also calls [`FileGuard::visible`] for each entry in a directory list.
pub trait FileGuard {
    /// Check a host file operation for the app with id `app_id` and requested
    /// capability bits `requested`. `write` is true for create, delete, mkdir
    /// and open for writing. `answers` holds the current `permissions` file bytes
    /// (empty when the file is missing or bad).
    fn check_file(
        &mut self,
        app_id: &[u8],
        requested: u32,
        write: bool,
        path: &str,
        answers: &[u8],
    ) -> FileDecision;
    /// True when the app with id `app_id` may see `path` in a directory
    /// list. The default shows every entry.
    fn visible(&mut self, _app_id: &[u8], _path: &str) -> bool {
        true
    }
}

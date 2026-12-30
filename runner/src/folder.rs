//! Host folder backend for the VM file bridge.
//!
//! The host folder is the volume root. Guest paths are relative to it and use
//! `/`. Symlinks are never followed, so a path cannot leave the folder.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::PathBuf;

use sver_vm::file::{FILE_MAX_OPEN, FILE_PATH_MAX};
use sver_vm::{DirEntry, FileError, FileKind, FileStat, HostFiles};

const MAX_OPEN: usize = FILE_MAX_OPEN;
const PATH_MAX: usize = FILE_PATH_MAX;

struct OpenFile {
    file: File,
    write: bool,
}

pub struct FolderFiles {
    root: PathBuf,
    open: Vec<Option<OpenFile>>,
}

impl FolderFiles {
    /// Open a host folder as a volume. The folder must already exist.
    pub fn open(path: &str) -> Result<Self, String> {
        let root = fs::canonicalize(path).map_err(|e| format!("cannot open folder {path}: {e}"))?;
        let metadata =
            fs::metadata(&root).map_err(|e| format!("cannot read folder {path}: {e}"))?;
        if !metadata.is_dir() {
            return Err(format!("not a folder: {path}"));
        }
        Ok(Self {
            root,
            open: (0..MAX_OPEN).map(|_| None).collect(),
        })
    }

    /// Turn a guest path into a host path. Rejects absolute paths, empty
    /// parts, `.` and `..`, NUL, non-filesystem names and symlinks.
    fn resolve(&self, path: &str, allow_root: bool) -> Result<PathBuf, FileError> {
        if path.is_empty() {
            return if allow_root {
                Ok(self.root.clone())
            } else {
                Err(FileError::BadPath)
            };
        }
        if path.len() > PATH_MAX || path.starts_with('/') {
            return Err(FileError::BadPath);
        }
        let mut joined = self.root.clone();
        for part in path.split('/') {
            if part.is_empty() || part == "." || part == ".." || part.contains('\0') {
                return Err(FileError::BadPath);
            }
            joined.push(part);
            if let Ok(metadata) = fs::symlink_metadata(&joined) {
                if metadata.file_type().is_symlink() {
                    return Err(FileError::BadPath);
                }
            }
        }
        Ok(joined)
    }

    fn handle_index(handle: u32) -> Result<usize, FileError> {
        let index = handle.checked_sub(1).ok_or(FileError::BadFd)? as usize;
        if index >= MAX_OPEN {
            return Err(FileError::BadFd);
        }
        Ok(index)
    }
}

fn map_io(error: std::io::Error) -> FileError {
    if error.kind() == std::io::ErrorKind::NotFound {
        FileError::NotFound
    } else {
        FileError::Io
    }
}

fn file_size(metadata: &fs::Metadata) -> u32 {
    metadata.len().min(u32::MAX as u64) as u32
}

impl HostFiles for FolderFiles {
    fn open(&mut self, path: &str, write: bool) -> Result<u32, FileError> {
        let resolved = self.resolve(path, false)?;
        let metadata = fs::symlink_metadata(&resolved).map_err(map_io)?;
        if !metadata.is_file() {
            return Err(FileError::Io);
        }
        let mut options = OpenOptions::new();
        if write {
            options.write(true);
        } else {
            options.read(true);
        }
        let file = options.open(&resolved).map_err(map_io)?;
        let index = self
            .open
            .iter()
            .position(|slot| slot.is_none())
            .ok_or(FileError::NoSpace)?;
        self.open[index] = Some(OpenFile { file, write });
        Ok(index as u32 + 1)
    }

    fn read(&mut self, handle: u32, buf: &mut [u8]) -> Result<usize, FileError> {
        let index = Self::handle_index(handle)?;
        let slot = self.open[index].as_mut().ok_or(FileError::BadFd)?;
        if slot.write {
            return Err(FileError::Io);
        }
        slot.file.read(buf).map_err(|_| FileError::Io)
    }

    fn write(&mut self, handle: u32, data: &[u8]) -> Result<usize, FileError> {
        let index = Self::handle_index(handle)?;
        let slot = self.open[index].as_mut().ok_or(FileError::BadFd)?;
        if !slot.write {
            return Err(FileError::Io);
        }
        slot.file.write(data).map_err(|_| FileError::Io)
    }

    fn close(&mut self, handle: u32) -> Result<(), FileError> {
        let index = Self::handle_index(handle)?;
        if self.open[index].take().is_none() {
            return Err(FileError::BadFd);
        }
        Ok(())
    }

    fn create(&mut self, path: &str) -> Result<(), FileError> {
        let resolved = self.resolve(path, false)?;
        match fs::symlink_metadata(&resolved) {
            Ok(metadata) => {
                if !metadata.is_file() {
                    return Err(FileError::Io);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(map_io(error)),
        }
        File::create(&resolved).map_err(map_io)?;
        Ok(())
    }

    fn delete(&mut self, path: &str) -> Result<(), FileError> {
        let resolved = self.resolve(path, false)?;
        let metadata = fs::symlink_metadata(&resolved).map_err(map_io)?;
        if !metadata.is_file() {
            return Err(FileError::Io);
        }
        fs::remove_file(&resolved).map_err(map_io)
    }

    fn mkdir(&mut self, path: &str) -> Result<(), FileError> {
        let resolved = self.resolve(path, false)?;
        if fs::symlink_metadata(&resolved).is_ok() {
            return Err(FileError::Io);
        }
        fs::create_dir(&resolved).map_err(map_io)
    }

    fn stat(&mut self, path: &str) -> Result<FileStat, FileError> {
        let resolved = self.resolve(path, false)?;
        let metadata = fs::symlink_metadata(&resolved).map_err(map_io)?;
        if metadata.is_file() {
            Ok(FileStat {
                kind: FileKind::File,
                size: file_size(&metadata),
            })
        } else if metadata.is_dir() {
            Ok(FileStat {
                kind: FileKind::Dir,
                size: 0,
            })
        } else {
            Err(FileError::Io)
        }
    }

    fn list(&mut self, path: &str) -> Result<Vec<DirEntry>, FileError> {
        let resolved = self.resolve(path, true)?;
        let listing = fs::read_dir(&resolved).map_err(map_io)?;
        let mut entries = Vec::new();
        for item in listing {
            let entry = item.map_err(|_| FileError::Io)?;
            let name = match entry.file_name().into_string() {
                Ok(name) => name,
                Err(_) => continue,
            };
            if name.len() > PATH_MAX {
                continue;
            }
            let file_type = entry.file_type().map_err(|_| FileError::Io)?;
            let (kind, size) = if file_type.is_file() {
                let size = entry
                    .metadata()
                    .map(|metadata| file_size(&metadata))
                    .unwrap_or(0);
                (FileKind::File, size)
            } else if file_type.is_dir() {
                (FileKind::Dir, 0)
            } else {
                continue;
            };
            entries.push(DirEntry { name, kind, size });
        }
        entries.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

    struct TempFolder {
        path: PathBuf,
    }

    impl TempFolder {
        fn new(name: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "sver-folder-test-{}-{}-{}",
                std::process::id(),
                id,
                name
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp folder");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }

        fn open(&self) -> FolderFiles {
            FolderFiles::open(self.path.to_str().expect("utf-8 temp path")).expect("open folder")
        }
    }

    impl Drop for TempFolder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn folder_reports_non_directory() {
        let folder = TempFolder::new("not-dir");
        fs::write(folder.path().join("file.txt"), b"x").unwrap();
        let file_path = folder.path().join("file.txt");
        assert!(FolderFiles::open(file_path.to_str().unwrap()).is_err());
        assert!(FolderFiles::open("/definitely/not/here/sver").is_err());
    }

    #[test]
    fn create_write_read_stat_list_delete() {
        let folder = TempFolder::new("crud");
        let mut files = folder.open();
        assert_eq!(files.list(""), Ok(Vec::new()));
        assert_eq!(files.create("hello.txt"), Ok(()));

        let handle = files.open("hello.txt", true).unwrap();
        assert_eq!(files.write(handle, b"hello file\n"), Ok(11));
        assert_eq!(files.close(handle), Ok(()));

        assert_eq!(
            files.stat("hello.txt"),
            Ok(FileStat {
                kind: FileKind::File,
                size: 11
            })
        );
        assert_eq!(
            files.list("").unwrap(),
            vec![DirEntry {
                name: "hello.txt".to_string(),
                kind: FileKind::File,
                size: 11
            }]
        );

        let handle = files.open("hello.txt", false).unwrap();
        let mut buf = [0u8; 32];
        assert_eq!(files.read(handle, &mut buf), Ok(11));
        assert_eq!(&buf[..11], b"hello file\n");
        assert_eq!(files.read(handle, &mut buf), Ok(0));
        assert_eq!(files.close(handle), Ok(()));

        assert_eq!(files.delete("hello.txt"), Ok(()));
        assert_eq!(files.open("hello.txt", false), Err(FileError::NotFound));
        assert_eq!(files.stat("hello.txt"), Err(FileError::NotFound));
        assert_eq!(files.list("").unwrap(), Vec::new());
    }

    #[test]
    fn open_limit_reuses_closed_handles() {
        let folder = TempFolder::new("open-limit");
        let mut files = folder.open();
        files.create("one.txt").unwrap();
        let mut handles = Vec::new();
        for _ in 0..FILE_MAX_OPEN {
            handles.push(files.open("one.txt", false).unwrap());
        }
        assert_eq!(files.open("one.txt", false), Err(FileError::NoSpace));
        let first = handles[0];
        assert_eq!(files.close(first), Ok(()));
        assert_eq!(files.open("one.txt", false), Ok(first));
    }

    #[test]
    fn create_truncates_and_modes_are_enforced() {
        let folder = TempFolder::new("modes");
        let mut files = folder.open();
        files.create("data.txt").unwrap();
        let handle = files.open("data.txt", true).unwrap();
        assert_eq!(files.write(handle, b"abcdef"), Ok(6));
        assert_eq!(files.read(handle, &mut [0u8; 4]), Err(FileError::Io));
        files.close(handle).unwrap();

        files.create("data.txt").unwrap();
        assert_eq!(
            files.stat("data.txt").unwrap(),
            FileStat {
                kind: FileKind::File,
                size: 0
            }
        );
        let handle = files.open("data.txt", false).unwrap();
        assert_eq!(files.write(handle, b"x"), Err(FileError::Io));
        files.close(handle).unwrap();

        assert_eq!(files.open("missing.txt", false), Err(FileError::NotFound));
        assert_eq!(files.open("missing.txt", true), Err(FileError::NotFound));
        assert_eq!(files.create(""), Err(FileError::BadPath));
        assert_eq!(files.stat(""), Err(FileError::BadPath));
        assert_eq!(files.delete(""), Err(FileError::BadPath));
        assert_eq!(files.close(99), Err(FileError::BadFd));
        assert_eq!(files.read(1, &mut [0u8; 4]), Err(FileError::BadFd));
    }

    #[test]
    fn unsafe_paths_are_rejected() {
        let folder = TempFolder::new("paths");
        let mut files = folder.open();
        files.create("ok.txt").unwrap();
        for bad in [
            "../escape",
            "/etc/passwd",
            "a//b",
            "a/./b",
            "a/../b",
            ".",
            "..",
            "a/",
            "bad\0name",
        ] {
            assert_eq!(files.open(bad, false), Err(FileError::BadPath), "{bad}");
            assert_eq!(files.stat(bad), Err(FileError::BadPath), "{bad}");
            assert_eq!(files.create(bad), Err(FileError::BadPath), "{bad}");
        }
        assert_eq!(files.list("").unwrap().len(), 1);
    }

    #[test]
    fn nested_directories_list_and_cannot_be_deleted() {
        let folder = TempFolder::new("nested");
        let mut files = folder.open();
        fs::create_dir_all(folder.path().join("sub")).unwrap();
        files.create("sub/b.txt").unwrap();
        files.create("a.txt").unwrap();
        files.mkdir("made").unwrap();
        assert_eq!(
            files.stat("made"),
            Ok(FileStat {
                kind: FileKind::Dir,
                size: 0
            })
        );
        assert_eq!(files.mkdir("made"), Err(FileError::Io));
        assert!(files.mkdir("missing/x").is_err());
        assert_eq!(files.mkdir(""), Err(FileError::BadPath));
        assert_eq!(
            files.list("").unwrap(),
            vec![
                DirEntry {
                    name: "a.txt".to_string(),
                    kind: FileKind::File,
                    size: 0
                },
                DirEntry {
                    name: "made".to_string(),
                    kind: FileKind::Dir,
                    size: 0
                },
                DirEntry {
                    name: "sub".to_string(),
                    kind: FileKind::Dir,
                    size: 0
                },
            ]
        );
        assert_eq!(
            files.stat("sub"),
            Ok(FileStat {
                kind: FileKind::Dir,
                size: 0
            })
        );
        assert_eq!(files.list("sub").unwrap()[0].name, "b.txt");
        assert_eq!(files.delete("sub"), Err(FileError::Io));
        assert_eq!(files.open("sub", false), Err(FileError::Io));
        assert_eq!(files.list("a.txt"), Err(FileError::Io));
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_rejected_and_hidden() {
        use std::os::unix::fs::symlink;

        let folder = TempFolder::new("symlink");
        let outside = TempFolder::new("outside");
        fs::write(outside.path().join("secret.txt"), b"secret").unwrap();
        symlink(outside.path(), folder.path().join("linkdir")).unwrap();
        symlink(
            outside.path().join("secret.txt"),
            folder.path().join("linkfile"),
        )
        .unwrap();
        fs::write(folder.path().join("safe.txt"), b"safe").unwrap();

        let mut files = folder.open();
        assert_eq!(
            files.open("linkdir/secret.txt", false),
            Err(FileError::BadPath)
        );
        assert_eq!(files.open("linkfile", false), Err(FileError::BadPath));
        assert_eq!(files.stat("linkfile"), Err(FileError::BadPath));
        assert_eq!(files.delete("linkfile"), Err(FileError::BadPath));
        assert_eq!(files.list("linkdir"), Err(FileError::BadPath));
        assert_eq!(files.list("").unwrap().len(), 1);
        assert_eq!(files.list("").unwrap()[0].name, "safe.txt");
    }
}

//! Shared host folder or image mounted at guest path `host`.
//!
//! The normal volume stays the root. Paths `host` and `host/...` go to the
//! shared backend; other paths go to the normal volume. While mounted, the
//! shared backend hides any `host` entry in the normal volume.
//!
//! Open handles from the two backends can overlap, so this wrapper keeps its
//! own handle table and maps each handle back to its backend.

use sver_vm::file::{FILE_MAX_OPEN, FILE_PATH_MAX};
use sver_vm::{DirEntry, FileError, FileKind, FileStat, HostFiles};

/// Guest path of the mounted share.
pub const MOUNT_NAME: &str = "host";
const PATH_MAX: usize = FILE_PATH_MAX;
const MAX_OPEN: usize = FILE_MAX_OPEN;

#[derive(Clone, Copy)]
enum Route {
    Base,
    Share,
}

#[derive(Clone, Copy)]
struct OpenTarget {
    route: Route,
    handle: u32,
}

enum Target<'a> {
    Base(&'a str),
    Share(&'a str),
}

/// A normal volume with a shared source mounted at `host`.
pub struct MountedFiles {
    base: Option<Box<dyn HostFiles>>,
    share: Box<dyn HostFiles>,
    open: Vec<Option<OpenTarget>>,
}

impl MountedFiles {
    pub fn new(base: Option<Box<dyn HostFiles>>, share: Box<dyn HostFiles>) -> Self {
        Self {
            base,
            share,
            open: Vec::new(),
        }
    }

    fn free_handle(&self) -> Option<usize> {
        if let Some(index) = self.open.iter().position(Option::is_none) {
            Some(index)
        } else if self.open.len() < MAX_OPEN {
            Some(self.open.len())
        } else {
            None
        }
    }

    fn remember(&mut self, index: usize, route: Route, handle: u32) {
        let target = Some(OpenTarget { route, handle });
        if index == self.open.len() {
            self.open.push(target);
        } else {
            self.open[index] = target;
        }
    }

    fn lookup(&self, handle: u32) -> Result<(usize, OpenTarget), FileError> {
        let index = handle.checked_sub(1).ok_or(FileError::BadFd)? as usize;
        let target = self
            .open
            .get(index)
            .and_then(|slot| *slot)
            .ok_or(FileError::BadFd)?;
        Ok((index, target))
    }
}

fn valid_path(path: &str, allow_root: bool) -> Result<(), FileError> {
    if path.is_empty() {
        return if allow_root {
            Ok(())
        } else {
            Err(FileError::BadPath)
        };
    }
    if path.len() > PATH_MAX || path.starts_with('/') {
        return Err(FileError::BadPath);
    }
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains('\0') {
            return Err(FileError::BadPath);
        }
    }
    Ok(())
}

fn route(path: &str) -> Target<'_> {
    if path == MOUNT_NAME {
        Target::Share("")
    } else if let Some(rest) = path.strip_prefix("host/") {
        Target::Share(rest)
    } else {
        Target::Base(path)
    }
}

impl HostFiles for MountedFiles {
    fn open(&mut self, path: &str, write: bool) -> Result<u32, FileError> {
        valid_path(path, false)?;
        match route(path) {
            Target::Share(target_path) => {
                let index = self.free_handle().ok_or(FileError::NoSpace)?;
                let handle = self.share.open(target_path, write)?;
                self.remember(index, Route::Share, handle);
                Ok(index as u32 + 1)
            }
            Target::Base(target_path) => {
                if self.base.is_none() {
                    return Err(FileError::NotFound);
                }
                let index = self.free_handle().ok_or(FileError::NoSpace)?;
                let handle = self.base.as_mut().unwrap().open(target_path, write)?;
                self.remember(index, Route::Base, handle);
                Ok(index as u32 + 1)
            }
        }
    }

    fn read(&mut self, handle: u32, buf: &mut [u8]) -> Result<usize, FileError> {
        let (_, target) = self.lookup(handle)?;
        match target.route {
            Route::Base => match self.base.as_mut() {
                Some(base) => base.read(target.handle, buf),
                None => Err(FileError::BadFd),
            },
            Route::Share => self.share.read(target.handle, buf),
        }
    }

    fn write(&mut self, handle: u32, data: &[u8]) -> Result<usize, FileError> {
        let (_, target) = self.lookup(handle)?;
        match target.route {
            Route::Base => match self.base.as_mut() {
                Some(base) => base.write(target.handle, data),
                None => Err(FileError::BadFd),
            },
            Route::Share => self.share.write(target.handle, data),
        }
    }

    fn close(&mut self, handle: u32) -> Result<(), FileError> {
        let (index, target) = self.lookup(handle)?;
        let result = match target.route {
            Route::Base => match self.base.as_mut() {
                Some(base) => base.close(target.handle),
                None => Err(FileError::BadFd),
            },
            Route::Share => self.share.close(target.handle),
        };
        self.open[index] = None;
        result
    }

    fn create(&mut self, path: &str) -> Result<(), FileError> {
        valid_path(path, false)?;
        match route(path) {
            Target::Share(target_path) => self.share.create(target_path),
            Target::Base(target_path) => match self.base.as_mut() {
                Some(base) => base.create(target_path),
                None => Err(FileError::Io),
            },
        }
    }

    fn mkdir(&mut self, path: &str) -> Result<(), FileError> {
        valid_path(path, false)?;
        match route(path) {
            Target::Share(target_path) => self.share.mkdir(target_path),
            Target::Base(target_path) => match self.base.as_mut() {
                Some(base) => base.mkdir(target_path),
                None => Err(FileError::Io),
            },
        }
    }

    fn delete(&mut self, path: &str) -> Result<(), FileError> {
        valid_path(path, false)?;
        match route(path) {
            Target::Share(target_path) => self.share.delete(target_path),
            Target::Base(target_path) => match self.base.as_mut() {
                Some(base) => base.delete(target_path),
                None => Err(FileError::NotFound),
            },
        }
    }

    fn stat(&mut self, path: &str) -> Result<FileStat, FileError> {
        valid_path(path, false)?;
        match route(path) {
            Target::Share(target_path) if target_path.is_empty() => Ok(FileStat {
                kind: FileKind::Dir,
                size: 0,
            }),
            Target::Share(target_path) => self.share.stat(target_path),
            Target::Base(target_path) => match self.base.as_mut() {
                Some(base) => base.stat(target_path),
                None => Err(FileError::NotFound),
            },
        }
    }

    fn list(&mut self, path: &str) -> Result<Vec<DirEntry>, FileError> {
        valid_path(path, true)?;
        match route(path) {
            Target::Share(target_path) => self.share.list(target_path),
            Target::Base("") => {
                let mut entries = match self.base.as_mut() {
                    Some(base) => base.list("")?,
                    None => Vec::new(),
                };
                entries.retain(|entry| entry.name != MOUNT_NAME);
                entries.push(DirEntry {
                    name: MOUNT_NAME.to_string(),
                    kind: FileKind::Dir,
                    size: 0,
                });
                entries.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
                Ok(entries)
            }
            Target::Base(target_path) => match self.base.as_mut() {
                Some(base) => base.list(target_path),
                None => Err(FileError::NotFound),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::FolderFiles;
    use crate::image::ImageFiles;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

    struct TempPath {
        path: PathBuf,
    }

    impl TempPath {
        fn dir(name: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "sver-share-test-{}-{}-{}",
                std::process::id(),
                id,
                name
            ));
            let _ = fs::remove_file(&path);
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp folder");
            Self { path }
        }

        fn file(name: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "sver-share-test-{}-{}-{}.img",
                std::process::id(),
                id,
                name
            ));
            let _ = fs::remove_file(&path);
            let _ = fs::remove_dir_all(&path);
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }

        fn str(&self) -> &str {
            self.path.to_str().expect("utf-8 temp path")
        }
    }

    impl Drop for TempPath {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn read_all(files: &mut MountedFiles, path: &str) -> Result<Vec<u8>, FileError> {
        let handle = files.open(path, false)?;
        let mut data = Vec::new();
        let mut buf = [0u8; 32];
        loop {
            let count = files.read(handle, &mut buf)?;
            if count == 0 {
                break;
            }
            data.extend_from_slice(&buf[..count]);
        }
        files.close(handle)?;
        Ok(data)
    }

    #[test]
    fn share_routes_host_and_masks_normal_host_entry() {
        let base = TempPath::dir("base");
        let shared = TempPath::dir("shared");

        fs::create_dir_all(base.path().join("apps")).unwrap();
        fs::write(base.path().join("apps/app.txt"), b"app").unwrap();
        fs::create_dir_all(base.path().join("host")).unwrap();
        fs::write(base.path().join("host/disk.txt"), b"disk host").unwrap();
        fs::write(base.path().join("root.txt"), b"base root").unwrap();

        fs::write(shared.path().join("shared.txt"), b"share text").unwrap();
        fs::create_dir_all(shared.path().join("sub")).unwrap();
        fs::write(shared.path().join("sub/inner.txt"), b"share inner").unwrap();
        fs::create_dir_all(shared.path().join("host")).unwrap();
        fs::write(shared.path().join("host/own.txt"), b"share own").unwrap();

        let mut files = MountedFiles::new(
            Some(Box::new(FolderFiles::open(base.str()).unwrap())),
            Box::new(FolderFiles::open(shared.str()).unwrap()),
        );

        let names: Vec<String> = files
            .list("")
            .unwrap()
            .into_iter()
            .map(|entry| entry.name)
            .collect();
        assert_eq!(names, vec!["apps", "host", "root.txt"]);
        assert_eq!(
            files.stat("host"),
            Ok(FileStat {
                kind: FileKind::Dir,
                size: 0
            })
        );
        assert_eq!(files.list("host").unwrap().len(), 3);
        assert_eq!(files.stat("host/disk.txt"), Err(FileError::NotFound));
        assert_eq!(files.open("host/disk.txt", false), Err(FileError::NotFound));

        assert_eq!(
            read_all(&mut files, "host/shared.txt").unwrap(),
            b"share text"
        );
        assert_eq!(
            read_all(&mut files, "host/sub/inner.txt").unwrap(),
            b"share inner"
        );
        assert_eq!(
            read_all(&mut files, "host/host/own.txt").unwrap(),
            b"share own"
        );
        assert_eq!(read_all(&mut files, "root.txt").unwrap(), b"base root");
        assert_eq!(
            files.stat("host/shared.txt"),
            Ok(FileStat {
                kind: FileKind::File,
                size: 10
            })
        );

        files.create("host/new.txt").unwrap();
        let handle = files.open("host/new.txt", true).unwrap();
        assert_eq!(files.write(handle, b"new share file"), Ok(14));
        files.close(handle).unwrap();
        assert_eq!(
            fs::read(shared.path().join("new.txt")).unwrap(),
            b"new share file"
        );
        assert_eq!(
            read_all(&mut files, "host/new.txt").unwrap(),
            b"new share file"
        );
        files.delete("host/new.txt").unwrap();
        assert!(!shared.path().join("new.txt").exists());

        files.create("base-new.txt").unwrap();
        assert_eq!(
            read_all(&mut files, "base-new.txt").unwrap(),
            Vec::<u8>::new()
        );
        files.delete("base-new.txt").unwrap();

        // The masked folder on the normal volume stays on disk.
        assert_eq!(
            fs::read(base.path().join("host/disk.txt")).unwrap(),
            b"disk host"
        );
    }

    #[test]
    fn open_handles_do_not_collide_between_backends() {
        let base = TempPath::dir("handles-base");
        let shared = TempPath::dir("handles-shared");
        fs::write(base.path().join("a.txt"), b"base file").unwrap();
        fs::write(shared.path().join("b.txt"), b"share file").unwrap();

        let mut files = MountedFiles::new(
            Some(Box::new(FolderFiles::open(base.str()).unwrap())),
            Box::new(FolderFiles::open(shared.str()).unwrap()),
        );
        let base_handle = files.open("a.txt", false).unwrap();
        let share_handle = files.open("host/b.txt", false).unwrap();
        assert_ne!(base_handle, share_handle);

        let mut buf = [0u8; 32];
        let mut base_data = Vec::new();
        loop {
            let count = files.read(base_handle, &mut buf).unwrap();
            if count == 0 {
                break;
            }
            base_data.extend_from_slice(&buf[..count]);
        }
        assert_eq!(base_data, b"base file");
        files.close(base_handle).unwrap();

        let mut share_data = Vec::new();
        loop {
            let count = files.read(share_handle, &mut buf).unwrap();
            if count == 0 {
                break;
            }
            share_data.extend_from_slice(&buf[..count]);
        }
        assert_eq!(share_data, b"share file");
        files.close(share_handle).unwrap();
        assert_eq!(files.close(share_handle), Err(FileError::BadFd));
        assert_eq!(files.read(share_handle, &mut buf), Err(FileError::BadFd));
    }

    #[test]
    fn share_rejects_bad_paths_and_root_edits() {
        let base = TempPath::dir("bad-base");
        let shared = TempPath::dir("bad-shared");
        fs::write(base.path().join("ok.txt"), b"ok").unwrap();
        fs::write(shared.path().join("s.txt"), b"s").unwrap();

        let mut files = MountedFiles::new(
            Some(Box::new(FolderFiles::open(base.str()).unwrap())),
            Box::new(FolderFiles::open(shared.str()).unwrap()),
        );
        for bad in [
            "/host/s.txt",
            "../escape",
            "host/",
            "host//s.txt",
            "host/./s.txt",
            "host/../s.txt",
            "a//b",
            "a/./b",
            "a/../b",
            "bad\0name",
        ] {
            assert_eq!(files.list(bad), Err(FileError::BadPath), "list {bad}");
            assert_eq!(files.stat(bad), Err(FileError::BadPath), "stat {bad}");
            assert_eq!(
                files.open(bad, false),
                Err(FileError::BadPath),
                "open {bad}"
            );
            assert_eq!(files.create(bad), Err(FileError::BadPath), "create {bad}");
        }
        assert_eq!(files.create("host"), Err(FileError::BadPath));
        assert_eq!(files.delete("host"), Err(FileError::BadPath));
        assert_eq!(files.open("host", false), Err(FileError::BadPath));
        assert_eq!(files.stat(""), Err(FileError::BadPath));
    }

    #[test]
    fn share_works_without_a_base_volume() {
        let shared = TempPath::dir("alone-shared");
        fs::write(shared.path().join("alone.txt"), b"alone").unwrap();
        let mut files = MountedFiles::new(None, Box::new(FolderFiles::open(shared.str()).unwrap()));

        assert_eq!(
            files.list("").unwrap(),
            vec![DirEntry {
                name: "host".to_string(),
                kind: FileKind::Dir,
                size: 0
            }]
        );
        assert_eq!(
            files.stat("host"),
            Ok(FileStat {
                kind: FileKind::Dir,
                size: 0
            })
        );
        assert_eq!(read_all(&mut files, "host/alone.txt").unwrap(), b"alone");
        assert_eq!(files.open("other.txt", false), Err(FileError::NotFound));
        assert_eq!(files.stat("other.txt"), Err(FileError::NotFound));
        assert_eq!(files.create("other.txt"), Err(FileError::Io));
        assert_eq!(files.delete("other.txt"), Err(FileError::NotFound));
        files.create("host/new.txt").unwrap();
        assert!(shared.path().join("new.txt").exists());
    }

    #[test]
    fn share_image_writes_through_the_image_backend() {
        let image_path = TempPath::file("share");
        let mut image = ImageFiles::create_new(image_path.str()).unwrap();
        image.create("pic.txt").unwrap();
        let handle = image.open("pic.txt", true).unwrap();
        image.write(handle, b"image data").unwrap();
        image.close(handle).unwrap();
        drop(image);

        let share = ImageFiles::open_existing(image_path.str()).unwrap();
        let mut files = MountedFiles::new(None, Box::new(share));
        assert_eq!(
            files.list("").unwrap(),
            vec![DirEntry {
                name: "host".to_string(),
                kind: FileKind::Dir,
                size: 0
            }]
        );
        assert_eq!(
            files.stat("host"),
            Ok(FileStat {
                kind: FileKind::Dir,
                size: 0
            })
        );
        assert_eq!(read_all(&mut files, "host/pic.txt").unwrap(), b"image data");
        files.create("host/new.txt").unwrap();
        let handle = files.open("host/new.txt", true).unwrap();
        assert_eq!(files.write(handle, b"written"), Ok(7));
        files.close(handle).unwrap();
        drop(files);

        let mut image = ImageFiles::open_existing(image_path.str()).unwrap();
        let mut names: Vec<String> = HostFiles::list(&mut image, "")
            .unwrap()
            .into_iter()
            .map(|entry| entry.name)
            .collect();
        names.sort();
        assert_eq!(names, vec!["new.txt", "pic.txt"]);
        let handle = image.open("new.txt", false).unwrap();
        let mut buf = [0u8; 16];
        assert_eq!(image.read(handle, &mut buf).unwrap(), 7);
        assert_eq!(&buf[..7], b"written");
        image.close(handle).unwrap();
    }
}

//! Host image backend for the VM file bridge, plus image tools.
//!
//! The image is one host file made of 4096-byte blocks:
//! - block 0: superblock (`SVERIMG\0`, version 1, block size, block count,
//!   bitmap block 1, root node block 2).
//! - block 1: allocation bitmap, one bit per block (up to 32768 blocks).
//! - block 2: root directory node.
//!
//! Every file or directory has one node block. A node holds its kind, byte
//! size, and a direct list of up to 1020 data blocks. Directory data is a
//! byte stream of records: `[name_len u16, reserved u16, node_block u32,
//! name bytes, zero pad to 4 bytes]`. Files and directories use the same
//! block allocator. The host file grows as blocks are allocated.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sver_vm::file::{self, FILE_MAX_OPEN, FILE_PATH_MAX};
use sver_vm::{DirEntry, FileError, FileKind, FileStat, HostFiles};

const BLOCK_SIZE: usize = 4096;
const BLOCK_SIZE_U64: u64 = BLOCK_SIZE as u64;
const MAX_BLOCKS: u32 = 32768;
const MIN_BLOCKS: u32 = 3;
const BITMAP_BLOCK: u32 = 1;
const ROOT_BLOCK: u32 = 2;
const SUPER_MAGIC: &[u8; 8] = b"SVERIMG\0";
const SUPER_VERSION: u32 = 1;
/// Node block magic bytes `SVND`, little-endian as a `u32`.
const NODE_MAGIC: u32 = 0x444e_5653;
const NODE_HEADER_BYTES: usize = 16;
const MAX_NODE_BLOCKS: usize = (BLOCK_SIZE - NODE_HEADER_BYTES) / 4;
const MAX_FILE_SIZE: usize = MAX_NODE_BLOCKS * BLOCK_SIZE;
const MAX_OPEN: usize = FILE_MAX_OPEN;
const PATH_MAX: usize = FILE_PATH_MAX;
const DIR_ENTRY_HEADER: usize = 8;
const COPY_CHUNK: usize = 64 * 1024;

#[derive(Clone)]
struct OpenFile {
    node: u32,
    write: bool,
    offset: u32,
}

#[derive(Clone)]
struct Node {
    kind: FileKind,
    size: u32,
    blocks: Vec<u32>,
}

pub struct ImageFiles {
    file: File,
    block_count: u32,
    root_block: u32,
    bitmap: Vec<u8>,
    open: Vec<Option<OpenFile>>,
}

fn get_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    if end > bytes.len() {
        return None;
    }
    Some(u16::from_le_bytes([bytes[offset], bytes[offset + 1]]))
}

fn get_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    if end > bytes.len() {
        return None;
    }
    Some(u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ]))
}

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn kind_value(kind: FileKind) -> u32 {
    match kind {
        FileKind::File => file::kind::FILE,
        FileKind::Dir => file::kind::DIR,
    }
}

fn kind_from_value(value: u32) -> Option<FileKind> {
    match value {
        file::kind::FILE => Some(FileKind::File),
        file::kind::DIR => Some(FileKind::Dir),
        _ => None,
    }
}

fn bit_is_set(bitmap: &[u8], block: u32) -> bool {
    let index = block as usize;
    index / 8 < bitmap.len() && (bitmap[index / 8] & (1 << (index % 8))) != 0
}

fn set_bit(bitmap: &mut [u8], block: u32, value: bool) {
    let index = block as usize;
    if index / 8 >= bitmap.len() {
        return;
    }
    if value {
        bitmap[index / 8] |= 1 << (index % 8);
    } else {
        bitmap[index / 8] &= !(1 << (index % 8));
    }
}

fn path_parts(path: &str, allow_root: bool) -> Result<Vec<&str>, FileError> {
    if path.is_empty() {
        return if allow_root {
            Ok(Vec::new())
        } else {
            Err(FileError::BadPath)
        };
    }
    if path.len() > PATH_MAX || path.starts_with('/') {
        return Err(FileError::BadPath);
    }
    let mut parts = Vec::new();
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains('\0') {
            return Err(FileError::BadPath);
        }
        parts.push(part);
    }
    Ok(parts)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= PATH_MAX
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\0')
}

fn encode_dir(entries: &[(String, u32)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (name, node) in entries {
        let name = name.as_bytes();
        bytes.extend_from_slice(&(name.len() as u16).to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&node.to_le_bytes());
        bytes.extend_from_slice(name);
        let padding = (4 - name.len() % 4) % 4;
        bytes.resize(bytes.len() + padding, 0);
    }
    bytes
}

fn decode_dir(bytes: &[u8]) -> Result<Vec<(String, u32)>, FileError> {
    let mut entries = Vec::new();
    let mut offset = 0usize;
    while offset < bytes.len() {
        let name_len = get_u16(bytes, offset).ok_or(FileError::Io)? as usize;
        let node = get_u32(bytes, offset + 4).ok_or(FileError::Io)?;
        let padded = (name_len + 3) / 4 * 4;
        let end = offset
            .checked_add(DIR_ENTRY_HEADER + padded)
            .ok_or(FileError::Io)?;
        if name_len == 0 || end > bytes.len() {
            return Err(FileError::Io);
        }
        let name = core::str::from_utf8(
            &bytes[offset + DIR_ENTRY_HEADER..offset + DIR_ENTRY_HEADER + name_len],
        )
        .map_err(|_| FileError::Io)?;
        if !valid_name(name) {
            return Err(FileError::Io);
        }
        entries.push((name.to_string(), node));
        offset = end;
    }
    Ok(entries)
}

fn read_block_from(file: &mut File, block: u32) -> Result<[u8; BLOCK_SIZE], FileError> {
    let offset = u64::from(block) * BLOCK_SIZE_U64;
    file.seek(SeekFrom::Start(offset))
        .map_err(|_| FileError::Io)?;
    let mut bytes = [0u8; BLOCK_SIZE];
    file.read_exact(&mut bytes).map_err(|_| FileError::Io)?;
    Ok(bytes)
}

fn write_block_to(file: &mut File, block: u32, bytes: &[u8; BLOCK_SIZE]) -> Result<(), FileError> {
    let offset = u64::from(block) * BLOCK_SIZE_U64;
    file.seek(SeekFrom::Start(offset))
        .map_err(|_| FileError::Io)?;
    file.write_all(bytes).map_err(|_| FileError::Io)
}

fn describe(error: FileError) -> &'static str {
    match error {
        FileError::BadPath => "bad path",
        FileError::NotFound => "not found",
        FileError::TooSmall => "buffer too small",
        FileError::Io => "I/O error",
        FileError::NoSpace => "no space",
        FileError::BadFd => "bad file descriptor",
    }
}

impl ImageFiles {
    /// Open an existing image, or create a new empty image if the file does not
    /// exist. This is used by the runner `--image` option.
    pub fn open_or_create(path: &str) -> Result<Self, String> {
        if Path::new(path).exists() {
            Self::open_existing(path)
        } else {
            Self::create_new(path)
        }
    }

    /// Open an existing image file.
    pub fn open_existing(path: &str) -> Result<Self, String> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|e| format!("cannot open image {path}: {e}"))?;
        Self::load(file, path)
    }

    /// Create a new image file. Fails if the file already exists.
    pub fn create_new(path: &str) -> Result<Self, String> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| format!("cannot create image {path}: {e}"))?;
        let mut image = Self {
            file,
            block_count: MIN_BLOCKS,
            root_block: ROOT_BLOCK,
            bitmap: vec![0; BLOCK_SIZE],
            open: (0..MAX_OPEN).map(|_| None).collect(),
        };
        for block in 0..MIN_BLOCKS {
            set_bit(&mut image.bitmap, block, true);
        }
        image
            .write_node(
                ROOT_BLOCK,
                &Node {
                    kind: FileKind::Dir,
                    size: 0,
                    blocks: Vec::new(),
                },
            )
            .map_err(|_| format!("cannot write image {path}"))?;
        image
            .flush_metadata()
            .map_err(|_| format!("cannot write image {path}"))?;
        Ok(image)
    }

    fn load(mut file: File, display_path: &str) -> Result<Self, String> {
        let invalid = |reason: &str| format!("invalid image {display_path}: {reason}");
        let file_len = file
            .metadata()
            .map_err(|e| format!("cannot read image {display_path}: {e}"))?
            .len();
        if file_len < u64::from(MIN_BLOCKS) * BLOCK_SIZE_U64 {
            return Err(invalid("file is too small"));
        }
        let superblock =
            read_block_from(&mut file, 0).map_err(|_| invalid("cannot read superblock"))?;
        if &superblock[0..8] != SUPER_MAGIC {
            return Err(invalid("bad magic"));
        }
        let version = get_u32(&superblock, 8).unwrap_or(0);
        if version != SUPER_VERSION {
            return Err(invalid("unsupported version"));
        }
        let block_size = get_u32(&superblock, 12).unwrap_or(0);
        if block_size as usize != BLOCK_SIZE {
            return Err(invalid("bad block size"));
        }
        let block_count = get_u32(&superblock, 16).unwrap_or(0);
        if !(MIN_BLOCKS..=MAX_BLOCKS).contains(&block_count) {
            return Err(invalid("bad block count"));
        }
        let bitmap_block = get_u32(&superblock, 20).unwrap_or(0);
        let root_block = get_u32(&superblock, 24).unwrap_or(0);
        if bitmap_block != BITMAP_BLOCK || root_block != ROOT_BLOCK {
            return Err(invalid("bad metadata block"));
        }
        if file_len < u64::from(block_count) * BLOCK_SIZE_U64 {
            return Err(invalid("file is shorter than block count"));
        }
        let bitmap =
            read_block_from(&mut file, BITMAP_BLOCK).map_err(|_| invalid("cannot read bitmap"))?;
        for block in 0..MIN_BLOCKS {
            if !bit_is_set(&bitmap, block) {
                return Err(invalid("metadata block is not allocated"));
            }
        }
        let mut image = Self {
            file,
            block_count,
            root_block,
            bitmap: bitmap.to_vec(),
            open: (0..MAX_OPEN).map(|_| None).collect(),
        };
        let root = image
            .read_node(ROOT_BLOCK)
            .map_err(|_| invalid("bad root node"))?;
        if root.kind != FileKind::Dir {
            return Err(invalid("root is not a directory"));
        }
        Ok(image)
    }

    fn read_block(&mut self, block: u32) -> Result<[u8; BLOCK_SIZE], FileError> {
        if block >= self.block_count {
            return Err(FileError::Io);
        }
        read_block_from(&mut self.file, block)
    }

    fn write_block(&mut self, block: u32, bytes: &[u8; BLOCK_SIZE]) -> Result<(), FileError> {
        if block >= self.block_count {
            return Err(FileError::Io);
        }
        write_block_to(&mut self.file, block, bytes)
    }

    fn flush_metadata(&mut self) -> Result<(), FileError> {
        let mut superblock = [0u8; BLOCK_SIZE];
        superblock[0..8].copy_from_slice(SUPER_MAGIC);
        put_u32(&mut superblock, 8, SUPER_VERSION);
        put_u32(&mut superblock, 12, BLOCK_SIZE as u32);
        put_u32(&mut superblock, 16, self.block_count);
        put_u32(&mut superblock, 20, BITMAP_BLOCK);
        put_u32(&mut superblock, 24, self.root_block);
        write_block_to(&mut self.file, 0, &superblock)?;
        let mut bitmap = [0u8; BLOCK_SIZE];
        bitmap.copy_from_slice(&self.bitmap);
        write_block_to(&mut self.file, BITMAP_BLOCK, &bitmap)
    }

    fn alloc_block(&mut self) -> Result<u32, FileError> {
        let mut chosen = None;
        for block in MIN_BLOCKS..self.block_count {
            if !bit_is_set(&self.bitmap, block) {
                chosen = Some(block);
                break;
            }
        }
        let block = match chosen {
            Some(block) => block,
            None => {
                if self.block_count >= MAX_BLOCKS {
                    return Err(FileError::NoSpace);
                }
                let block = self.block_count;
                self.block_count += 1;
                block
            }
        };
        set_bit(&mut self.bitmap, block, true);
        let zero = [0u8; BLOCK_SIZE];
        if let Err(error) = self.write_block(block, &zero) {
            set_bit(&mut self.bitmap, block, false);
            return Err(error);
        }
        self.flush_metadata()?;
        Ok(block)
    }

    fn free_block(&mut self, block: u32) -> Result<(), FileError> {
        if block < MIN_BLOCKS || block >= self.block_count {
            return Err(FileError::Io);
        }
        set_bit(&mut self.bitmap, block, false);
        self.flush_metadata()
    }

    fn read_node(&mut self, block: u32) -> Result<Node, FileError> {
        let bytes = self.read_block(block)?;
        if get_u32(&bytes, 0) != Some(NODE_MAGIC) {
            return Err(FileError::Io);
        }
        let kind = get_u32(&bytes, 4)
            .and_then(kind_from_value)
            .ok_or(FileError::Io)?;
        let size = get_u32(&bytes, 8).ok_or(FileError::Io)?;
        let count = get_u32(&bytes, 12).ok_or(FileError::Io)? as usize;
        if count > MAX_NODE_BLOCKS || size as usize > count * BLOCK_SIZE {
            return Err(FileError::Io);
        }
        let mut blocks = Vec::with_capacity(count);
        for index in 0..count {
            let block = get_u32(&bytes, NODE_HEADER_BYTES + index * 4).ok_or(FileError::Io)?;
            if block < MIN_BLOCKS || block >= self.block_count || !bit_is_set(&self.bitmap, block) {
                return Err(FileError::Io);
            }
            blocks.push(block);
        }
        Ok(Node { kind, size, blocks })
    }

    fn write_node(&mut self, block: u32, node: &Node) -> Result<(), FileError> {
        if node.blocks.len() > MAX_NODE_BLOCKS
            || node.size as usize > node.blocks.len() * BLOCK_SIZE
        {
            return Err(FileError::Io);
        }
        let mut bytes = [0u8; BLOCK_SIZE];
        put_u32(&mut bytes, 0, NODE_MAGIC);
        put_u32(&mut bytes, 4, kind_value(node.kind));
        put_u32(&mut bytes, 8, node.size);
        put_u32(&mut bytes, 12, node.blocks.len() as u32);
        for (index, &data_block) in node.blocks.iter().enumerate() {
            put_u32(&mut bytes, NODE_HEADER_BYTES + index * 4, data_block);
        }
        self.write_block(block, &bytes)
    }

    fn alloc_node(&mut self, kind: FileKind) -> Result<u32, FileError> {
        let block = self.alloc_block()?;
        let node = Node {
            kind,
            size: 0,
            blocks: Vec::new(),
        };
        if let Err(error) = self.write_node(block, &node) {
            let _ = self.free_block(block);
            return Err(error);
        }
        Ok(block)
    }

    fn free_node(&mut self, block: u32, node: &Node) -> Result<(), FileError> {
        for &data_block in &node.blocks {
            self.free_block(data_block)?;
        }
        self.free_block(block)
    }

    fn read_node_data(&mut self, node: &Node) -> Result<Vec<u8>, FileError> {
        let mut data = Vec::with_capacity(node.size as usize);
        let size = node.size as usize;
        for &block in &node.blocks {
            if data.len() >= size {
                break;
            }
            let bytes = self.read_block(block)?;
            let take = (size - data.len()).min(BLOCK_SIZE);
            data.extend_from_slice(&bytes[..take]);
        }
        if data.len() != size {
            return Err(FileError::Io);
        }
        Ok(data)
    }

    fn set_node_data(&mut self, node_block: u32, data: &[u8]) -> Result<(), FileError> {
        if data.len() > MAX_FILE_SIZE {
            return Err(FileError::NoSpace);
        }
        let mut node = self.read_node(node_block)?;
        let needed = data.len().div_ceil(BLOCK_SIZE);
        let old_len = node.blocks.len();
        while node.blocks.len() < needed {
            match self.alloc_block() {
                Ok(block) => node.blocks.push(block),
                Err(error) => {
                    let extra: Vec<u32> = node.blocks.drain(old_len..).collect();
                    for block in extra {
                        let _ = self.free_block(block);
                    }
                    return Err(error);
                }
            }
        }
        for index in 0..needed {
            let mut block = [0u8; BLOCK_SIZE];
            let start = index * BLOCK_SIZE;
            let end = (start + BLOCK_SIZE).min(data.len());
            block[..end - start].copy_from_slice(&data[start..end]);
            let data_block = node.blocks[index];
            self.write_block(data_block, &block)?;
        }
        if node.blocks.len() > needed {
            let extra: Vec<u32> = node.blocks.split_off(needed);
            for block in extra {
                self.free_block(block)?;
            }
        }
        node.size = data.len() as u32;
        self.write_node(node_block, &node)
    }

    fn read_dir_entries(&mut self, dir_block: u32) -> Result<Vec<(String, u32)>, FileError> {
        let node = self.read_node(dir_block)?;
        if node.kind != FileKind::Dir {
            return Err(FileError::Io);
        }
        let data = self.read_node_data(&node)?;
        decode_dir(&data)
    }

    fn write_dir_entries(
        &mut self,
        dir_block: u32,
        entries: &mut Vec<(String, u32)>,
    ) -> Result<(), FileError> {
        entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        let data = encode_dir(entries);
        self.set_node_data(dir_block, &data)
    }

    fn resolve_dir_parts(&mut self, parts: &[&str]) -> Result<u32, FileError> {
        let mut current = self.root_block;
        for name in parts {
            let node = self.read_node(current)?;
            if node.kind != FileKind::Dir {
                return Err(FileError::Io);
            }
            let entries = self.read_dir_entries(current)?;
            current = entries
                .iter()
                .find(|(entry_name, _)| entry_name == name)
                .map(|(_, block)| *block)
                .ok_or(FileError::NotFound)?;
        }
        let node = self.read_node(current)?;
        if node.kind != FileKind::Dir {
            return Err(FileError::Io);
        }
        Ok(current)
    }

    fn resolve_final(&mut self, parts: &[&str]) -> Result<(u32, Node), FileError> {
        let (last, parent_parts) = parts.split_last().ok_or(FileError::BadPath)?;
        let parent = self.resolve_dir_parts(parent_parts)?;
        let entries = self.read_dir_entries(parent)?;
        let child = entries
            .iter()
            .find(|(name, _)| name == last)
            .map(|(_, block)| *block)
            .ok_or(FileError::NotFound)?;
        let node = self.read_node(child)?;
        Ok((child, node))
    }

    fn node_is_open(&self, node_block: u32) -> bool {
        self.open
            .iter()
            .any(|slot| slot.as_ref().is_some_and(|open| open.node == node_block))
    }

    fn ensure_directory(&mut self, path: &str) -> Result<(), FileError> {
        let parts = path_parts(path, false)?;
        let mut current = self.root_block;
        for name in parts {
            let node = self.read_node(current)?;
            if node.kind != FileKind::Dir {
                return Err(FileError::Io);
            }
            let mut entries = self.read_dir_entries(current)?;
            if let Some((_, child)) = entries.iter().find(|(entry_name, _)| entry_name == name) {
                let child = *child;
                let child_node = self.read_node(child)?;
                if child_node.kind != FileKind::Dir {
                    return Err(FileError::Io);
                }
                current = child;
            } else {
                let new_dir = self.alloc_node(FileKind::Dir)?;
                entries.push((name.to_string(), new_dir));
                if let Err(error) = self.write_dir_entries(current, &mut entries) {
                    let dir_node = self.read_node(new_dir)?;
                    let _ = self.free_node(new_dir, &dir_node);
                    return Err(error);
                }
                current = new_dir;
            }
        }
        Ok(())
    }

    /// Import a host folder tree into this image. Existing files are
    /// overwritten. Symlinks and special files are rejected.
    pub fn import_folder(&mut self, folder: &str) -> Result<(), String> {
        let root =
            fs::canonicalize(folder).map_err(|e| format!("cannot open folder {folder}: {e}"))?;
        let metadata =
            fs::metadata(&root).map_err(|e| format!("cannot read folder {folder}: {e}"))?;
        if !metadata.is_dir() {
            return Err(format!("not a folder: {folder}"));
        }
        self.import_dir(&root, "")
    }

    fn import_dir(&mut self, host_dir: &Path, rel: &str) -> Result<(), String> {
        let mut entries: Vec<(String, PathBuf)> = Vec::new();
        let listing = fs::read_dir(host_dir)
            .map_err(|e| format!("cannot read folder {}: {e}", host_dir.display()))?;
        for item in listing {
            let entry =
                item.map_err(|e| format!("cannot read folder {}: {e}", host_dir.display()))?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| format!("non-UTF-8 file name in folder {}", host_dir.display()))?;
            entries.push((name, entry.path()));
        }
        entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        for (name, path) in entries {
            if !valid_name(&name) {
                return Err(format!("unsupported file name: {name}"));
            }
            let image_path = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if image_path.len() > PATH_MAX {
                return Err(format!("path too long for image: {image_path}"));
            }
            let metadata = fs::symlink_metadata(&path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            if metadata.file_type().is_symlink() {
                return Err(format!("symlinks are not supported: {}", path.display()));
            }
            if metadata.is_dir() {
                self.ensure_directory(&image_path)
                    .map_err(|e| format!("cannot create folder {image_path}: {}", describe(e)))?;
                self.import_dir(&path, &image_path)?;
            } else if metadata.is_file() {
                if metadata.len() > MAX_FILE_SIZE as u64 {
                    return Err(format!("file too large for image: {}", path.display()));
                }
                let data =
                    fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                HostFiles::create(self, &image_path)
                    .map_err(|e| format!("cannot create {image_path}: {}", describe(e)))?;
                let handle = HostFiles::open(self, &image_path, true)
                    .map_err(|e| format!("cannot open {image_path}: {}", describe(e)))?;
                let mut offset = 0usize;
                while offset < data.len() {
                    let end = (offset + COPY_CHUNK).min(data.len());
                    let written = match HostFiles::write(self, handle, &data[offset..end]) {
                        Ok(written) => written,
                        Err(error) => {
                            let _ = HostFiles::close(self, handle);
                            return Err(format!("cannot write {image_path}: {}", describe(error)));
                        }
                    };
                    if written == 0 {
                        let _ = HostFiles::close(self, handle);
                        return Err(format!("cannot write {image_path}: short write"));
                    }
                    offset += written;
                }
                HostFiles::close(self, handle)
                    .map_err(|e| format!("cannot close {image_path}: {}", describe(e)))?;
            } else {
                return Err(format!("unsupported file type: {}", path.display()));
            }
        }
        Ok(())
    }

    fn write_file_bytes(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        HostFiles::create(self, path)
            .map_err(|e| format!("cannot create {path}: {}", describe(e)))?;
        let handle = HostFiles::open(self, path, true)
            .map_err(|e| format!("cannot open {path}: {}", describe(e)))?;
        let mut offset = 0usize;
        while offset < data.len() {
            let end = (offset + COPY_CHUNK).min(data.len());
            let written = match HostFiles::write(self, handle, &data[offset..end]) {
                Ok(written) => written,
                Err(error) => {
                    let _ = HostFiles::close(self, handle);
                    return Err(format!("cannot write {path}: {}", describe(error)));
                }
            };
            if written == 0 {
                let _ = HostFiles::close(self, handle);
                return Err(format!("cannot write {path}: short write"));
            }
            offset += written;
        }
        HostFiles::close(self, handle).map_err(|e| format!("cannot close {path}: {}", describe(e)))
    }

    /// Install one built app into `apps/<id>/`. Existing files are overwritten.
    pub fn install_app(
        &mut self,
        id: &str,
        entry: &str,
        manifest: &[u8],
        elf: &[u8],
        icon: Option<(&str, &[u8])>,
        extras: &[(&str, &[u8])],
    ) -> Result<(), String> {
        if !valid_name(id) || !valid_name(entry) {
            return Err("bad app id or entry name".to_string());
        }
        if let Some((name, _)) = icon {
            if !valid_name(name) {
                return Err("bad icon name".to_string());
            }
        }
        let apps = core::str::from_utf8(sver_vm::app::APP_FOLDER)
            .map_err(|_| "bad app folder name".to_string())?;
        let manifest_name = core::str::from_utf8(sver_vm::app::MANIFEST_NAME)
            .map_err(|_| "bad manifest name".to_string())?;
        for (index, (name, _)) in extras.iter().enumerate() {
            if !valid_name(name) {
                return Err("bad extra file name".to_string());
            }
            let conflict = *name == manifest_name
                || *name == entry
                || icon.map_or(false, |(icon_name, _)| *name == icon_name)
                || extras[..index].iter().any(|(old, _)| old == name);
            if conflict {
                return Err("extra file name conflicts with app files".to_string());
            }
        }
        let dir = format!("{apps}/{id}");
        self.ensure_directory(apps)
            .map_err(|e| format!("cannot create {apps}: {}", describe(e)))?;
        self.ensure_directory(&dir)
            .map_err(|e| format!("cannot create {dir}: {}", describe(e)))?;
        self.write_file_bytes(&format!("{dir}/{manifest_name}"), manifest)?;
        self.write_file_bytes(&format!("{dir}/{entry}"), elf)?;
        if let Some((name, bytes)) = icon {
            self.write_file_bytes(&format!("{dir}/{name}"), bytes)?;
        }
        for (name, bytes) in extras {
            self.write_file_bytes(&format!("{dir}/{name}"), bytes)?;
        }
        Ok(())
    }

    /// Export the image tree into a new or empty host folder.
    pub fn export_folder(&mut self, folder: &str) -> Result<(), String> {
        let target = Path::new(folder);
        match fs::symlink_metadata(target) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() || !metadata.is_dir() {
                    return Err(format!("not a folder: {folder}"));
                }
                let mut listing = fs::read_dir(target)
                    .map_err(|e| format!("cannot read folder {folder}: {e}"))?;
                if listing.next().is_some() {
                    return Err(format!("folder is not empty: {folder}"));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir_all(target)
                    .map_err(|e| format!("cannot create folder {folder}: {e}"))?;
            }
            Err(error) => return Err(format!("cannot read folder {folder}: {error}")),
        }
        self.export_dir("", target)
    }

    fn export_dir(&mut self, image_dir: &str, host_dir: &Path) -> Result<(), String> {
        let entries = HostFiles::list(self, image_dir)
            .map_err(|e| format!("cannot list image folder: {}", describe(e)))?;
        for entry in entries {
            let image_path = if image_dir.is_empty() {
                entry.name.clone()
            } else {
                format!("{image_dir}/{}", entry.name)
            };
            let host_path = host_dir.join(&entry.name);
            match entry.kind {
                FileKind::Dir => {
                    fs::create_dir(&host_path)
                        .map_err(|e| format!("cannot create {}: {e}", host_path.display()))?;
                    self.export_dir(&image_path, &host_path)?;
                }
                FileKind::File => {
                    let handle = HostFiles::open(self, &image_path, false)
                        .map_err(|e| format!("cannot open {image_path}: {}", describe(e)))?;
                    let mut out = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&host_path)
                        .map_err(|e| {
                            let _ = HostFiles::close(self, handle);
                            format!("cannot create {}: {e}", host_path.display())
                        })?;
                    let mut buffer = vec![0u8; COPY_CHUNK];
                    loop {
                        let count = match HostFiles::read(self, handle, &mut buffer) {
                            Ok(count) => count,
                            Err(error) => {
                                let _ = HostFiles::close(self, handle);
                                return Err(format!(
                                    "cannot read {image_path}: {}",
                                    describe(error)
                                ));
                            }
                        };
                        if count == 0 {
                            break;
                        }
                        if let Err(error) = out.write_all(&buffer[..count]) {
                            let _ = HostFiles::close(self, handle);
                            return Err(format!("cannot write {}: {error}", host_path.display()));
                        }
                    }
                    HostFiles::close(self, handle)
                        .map_err(|e| format!("cannot close {image_path}: {}", describe(e)))?;
                }
            }
        }
        Ok(())
    }

    /// Shrink an image by copying its tree into a new, tightly packed image
    /// file and replacing the old file.
    pub fn compact(path: &str) -> Result<(u64, u64), String> {
        let before = fs::metadata(path)
            .map_err(|e| format!("cannot read image {path}: {e}"))?
            .len();
        let mut source = Self::open_existing(path)?;
        let temp_path = format!("{path}.compact.{}.tmp", std::process::id());
        let mut target = Self::create_new(&temp_path)?;
        if let Err(error) = source.copy_contents_to(&mut target) {
            drop(target);
            let _ = fs::remove_file(&temp_path);
            return Err(error);
        }
        drop(target);
        drop(source);
        if let Err(error) = fs::rename(&temp_path, path) {
            let _ = fs::remove_file(&temp_path);
            return Err(format!("cannot replace image {path}: {error}"));
        }
        let after = fs::metadata(path)
            .map_err(|e| format!("cannot read image {path}: {e}"))?
            .len();
        Ok((before, after))
    }

    fn copy_contents_to(&mut self, target: &mut ImageFiles) -> Result<(), String> {
        self.copy_dir_to("", target)
    }

    fn copy_dir_to(&mut self, dir_path: &str, target: &mut ImageFiles) -> Result<(), String> {
        let entries = HostFiles::list(self, dir_path)
            .map_err(|e| format!("cannot list image: {}", describe(e)))?;
        for entry in entries {
            let path = if dir_path.is_empty() {
                entry.name.clone()
            } else {
                format!("{dir_path}/{}", entry.name)
            };
            match entry.kind {
                FileKind::Dir => {
                    target
                        .ensure_directory(&path)
                        .map_err(|e| format!("cannot copy folder {path}: {}", describe(e)))?;
                    self.copy_dir_to(&path, target)?;
                }
                FileKind::File => {
                    let input = HostFiles::open(self, &path, false)
                        .map_err(|e| format!("cannot open {path}: {}", describe(e)))?;
                    HostFiles::create(target, &path)
                        .map_err(|e| format!("cannot create {path}: {}", describe(e)))?;
                    let output = HostFiles::open(target, &path, true)
                        .map_err(|e| format!("cannot open {path}: {}", describe(e)))?;
                    let mut buffer = vec![0u8; COPY_CHUNK];
                    loop {
                        let count = match HostFiles::read(self, input, &mut buffer) {
                            Ok(count) => count,
                            Err(error) => {
                                let _ = HostFiles::close(self, input);
                                let _ = HostFiles::close(target, output);
                                return Err(format!("cannot read {path}: {}", describe(error)));
                            }
                        };
                        if count == 0 {
                            break;
                        }
                        let mut offset = 0usize;
                        while offset < count {
                            match HostFiles::write(target, output, &buffer[offset..count]) {
                                Ok(0) => {
                                    let _ = HostFiles::close(self, input);
                                    let _ = HostFiles::close(target, output);
                                    return Err(format!("cannot write {path}: short write"));
                                }
                                Ok(written) => offset += written,
                                Err(error) => {
                                    let _ = HostFiles::close(self, input);
                                    let _ = HostFiles::close(target, output);
                                    return Err(format!(
                                        "cannot write {path}: {}",
                                        describe(error)
                                    ));
                                }
                            }
                        }
                    }
                    HostFiles::close(self, input)
                        .map_err(|e| format!("cannot close {path}: {}", describe(e)))?;
                    HostFiles::close(target, output)
                        .map_err(|e| format!("cannot close {path}: {}", describe(e)))?;
                }
            }
        }
        Ok(())
    }

    fn handle_index(handle: u32) -> Result<usize, FileError> {
        let index = handle.checked_sub(1).ok_or(FileError::BadFd)? as usize;
        if index >= MAX_OPEN {
            return Err(FileError::BadFd);
        }
        Ok(index)
    }
}

impl HostFiles for ImageFiles {
    fn open(&mut self, path: &str, write: bool) -> Result<u32, FileError> {
        let parts = path_parts(path, false)?;
        let (node_block, node) = self.resolve_final(&parts)?;
        if node.kind != FileKind::File {
            return Err(FileError::Io);
        }
        let index = self
            .open
            .iter()
            .position(|slot| slot.is_none())
            .ok_or(FileError::NoSpace)?;
        self.open[index] = Some(OpenFile {
            node: node_block,
            write,
            offset: 0,
        });
        Ok(index as u32 + 1)
    }

    fn read(&mut self, handle: u32, buf: &mut [u8]) -> Result<usize, FileError> {
        let index = Self::handle_index(handle)?;
        let open = self.open[index].clone().ok_or(FileError::BadFd)?;
        if open.write {
            return Err(FileError::Io);
        }
        let node = self.read_node(open.node)?;
        if open.offset >= node.size || buf.is_empty() {
            return Ok(0);
        }
        let count = (node.size - open.offset) as usize;
        let count = count.min(buf.len());
        let mut done = 0usize;
        while done < count {
            let position = open.offset as usize + done;
            let block_index = position / BLOCK_SIZE;
            let in_block = position % BLOCK_SIZE;
            let take = (count - done).min(BLOCK_SIZE - in_block);
            let block = *node.blocks.get(block_index).ok_or(FileError::Io)?;
            let bytes = self.read_block(block)?;
            buf[done..done + take].copy_from_slice(&bytes[in_block..in_block + take]);
            done += take;
        }
        if let Some(slot) = self.open[index].as_mut() {
            slot.offset += done as u32;
        }
        Ok(done)
    }

    fn write(&mut self, handle: u32, data: &[u8]) -> Result<usize, FileError> {
        let index = Self::handle_index(handle)?;
        let open = self.open[index].clone().ok_or(FileError::BadFd)?;
        if !open.write {
            return Err(FileError::Io);
        }
        if data.is_empty() {
            return Ok(0);
        }
        let end = open.offset as u64 + data.len() as u64;
        if end > MAX_FILE_SIZE as u64 {
            return Err(FileError::NoSpace);
        }
        let mut node = self.read_node(open.node)?;
        let needed = (end as usize).div_ceil(BLOCK_SIZE);
        let old_len = node.blocks.len();
        while node.blocks.len() < needed {
            match self.alloc_block() {
                Ok(block) => node.blocks.push(block),
                Err(error) => {
                    let extra: Vec<u32> = node.blocks.drain(old_len..).collect();
                    for block in extra {
                        let _ = self.free_block(block);
                    }
                    return Err(error);
                }
            }
        }
        let mut done = 0usize;
        while done < data.len() {
            let position = open.offset as usize + done;
            let block_index = position / BLOCK_SIZE;
            let in_block = position % BLOCK_SIZE;
            let take = (data.len() - done).min(BLOCK_SIZE - in_block);
            let block = *node.blocks.get(block_index).ok_or(FileError::Io)?;
            let mut bytes = self.read_block(block)?;
            bytes[in_block..in_block + take].copy_from_slice(&data[done..done + take]);
            self.write_block(block, &bytes)?;
            done += take;
        }
        node.size = node.size.max(end as u32);
        self.write_node(open.node, &node)?;
        if let Some(slot) = self.open[index].as_mut() {
            slot.offset = end as u32;
        }
        Ok(data.len())
    }

    fn close(&mut self, handle: u32) -> Result<(), FileError> {
        let index = Self::handle_index(handle)?;
        if self.open[index].take().is_none() {
            return Err(FileError::BadFd);
        }
        Ok(())
    }

    fn create(&mut self, path: &str) -> Result<(), FileError> {
        let parts = path_parts(path, false)?;
        let (name, parent_parts) = parts.split_last().ok_or(FileError::BadPath)?;
        let parent = self.resolve_dir_parts(parent_parts)?;
        let mut entries = self.read_dir_entries(parent)?;
        if let Some(position) = entries
            .iter()
            .position(|(entry_name, _)| entry_name == name)
        {
            let old_block = entries[position].1;
            let old_node = self.read_node(old_block)?;
            if old_node.kind != FileKind::File || self.node_is_open(old_block) {
                return Err(FileError::Io);
            }
            let new_node = self.alloc_node(FileKind::File)?;
            entries[position].1 = new_node;
            if let Err(error) = self.write_dir_entries(parent, &mut entries) {
                let node = self.read_node(new_node)?;
                let _ = self.free_node(new_node, &node);
                return Err(error);
            }
            self.free_node(old_block, &old_node)?;
        } else {
            let new_node = self.alloc_node(FileKind::File)?;
            entries.push((name.to_string(), new_node));
            if let Err(error) = self.write_dir_entries(parent, &mut entries) {
                let node = self.read_node(new_node)?;
                let _ = self.free_node(new_node, &node);
                return Err(error);
            }
        }
        Ok(())
    }

    fn mkdir(&mut self, path: &str) -> Result<(), FileError> {
        let parts = path_parts(path, false)?;
        let (name, parent_parts) = parts.split_last().ok_or(FileError::BadPath)?;
        let parent = self.resolve_dir_parts(parent_parts)?;
        let mut entries = self.read_dir_entries(parent)?;
        if entries.iter().any(|(entry_name, _)| entry_name == name) {
            return Err(FileError::Io);
        }
        let new_node = self.alloc_node(FileKind::Dir)?;
        entries.push((name.to_string(), new_node));
        if let Err(error) = self.write_dir_entries(parent, &mut entries) {
            let node = self.read_node(new_node)?;
            let _ = self.free_node(new_node, &node);
            return Err(error);
        }
        Ok(())
    }

    fn delete(&mut self, path: &str) -> Result<(), FileError> {
        let parts = path_parts(path, false)?;
        let (name, parent_parts) = parts.split_last().ok_or(FileError::BadPath)?;
        let parent = self.resolve_dir_parts(parent_parts)?;
        let mut entries = self.read_dir_entries(parent)?;
        let position = entries
            .iter()
            .position(|(entry_name, _)| entry_name == name)
            .ok_or(FileError::NotFound)?;
        let block = entries[position].1;
        let node = self.read_node(block)?;
        if node.kind != FileKind::File || self.node_is_open(block) {
            return Err(FileError::Io);
        }
        entries.remove(position);
        self.write_dir_entries(parent, &mut entries)?;
        self.free_node(block, &node)?;
        Ok(())
    }

    fn stat(&mut self, path: &str) -> Result<FileStat, FileError> {
        let parts = path_parts(path, false)?;
        let (_, node) = self.resolve_final(&parts)?;
        Ok(FileStat {
            kind: node.kind,
            size: if node.kind == FileKind::File {
                node.size
            } else {
                0
            },
        })
    }

    fn list(&mut self, path: &str) -> Result<Vec<DirEntry>, FileError> {
        let parts = path_parts(path, true)?;
        let dir_block = if parts.is_empty() {
            let root = self.read_node(self.root_block)?;
            if root.kind != FileKind::Dir {
                return Err(FileError::Io);
            }
            self.root_block
        } else {
            let (block, node) = self.resolve_final(&parts)?;
            if node.kind != FileKind::Dir {
                return Err(FileError::Io);
            }
            block
        };
        let entries = self.read_dir_entries(dir_block)?;
        let mut result = Vec::with_capacity(entries.len());
        for (name, child) in entries {
            let node = self.read_node(child)?;
            result.push(DirEntry {
                name,
                kind: node.kind,
                size: if node.kind == FileKind::File {
                    node.size
                } else {
                    0
                },
            });
        }
        result.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
        Ok(result)
    }
}

/// Run one image tool command. `args` are the words after `sver image`.
pub fn run_tool(args: &[String]) -> Result<String, String> {
    let Some(command) = args.first().map(String::as_str) else {
        return Err("missing image command (mkimage, import, export, compact)".to_string());
    };
    match command {
        "mkimage" => {
            if args.len() != 2 {
                return Err("usage: sver image mkimage <image>".to_string());
            }
            ImageFiles::create_new(&args[1])?;
            Ok(format!("created {}", args[1]))
        }
        "import" => {
            if args.len() != 3 {
                return Err("usage: sver image import <image> <folder>".to_string());
            }
            let mut image = ImageFiles::open_or_create(&args[1])?;
            image.import_folder(&args[2])?;
            Ok(format!("imported {} into {}", args[2], args[1]))
        }
        "export" => {
            if args.len() != 3 {
                return Err("usage: sver image export <image> <folder>".to_string());
            }
            let mut image = ImageFiles::open_existing(&args[1])?;
            image.export_folder(&args[2])?;
            Ok(format!("exported {} to {}", args[1], args[2]))
        }
        "compact" => {
            if args.len() != 2 {
                return Err("usage: sver image compact <image>".to_string());
            }
            let (before, after) = ImageFiles::compact(&args[1])?;
            Ok(format!("compacted {}: {before} -> {after} bytes", args[1]))
        }
        _ => Err(format!(
            "unknown image command: {command} (want mkimage, import, export, compact)"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

    struct TempPath {
        path: PathBuf,
    }

    impl TempPath {
        fn new(name: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "sver-image-test-{}-{}-{}",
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

    #[test]
    fn image_crud_grows_blocks_and_persists() {
        let temp = TempPath::new("crud.img");
        let path = temp.str();
        let mut image = ImageFiles::open_or_create(path).unwrap();
        assert_eq!(image.list("").unwrap(), Vec::new());
        assert_eq!(fs::metadata(path).unwrap().len(), 3 * 4096);

        image.create("hello.txt").unwrap();
        let before_write = fs::metadata(path).unwrap().len();
        assert!(before_write > 3 * 4096);
        let handle = image.open("hello.txt", true).unwrap();
        assert_eq!(image.write(handle, b"hello image\n"), Ok(12));
        image.close(handle).unwrap();
        let after_write = fs::metadata(path).unwrap().len();
        assert!(after_write > before_write);
        assert_eq!(
            image.stat("hello.txt"),
            Ok(FileStat {
                kind: FileKind::File,
                size: 12
            })
        );
        assert_eq!(
            image.list("").unwrap(),
            vec![DirEntry {
                name: "hello.txt".to_string(),
                kind: FileKind::File,
                size: 12
            }]
        );
        drop(image);

        let mut image = ImageFiles::open_or_create(path).unwrap();
        let handle = image.open("hello.txt", false).unwrap();
        let mut buf = [0u8; 32];
        assert_eq!(image.read(handle, &mut buf), Ok(12));
        assert_eq!(&buf[..12], b"hello image\n");
        assert_eq!(image.read(handle, &mut buf), Ok(0));
        image.close(handle).unwrap();
        image.delete("hello.txt").unwrap();
        assert_eq!(image.open("hello.txt", false), Err(FileError::NotFound));
        assert_eq!(image.list("").unwrap(), Vec::new());
        // Freed blocks stay in the host file until compact.
        assert_eq!(fs::metadata(path).unwrap().len(), after_write);
    }

    #[test]
    fn image_create_truncates_and_checks_modes_and_paths() {
        let temp = TempPath::new("modes.img");
        let mut image = ImageFiles::open_or_create(temp.str()).unwrap();
        image.create("data.txt").unwrap();
        let handle = image.open("data.txt", true).unwrap();
        image.write(handle, b"abcdef").unwrap();
        assert_eq!(image.read(handle, &mut [0u8; 4]), Err(FileError::Io));
        image.close(handle).unwrap();
        image.create("data.txt").unwrap();
        assert_eq!(image.stat("data.txt").unwrap().size, 0);
        let handle = image.open("data.txt", false).unwrap();
        assert_eq!(image.write(handle, b"x"), Err(FileError::Io));
        image.close(handle).unwrap();
        assert_eq!(image.open("missing.txt", false), Err(FileError::NotFound));
        assert_eq!(image.close(99), Err(FileError::BadFd));
        for bad in [
            "../escape",
            "/etc/passwd",
            "a//b",
            "a/./b",
            "a/../b",
            ".",
            "..",
            "a/",
        ] {
            assert_eq!(image.stat(bad), Err(FileError::BadPath), "{bad}");
            assert_eq!(image.create(bad), Err(FileError::BadPath), "{bad}");
        }
    }

    #[test]
    fn image_nested_directories_work() {
        let temp = TempPath::new("nested.img");
        let mut image = ImageFiles::open_or_create(temp.str()).unwrap();
        image.ensure_directory("sub").unwrap();
        image.mkdir("made").unwrap();
        assert_eq!(
            image.stat("made"),
            Ok(FileStat {
                kind: FileKind::Dir,
                size: 0
            })
        );
        assert_eq!(image.mkdir("made"), Err(FileError::Io));
        assert!(image.mkdir("missing/x").is_err());
        assert_eq!(image.mkdir(""), Err(FileError::BadPath));
        image.create("sub/b.txt").unwrap();
        let handle = image.open("sub/b.txt", true).unwrap();
        image.write(handle, b"nested").unwrap();
        image.close(handle).unwrap();
        assert_eq!(
            image.stat("sub"),
            Ok(FileStat {
                kind: FileKind::Dir,
                size: 0
            })
        );
        assert_eq!(image.list("sub").unwrap()[0].name, "b.txt");
        let mut buf = [0u8; 16];
        let handle = image.open("sub/b.txt", false).unwrap();
        assert_eq!(image.read(handle, &mut buf), Ok(6));
        image.close(handle).unwrap();
        assert_eq!(image.delete("sub"), Err(FileError::Io));
        assert_eq!(image.delete("sub/b.txt"), Ok(()));
        assert_eq!(image.open("sub/b.txt", false), Err(FileError::NotFound));
    }

    #[test]
    fn import_export_and_tools_round_trip() {
        let folder = TempPath::new("folder");
        fs::create_dir_all(folder.path().join("sub")).unwrap();
        fs::write(folder.path().join("hello.txt"), b"from folder\n").unwrap();
        fs::write(folder.path().join("sub/inner.txt"), b"inner\n").unwrap();
        let image = TempPath::new("tools.img");

        assert!(
            run_tool(&[
                "import".to_string(),
                image.str().to_string(),
                folder.str().to_string()
            ])
            .is_ok()
        );
        let exported = TempPath::new("exported");
        assert!(
            run_tool(&[
                "export".to_string(),
                image.str().to_string(),
                exported.str().to_string()
            ])
            .is_ok()
        );
        assert_eq!(
            fs::read(exported.path().join("hello.txt")).unwrap(),
            b"from folder\n"
        );
        assert_eq!(
            fs::read(exported.path().join("sub/inner.txt")).unwrap(),
            b"inner\n"
        );
        // Export refuses a non-empty target.
        assert!(
            run_tool(&[
                "export".to_string(),
                image.str().to_string(),
                exported.str().to_string()
            ])
            .is_err()
        );

        let fresh = TempPath::new("fresh.img");
        assert!(run_tool(&["mkimage".to_string(), fresh.str().to_string()]).is_ok());
        assert!(run_tool(&["mkimage".to_string(), fresh.str().to_string()]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn import_rejects_symlinks() {
        use std::os::unix::fs::symlink;

        let folder = TempPath::new("symlink-folder");
        fs::create_dir_all(folder.path()).unwrap();
        fs::write(folder.path().join("real.txt"), b"x").unwrap();
        symlink(
            folder.path().join("real.txt"),
            folder.path().join("link.txt"),
        )
        .unwrap();
        let image = TempPath::new("symlink.img");
        let mut files = ImageFiles::open_or_create(image.str()).unwrap();
        assert!(files.import_folder(folder.str()).is_err());
    }

    #[test]
    fn compact_shrinks_deleted_space() {
        let temp = TempPath::new("compact.img");
        let path = temp.str();
        let mut image = ImageFiles::open_or_create(path).unwrap();
        image.create("a.bin").unwrap();
        let handle = image.open("a.bin", true).unwrap();
        image.write(handle, &[b'a'; 5000]).unwrap();
        image.close(handle).unwrap();
        image.create("b.bin").unwrap();
        let handle = image.open("b.bin", true).unwrap();
        image.write(handle, b"keep").unwrap();
        image.close(handle).unwrap();
        image.delete("a.bin").unwrap();
        drop(image);

        let before = fs::metadata(path).unwrap().len();
        let (reported_before, after) = ImageFiles::compact(path).unwrap();
        assert_eq!(reported_before, before);
        assert!(after < before);

        let mut image = ImageFiles::open_existing(path).unwrap();
        assert_eq!(
            image.list("").unwrap(),
            vec![DirEntry {
                name: "b.bin".to_string(),
                kind: FileKind::File,
                size: 4
            }]
        );
        let handle = image.open("b.bin", false).unwrap();
        let mut buf = [0u8; 8];
        assert_eq!(image.read(handle, &mut buf), Ok(4));
        assert_eq!(&buf[..4], b"keep");
    }

    #[test]
    fn invalid_images_are_rejected() {
        let temp = TempPath::new("bad.img");
        fs::write(temp.path(), b"not an image").unwrap();
        assert!(ImageFiles::open_existing(temp.str()).is_err());
        let empty = TempPath::new("empty.img");
        fs::File::create(empty.path()).unwrap();
        assert!(ImageFiles::open_existing(empty.str()).is_err());
    }
}

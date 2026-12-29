//! App manifest parser, ELF loader and process launcher.
//!
//! Apps live in the volume folder `apps/<id>/`. Each app folder has a
//! `manifest` file with `name=...` and `entry=...` lines, plus the ELF32
//! RISC-V file named by `entry`. The kernel loads a flat user image into a
//! process slot of 256 KiB, with read/execute text pages and read/write data
//! pages.

use core::cell::UnsafeCell;

use sver_abi::app::{
    APP_ARG_MAX, APP_FOLDER, APP_ID_MAX, APP_NAME_MAX, BOOT_FILE, BOOT_MAX, CATEGORY_MAX,
    MANIFEST_MAX, MANIFEST_NAME,
};
use sver_abi::file::{self, FILE_IO_MAX, FILE_LIST_HEADER_BYTES, FILE_PATH_MAX, list_entry_bytes};
use sver_abi::syscall::{
    ERR_BAD_BUFFER, ERR_BAD_COMMAND, ERR_BAD_PATH, ERR_IO, ERR_NOT_FOUND, ERR_NO_SPACE,
    ERR_TOO_SMALL, is_error,
};
use sver_abi::ui::{
    APP_ENTRY_BYTES, APP_ENTRY_ID_MAX, APP_ENTRY_NAME_MAX, APP_TABLE_MAX, UI_APP_TABLE,
};
use sver_abi::{
    DEVICE_ROOT_ENTRIES, KERNEL_BASE, KERNEL_ROOT_ENTRIES, SUPERPAGE_SIZE, USER_ROOT_ENTRIES,
    USER_SPACE_BASE,
};

use crate::{
    L0_TABLES, PTE_A, PTE_D, PTE_R, PTE_U, PTE_V, PTE_W, PTE_X, Process, ROOT_TABLES, STATE,
    TrapFrame, USER_AREA_SIZE, USER_PAGES_PER_PROC, USER_PAGE_SIZE,
};

/// Largest ELF file accepted for an app.
const MAX_ELF_FILE: usize = 256 * 1024;
/// Largest number of ELF program headers.
const MAX_PHDRS: usize = 8;
/// ELF program header type: loadable segment.
const PT_LOAD: u32 = 1;
/// ELF segment flags.
const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;

#[repr(align(4))]
struct Buf<const N: usize>(UnsafeCell<[u8; N]>);

// SAFETY: the kernel has one core. App loading runs before interrupts are
// enabled or in a syscall with supervisor interrupts disabled.
unsafe impl<const N: usize> Sync for Buf<N> {}

static LIST_BUF: Buf<{ FILE_IO_MAX }> = Buf(UnsafeCell::new([0; FILE_IO_MAX]));
static MANIFEST_BUF: Buf<MANIFEST_MAX> = Buf(UnsafeCell::new([0; MANIFEST_MAX]));
static BOOT_BUF: Buf<BOOT_MAX> = Buf(UnsafeCell::new([0; BOOT_MAX]));

#[repr(C)]
struct TableEntry {
    id_len: u32,
    name_len: u32,
    id: [u8; APP_ENTRY_ID_MAX],
    name: [u8; APP_ENTRY_NAME_MAX],
    pad: u8,
    perm: u32,
}

impl TableEntry {
    const fn empty() -> Self {
        Self {
            id_len: 0,
            name_len: 0,
            id: [0; APP_ENTRY_ID_MAX],
            name: [0; APP_ENTRY_NAME_MAX],
            pad: 0,
            perm: 0,
        }
    }
}

#[repr(C)]
struct AppTable {
    count: u32,
    entries: [TableEntry; APP_TABLE_MAX],
}

const _: () = assert!(core::mem::size_of::<TableEntry>() == APP_ENTRY_BYTES as usize);

struct AppTableCell(UnsafeCell<AppTable>);

// SAFETY: the kernel has one core. The table is built at boot before
// interrupts are enabled and then only read in trap handlers.
unsafe impl Sync for AppTableCell {}

static APP_TABLE: AppTableCell = AppTableCell(UnsafeCell::new(AppTable {
    count: 0,
    entries: [const { TableEntry::empty() }; APP_TABLE_MAX],
}));

fn list_buf() -> &'static mut [u8] {
    unsafe { core::slice::from_raw_parts_mut(LIST_BUF.0.get().cast::<u8>(), FILE_IO_MAX) }
}

fn manifest_buf() -> &'static mut [u8] {
    unsafe { core::slice::from_raw_parts_mut(MANIFEST_BUF.0.get().cast::<u8>(), MANIFEST_MAX) }
}

fn boot_buf() -> &'static mut [u8] {
    unsafe { core::slice::from_raw_parts_mut(BOOT_BUF.0.get().cast::<u8>(), BOOT_MAX) }
}

#[derive(Clone, Copy)]
enum AppError {
    NotFound,
    BadPath,
    BadCommand,
    NoSpace,
    Io,
}

impl AppError {
    fn code(self) -> u32 {
        match self {
            AppError::NotFound => ERR_NOT_FOUND,
            AppError::BadPath => ERR_BAD_PATH,
            AppError::BadCommand => ERR_BAD_COMMAND,
            AppError::NoSpace => ERR_NO_SPACE,
            AppError::Io => ERR_IO,
        }
    }

}

fn map_error(code: u32) -> AppError {
    if code == ERR_NOT_FOUND {
        AppError::NotFound
    } else if code == ERR_BAD_PATH {
        AppError::BadPath
    } else if code == ERR_NO_SPACE {
        AppError::NoSpace
    } else if code == ERR_TOO_SMALL {
        AppError::BadCommand
    } else {
        AppError::Io
    }
}

fn valid_id(id: &[u8]) -> bool {
    !id.is_empty()
        && id.len() <= APP_ID_MAX
        && id != &b"."[..]
        && id != &b".."[..]
        && !id.iter().any(|&byte| byte == b'/' || byte == 0)
}

fn valid_entry(name: &[u8]) -> bool {
    !name.is_empty()
        && name.len() <= FILE_PATH_MAX
        && name != &b"."[..]
        && name != &b".."[..]
        && !name.iter().any(|&byte| byte == b'/' || byte == 0)
        && core::str::from_utf8(name).is_ok()
}

fn valid_category(name: &[u8]) -> bool {
    !name.is_empty()
        && name.len() <= CATEGORY_MAX
        && name
            .iter()
            .all(|&byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn append_path(
    dst: &mut [u8; FILE_PATH_MAX],
    len: &mut usize,
    part: &[u8],
) -> Result<(), AppError> {
    let need = *len + if *len == 0 { 0 } else { 1 } + part.len();
    if need > FILE_PATH_MAX {
        return Err(AppError::BadPath);
    }
    if *len > 0 {
        dst[*len] = b'/';
        *len += 1;
    }
    dst[*len..*len + part.len()].copy_from_slice(part);
    *len += part.len();
    Ok(())
}

fn trim(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if first == b' ' || first == b'\t' || first == b'\r' {
            bytes = rest;
        } else {
            break;
        }
    }
    while let Some((&last, rest)) = bytes.split_last() {
        if last == b' ' || last == b'\t' || last == b'\r' {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

struct Manifest {
    name: [u8; APP_NAME_MAX],
    name_len: usize,
    entry: [u8; FILE_PATH_MAX],
    entry_len: usize,
    perm: u32,
}

fn parse_manifest(bytes: &[u8]) -> Result<Manifest, AppError> {
    let mut manifest = Manifest {
        name: [0; APP_NAME_MAX],
        name_len: 0,
        entry: [0; FILE_PATH_MAX],
        entry_len: 0,
        perm: 0,
    };
    let mut have_name = false;
    let mut have_entry = false;
    let mut have_category = false;
    let mut have_icon = false;
    let mut have_perm = false;
    for raw_line in bytes.split(|&byte| byte == b'\n') {
        let line = trim(raw_line);
        if line.is_empty() || line[0] == b'#' {
            continue;
        }
        let eq = match line.iter().position(|&byte| byte == b'=') {
            Some(index) => index,
            None => return Err(AppError::BadCommand),
        };
        let key = trim(&line[..eq]);
        let value = trim(&line[eq + 1..]);
        if key == &b"name"[..] {
            if have_name
                || value.is_empty()
                || value.len() > APP_NAME_MAX
                || core::str::from_utf8(value).is_err()
            {
                return Err(AppError::BadCommand);
            }
            have_name = true;
            manifest.name[..value.len()].copy_from_slice(value);
            manifest.name_len = value.len();
        } else if key == &b"entry"[..] {
            if have_entry || !valid_entry(value) {
                return Err(AppError::BadCommand);
            }
            manifest.entry[..value.len()].copy_from_slice(value);
            manifest.entry_len = value.len();
            have_entry = true;
        } else if key == &b"category"[..] {
            if have_category || !valid_category(value) {
                return Err(AppError::BadCommand);
            }
            have_category = true;
        } else if key == &b"icon"[..] {
            if have_icon || !valid_entry(value) {
                return Err(AppError::BadCommand);
            }
            have_icon = true;
        } else if key == &b"perm"[..] {
            if have_perm {
                return Err(AppError::BadCommand);
            }
            match sver_abi::app::perm::parse(value) {
                Some(bits) => manifest.perm = bits,
                None => return Err(AppError::BadCommand),
            }
            have_perm = true;
        } else {
            return Err(AppError::BadCommand);
        }
    }
    if !have_name || !have_entry {
        return Err(AppError::BadCommand);
    }
    Ok(manifest)
}

fn read_manifest(id: &[u8]) -> Result<Manifest, AppError> {
    let mut path = [0u8; FILE_PATH_MAX];
    let mut len = 0;
    append_path(&mut path, &mut len, APP_FOLDER)?;
    append_path(&mut path, &mut len, id)?;
    append_path(&mut path, &mut len, MANIFEST_NAME)?;
    let mut kind = 0u32;
    let mut size = 0u32;
    let result = crate::files::kernel_stat(&path[..len], &mut kind, &mut size);
    if result != 0 {
        return Err(map_error(result));
    }
    if kind != file::kind::FILE || size as usize > MANIFEST_MAX {
        return Err(AppError::BadCommand);
    }
    let handle = crate::files::kernel_open(&path[..len]);
    if is_error(handle) {
        return Err(map_error(handle));
    }
    let buf = manifest_buf();
    let mut total = 0usize;
    while total < size as usize {
        let count = crate::files::kernel_read(handle, &mut buf[total..size as usize]);
        if is_error(count) {
            let _ = crate::files::kernel_close(handle);
            return Err(map_error(count));
        }
        if count == 0 {
            let _ = crate::files::kernel_close(handle);
            return Err(AppError::BadCommand);
        }
        total += count as usize;
    }
    let _ = crate::files::kernel_close(handle);
    parse_manifest(&buf[..total])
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

#[derive(Clone, Copy)]
struct Segment {
    offset: u32,
    vaddr: u32,
    filesz: u32,
}

fn elf_flags_to_pte(flags: u32) -> Result<u8, AppError> {
    if flags & !7 != 0 || flags & PF_R == 0 || flags & PF_W != 0 && flags & PF_X != 0 {
        return Err(AppError::BadCommand);
    }
    let mut pte = PTE_R as u8;
    if flags & PF_W != 0 {
        pte |= PTE_W as u8;
    }
    if flags & PF_X != 0 {
        pte |= PTE_X as u8;
    }
    Ok(pte)
}

fn clear_slot(slot: usize) {
    let root = &ROOT_TABLES[slot];
    let l0 = &L0_TABLES[slot];
    crate::zero_words(root.0.get() as u32, 4096);
    crate::zero_words(l0.0.get() as u32, 4096);
}

fn setup_root(slot: usize) {
    let root = &ROOT_TABLES[slot];
    let l0 = &L0_TABLES[slot];
    for entry in DEVICE_ROOT_ENTRIES {
        let pa = (entry as u32) * SUPERPAGE_SIZE;
        unsafe {
            root.write(
                entry,
                crate::pte(pa, PTE_V | PTE_R | PTE_W | PTE_A | PTE_D),
            );
        }
    }
    let kernel_pages = crate::mem::ram_size().div_ceil(SUPERPAGE_SIZE as usize);
    for page in 0..kernel_pages {
        let entry = KERNEL_ROOT_ENTRIES.start + page;
        let pa = KERNEL_BASE + (page as u32) * SUPERPAGE_SIZE;
        unsafe {
            root.write(
                entry,
                crate::pte(pa, PTE_V | PTE_R | PTE_W | PTE_X | PTE_A | PTE_D),
            );
        }
    }
    unsafe {
        root.write(USER_ROOT_ENTRIES.start, crate::pte(l0.addr(), PTE_V));
    }
}

fn copy_file_chunk(
    pages: &[u32; USER_PAGES_PER_PROC],
    segments: &[Segment],
    chunk_offset: u32,
    chunk: &[u8],
) {
    let chunk_end = chunk_offset + chunk.len() as u32;
    for segment in segments {
        if segment.filesz == 0 {
            continue;
        }
        let seg_end = segment.offset + segment.filesz;
        let start = core::cmp::max(chunk_offset, segment.offset);
        let end = core::cmp::min(chunk_end, seg_end);
        if start >= end {
            continue;
        }
        let mut va = segment.vaddr + (start - segment.offset);
        let mut source = (start - chunk_offset) as usize;
        let mut left = (end - start) as usize;
        while left > 0 {
            let page = ((va - USER_SPACE_BASE) as usize) / USER_PAGE_SIZE;
            let in_page = (va & 0xfff) as usize;
            let take = core::cmp::min(left, USER_PAGE_SIZE - in_page);
            crate::copy_words(
                pages[page] + in_page as u32,
                unsafe { chunk.as_ptr().add(source) },
                take,
            );
            va += take as u32;
            source += take;
            left -= take;
        }
    }
}

fn load_elf(
    slot: usize,
    pages: &[u32; USER_PAGES_PER_PROC],
    path: &[u8],
    file_size: u32,
) -> Result<u32, AppError> {
    let handle = crate::files::kernel_open(path);
    if is_error(handle) {
        return Err(map_error(handle));
    }
    let result = load_elf_stream(slot, pages, handle, file_size);
    let _ = crate::files::kernel_close(handle);
    result
}

fn load_elf_stream(
    slot: usize,
    pages: &[u32; USER_PAGES_PER_PROC],
    handle: u32,
    file_size: u32,
) -> Result<u32, AppError> {
    if file_size < 52 || file_size as usize > MAX_ELF_FILE {
        return Err(AppError::BadCommand);
    }
    let chunk = match crate::files::kernel_read_stage(handle, file_size as usize) {
        Ok(slice) => slice,
        Err(error) => return Err(map_error(error)),
    };
    let first_len = chunk.len();
    if first_len < 52
        || &chunk[0..4] != b"\x7fELF"
        || chunk[4] != 1
        || chunk[5] != 1
        || chunk[6] != 1
        || get_u16(chunk, 16) != Some(2)
        || get_u16(chunk, 18) != Some(243)
        || get_u32(chunk, 20) != Some(1)
    {
        return Err(AppError::BadCommand);
    }
    let entry = get_u32(chunk, 24).ok_or(AppError::BadCommand)?;
    let phoff = get_u32(chunk, 28).ok_or(AppError::BadCommand)? as usize;
    let phentsize = get_u16(chunk, 42).ok_or(AppError::BadCommand)? as usize;
    let phnum = get_u16(chunk, 44).ok_or(AppError::BadCommand)? as usize;
    if phentsize != 32 || phnum == 0 || phnum > MAX_PHDRS {
        return Err(AppError::BadCommand);
    }
    let ph_end = phoff
        .checked_add(phnum * 32)
        .ok_or(AppError::BadCommand)?;
    if ph_end > first_len {
        return Err(AppError::BadCommand);
    }

    let mut segments = [Segment {
        offset: 0,
        vaddr: 0,
        filesz: 0,
    }; MAX_PHDRS];
    let mut segment_count = 0usize;
    let mut page_flags = [0u8; USER_PAGES_PER_PROC];

    for index in 0..phnum {
        let base = phoff + index * 32;
        let p_type = get_u32(chunk, base).ok_or(AppError::BadCommand)?;
        if p_type != PT_LOAD {
            continue;
        }
        let p_offset = get_u32(chunk, base + 4).ok_or(AppError::BadCommand)?;
        let p_vaddr = get_u32(chunk, base + 8).ok_or(AppError::BadCommand)?;
        let p_filesz = get_u32(chunk, base + 16).ok_or(AppError::BadCommand)?;
        let p_memsz = get_u32(chunk, base + 20).ok_or(AppError::BadCommand)?;
        let p_flags = get_u32(chunk, base + 24).ok_or(AppError::BadCommand)?;
        if p_filesz > p_memsz {
            return Err(AppError::BadCommand);
        }
        if p_offset
            .checked_add(p_filesz)
            .ok_or(AppError::BadCommand)? as usize
            > file_size as usize
        {
            return Err(AppError::BadCommand);
        }
        if p_memsz == 0 {
            continue;
        }
        if p_vaddr < USER_SPACE_BASE {
            return Err(AppError::BadCommand);
        }
        let end_va = p_vaddr
            .checked_add(p_memsz)
            .ok_or(AppError::BadCommand)?;
        let area_end = USER_SPACE_BASE as u64 + USER_AREA_SIZE as u64;
        if end_va as u64 > area_end {
            return Err(AppError::BadCommand);
        }
        let pte_flags = elf_flags_to_pte(p_flags)?;
        let start_page = ((p_vaddr - USER_SPACE_BASE) as usize) / USER_PAGE_SIZE;
        let end_page = ((end_va - 1 - USER_SPACE_BASE) as usize) / USER_PAGE_SIZE;
        if start_page >= USER_PAGES_PER_PROC || end_page >= USER_PAGES_PER_PROC {
            return Err(AppError::BadCommand);
        }
        for page in start_page..=end_page {
            page_flags[page] |= pte_flags;
        }
        segments[segment_count] = Segment {
            offset: p_offset,
            vaddr: p_vaddr,
            filesz: p_filesz,
        };
        segment_count += 1;
    }
    if segment_count == 0 {
        return Err(AppError::BadCommand);
    }
    if entry < USER_SPACE_BASE {
        return Err(AppError::BadCommand);
    }
    let entry_offset = (entry - USER_SPACE_BASE) as usize;
    if entry_offset >= USER_AREA_SIZE {
        return Err(AppError::BadCommand);
    }
    if page_flags[entry_offset / USER_PAGE_SIZE] & (PTE_X as u8) == 0 {
        return Err(AppError::BadCommand);
    }
    for page in 0..USER_PAGES_PER_PROC {
        let flags = page_flags[page];
        if flags & (PTE_W as u8) != 0 && flags & (PTE_X as u8) != 0 {
            return Err(AppError::BadCommand);
        }
        if flags != 0 {
            let pa = pages[page];
            unsafe {
                L0_TABLES[slot].write(
                    page,
                    crate::pte(pa, flags as u32 | PTE_V | PTE_U | PTE_A | PTE_D),
                );
            }
        }
    }
    crate::mem::zero_user_pages(pages, &page_flags);

    copy_file_chunk(pages, &segments[..segment_count], 0, &chunk[..first_len]);
    let mut file_pos = first_len as u32;
    while (file_pos as usize) < file_size as usize {
        let remaining = file_size as usize - file_pos as usize;
        let want = core::cmp::min(remaining, FILE_IO_MAX);
        let next = match crate::files::kernel_read_stage(handle, want) {
            Ok(slice) => slice,
            Err(error) => return Err(map_error(error)),
        };
        if next.is_empty() {
            return Err(AppError::BadCommand);
        }
        copy_file_chunk(pages, &segments[..segment_count], file_pos, next);
        file_pos += next.len() as u32;
    }
    Ok(entry)
}

fn load_app(slot: usize, id: &[u8], arg: &[u8], parent_id: u32) -> Result<(), AppError> {
    if !valid_id(id) || arg.len() > APP_ARG_MAX {
        return Err(AppError::BadPath);
    }
    let manifest = read_manifest(id)?;
    let mut path = [0u8; FILE_PATH_MAX];
    let mut len = 0;
    append_path(&mut path, &mut len, APP_FOLDER)?;
    append_path(&mut path, &mut len, id)?;
    append_path(&mut path, &mut len, &manifest.entry[..manifest.entry_len])?;
    let mut kind = 0u32;
    let mut size = 0u32;
    let result = crate::files::kernel_stat(&path[..len], &mut kind, &mut size);
    if result != 0 {
        return Err(map_error(result));
    }
    if kind != file::kind::FILE || size == 0 || size as usize > MAX_ELF_FILE {
        return Err(AppError::BadCommand);
    }

    clear_slot(slot);
    setup_root(slot);
    let mut user_pages = [0u32; USER_PAGES_PER_PROC];
    if !crate::mem::alloc_user_pages(&mut user_pages) {
        return Err(AppError::NoSpace);
    }
    let entry = match load_elf(slot, &user_pages, &path[..len], size) {
        Ok(entry) => entry,
        Err(error) => {
            crate::mem::free_user_pages(&mut user_pages);
            return Err(error);
        }
    };
    let satp = (1 << 31) | (ROOT_TABLES[slot].addr() >> 12);
    let mut frame = TrapFrame::new();
    frame.regs[2] = USER_SPACE_BASE + USER_AREA_SIZE as u32;
    frame.sepc = entry;
    let mut process = Process::new();
    process.satp = satp;
    process.frame = frame;
    process.active = true;
    process.arg[..arg.len()].copy_from_slice(arg);
    process.arg_len = arg.len() as u32;
    process.app_id[..id.len()].copy_from_slice(id);
    process.app_id_len = id.len() as u32;
    process.user_pages = user_pages;
    let state = unsafe { &mut *STATE.0.get() };
    let id = state.next_id;
    state.next_id = if state.next_id == u32::MAX {
        1
    } else {
        state.next_id + 1
    };
    process.id = id;
    process.parent_id = parent_id;
    state.processes[slot] = process;
    state.launches = state.launches.wrapping_add(1);
    if parent_id != 0 {
        for index in 0..crate::MAX_PROCS {
            let parent = &mut state.processes[index];
            if parent.active && parent.id == parent_id {
                parent.live_children += 1;
                break;
            }
        }
    }
    Ok(())
}

fn launch_app(id: &[u8], arg: &[u8], parent_id: u32) -> Result<usize, AppError> {
    if !valid_id(id) || arg.len() > APP_ARG_MAX {
        return Err(AppError::BadPath);
    }
    let slot = {
        let state = unsafe { &*STATE.0.get() };
        match state.processes.iter().position(|process| !process.active) {
            Some(slot) => slot,
            None => return Err(AppError::NoSpace),
        }
    };
    load_app(slot, id, arg, parent_id)?;
    Ok(slot)
}

/// Scan the volume `apps` folder at boot, fill the app table, and publish its
/// address to the host UI service. Bad app folders are skipped.
pub fn load_app_list() {
    let table = unsafe { &mut *APP_TABLE.0.get() };
    table.count = 0;
    if crate::files::available() {
        let buf = list_buf();
        let count = crate::files::kernel_list(APP_FOLDER, buf);
        if !is_error(count) {
            let count = count as usize;
            let mut offset = 0usize;
            while offset < count && (table.count as usize) < APP_TABLE_MAX {
                if offset + FILE_LIST_HEADER_BYTES > count {
                    break;
                }
                let name_len = match get_u32(buf, offset) {
                    Some(value) => value as usize,
                    None => break,
                };
                let kind = match get_u32(buf, offset + 4) {
                    Some(value) => value,
                    None => break,
                };
                if name_len == 0 || name_len > APP_ID_MAX {
                    break;
                }
                let record_bytes = list_entry_bytes(name_len);
                if offset + record_bytes > count {
                    break;
                }
                let name_start = offset + FILE_LIST_HEADER_BYTES;
                let mut id = [0u8; APP_ID_MAX];
                id[..name_len].copy_from_slice(&buf[name_start..name_start + name_len]);
                offset += record_bytes;
                if kind != file::kind::DIR {
                    continue;
                }
                let manifest = match read_manifest(&id[..name_len]) {
                    Ok(manifest) => manifest,
                    Err(_) => continue,
                };
                let entry = &mut table.entries[table.count as usize];
                entry.id_len = name_len as u32;
                entry.name_len = manifest.name_len as u32;
                entry.id[..name_len].copy_from_slice(&id[..name_len]);
                entry.name[..manifest.name_len]
                    .copy_from_slice(&manifest.name[..manifest.name_len]);
                entry.perm = manifest.perm;
                table.count += 1;
            }
        }
    }
    crate::write32(UI_APP_TABLE, APP_TABLE.0.get() as u32);
}

fn write_boot_error(prefix: &str, id: &[u8]) {
    crate::console::write_str(prefix);
    for &byte in id {
        crate::console::put_byte(byte);
    }
    crate::console::put_byte(b'\n');
}

/// Read the volume file `boot` and queue the listed app ids for launch on the
/// first timer tick. Lines hold app ids (folder names under `apps/`); blank
/// lines and `#` comment lines are ignored. Unknown ids print a message and
/// are skipped. Returns the number of queued apps.
pub fn queue_boot_apps() -> usize {
    if !crate::files::available() {
        return 0;
    }
    let mut kind = 0u32;
    let mut size = 0u32;
    if crate::files::kernel_stat(BOOT_FILE, &mut kind, &mut size) != 0 {
        return 0;
    }
    if kind != file::kind::FILE || size as usize > BOOT_MAX {
        crate::console::write_str("kernel: bad boot file\n");
        return 0;
    }
    if size == 0 {
        return 0;
    }
    let handle = crate::files::kernel_open(BOOT_FILE);
    if is_error(handle) {
        crate::console::write_str("kernel: bad boot file\n");
        return 0;
    }
    let buf = boot_buf();
    let mut total = 0usize;
    while total < size as usize {
        let count = crate::files::kernel_read(handle, &mut buf[total..size as usize]);
        if is_error(count) || count == 0 {
            let _ = crate::files::kernel_close(handle);
            crate::console::write_str("kernel: bad boot file\n");
            return 0;
        }
        total += count as usize;
    }
    let _ = crate::files::kernel_close(handle);
    let mut queued = 0usize;
    for raw_line in buf[..total].split(|&byte| byte == b'\n') {
        let id = trim(raw_line);
        if id.is_empty() || id[0] == b'#' {
            continue;
        }
        let table = unsafe { &*APP_TABLE.0.get() };
        let index = (0..table.count as usize).find(|&i| {
            let entry = &table.entries[i];
            entry.id_len as usize == id.len() && &entry.id[..id.len()] == id
        });
        match index {
            Some(index) if valid_id(id) => {
                crate::window::queue_launch(index as u32);
                queued += 1;
            }
            _ => write_boot_error("kernel: boot app not found: ", id),
        }
    }
    queued
}

/// App table index of the app that process `owner` runs, or `u32::MAX` when
/// the process is not running an app from the table.
pub fn app_index_for_process(owner: usize) -> u32 {
    let state = unsafe { &*STATE.0.get() };
    let process = &state.processes[owner];
    let id = &process.app_id[..process.app_id_len as usize];
    let table = unsafe { &*APP_TABLE.0.get() };
    for index in 0..table.count as usize {
        let entry = &table.entries[index];
        if entry.id_len as usize == id.len() && &entry.id[..id.len()] == id {
            return index as u32;
        }
    }
    u32::MAX
}

/// Start app `index` from the app table with an empty argument.
pub fn launch_index(index: u32) {
    let table = unsafe { &*APP_TABLE.0.get() };
    if index >= table.count || index as usize >= APP_TABLE_MAX {
        return;
    }
    let entry = &table.entries[index as usize];
    let id_len = entry.id_len as usize;
    if id_len == 0 || id_len > APP_ID_MAX {
        return;
    }
    let mut id = [0u8; APP_ID_MAX];
    id[..id_len].copy_from_slice(&entry.id[..id_len]);
    if launch_app(&id[..id_len], b"", 0).is_err() {
        crate::console::write_str("kernel: app launch failed\n");
    }
}

/// `app_launch` syscall: start an app with id bytes and an argument path.
pub fn launch_user(
    _owner: usize,
    root_pa: u32,
    id_ptr: u32,
    id_len: u32,
    arg_ptr: u32,
    arg_len: u32,
) -> u32 {
    if id_len == 0 || id_len as usize > APP_ID_MAX || arg_len as usize > APP_ARG_MAX {
        return ERR_BAD_PATH;
    }
    let mut id = [0u8; APP_ID_MAX];
    if !crate::copy_user_bytes(root_pa, id_ptr, id_len, id.as_mut_ptr()) {
        return ERR_BAD_BUFFER;
    }
    let mut arg = [0u8; APP_ARG_MAX];
    if arg_len > 0 && !crate::copy_user_bytes(root_pa, arg_ptr, arg_len, arg.as_mut_ptr()) {
        return ERR_BAD_BUFFER;
    }
    let parent_id = {
        let state = unsafe { &*STATE.0.get() };
        state.processes[_owner].id
    };
    match launch_app(&id[..id_len as usize], &arg[..arg_len as usize], parent_id) {
        Ok(_) => 0,
        Err(error) => error.code(),
    }
}

/// Result of `app_wait`: a value to return now, or the caller must block.
pub enum WaitResult {
    Ready(u32),
    Blocked,
}

fn pop_exit(process: &mut Process) -> (u32, u32) {
    let pid = process.exit_pids[process.exit_head as usize];
    let code = process.exit_codes[process.exit_head as usize];
    process.exit_head = (process.exit_head + 1) % crate::MAX_PROCS as u32;
    process.exit_count -= 1;
    (pid, code)
}

fn write_pid(root_pa: u32, ptr: u32, pid: u32) -> bool {
    let bytes = pid.to_le_bytes();
    crate::copy_bytes_to_user(root_pa, bytes.as_ptr(), ptr, 4)
}

/// `app_wait` syscall: collect a child exit code and id, report an error when
/// the caller has no child or lost an exit record, or report that the caller
/// must sleep.
pub fn wait_user(owner: usize, root_pa: u32, pid_ptr: u32, pid_len: u32) -> WaitResult {
    if pid_len < 4 || !crate::user_range_writable(root_pa, pid_ptr, 4) {
        return WaitResult::Ready(ERR_BAD_BUFFER);
    }
    let state = unsafe { &mut *STATE.0.get() };
    let process = &mut state.processes[owner];
    if process.exit_count > 0 {
        let (pid, code) = pop_exit(process);
        if !write_pid(root_pa, pid_ptr, pid) {
            return WaitResult::Ready(ERR_BAD_BUFFER);
        }
        return WaitResult::Ready(code);
    }
    if process.exit_overflow > 0 {
        process.exit_overflow -= 1;
        return WaitResult::Ready(ERR_NO_SPACE);
    }
    if process.live_children == 0 {
        return WaitResult::Ready(ERR_NOT_FOUND);
    }
    process.wait_pid_ptr = pid_ptr;
    WaitResult::Blocked
}

/// Record that child `pid` of process `parent_id` exited with `code`. A parent
/// that sleeps in `app_wait` gets the id in its user buffer and the code as
/// the syscall return value. An exit that does not fit the parent's queue is
/// dropped and counted, so a later `app_wait` returns `ERR_NO_SPACE`.
pub fn child_exited(parent_id: u32, pid: u32, code: u32) {
    if parent_id == 0 {
        return;
    }
    let state = unsafe { &mut *STATE.0.get() };
    for index in 0..crate::MAX_PROCS {
        let parent = &mut state.processes[index];
        if !parent.active || parent.id != parent_id {
            continue;
        }
        if parent.live_children > 0 {
            parent.live_children -= 1;
        }
        if (parent.exit_count as usize) < crate::MAX_PROCS {
            let slot = (parent.exit_head as usize + parent.exit_count as usize) % crate::MAX_PROCS;
            parent.exit_codes[slot] = code;
            parent.exit_pids[slot] = pid;
            parent.exit_count += 1;
            if parent.waiting && parent.wait_child {
                let (child_pid, value) = pop_exit(parent);
                parent.waiting = false;
                parent.wait_child = false;
                let root_pa = (parent.satp & 0x3f_ffff) << 12;
                let _ = write_pid(root_pa, parent.wait_pid_ptr, child_pid);
                parent.frame.regs[10] = value;
            }
        } else {
            parent.exit_overflow = parent.exit_overflow.saturating_add(1);
        }
        break;
    }
}

/// `app_arg` syscall: copy the launch argument of process `owner`.
pub fn arg_user(owner: usize, root_pa: u32, ptr: u32, len: u32) -> u32 {
    let state = unsafe { &*STATE.0.get() };
    let process = &state.processes[owner];
    let arg_len = process.arg_len as usize;
    let count = core::cmp::min(len as usize, arg_len);
    if count > 0 {
        if !crate::user_range_writable(root_pa, ptr, count as u32) {
            return ERR_BAD_BUFFER;
        }
        if !crate::copy_bytes_to_user(root_pa, process.arg.as_ptr(), ptr, count as u32) {
            return ERR_BAD_BUFFER;
        }
    }
    count as u32
}


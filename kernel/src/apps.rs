//! App manifest parser, ELF loader and process launcher.
//!
//! Apps live in the volume folder `apps/<id>/`. Each app folder has a
//! `manifest` file with `name=...` and `entry=...` lines, plus the ELF32
//! RISC-V file named by `entry`. The kernel loads a flat user image into a
//! process image area of 16 MiB, with read/execute text pages and read/write
//! data pages, and manages a growable heap above it.
//!
//! Read-only image pages come from a shared image cache keyed by the app
//! table entry, so copies of one app share the same physical text pages.
//! Writable image pages with file bytes are private and filled at load.
//! Writable pages with no file bytes (BSS and stack) stay unmapped until the
//! first user or kernel touch allocates and clears a page. Heap pages are
//! allocated, zeroed and mapped by `mem_set_size`.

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
    DEVICE_ROOT_ENTRIES, KERNEL_BASE, KERNEL_ROOT_ENTRIES, SUPERPAGE_SIZE, USER_HEAP_BASE,
    USER_HEAP_MAX_SIZE, USER_IMAGE_SIZE, USER_ROOT_ENTRIES, USER_SPACE_BASE,
};

use crate::{
    MAX_PROCS, NO_IMAGE_CACHE, PTE_A, PTE_D, PTE_R, PTE_SHARED, PTE_U, PTE_V, PTE_W, PTE_X,
    Process, ROOT_TABLES, STATE, TrapFrame, USER_PAGE_SIZE,
};

/// User image area in 4 KiB pages: 16 MiB is 4096 pages.
const USER_IMAGE_PAGES: usize = (USER_IMAGE_SIZE / USER_PAGE_SIZE as u32) as usize;
/// Largest ELF file accepted for an app.
const MAX_ELF_FILE: usize = USER_IMAGE_SIZE as usize;
/// Largest number of ELF program headers.
const MAX_PHDRS: usize = 8;
/// ELF program header type: loadable segment.
const PT_LOAD: u32 = 1;
/// ELF segment flags.
const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;

/// Load-time page marks, one bit per image page.
struct PageBits([u32; USER_IMAGE_PAGES / 32]);

impl PageBits {
    const fn new() -> Self {
        Self([0; USER_IMAGE_PAGES / 32])
    }

    fn set(&mut self, page: usize) {
        self.0[page / 32] |= 1 << (page % 32);
    }

    fn get(&self, page: usize) -> bool {
        self.0[page / 32] & (1 << (page % 32)) != 0
    }
}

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

/// Shared read-only image pages for one app table entry.
#[derive(Clone, Copy)]
struct ImageCache {
    /// App table index, or `NO_TABLE_ENTRY` when the slot is free.
    table_index: u32,
    /// True when all read-only pages hold complete file content.
    ready: bool,
    /// Physical page for each read-only image page, or 0 when not allocated.
    pages: [u32; USER_IMAGE_PAGES],
    /// Live process references for each shared page.
    refs: [u8; USER_IMAGE_PAGES],
}

const NO_TABLE_ENTRY: u32 = u32::MAX;
/// One shared image cache per process slot: at most `MAX_PROCS` apps run at
/// once, and a cache slot returns to the free list when its last process
/// exits.
const IMAGE_CACHE_SLOTS: usize = MAX_PROCS;

impl ImageCache {
    const fn empty() -> Self {
        Self {
            table_index: NO_TABLE_ENTRY,
            ready: false,
            pages: [0; USER_IMAGE_PAGES],
            refs: [0; USER_IMAGE_PAGES],
        }
    }
}

struct ImageCacheCell(UnsafeCell<[ImageCache; IMAGE_CACHE_SLOTS]>);

// SAFETY: the kernel has one core. App loading, user faults and process
// exits run with supervisor interrupts disabled.
unsafe impl Sync for ImageCacheCell {}

static IMAGE_CACHES: ImageCacheCell =
    ImageCacheCell(UnsafeCell::new([ImageCache::empty(); IMAGE_CACHE_SLOTS]));

fn image_caches() -> &'static mut [ImageCache; IMAGE_CACHE_SLOTS] {
    unsafe { &mut *IMAGE_CACHES.0.get() }
}

/// Result of a user-mode page fault or a kernel user-memory touch.
pub(crate) enum PageFaultAction {
    /// The page is mapped now; run the faulting instruction again.
    Retry,
    /// The access is not allowed or the page is outside the image.
    Kill,
    /// The page is part of the image, but no physical page is free.
    OutOfMemory,
}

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
    crate::zero_words(root.0.get() as u32, 4096);
}

fn app_table_index(id: &[u8]) -> Option<usize> {
    let table = unsafe { &*APP_TABLE.0.get() };
    (0..table.count as usize).find(|&index| {
        let entry = &table.entries[index];
        entry.id_len as usize == id.len() && &entry.id[..id.len()] == id
    })
}

/// Find or reserve the shared image cache for app table entry `table_index`.
/// Returns `None` when all cache slots are busy.
fn image_cache_for(table_index: usize) -> Option<usize> {
    let caches = image_caches();
    if let Some(slot) = (0..IMAGE_CACHE_SLOTS)
        .find(|&slot| caches[slot].table_index == table_index as u32)
    {
        return Some(slot);
    }
    let slot = (0..IMAGE_CACHE_SLOTS).find(|&slot| caches[slot].table_index == NO_TABLE_ENTRY)?;
    caches[slot] = ImageCache::empty();
    caches[slot].table_index = table_index as u32;
    Some(slot)
}

/// Add a reference to read-only `page` of shared cache `slot`. Returns the
/// physical page and whether this load created it (and so must fill it).
fn cache_page(slot: usize, page: usize) -> Result<(u32, bool), AppError> {
    let cache = &mut image_caches()[slot];
    if cache.pages[page] != 0 {
        cache.refs[page] = cache.refs[page].saturating_add(1);
        return Ok((cache.pages[page], false));
    }
    if cache.ready {
        return Err(AppError::NoSpace);
    }
    let pa = crate::mem::alloc_zeroed_page().ok_or(AppError::NoSpace)?;
    cache.pages[page] = pa;
    cache.refs[page] = 1;
    Ok((pa, true))
}

/// Free every mapped user page and leaf table in the user address space at
/// `root_pa`. Shared read-only pages drop their cache reference; when the
/// cache has no more references, free its pages and reset the slot so a later
/// launch reloads the app file.
fn free_user_memory(root_pa: u32, cache_slot: Option<usize>) {
    for l1_index in USER_ROOT_ENTRIES {
        let entry = crate::read32(root_pa + l1_index as u32 * 4);
        if entry & PTE_V == 0 || entry & (PTE_R | PTE_W | PTE_X) != 0 {
            continue;
        }
        let ppn = entry >> 10;
        if ppn >= 0x10_0000 {
            continue;
        }
        let table = ppn << 12;
        for l0_index in 0..1024usize {
            let leaf = crate::read32(table + l0_index as u32 * 4);
            if leaf & PTE_V == 0 {
                continue;
            }
            let pa = (leaf >> 10) << 12;
            if leaf & PTE_SHARED != 0 {
                if let Some(cache_slot) = cache_slot {
                    let page = (l1_index - USER_ROOT_ENTRIES.start) * 1024 + l0_index;
                    if page < USER_IMAGE_PAGES {
                        let cache = &mut image_caches()[cache_slot];
                        if cache.pages[page] == pa {
                            if cache.refs[page] > 0 {
                                cache.refs[page] -= 1;
                                if cache.refs[page] == 0 {
                                    crate::mem::free_page(pa);
                                    cache.pages[page] = 0;
                                }
                            }
                        }
                    }
                }
            } else {
                crate::mem::free_page(pa);
            }
        }
        crate::mem::free_page(table);
        crate::write32(root_pa + l1_index as u32 * 4, 0);
    }
    if let Some(cache_slot) = cache_slot {
        let cache = &mut image_caches()[cache_slot];
        if cache.refs.iter().all(|&count| count == 0) {
            *cache = ImageCache::empty();
        }
    }
    crate::flush_tlb();
}

/// Release the user pages and leaf tables of an exiting process.
pub(crate) fn free_process_pages(process: &mut Process) {
    let cache_slot = if process.image_cache == NO_IMAGE_CACHE {
        None
    } else {
        Some(process.image_cache as usize)
    };
    let root_pa = (process.satp & 0x3f_ffff) << 12;
    free_user_memory(root_pa, cache_slot);
    process.image_cache = NO_IMAGE_CACHE;
    process.heap_size = 0;
}

/// Current heap size of process `owner` in bytes.
pub(crate) fn mem_get_size(owner: usize) -> u32 {
    let state = unsafe { &*STATE.0.get() };
    state.processes[owner].heap_size
}

/// Free the heap pages in `[start_offset, end_offset)` and clear their PTEs.
fn free_heap_range(root_pa: u32, start_offset: u32, end_offset: u32) {
    let mut offset = start_offset;
    while offset < end_offset {
        let va = USER_HEAP_BASE + offset;
        if let Some(pte_addr) = crate::user_pte_addr(root_pa, va) {
            let leaf = crate::read32(pte_addr);
            if leaf & PTE_V != 0 {
                crate::mem::free_page((leaf >> 10) << 12);
            }
            crate::write32(pte_addr, 0);
        }
        offset += USER_PAGE_SIZE as u32;
    }
}

/// Free every heap leaf table in `[start_offset, end_offset)` that has no
/// entries left, and clear its root entry.
fn free_empty_heap_tables(root_pa: u32, start_offset: u32, end_offset: u32) {
    if end_offset <= start_offset {
        return;
    }
    let first = ((USER_HEAP_BASE + start_offset) >> 22) & 0x3ff;
    let last = ((USER_HEAP_BASE + end_offset - 1) >> 22) & 0x3ff;
    for l1_index in first..=last {
        let entry = crate::read32(root_pa + l1_index * 4);
        if entry & PTE_V == 0 || entry & (PTE_R | PTE_W | PTE_X) != 0 {
            continue;
        }
        let ppn = entry >> 10;
        if ppn >= 0x10_0000 {
            continue;
        }
        let table = ppn << 12;
        let mut empty = true;
        for index in 0..1024u32 {
            if crate::read32(table + index * 4) != 0 {
                empty = false;
                break;
            }
        }
        if empty {
            crate::mem::free_page(table);
            crate::write32(root_pa + l1_index * 4, 0);
        }
    }
}

/// `mem_set_size` syscall: set the total heap size of process `owner`.
pub(crate) fn mem_set_size(owner: usize, bytes: u32) -> u32 {
    if bytes > USER_HEAP_MAX_SIZE {
        return ERR_BAD_COMMAND;
    }
    let new_size = bytes.div_ceil(USER_PAGE_SIZE as u32) * USER_PAGE_SIZE as u32;
    let state = unsafe { &mut *STATE.0.get() };
    let process = &mut state.processes[owner];
    let old_size = process.heap_size;
    if new_size == old_size {
        return new_size;
    }
    let root_pa = (process.satp & 0x3f_ffff) << 12;
    if new_size > old_size {
        let mut offset = old_size;
        let mut touched_end = old_size;
        let mut failed = false;
        while offset < new_size {
            let va = USER_HEAP_BASE + offset;
            let pte_addr = match crate::ensure_user_pte_addr(root_pa, va) {
                Some(addr) => addr,
                None => {
                    failed = true;
                    break;
                }
            };
            touched_end = offset + USER_PAGE_SIZE as u32;
            let pa = match crate::mem::alloc_zeroed_page() {
                Some(pa) => pa,
                None => {
                    failed = true;
                    break;
                }
            };
            crate::write32(
                pte_addr,
                crate::pte(pa, PTE_R | PTE_W | PTE_U | PTE_V | PTE_A | PTE_D),
            );
            offset += USER_PAGE_SIZE as u32;
        }
        if failed {
            free_heap_range(root_pa, old_size, offset);
            free_empty_heap_tables(root_pa, old_size, touched_end);
            crate::flush_tlb();
            return ERR_NO_SPACE;
        }
    } else {
        free_heap_range(root_pa, new_size, old_size);
        free_empty_heap_tables(root_pa, new_size, old_size);
    }
    crate::flush_tlb();
    process.heap_size = new_size;
    new_size
}

/// Give a lazy user page its zeroed physical page and map it present.
fn map_lazy_page(pte_addr: u32, planned: u32) -> Option<u32> {
    let flags = planned & 0xff;
    let pa = crate::mem::alloc_zeroed_page()?;
    crate::write32(pte_addr, crate::pte(pa, flags | PTE_V | PTE_A | PTE_D));
    crate::flush_tlb();
    Some(pa)
}

/// Map the lazy zero page for user page `page_va` when a kernel user-memory
/// access touches it. `root_pa` is the root page-table address of the
/// process. Returns the physical page when it is mapped with the needed
/// permission.
pub(crate) fn ensure_user_page(root_pa: u32, page_va: u32, write: bool) -> Option<u32> {
    let slot = (0..MAX_PROCS).find(|&index| ROOT_TABLES[index].addr() == root_pa)?;
    let page_va = page_va & !0xfff;
    if page_va < USER_SPACE_BASE {
        return None;
    }
    let offset = (page_va - USER_SPACE_BASE) as usize;
    if offset >= USER_IMAGE_SIZE as usize {
        return None;
    }
    let pte_addr = crate::user_pte_addr(root_pa, page_va)?;
    let leaf = crate::read32(pte_addr);
    let flags = leaf & 0xff;
    let need = if write {
        (PTE_R | PTE_W) as u32
    } else {
        PTE_R as u32
    };
    let active = unsafe { (*STATE.0.get()).processes[slot].active };
    if !active || flags & need != need || flags & PTE_U as u32 == 0 {
        return None;
    }
    if leaf & PTE_V != 0 {
        let ppn = leaf >> 10;
        if ppn >= 0x10_0000 {
            return None;
        }
        return Some(ppn << 12);
    }
    map_lazy_page(pte_addr, leaf)
}

/// Handle a page fault from user mode on `fault_addr` for `access` (PTE_R,
/// PTE_X or PTE_R | PTE_W). Map a zero page when the page is part of the app
/// image, has the needed permission and is not mapped yet, so the instruction
/// can run again.
pub(crate) fn handle_user_page_fault(slot: usize, fault_addr: u32, access: u8) -> PageFaultAction {
    if fault_addr < USER_SPACE_BASE {
        return PageFaultAction::Kill;
    }
    let offset = (fault_addr - USER_SPACE_BASE) as usize;
    if offset >= USER_IMAGE_SIZE as usize {
        return PageFaultAction::Kill;
    }
    let state = unsafe { &mut *STATE.0.get() };
    let process = &mut state.processes[slot];
    if !process.active {
        return PageFaultAction::Kill;
    }
    let root_pa = (process.satp & 0x3f_ffff) << 12;
    let page_va = fault_addr & !0xfff;
    let pte_addr = match crate::user_pte_addr(root_pa, page_va) {
        Some(addr) => addr,
        None => return PageFaultAction::Kill,
    };
    let leaf = crate::read32(pte_addr);
    if leaf & PTE_V != 0 {
        return PageFaultAction::Kill;
    }
    let flags = leaf & 0xff;
    if flags & PTE_U as u32 == 0 || flags & access as u32 != access as u32 {
        return PageFaultAction::Kill;
    }
    match map_lazy_page(pte_addr, leaf) {
        Some(_) => PageFaultAction::Retry,
        None => PageFaultAction::OutOfMemory,
    }
}

fn setup_root(slot: usize) {
    let root = &ROOT_TABLES[slot];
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
}

fn copy_file_chunk(
    root_pa: u32,
    segments: &[Segment],
    chunk_offset: u32,
    chunk: &[u8],
    skip: &PageBits,
) -> Result<(), AppError> {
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
            if !skip.get(page) {
                let page_va = va & !0xfff;
                let pte_addr = crate::user_pte_addr(root_pa, page_va)
                    .ok_or(AppError::BadCommand)?;
                let mut leaf = crate::read32(pte_addr);
                if leaf & PTE_V == 0 {
                    let flags = leaf & 0xff;
                    if flags & PTE_R == 0 {
                        return Err(AppError::BadCommand);
                    }
                    let pa = crate::mem::alloc_zeroed_page().ok_or(AppError::NoSpace)?;
                    leaf = crate::pte(pa, flags | PTE_V | PTE_A | PTE_D);
                    crate::write32(pte_addr, leaf);
                }
                let pa = (leaf >> 10) << 12;
                crate::copy_words(
                    pa + in_page as u32,
                    unsafe { chunk.as_ptr().add(source) },
                    take,
                );
            }
            va += take as u32;
            source += take;
            left -= take;
        }
    }
    Ok(())
}

fn load_elf(
    slot: usize,
    cache_slot: Option<usize>,
    path: &[u8],
    file_size: u32,
) -> Result<u32, AppError> {
    let handle = crate::files::kernel_open(path);
    if is_error(handle) {
        return Err(map_error(handle));
    }
    let result = load_elf_stream(slot, cache_slot, handle, file_size);
    let _ = crate::files::kernel_close(handle);
    result
}

fn load_elf_stream(
    slot: usize,
    cache_slot: Option<usize>,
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
        let area_end = USER_SPACE_BASE as u64 + USER_IMAGE_SIZE as u64;
        if end_va as u64 > area_end {
            return Err(AppError::BadCommand);
        }
        let pte_flags = elf_flags_to_pte(p_flags)? as u32;
        let start_page = ((p_vaddr - USER_SPACE_BASE) as usize) / USER_PAGE_SIZE;
        let end_page = ((end_va - 1 - USER_SPACE_BASE) as usize) / USER_PAGE_SIZE;
        if start_page >= USER_IMAGE_PAGES || end_page >= USER_IMAGE_PAGES {
            return Err(AppError::BadCommand);
        }
        let root_pa = ROOT_TABLES[slot].addr();
        for page in start_page..=end_page {
            let page_va = USER_SPACE_BASE + (page * USER_PAGE_SIZE) as u32;
            let pte_addr =
                crate::ensure_user_pte_addr(root_pa, page_va).ok_or(AppError::NoSpace)?;
            let old = crate::read32(pte_addr) & 0xff;
            let new_flags = old | pte_flags | PTE_U;
            if new_flags & PTE_W != 0 && new_flags & PTE_X != 0 {
                return Err(AppError::BadCommand);
            }
            crate::write32(pte_addr, new_flags);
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
    if entry_offset >= USER_IMAGE_SIZE as usize {
        return Err(AppError::BadCommand);
    }
    let root_pa = ROOT_TABLES[slot].addr();
    let entry_pte = crate::user_pte_addr(root_pa, entry & !0xfff)
        .map(|addr| crate::read32(addr))
        .unwrap_or(0);
    if entry_pte & PTE_X == 0 {
        return Err(AppError::BadCommand);
    }

    // Give every read-only page its shared image cache page. Other pages with
    // file bytes get a private page when the file chunks arrive; pages with no
    // file bytes stay non-present with planned permissions until first use.
    let mut skip_copy = PageBits::new();
    if let Some(cache) = cache_slot {
        for page in 0..USER_IMAGE_PAGES {
            let page_va = USER_SPACE_BASE + (page * USER_PAGE_SIZE) as u32;
            let pte_addr = match crate::user_pte_addr(root_pa, page_va) {
                Some(addr) => addr,
                None => continue,
            };
            let planned = crate::read32(pte_addr);
            let flags = planned & 0xff;
            if planned & PTE_V != 0 || flags & PTE_R == 0 || flags & PTE_W != 0 {
                continue;
            }
            let (pa, fresh) = cache_page(cache, page)?;
            if !fresh {
                skip_copy.set(page);
            }
            crate::write32(
                pte_addr,
                crate::pte(pa, flags | PTE_V | PTE_A | PTE_D | PTE_SHARED),
            );
        }
    }

    copy_file_chunk(
        root_pa,
        &segments[..segment_count],
        0,
        &chunk[..first_len],
        &skip_copy,
    )?;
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
        copy_file_chunk(
            root_pa,
            &segments[..segment_count],
            file_pos,
            next,
            &skip_copy,
        )?;
        file_pos += next.len() as u32;
    }
    if let Some(cache) = cache_slot {
        image_caches()[cache].ready = true;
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
    let cache_slot = app_table_index(id).and_then(image_cache_for);
    let root_pa = ROOT_TABLES[slot].addr();
    let entry = match load_elf(slot, cache_slot, &path[..len], size) {
        Ok(entry) => entry,
        Err(error) => {
            free_user_memory(root_pa, cache_slot);
            clear_slot(slot);
            return Err(error);
        }
    };
    let satp = (1 << 31) | (ROOT_TABLES[slot].addr() >> 12);
    let mut frame = TrapFrame::new();
    frame.regs[2] = USER_SPACE_BASE + USER_IMAGE_SIZE;
    frame.sepc = entry;
    let mut process = Process::new();
    process.satp = satp;
    process.frame = frame;
    process.active = true;
    process.arg[..arg.len()].copy_from_slice(arg);
    process.arg_len = arg.len() as u32;
    process.app_id[..id.len()].copy_from_slice(id);
    process.app_id_len = id.len() as u32;
    process.image_cache = match cache_slot {
        Some(slot) => slot as u8,
        None => NO_IMAGE_CACHE,
    };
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


//! Physical page allocator for user pages.
//!
//! The kernel maps all configured RAM in its kernel area. User pages come from
//! 4 KiB pages after the kernel image and static data, tracked by one bitmap.
//! Pages are allocated when an app loads and returned when the app exits.

use core::cell::UnsafeCell;

use sver_abi::{MAX_RAM_SIZE, RAM_BASE, RAM_SIZE_ADDR};

use crate::{USER_PAGES_PER_PROC, USER_PAGE_SIZE, read32};

/// Pages in the largest RAM size.
const MAX_PAGES: usize = MAX_RAM_SIZE / USER_PAGE_SIZE;
/// Words in the page bitmap.
const BITMAP_WORDS: usize = MAX_PAGES / 32;

unsafe extern "C" {
    static __bss_end: u8;
}

struct Allocator {
    used: [u32; BITMAP_WORDS],
    ram_pages: usize,
    first_page: usize,
    next: usize,
    ready: bool,
}

struct AllocatorCell(UnsafeCell<Allocator>);

// SAFETY: the kernel has one core. The allocator is set up at boot before
// interrupts are enabled and used in syscalls with supervisor interrupts
// disabled.
unsafe impl Sync for AllocatorCell {}

static ALLOCATOR: AllocatorCell = AllocatorCell(UnsafeCell::new(Allocator {
    used: [0; BITMAP_WORDS],
    ram_pages: 0,
    first_page: 0,
    next: 0,
    ready: false,
}));

fn allocator() -> &'static mut Allocator {
    unsafe { &mut *ALLOCATOR.0.get() }
}

fn set_used(allocator: &mut Allocator, page: usize) {
    allocator.used[page / 32] |= 1 << (page % 32);
}

fn clear_used(allocator: &mut Allocator, page: usize) {
    allocator.used[page / 32] &= !(1 << (page % 32));
}

fn is_used(allocator: &Allocator, page: usize) -> bool {
    allocator.used[page / 32] & (1 << (page % 32)) != 0
}

/// Read the configured RAM size from the machine and set up the allocator.
/// Pages that hold the kernel image and its static data are marked used.
pub(crate) fn init() {
    let ram_size = (read32(RAM_SIZE_ADDR) as usize).min(MAX_RAM_SIZE);
    let kernel_end = core::ptr::addr_of!(__bss_end) as u32;
    let first_page = if kernel_end <= RAM_BASE {
        0
    } else {
        ((kernel_end - RAM_BASE) as usize).div_ceil(USER_PAGE_SIZE)
    };
    let allocator = allocator();
    allocator.used = [0; BITMAP_WORDS];
    allocator.ram_pages = ram_size / USER_PAGE_SIZE;
    allocator.first_page = first_page.min(allocator.ram_pages);
    allocator.next = allocator.first_page;
    for page in 0..allocator.first_page {
        set_used(allocator, page);
    }
    allocator.ready = true;
}

/// Configured RAM size in bytes.
pub(crate) fn ram_size() -> usize {
    allocator().ram_pages * USER_PAGE_SIZE
}

fn alloc_page() -> Option<u32> {
    let allocator = allocator();
    if !allocator.ready || allocator.ram_pages <= allocator.first_page {
        return None;
    }
    let count = allocator.ram_pages - allocator.first_page;
    let start = allocator.next.max(allocator.first_page);
    for offset in 0..count {
        let page = allocator.first_page + (start - allocator.first_page + offset) % count;
        if !is_used(allocator, page) {
            set_used(allocator, page);
            allocator.next = allocator.first_page + (page - allocator.first_page + 1) % count;
            return Some(RAM_BASE + (page as u32) * USER_PAGE_SIZE as u32);
        }
    }
    None
}

fn free_page(pa: u32) {
    let allocator = allocator();
    if !allocator.ready || pa < RAM_BASE {
        return;
    }
    let page = ((pa - RAM_BASE) as usize) / USER_PAGE_SIZE;
    if page < allocator.first_page || page >= allocator.ram_pages {
        return;
    }
    clear_used(allocator, page);
    if page < allocator.next {
        allocator.next = page;
    }
}

/// Free user-page bytes in the allocator.
pub(crate) fn free_bytes() -> usize {
    let allocator = allocator();
    if !allocator.ready || allocator.ram_pages <= allocator.first_page {
        return 0;
    }
    let mut free = 0usize;
    for page in allocator.first_page..allocator.ram_pages {
        if !is_used(allocator, page) {
            free += 1;
        }
    }
    free * USER_PAGE_SIZE
}

/// Allocate a fresh set of user pages for one process.
pub(crate) fn alloc_user_pages(pages: &mut [u32; USER_PAGES_PER_PROC]) -> bool {
    let mut count = 0usize;
    while count < USER_PAGES_PER_PROC {
        match alloc_page() {
            Some(pa) => {
                pages[count] = pa;
                count += 1;
            }
            None => {
                free_user_pages(pages);
                return false;
            }
        }
    }
    true
}

/// Zero the user pages that an app maps. Pages outside the app image are not
/// mapped, so they cannot be reached and need no clear.
pub(crate) fn zero_user_pages(
    pages: &[u32; USER_PAGES_PER_PROC],
    flags: &[u8; USER_PAGES_PER_PROC],
) {
    for (page, &pa) in pages.iter().enumerate() {
        if flags[page] != 0 {
            crate::zero_words(pa, USER_PAGE_SIZE);
        }
    }
}

/// Return the user pages of a process to the allocator.
pub(crate) fn free_user_pages(pages: &mut [u32; USER_PAGES_PER_PROC]) {
    for pa in pages.iter_mut() {
        if *pa != 0 {
            free_page(*pa);
            *pa = 0;
        }
    }
}

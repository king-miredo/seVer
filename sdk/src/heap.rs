//! Global heap allocator for Rust apps.
//!
//! The allocator uses the process heap at `USER_HEAP_BASE` through the memory
//! syscalls `mem_get_size` (61) and `mem_set_size` (62). Blocks stay in address
//! order in one list, split on allocation and merge with free neighbours on
//! free. The heap grows in pages as needed. A failed growth returns null, so
//! `try_reserve` reports an error; normal `Vec` or `String` growth panics with
//! an out-of-memory message and exits 1.
//!
//! Apps have one thread, so the allocator needs no lock. An app uses it with
//! `extern crate alloc;` and the usual `Box`, `Vec`, `String` and `Rc` types.

use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::ptr;

use sver_abi::syscall::{is_error, mem_get_size, mem_set_size};
use sver_abi::{USER_HEAP_BASE, USER_HEAP_MAX_SIZE};

/// Payload alignment for small requests and the gap between blocks.
const ALIGN: usize = 16;
/// Block header size in bytes.
const HEADER: usize = 16;
/// Smallest piece that can become its own block.
const MIN_BLOCK: usize = HEADER + ALIGN;

#[repr(C)]
struct Block {
    /// Payload bytes after the header.
    size: usize,
    /// 1 when the block is allocated, 0 when free.
    used: usize,
    next: *mut Block,
    prev: *mut Block,
}

const _: () = assert!(core::mem::size_of::<Block>() == HEADER);

struct HeapState {
    first: *mut Block,
    last: *mut Block,
    arena_size: usize,
    ready: bool,
}

struct HeapCell(UnsafeCell<HeapState>);

// SAFETY: each app has one thread, so only one access happens at a time.
unsafe impl Sync for HeapCell {}

static STATE: HeapCell = HeapCell(UnsafeCell::new(HeapState {
    first: ptr::null_mut(),
    last: ptr::null_mut(),
    arena_size: 0,
    ready: false,
}));

fn align_up(value: usize, align: usize) -> Option<usize> {
    let mask = align - 1;
    Some(value.checked_add(mask)? & !mask)
}

/// Follow the kernel heap size and keep the block list in step. Returns false
/// when the app shrank the heap under live blocks.
unsafe fn heap_sync() -> bool {
    let raw = mem_get_size();
    if is_error(raw) {
        return false;
    }
    let size = raw as usize;
    // SAFETY: one thread and one event loop, so the cell has one owner here.
    let state = unsafe { &mut *STATE.0.get() };
    if state.ready && size == state.arena_size {
        return true;
    }
    if size == 0 {
        state.first = ptr::null_mut();
        state.last = ptr::null_mut();
        state.arena_size = 0;
        state.ready = false;
        return true;
    }
    if state.ready && size < state.arena_size {
        let mut block = state.first;
        while !block.is_null() {
            // SAFETY: block points into the mapped heap list.
            if unsafe { (*block).used } != 0 {
                return false;
            }
            // SAFETY: block is a valid block in the list.
            block = unsafe { (*block).next };
        }
        state.first = ptr::null_mut();
        state.last = ptr::null_mut();
        state.arena_size = 0;
        state.ready = false;
    }
    if !state.ready {
        if size <= HEADER {
            return false;
        }
        let first = USER_HEAP_BASE as usize as *mut Block;
        // SAFETY: the heap starts at USER_HEAP_BASE and the kernel mapped it.
        unsafe {
            ptr::write(
                first,
                Block {
                    size: size - HEADER,
                    used: 0,
                    next: ptr::null_mut(),
                    prev: ptr::null_mut(),
                },
            );
        }
        state.first = first;
        state.last = first;
        state.arena_size = size;
        state.ready = true;
        return true;
    }
    // The kernel heap grew outside this allocator (direct syscall or new pages).
    let extra = size - state.arena_size;
    let last = state.last;
    if !last.is_null() && unsafe { (*last).used } == 0 {
        // SAFETY: last is the final free block, its payload reaches old heap end.
        unsafe {
            (*last).size += extra;
        }
    } else {
        let block = (USER_HEAP_BASE as usize + state.arena_size) as *mut Block;
        // SAFETY: the new block sits in the newly mapped heap pages.
        unsafe {
            ptr::write(
                block,
                Block {
                    size: extra - HEADER,
                    used: 0,
                    next: ptr::null_mut(),
                    prev: last,
                },
            );
            if !last.is_null() {
                (*last).next = block;
            } else {
                state.first = block;
            }
        }
        state.last = block;
    }
    state.arena_size = size;
    true
}

/// Split `block` down to `need` payload bytes when the rest can hold a block.
unsafe fn split(block: *mut Block, need: usize) {
    // SAFETY: block is a live block in the heap list.
    let old_size = unsafe { (*block).size };
    if old_size < need + HEADER + ALIGN {
        return;
    }
    let rest = (block as usize + HEADER + need) as *mut Block;
    // SAFETY: rest lies inside the old payload and the old links stay valid.
    unsafe {
        let next = (*block).next;
        ptr::write(
            rest,
            Block {
                size: old_size - need - HEADER,
                used: 0,
                next,
                prev: block,
            },
        );
        if !next.is_null() {
            (*next).prev = rest;
        } else {
            (*STATE.0.get()).last = rest;
        }
        (*block).next = rest;
        (*block).size = need;
    }
}

unsafe fn take(block: *mut Block, need: usize) -> *mut u8 {
    unsafe {
        split(block, need);
        (*block).used = 1;
        (block as *mut u8).add(HEADER)
    }
}

/// Find a free block that fits an aligned request and allocate from it.
unsafe fn allocate(need: usize, align: usize) -> *mut u8 {
    // SAFETY: one thread owns the allocator state here.
    let state = unsafe { &mut *STATE.0.get() };
    let mut block = state.first;
    while !block.is_null() {
        // SAFETY: block is a valid block in the list.
        let (size, used, next) = unsafe { ((*block).size, (*block).used, (*block).next) };
        if used == 0 {
            let start = block as usize;
            let mut pad = 0usize;
            if align > ALIGN {
                let rem = (start + HEADER) % align;
                if rem != 0 {
                    pad = align - rem;
                }
            }
            if pad != 0 && pad < MIN_BLOCK {
                pad += align;
            }
            if size >= pad + need {
                let mut target = block;
                if pad > 0 {
                    let new_block = (start + pad) as *mut Block;
                    // SAFETY: the front piece keeps its header; the target block
                    // starts at the aligned address inside the old payload.
                    unsafe {
                        ptr::write(
                            new_block,
                            Block {
                                size: size - pad,
                                used: 0,
                                next,
                                prev: block,
                            },
                        );
                        (*block).size = pad - HEADER;
                        (*block).used = 0;
                        (*block).next = new_block;
                        if !next.is_null() {
                            (*next).prev = new_block;
                        } else {
                            state.last = new_block;
                        }
                    }
                    target = new_block;
                }
                return unsafe { take(target, need) };
            }
        }
        block = next;
    }
    ptr::null_mut()
}

pub struct HeapAllocator;

unsafe impl GlobalAlloc for HeapAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let align = layout.align().max(ALIGN);
        let size = layout.size();
        if size == 0 {
            return layout.align() as *mut u8;
        }
        let need = match align_up(size, ALIGN) {
            Some(value) => value,
            None => return ptr::null_mut(),
        };
        // SAFETY: the allocator is called inside this single-threaded process.
        if !unsafe { heap_sync() } {
            return ptr::null_mut();
        }
        let found = unsafe { allocate(need, align) };
        if !found.is_null() {
            return found;
        }
        let current = unsafe { (*STATE.0.get()).arena_size };
        let grow = match need
            .checked_add(HEADER)
            .and_then(|value| value.checked_add(align))
            .and_then(|value| current.checked_add(value))
        {
            Some(value) => value,
            None => return ptr::null_mut(),
        };
        if grow > USER_HEAP_MAX_SIZE as usize {
            return ptr::null_mut();
        }
        let result = mem_set_size(grow as u32);
        if is_error(result) {
            return ptr::null_mut();
        }
        // SAFETY: the kernel mapped the new heap pages.
        if !unsafe { heap_sync() } {
            return ptr::null_mut();
        }
        unsafe { allocate(need, align) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ptr.is_null() || layout.size() == 0 {
            return;
        }
        // SAFETY: ptr came from this allocator and points after a block header.
        unsafe {
            let block = ptr.sub(HEADER) as *mut Block;
            if (*block).used == 0 {
                return;
            }
            (*block).used = 0;
            let state = &mut *STATE.0.get();
            let next = (*block).next;
            if !next.is_null() && (*next).used == 0 {
                (*block).size += HEADER + (*next).size;
                (*block).next = (*next).next;
                if !(*next).next.is_null() {
                    (*(*next).next).prev = block;
                } else {
                    state.last = block;
                }
            }
            let prev = (*block).prev;
            if !prev.is_null() && (*prev).used == 0 {
                (*prev).size += HEADER + (*block).size;
                (*prev).next = (*block).next;
                if !(*block).next.is_null() {
                    (*(*block).next).prev = prev;
                } else {
                    state.last = prev;
                }
            }
        }
    }
}

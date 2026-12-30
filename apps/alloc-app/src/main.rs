//! Rust heap allocator example.
//!
//! Uses `Box`, `Vec`, `String` and `Rc` from the `alloc` crate over the SDK
//! global allocator. The self test runs on start and prints `alloc-app: ok` or
//! `alloc-app: FAIL` to the console. Closing the window exits.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use sver_sdk::abi::syscall;
use sver_sdk::abi::ui::control_kind::{BUTTON, LABEL};
use sver_sdk::{DrawList, Event, LIST_WORDS, StaticCell, Window, entry};

entry!();

const WIN_W: u32 = 380;
const WIN_H: u32 = 170;
const STATUS_ID: u32 = 1;
const TEST_ID: u32 = 2;
const ALLOC_ID: u32 = 3;

static LIST_BUF: StaticCell<[u32; LIST_WORDS]> = StaticCell::new([0; LIST_WORDS]);

fn self_test() -> bool {
    let mut values: Vec<u32> = Vec::new();
    for i in 0..128u32 {
        values.push(i * 3);
    }
    if values.len() != 128 || values[100] != 300 || values[127] != 381 {
        return false;
    }
    let text = String::from("seVer Rust heap");
    if text.as_bytes().len() != 15 {
        return false;
    }
    let boxed = Box::new(0x1234_5678u32);
    if *boxed != 0x1234_5678 {
        return false;
    }
    let shared = Rc::new(vec![1u8, 2, 3]);
    let copy = Rc::clone(&shared);
    if Rc::strong_count(&shared) != 2 || copy[2] != 3 {
        return false;
    }
    // A request above the heap maximum fails cleanly as a reserve error.
    let mut big: Vec<u8> = Vec::new();
    if big.try_reserve(0x4000_0000).is_ok() {
        return false;
    }
    true
}

fn show(window: &Window, ok: bool) {
    if ok {
        let _ = syscall::console_write(b"alloc-app: ok\n");
        let _ = window.control_set_text(STATUS_ID, b"allocator: ok");
    } else {
        let _ = syscall::console_write(b"alloc-app: FAIL\n");
        let _ = window.control_set_text(STATUS_ID, b"allocator: FAIL");
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let window = match Window::create(WIN_W as u16, WIN_H as u16, b"Rust Alloc") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    let handle = window.handle();
    if window
        .control_set(LABEL, STATUS_ID, 12, 10, 356, 24, b"Allocator")
        .is_err()
        || window
            .control_set(BUTTON, TEST_ID, 12, 42, 160, 28, b"Test")
            .is_err()
        || window
            .control_set(BUTTON, ALLOC_ID, 188, 42, 160, 28, b"Allocate 4 KiB")
            .is_err()
    {
        syscall::exit(1);
    }
    let list_buf = unsafe { &mut *LIST_BUF.get() };
    let mut list = DrawList::new(list_buf);
    list.begin(handle);
    list.fill(0, 0, WIN_W, WIN_H, 15);
    if list.submit().is_err() || window.present().is_err() {
        syscall::exit(1);
    }

    show(&window, self_test());

    loop {
        let mut changed = false;
        loop {
            match window.next_event() {
                Ok(Some(Event::Close)) => syscall::exit(0),
                Ok(Some(Event::Press { control, .. })) => {
                    if control == TEST_ID {
                        show(&window, self_test());
                        changed = true;
                    } else if control == ALLOC_ID {
                        let mut values: Vec<u32> = Vec::with_capacity(1024);
                        for i in 0..1024u32 {
                            values.push(i);
                        }
                        show(&window, values.len() == 1024 && values[1023] == 1023);
                        changed = true;
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => syscall::exit(1),
            }
        }
        if changed && window.present().is_err() {
            syscall::exit(1);
        }
        if window.wait_event().is_err() {
            syscall::exit(1);
        }
    }
}

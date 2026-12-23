#![no_std]
#![no_main]

use sver_sdk::abi::draw::gray;
use sver_sdk::abi::syscall;
use sver_sdk::{DrawList, Event, LIST_WORDS, StaticCell, Window, entry};

entry!();

static LIST_BUF: StaticCell<[u32; LIST_WORDS]> = StaticCell::new([0; LIST_WORDS]);

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let window = match Window::create(200, 80, b"__TITLE__") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    let mut list = DrawList::new(unsafe { &mut *LIST_BUF.get() });

    list.begin(window.handle());
    list.fill(0, 0, 200, 80, gray(15));
    list.text(8, 8, gray(0), b"Hello from seVer", 1);
    if list.submit().is_err() {
        syscall::exit(1);
    }
    if window.present().is_err() {
        syscall::exit(1);
    }

    loop {
        match window.next_event() {
            Ok(Some(Event::Close)) => syscall::exit(0),
            Ok(Some(_)) => {}
            Ok(None) => {
                if window.wait_event().is_err() {
                    syscall::exit(1);
                }
            }
            Err(_) => syscall::exit(1),
        }
    }
}

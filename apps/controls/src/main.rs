//! Controls demo app.
//!
//! Shows a label and two buttons that the host UI draws and handles. The
//! buttons change a counter label and print the read-back text to the console.

#![no_std]
#![no_main]

use sver_sdk::abi::draw::gray;
use sver_sdk::abi::syscall;
use sver_sdk::abi::ui::control_kind::{BUTTON, LABEL, LIST, TEXT_FIELD};
use sver_sdk::{DrawList, Event, LIST_WORDS, StaticCell, Window, entry};

entry!();

const WIN_W: u16 = 320;
const WIN_H: u16 = 200;
const LABEL_ID: u32 = 1;
const COUNT_ID: u32 = 2;
const ADD_ID: u32 = 3;
const RESET_ID: u32 = 4;
const NAME_ID: u32 = 5;
const LIST_ID: u32 = 6;

fn format_count(mut value: u32, buf: &mut [u8; 10]) -> usize {
    if value == 0 {
        buf[0] = b'0';
        return 1;
    }
    let mut digits = [0u8; 10];
    let mut count = 0;
    while value > 0 {
        digits[count] = b'0' + (value % 10) as u8;
        count += 1;
        value /= 10;
    }
    for index in 0..count {
        buf[index] = digits[count - 1 - index];
    }
    count
}

fn show_count(window: &Window, count: u32) {
    let mut digits = [0u8; 10];
    let len = format_count(count, &mut digits);
    let _ = window.control_set_text(COUNT_ID, &digits[..len]);
    let mut read_back = [0u8; 16];
    match window.control_get_text(COUNT_ID, &mut read_back) {
        Ok(n) => {
            let _ = syscall::console_write(b"controls: count=");
            let _ = syscall::console_write(&read_back[..n]);
            let _ = syscall::console_write(b"\n");
        }
        Err(_) => {
            let _ = syscall::console_write(b"controls: read failed\n");
        }
    }
}

fn show_selected(window: &Window) {
    let mut picked = [0u8; 64];
    match window.control_get_text(LIST_ID, &mut picked) {
        Ok(n) => {
            let _ = syscall::console_write(b"controls: picked=");
            let _ = syscall::console_write(&picked[..n]);
            let _ = syscall::console_write(b"\n");
        }
        Err(_) => {
            let _ = syscall::console_write(b"controls: pick read failed\n");
        }
    }
}

static LIST_BUF: StaticCell<[u32; LIST_WORDS]> = StaticCell::new([0; LIST_WORDS]);

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let mut list = DrawList::new(unsafe { &mut *LIST_BUF.get() });
    let window = match Window::create(WIN_W, WIN_H, b"Controls") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    let handle = window.handle();
    let _ = window.control_set(LABEL, LABEL_ID, 12, 12, 88, 16, b"Count:");
    let _ = window.control_set(LABEL, COUNT_ID, 108, 12, 80, 16, b"0");
    let _ = window.control_set(BUTTON, ADD_ID, 12, 44, 96, 20, b"Add one");
    let _ = window.control_set(BUTTON, RESET_ID, 116, 44, 80, 20, b"Reset");
    let _ = window.control_set(TEXT_FIELD, NAME_ID, 12, 76, 200, 18, b"Your name");
    let _ = window.control_set(LIST, LIST_ID, 12, 104, 200, 72, b"Pick one");
    for item in [
        b"Alpha".as_slice(),
        b"Beta".as_slice(),
        b"Gamma".as_slice(),
        b"Delta".as_slice(),
        b"Epsilon".as_slice(),
    ] {
        let _ = window.control_list_add(LIST_ID, item);
    }
    let mut count = 0u32;

    loop {
        loop {
            match window.next_event() {
                Ok(Some(Event::Close)) => syscall::exit(0),
                Ok(Some(Event::Press { control, .. })) => {
                    if control == ADD_ID {
                        count = count.saturating_add(1);
                        show_count(&window, count);
                    } else if control == RESET_ID {
                        count = 0;
                        show_count(&window, count);
                    } else if control == LIST_ID {
                        show_selected(&window);
                    }
                }
                Ok(Some(Event::Select { control, .. })) => {
                    if control == LIST_ID {
                        show_selected(&window);
                    }
                }
                Ok(Some(Event::Change { control, .. })) => {
                    if control == NAME_ID {
                        let mut name = [0u8; 64];
                        match window.control_get_text(NAME_ID, &mut name) {
                            Ok(n) => {
                                let _ = syscall::console_write(b"controls: name=");
                                let _ = syscall::console_write(&name[..n]);
                                let _ = syscall::console_write(b"\n");
                            }
                            Err(_) => {
                                let _ = syscall::console_write(b"controls: name read failed\n");
                            }
                        }
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => syscall::exit(1),
            }
        }
        list.begin(handle);
        list.fill(0, 0, WIN_W as u32, WIN_H as u32, gray(15));
        if list.submit().is_err() {
            syscall::exit(1);
        }
        if window.present().is_err() {
            syscall::exit(1);
        }
        syscall::yield_now();
    }
}

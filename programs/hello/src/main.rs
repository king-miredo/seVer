#![no_std]
#![no_main]

use core::panic::PanicInfo;

const CONSOLE: *mut u8 = 0x1000_0000 as *mut u8;
const HALT: *mut u32 = 0x1000_0004 as *mut u32;

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    let message = b"hello from seVer\n";
    let mut i = 0;
    while i < message.len() {
        unsafe {
            core::ptr::write_volatile(CONSOLE, message[i]);
        }
        i += 1;
    }
    unsafe {
        core::ptr::write_volatile(HALT, 0);
    }
    loop {}
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    let message = b"panic\n";
    let mut i = 0;
    while i < message.len() {
        unsafe {
            core::ptr::write_volatile(CONSOLE, message[i]);
        }
        i += 1;
    }
    unsafe {
        core::ptr::write_volatile(HALT, 1);
    }
    loop {}
}

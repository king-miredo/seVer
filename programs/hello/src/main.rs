#![no_std]
#![no_main]

use sver_abi::{console, halt};

sver_rt::entry!();

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    console::write_str("hello from seVer\n");
    halt(0)
}

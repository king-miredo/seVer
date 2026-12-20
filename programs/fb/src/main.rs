#![no_std]
#![no_main]

use sver_abi::display::Frame;

sver_rt::entry!();

/// Draw a bright border and an 8x8 checkerboard, then present forever.
#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let frame = Frame::new();
    let width = frame.width();
    let height = frame.height();
    frame.clear();

    let mut y = 0;
    while y < height {
        let mut x = 0;
        while x < width {
            let border = x < 2 || y < 2 || x + 2 >= width || y + 2 >= height;
            let checker = ((x / 8) + (y / 8)) & 1 == 0;
            let level = if border {
                15
            } else if checker {
                12
            } else {
                2
            };
            frame.set_gray(x, y, level);
            x += 1;
        }
        y += 1;
    }

    loop {
        frame.present();
    }
}

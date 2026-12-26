//! Controls demo app.
//!
//! Shows a label, buttons, a text field, a list, a scroll area, a check box
//! and two radio groups that the host UI draws and handles. The controls
//! change a counter label and print their state to the console.

#![no_std]
#![no_main]

use sver_sdk::abi::draw::gray;
use sver_sdk::abi::syscall::{self, DIALOG_BUTTON_CANCEL, DIALOG_BUTTON_NO, DIALOG_BUTTON_YES};
use sver_sdk::abi::ui::control_kind::{
    BUTTON, CHECKBOX, LABEL, LIST, RADIO, SCROLL_AREA, TEXT_FIELD,
};
use sver_sdk::{DrawList, Event, LIST_WORDS, StaticCell, Window, entry};

entry!();

const WIN_W: u16 = 320;
const WIN_H: u16 = 248;
const LABEL_ID: u32 = 1;
const COUNT_ID: u32 = 2;
const ADD_ID: u32 = 3;
const RESET_ID: u32 = 4;
const NAME_ID: u32 = 5;
const LIST_ID: u32 = 6;
const AREA_ID: u32 = 7;
const DIALOG_ID: u32 = 8;
const SHOW_COUNT_ID: u32 = 9;
const ORDER_ASC_ID: u32 = 10;
const ORDER_DESC_ID: u32 = 11;
const CASE_KEEP_ID: u32 = 12;
const CASE_UPPER_ID: u32 = 13;
const ORDER_GROUP: u32 = 1;
const CASE_GROUP: u32 = 2;
const AREA_X: i32 = 224;
const AREA_Y: i32 = 8;
const AREA_W: u32 = 84;
const AREA_H: u32 = 232;
const AREA_VIEW_W: u32 = AREA_W - 2 - 14;
const AREA_ROWS: u32 = 20;
const AREA_ROW_H: u32 = 16;
const AREA_CONTENT_H: u32 = AREA_ROWS * AREA_ROW_H;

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

fn draw_area_content(list: &mut DrawList, top: u32) {
    for row in 0..AREA_ROWS {
        let y = AREA_Y + 1 + (row as i32) * AREA_ROW_H as i32 - top as i32;
        let dark = row % 2 == 0;
        list.fill(
            AREA_X + 1,
            y,
            AREA_VIEW_W,
            AREA_ROW_H,
            gray(if dark { 7 } else { 12 }),
        );
        let mut text = [0u8; 10];
        text[0] = b'R';
        text[1] = b'o';
        text[2] = b'w';
        text[3] = b' ';
        let mut digits = [0u8; 10];
        let digit_len = format_count(row + 1, &mut digits);
        text[4..4 + digit_len].copy_from_slice(&digits[..digit_len]);
        list.text(
            AREA_X + 3,
            y,
            gray(if dark { 15 } else { 0 }),
            &text[..4 + digit_len],
            1,
        );
    }
}

fn show_scroll(top: u32) {
    let mut digits = [0u8; 10];
    let len = format_count(top, &mut digits);
    let _ = syscall::console_write(b"controls: scroll=");
    let _ = syscall::console_write(&digits[..len]);
    let _ = syscall::console_write(b"\n");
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
    let _ = window.control_set(LABEL, LABEL_ID, 12, 8, 88, 16, b"Count:");
    let _ = window.control_set(LABEL, COUNT_ID, 108, 8, 80, 16, b"0");
    let _ = window.control_set(BUTTON, ADD_ID, 12, 32, 76, 20, b"Add one");
    let _ = window.control_set(BUTTON, RESET_ID, 96, 32, 48, 20, b"Reset");
    let _ = window.control_set(BUTTON, DIALOG_ID, 152, 32, 56, 20, b"Dialog");
    let _ = window.control_set(TEXT_FIELD, NAME_ID, 12, 60, 200, 18, b"Your name");
    let _ = window.control_set(CHECKBOX, SHOW_COUNT_ID, 12, 84, 110, 16, b"Show count");
    let _ = window.control_set(RADIO, ORDER_ASC_ID, 12, 104, 100, 16, b"Ascending");
    let _ = window.control_set(RADIO, ORDER_DESC_ID, 112, 104, 100, 16, b"Descending");
    let _ = window.control_set(RADIO, CASE_KEEP_ID, 12, 124, 100, 16, b"Keep case");
    let _ = window.control_set(RADIO, CASE_UPPER_ID, 112, 124, 100, 16, b"Upper case");
    let _ = window.control_set_group(ORDER_ASC_ID, ORDER_GROUP);
    let _ = window.control_set_group(ORDER_DESC_ID, ORDER_GROUP);
    let _ = window.control_set_group(CASE_KEEP_ID, CASE_GROUP);
    let _ = window.control_set_group(CASE_UPPER_ID, CASE_GROUP);
    let _ = window.control_set_checked(SHOW_COUNT_ID, true);
    let _ = window.control_set_checked(ORDER_ASC_ID, true);
    let _ = window.control_set_checked(CASE_KEEP_ID, true);
    let _ = window.control_set(LIST, LIST_ID, 12, 148, 200, 64, b"Pick one");
    for item in [
        b"Alpha".as_slice(),
        b"Beta".as_slice(),
        b"Gamma".as_slice(),
        b"Delta".as_slice(),
        b"Epsilon".as_slice(),
    ] {
        let _ = window.control_list_add(LIST_ID, item);
    }
    let _ = window.control_set(
        SCROLL_AREA,
        AREA_ID,
        AREA_X as u16,
        AREA_Y as u16,
        AREA_W as u16,
        AREA_H as u16,
        b"Scroll",
    );
    let _ = window.control_scroll_set(AREA_ID, AREA_CONTENT_H);
    // Draw the window background once. Each redraw then replaces only the
    // clipped scroll area content, so the content is never shown cleared.
    list.begin(handle);
    list.fill(0, 0, WIN_W as u32, WIN_H as u32, gray(15));
    if list.submit().is_err() {
        syscall::exit(1);
    }
    let mut top = window.control_scroll_get(AREA_ID).unwrap_or(0);
    let mut count = 0u32;
    list.begin(handle);
    list.clip(
        AREA_X + 1,
        AREA_Y + 1,
        AREA_VIEW_W,
        AREA_H - 2,
    );
    draw_area_content(&mut list, top);
    if list.submit().is_err() {
        syscall::exit(1);
    }
    if window.present().is_err() {
        syscall::exit(1);
    }

    loop {
        let mut redraw = false;
        let mut changed = false;
        loop {
            match window.next_event() {
                Ok(Some(Event::Close)) => syscall::exit(0),
                Ok(Some(Event::Press { control, .. })) => {
                    changed = true;
                    if control == ADD_ID {
                        count = count.saturating_add(1);
                        show_count(&window, count);
                    } else if control == RESET_ID {
                        count = 0;
                        show_count(&window, count);
                    } else if control == LIST_ID {
                        show_selected(&window);
                    } else if control == DIALOG_ID {
                        let buttons = DIALOG_BUTTON_YES | DIALOG_BUTTON_NO | DIALOG_BUTTON_CANCEL;
                        let _ = window.confirm(b"Confirm", b"Choose Yes, No or Cancel.", buttons);
                    }
                }
                Ok(Some(Event::Select { control, .. })) => {
                    if control == LIST_ID {
                        show_selected(&window);
                        changed = true;
                    }
                }
                Ok(Some(Event::Scroll { control, data })) => {
                    if control == AREA_ID {
                        top = data;
                        show_scroll(top);
                        redraw = true;
                        changed = true;
                    }
                }
                Ok(Some(Event::Dialog { button, .. })) => {
                    let mut digits = [0u8; 10];
                    let len = format_count(button, &mut digits);
                    let _ = syscall::console_write(b"controls: dialog=");
                    let _ = syscall::console_write(&digits[..len]);
                    let _ = syscall::console_write(b"\n");
                }
                Ok(Some(Event::Change { control, data })) => {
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
                    } else if control == SHOW_COUNT_ID {
                        changed = true;
                        let _ = syscall::console_write(b"controls: show_count=");
                        if data != 0 {
                            let _ = syscall::console_write(b"1\n");
                            show_count(&window, count);
                        } else {
                            let _ = syscall::console_write(b"0\n");
                            let _ = window.control_set_text(COUNT_ID, b"");
                        }
                    } else if control == ORDER_ASC_ID
                        || control == ORDER_DESC_ID
                        || control == CASE_KEEP_ID
                        || control == CASE_UPPER_ID
                    {
                        changed = true;
                        let _ = syscall::console_write(b"controls: radio=");
                        let mut digits = [0u8; 10];
                        let len = format_count(control, &mut digits);
                        let _ = syscall::console_write(&digits[..len]);
                        let _ = syscall::console_write(b" on=");
                        let len = format_count(data, &mut digits);
                        let _ = syscall::console_write(&digits[..len]);
                        let _ = syscall::console_write(b"\n");
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => syscall::exit(1),
            }
        }
        if redraw {
            list.begin(handle);
            list.clip(
                AREA_X + 1,
                AREA_Y + 1,
                AREA_VIEW_W,
                AREA_H - 2,
            );
            draw_area_content(&mut list, top);
            if list.submit().is_err() {
                syscall::exit(1);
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

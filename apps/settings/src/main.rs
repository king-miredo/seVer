//! Settings app.
//!
//! Edits the screen mode, the palette (two or three color stops), the screen
//! size and the host pixel scale, and saves them to the volume file `settings`.
//! Apply sets them and saves; the size and scale apply at once with no
//! restart, and the kernel lowers the scale to fit the host screen. When the
//! requested size does not fit the host even at scale 1, Apply changes nothing
//! and shows a message. Preview shows the palette for 10 seconds and then the
//! kernel reverts it; Undo drops unapplied edits; Reset puts the defaults into
//! the fields without applying them. A row of fixed RGB swatches shows color
//! in color mode and gray levels in gray mode, so the active mode is visible
//! even with a black-to-white palette. A `now` label shows the size and scale
//! in use.

#![no_std]
#![no_main]

use sver_sdk::abi::draw::{self, gray};
use sver_sdk::abi::settings::{self, Settings, SETTINGS_MAX, SETTINGS_PATH, parse_hex_color};
use sver_sdk::abi::syscall::{self, is_error};
use sver_sdk::abi::ui::control_kind::{BUTTON, LABEL, RADIO, TEXT_FIELD};
use sver_sdk::abi::{DISPLAY_MODE_COLOR, DISPLAY_MODE_GRAY};
use sver_sdk::{DrawList, Event, LIST_WORDS, StaticCell, Window, entry};

entry!();

const WIN_W: u16 = 400;
const WIN_H: u16 = 252;
const STRIP_X: i32 = 12;
const STRIP_Y: i32 = 144;
const STRIP_BAND_W: i32 = 20;
const STRIP_H: u32 = 22;
const SWATCH_X: i32 = 176;
const SWATCH_Y: i32 = 38;
const SWATCH_W: u32 = 24;
const SWATCH_H: u32 = 88;
const SWATCH_GAP: i32 = 4;
const SWATCH_COLORS: [u32; 6] = [
    0xff0000, 0xffff00, 0x00ff00, 0x00ffff, 0x0000ff, 0xff00ff,
];

const MODE_ID: u32 = 1;
const GRAY_ID: u32 = 2;
const COLOR_ID: u32 = 3;
const MODE_GROUP: u32 = 1;
const DARK_LABEL_ID: u32 = 4;
const DARK_ID: u32 = 5;
const MID_LABEL_ID: u32 = 6;
const MID_ID: u32 = 7;
const LIGHT_LABEL_ID: u32 = 8;
const LIGHT_ID: u32 = 9;
const PREVIEW_ID: u32 = 10;
const APPLY_ID: u32 = 11;
const UNDO_ID: u32 = 12;
const RESET_ID: u32 = 13;
const STATUS_ID: u32 = 14;
const TEST_LABEL_ID: u32 = 15;
const SIZE_LABEL_ID: u32 = 16;
const WIDTH_ID: u32 = 17;
const X_LABEL_ID: u32 = 18;
const HEIGHT_ID: u32 = 19;
const SCALE_LABEL_ID: u32 = 20;
const SCALE_ID: u32 = 21;
const ACTIVE_ID: u32 = 22;

const FIELD_BUF: usize = 255;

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

fn set_status(window: &Window, message: &[u8]) {
    let _ = window.control_set_text(STATUS_ID, message);
}

fn show_mode(window: &Window, mode: u32) {
    if mode == DISPLAY_MODE_COLOR {
        let _ = window.control_set_text(MODE_ID, b"Screen mode: color");
        let _ = window.control_set_checked(COLOR_ID, true);
        let _ = window.control_set_checked(GRAY_ID, false);
    } else {
        let _ = window.control_set_text(MODE_ID, b"Screen mode: gray");
        let _ = window.control_set_checked(GRAY_ID, true);
        let _ = window.control_set_checked(COLOR_ID, false);
    }
}

fn show_color(window: &Window, id: u32, rgb: u32) {
    let mut hex = [0u8; 6];
    settings::format_hex_color(rgb, &mut hex);
    let _ = window.control_set_text(id, &hex);
}

fn show_number(window: &Window, id: u32, value: u32) {
    let mut digits = [0u8; 10];
    let len = settings::format_u32(value, &mut digits);
    let _ = window.control_set_text(id, &digits[..len]);
}

fn show_fields(window: &Window, pending: &Settings) {
    show_color(window, DARK_ID, pending.dark);
    match pending.mid {
        Some(mid) => show_color(window, MID_ID, mid),
        None => {
            let _ = window.control_set_text(MID_ID, b"");
        }
    }
    show_color(window, LIGHT_ID, pending.light);
    show_number(window, WIDTH_ID, pending.width);
    show_number(window, HEIGHT_ID, pending.height);
    show_number(window, SCALE_ID, pending.scale);
}

/// Show the screen size and host pixel scale in use, for example `now 640x360 x1`.
fn show_active(window: &Window) {
    let packed = syscall::display_get_size();
    let scale = syscall::display_get_scale();
    if is_error(packed) || is_error(scale) {
        return;
    }
    let mut buf = [0u8; 24];
    buf[..4].copy_from_slice(b"now ");
    let mut len = 4usize;
    let mut digits = [0u8; 10];
    let count = settings::format_u32(packed & 0xffff, &mut digits);
    buf[len..len + count].copy_from_slice(&digits[..count]);
    len += count;
    buf[len] = b'x';
    len += 1;
    let count = settings::format_u32(packed >> 16, &mut digits);
    buf[len..len + count].copy_from_slice(&digits[..count]);
    len += count;
    buf[len] = b' ';
    len += 1;
    buf[len] = b'x';
    len += 1;
    let count = settings::format_u32(scale, &mut digits);
    buf[len..len + count].copy_from_slice(&digits[..count]);
    len += count;
    let _ = window.control_set_text(ACTIVE_ID, &buf[..len]);
}

fn field_text(window: &Window, id: u32, buf: &mut [u8; FIELD_BUF]) -> Option<usize> {
    match window.control_get_text(id, buf) {
        Ok(count) => Some(count),
        Err(_) => None,
    }
}

fn field_color(window: &Window, id: u32) -> Option<u32> {
    let mut buf = [0u8; FIELD_BUF];
    let count = field_text(window, id, &mut buf)?;
    parse_hex_color(trim(&buf[..count]))
}

fn field_number(window: &Window, id: u32) -> Option<u32> {
    let mut buf = [0u8; FIELD_BUF];
    let count = field_text(window, id, &mut buf)?;
    settings::parse_u32(trim(&buf[..count]))
}

/// Read the palette color fields, the size fields and the scale field. A blank
/// Mid field means a two-color palette. Returns a message for a bad field.
fn read_pending(window: &Window, mode: u32, base: &Settings) -> Result<Settings, &'static [u8]> {
    const BAD_COLOR: &[u8] = b"bad color (use RRGGBB)";
    let dark = field_color(window, DARK_ID).ok_or(BAD_COLOR)?;
    let light = field_color(window, LIGHT_ID).ok_or(BAD_COLOR)?;
    let mut buf = [0u8; FIELD_BUF];
    let count = field_text(window, MID_ID, &mut buf).ok_or(BAD_COLOR)?;
    let mid_text = trim(&buf[..count]);
    let mid = if mid_text.is_empty() {
        None
    } else {
        Some(parse_hex_color(mid_text).ok_or(BAD_COLOR)?)
    };
    let width = field_number(window, WIDTH_ID).unwrap_or(0);
    let height = field_number(window, HEIGHT_ID).unwrap_or(0);
    if width < settings::MIN_WIDTH
        || width > settings::MAX_WIDTH
        || height < settings::MIN_HEIGHT
        || height > settings::MAX_HEIGHT
    {
        return Err(b"bad size (use 640..8192)");
    }
    let scale = field_number(window, SCALE_ID).unwrap_or(0);
    if !(settings::MIN_SCALE..=settings::MAX_SCALE).contains(&scale) {
        return Err(b"bad scale (use 1..8)");
    }
    Ok(Settings {
        mode,
        dark,
        mid,
        light,
        width,
        height,
        scale,
        theme: base.theme,
        theme_name: base.theme_name,
        theme_name_len: base.theme_name_len,
    })
}

fn load_settings(buf: &mut [u8; SETTINGS_MAX]) -> Option<Settings> {
    let mut stat = [0u8; 8];
    if syscall::file_stat(SETTINGS_PATH, &mut stat) != 0 {
        return None;
    }
    let kind = u32::from_le_bytes([stat[0], stat[1], stat[2], stat[3]]);
    let size = u32::from_le_bytes([stat[4], stat[5], stat[6], stat[7]]) as usize;
    if kind != 1 || size > SETTINGS_MAX {
        return None;
    }
    let fd = syscall::file_open(SETTINGS_PATH, false);
    if is_error(fd) {
        return None;
    }
    let mut total = 0usize;
    while total < size {
        let count = syscall::file_read(fd, &mut buf[total..size]);
        if is_error(count) {
            let _ = syscall::file_close(fd);
            return None;
        }
        if count == 0 {
            break;
        }
        total += count as usize;
    }
    let _ = syscall::file_close(fd);
    settings::parse(&buf[..total])
}

fn save_settings(pending: &Settings) -> bool {
    let mut text = [0u8; SETTINGS_MAX];
    let len = settings::format(pending, &mut text);
    if len == 0 || syscall::file_create(SETTINGS_PATH) != 0 {
        return false;
    }
    let fd = syscall::file_open(SETTINGS_PATH, true);
    if is_error(fd) {
        return false;
    }
    let mut offset = 0usize;
    while offset < len {
        let count = syscall::file_write(fd, &text[offset..len]);
        if is_error(count) || count == 0 {
            let _ = syscall::file_close(fd);
            return false;
        }
        offset += count as usize;
    }
    syscall::file_close(fd) == 0
}

fn current_mode() -> u32 {
    match syscall::display_get_mode() {
        DISPLAY_MODE_COLOR => DISPLAY_MODE_COLOR,
        _ => DISPLAY_MODE_GRAY,
    }
}

fn rgb_word(rgb: u32) -> u32 {
    draw::rgb(
        ((rgb >> 16) & 0xff) as u8,
        ((rgb >> 8) & 0xff) as u8,
        (rgb & 0xff) as u8,
    )
}

/// Redraw the window background, the 16-band palette strip and the fixed RGB
/// swatches. In color mode the strip shows the pending palette directly. In
/// gray mode it shows the gray levels, so the screen ramp (applied or
/// previewed) supplies the colors. The swatches always use direct RGB: color
/// mode shows the colors, and gray mode reduces them to gray levels.
fn render(list: &mut DrawList, handle: u32, pending: &Settings, mode: u32) {
    let ramp = pending.ramp();
    list.begin(handle);
    list.fill(0, 0, WIN_W as u32, WIN_H as u32, gray(15));
    for (index, &rgb) in ramp.iter().enumerate() {
        let color = if mode == DISPLAY_MODE_COLOR {
            rgb_word(rgb)
        } else {
            gray(index as u8)
        };
        list.fill(
            STRIP_X + index as i32 * STRIP_BAND_W,
            STRIP_Y,
            STRIP_BAND_W as u32,
            STRIP_H,
            color,
        );
    }
    for (index, &rgb) in SWATCH_COLORS.iter().enumerate() {
        list.fill(
            SWATCH_X + index as i32 * (SWATCH_W as i32 + SWATCH_GAP),
            SWATCH_Y,
            SWATCH_W,
            SWATCH_H,
            rgb_word(rgb),
        );
    }
    if list.submit().is_err() {
        syscall::exit(1);
    }
}

static LIST_BUF: StaticCell<[u32; LIST_WORDS]> = StaticCell::new([0; LIST_WORDS]);

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let mut list = DrawList::new(unsafe { &mut *LIST_BUF.get() });
    let window = match Window::create(WIN_W, WIN_H, b"Settings") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    let handle = window.handle();
    let _ = window.control_set(LABEL, MODE_ID, 12, 10, 330, 16, b"");
    let _ = window.control_set(RADIO, GRAY_ID, 12, 34, 64, 16, b"Gray");
    let _ = window.control_set(RADIO, COLOR_ID, 84, 34, 64, 16, b"Color");
    let _ = window.control_set_group(GRAY_ID, MODE_GROUP);
    let _ = window.control_set_group(COLOR_ID, MODE_GROUP);
    let _ = window.control_set(LABEL, DARK_LABEL_ID, 12, 66, 36, 16, b"Dark");
    let _ = window.control_set(TEXT_FIELD, DARK_ID, 52, 64, 100, 18, b"");
    let _ = window.control_set(LABEL, MID_LABEL_ID, 12, 92, 36, 16, b"Mid");
    let _ = window.control_set(TEXT_FIELD, MID_ID, 52, 90, 100, 18, b"");
    let _ = window.control_set(LABEL, LIGHT_LABEL_ID, 12, 118, 40, 16, b"Light");
    let _ = window.control_set(TEXT_FIELD, LIGHT_ID, 52, 116, 100, 18, b"");
    let _ = window.control_set(BUTTON, PREVIEW_ID, 12, 176, 64, 20, b"Preview");
    let _ = window.control_set(BUTTON, APPLY_ID, 84, 176, 56, 20, b"Apply");
    let _ = window.control_set(BUTTON, UNDO_ID, 148, 176, 56, 20, b"Undo");
    let _ = window.control_set(BUTTON, RESET_ID, 212, 176, 56, 20, b"Reset");
    let _ = window.control_set(LABEL, SIZE_LABEL_ID, 12, 204, 32, 16, b"Size");
    let _ = window.control_set(TEXT_FIELD, WIDTH_ID, 46, 202, 48, 18, b"");
    let _ = window.control_set(LABEL, X_LABEL_ID, 98, 204, 10, 16, b"x");
    let _ = window.control_set(TEXT_FIELD, HEIGHT_ID, 110, 202, 48, 18, b"");
    let _ = window.control_set(LABEL, SCALE_LABEL_ID, 162, 204, 40, 16, b"Scale");
    let _ = window.control_set(TEXT_FIELD, SCALE_ID, 204, 202, 32, 18, b"");
    let _ = window.control_set(LABEL, ACTIVE_ID, 242, 204, 150, 16, b"");
    let _ = window.control_set(LABEL, STATUS_ID, 12, 228, 376, 16, b"");
    let _ = window.control_set(LABEL, TEST_LABEL_ID, 176, 10, 120, 16, b"Test colors");

    let mut file_buf = [0u8; SETTINGS_MAX];
    let mut applied = load_settings(&mut file_buf).unwrap_or(Settings::default());
    let mut pending = applied;
    show_fields(&window, &pending);
    show_mode(&window, pending.mode);
    show_active(&window);
    set_status(&window, b"ready");
    render(&mut list, handle, &pending, current_mode());
    if window.present().is_err() {
        syscall::exit(1);
    }

    let mut redraw = false;
    loop {
        let mut changed = false;
        loop {
            match window.next_event() {
                Ok(Some(Event::Close)) => syscall::exit(0),
                Ok(Some(Event::Press { control, .. })) => {
                    redraw = true;
                    changed = true;
                    if control == PREVIEW_ID {
                        match read_pending(&window, pending.mode, &applied) {
                            Ok(next) => {
                                pending = next;
                                let ramp = pending.ramp();
                                if syscall::display_preview_ramp(&ramp) == 0 {
                                    set_status(&window, b"preview (reverts after 10 s)");
                                } else {
                                    set_status(&window, b"preview failed");
                                }
                            }
                            Err(message) => set_status(&window, message),
                        }
                    } else if control == APPLY_ID {
                        match read_pending(&window, pending.mode, &applied) {
                            Ok(next) => {
                                let geometry = syscall::display_set_geometry(
                                    next.width,
                                    next.height,
                                    next.scale,
                                );
                                if geometry == 0 {
                                    pending = next;
                                    let ramp = pending.ramp();
                                    let mode_result = syscall::display_set_mode(pending.mode);
                                    let ramp_result = syscall::display_set_ramp(&ramp);
                                    if mode_result == 0 && ramp_result == 0 {
                                        applied = pending;
                                        show_active(&window);
                                        if save_settings(&pending) {
                                            set_status(&window, b"saved");
                                        } else {
                                            set_status(&window, b"applied, save failed");
                                        }
                                    } else {
                                        set_status(&window, b"apply failed");
                                    }
                                } else if geometry == syscall::ERR_NO_FIT {
                                    set_status(&window, b"does not fit on this screen");
                                } else {
                                    set_status(&window, b"apply failed");
                                }
                            }
                            Err(message) => set_status(&window, message),
                        }
                    } else if control == UNDO_ID {
                        pending = applied;
                        show_fields(&window, &pending);
                        show_mode(&window, pending.mode);
                        let ramp = applied.ramp();
                        let _ = syscall::display_set_ramp(&ramp);
                        set_status(&window, b"undone");
                    } else if control == RESET_ID {
                        pending = Settings::default();
                        show_fields(&window, &pending);
                        show_mode(&window, pending.mode);
                        let ramp = applied.ramp();
                        let _ = syscall::display_set_ramp(&ramp);
                        set_status(&window, b"defaults (not applied)");
                    } else {
                        redraw = false;
                    }
                }
                Ok(Some(Event::Change { control, .. })) => {
                    if control == GRAY_ID || control == COLOR_ID {
                        redraw = true;
                        changed = true;
                        pending.mode = if control == COLOR_ID {
                            DISPLAY_MODE_COLOR
                        } else {
                            DISPLAY_MODE_GRAY
                        };
                        show_mode(&window, pending.mode);
                        if pending.mode == applied.mode {
                            set_status(&window, b"mode unchanged");
                        } else {
                            set_status(&window, b"mode not applied");
                        }
                    } else if control == DARK_ID
                        || control == MID_ID
                        || control == LIGHT_ID
                        || control == WIDTH_ID
                        || control == HEIGHT_ID
                        || control == SCALE_ID
                    {
                        redraw = true;
                        changed = true;
                        match read_pending(&window, pending.mode, &applied) {
                            Ok(next) => {
                                pending = next;
                                set_status(&window, b"changed (not applied)");
                            }
                            Err(message) => set_status(&window, message),
                        }
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => syscall::exit(1),
            }
        }
        if redraw {
            render(&mut list, handle, &pending, current_mode());
            redraw = false;
        }
        if changed && window.present().is_err() {
            syscall::exit(1);
        }
        if window.wait_event().is_err() {
            syscall::exit(1);
        }
    }
}

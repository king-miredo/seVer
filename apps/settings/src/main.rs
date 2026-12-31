//! Settings app.
//!
//! One window with four pages: Display, Desktop & Theme, Apps and About. A row
//! of page buttons swaps the page controls; the app keeps all field values in
//! memory. A shared bottom row has Preview, Apply, Revert, Reset and a status
//! label. Preview, Apply, Revert and Reset act only on the current page. On
//! the Display page Preview shows the mode, palette ramp, size, scale and
//! fullscreen state for 10 seconds and then the kernel reverts them; Apply
//! applies that page and writes the volume file `settings`. A size presets
//! list fills the size fields from the host screen size. Revert restores the
//! saved values of the current page, and Reset puts the defaults into the
//! fields of the current page without applying them. The Apps page lists
//! installed apps, their manifest `perm` names and their answer in the
//! `permissions` file; Allow and Deny write that answer for the selected app.
//! The About page shows version and system facts from `info_text`.
//! The bottom row is hidden on the About page.

#![no_std]
#![no_main]

use sver_sdk::abi::draw::{self, gray};
use sver_sdk::abi::settings::{
    self, SETTINGS_MAX, SETTINGS_PATH, Settings, format_color_value, parse_color_value,
};
use sver_sdk::abi::syscall::{self, ERR_NO_FIT, is_error};
use sver_sdk::abi::ui::control_kind::{BUTTON, CHECKBOX, LABEL, LIST, RADIO, TEXT_FIELD};
use sver_sdk::abi::{DISPLAY_MODE_COLOR, DISPLAY_MODE_GRAY};
use sver_sdk::{DrawList, Event, LIST_WORDS, StaticCell, Window, entry};

entry!();

const WIN_W: u16 = 480;
const WIN_H: u16 = 320;
const PAGE_Y: u16 = 62;
const BAR_Y: u16 = WIN_H - 50;
const STATUS_Y: u16 = WIN_H - 24;
const MAX_PRESETS: usize = 8;
const FIELD_BUF: usize = 255;
const LIST_BYTES: usize = 4096;
const PERM_BYTES: usize = 4096;
const PERMISSIONS_PATH: &[u8] = b"permissions";
const MAX_THEMES: usize = 32;
const MAX_APP_ROWS: usize = 32;

// Shared controls.
const PAGE_DISPLAY_ID: u32 = 100;
const PAGE_THEME_ID: u32 = 101;
const PAGE_APPS_ID: u32 = 102;
const PAGE_ABOUT_ID: u32 = 103;
const HEADING_ID: u32 = 105;
const PREVIEW_ID: u32 = 10;
const KEEP_ID: u32 = 11;
const REVERT_ID: u32 = 12;
const RESET_ID: u32 = 13;
const STATUS_ID: u32 = 14;

// Display page controls.
const MODE_LABEL_ID: u32 = 20;
const GRAY_ID: u32 = 21;
const COLOR_ID: u32 = 22;
const MODE_GROUP: u32 = 1;
const DARK_LABEL_ID: u32 = 23;
const DARK_ID: u32 = 24;
const MID_LABEL_ID: u32 = 25;
const MID_ID: u32 = 26;
const LIGHT_LABEL_ID: u32 = 27;
const LIGHT_ID: u32 = 28;
const TEST_LABEL_ID: u32 = 29;
const SIZE_LABEL_ID: u32 = 30;
const WIDTH_ID: u32 = 31;
const X_LABEL_ID: u32 = 32;
const HEIGHT_ID: u32 = 33;
const SCALE_LABEL_ID: u32 = 34;
const SCALE_ID: u32 = 35;
const NOW_LABEL_ID: u32 = 36;
const FULLSCREEN_ID: u32 = 37;
const PRESETS_ID: u32 = 38;
const PRESETS_LABEL_ID: u32 = 39;

// Desktop & Theme page controls.
const THEME_LABEL_ID: u32 = 40;
const THEME_NOW_ID: u32 = 41;
const THEME_LIST_ID: u32 = 42;
const T_DESKTOP_LABEL_ID: u32 = 43;
const T_DESKTOP_ID: u32 = 44;
const T_BORDER_LABEL_ID: u32 = 45;
const T_BORDER_ID: u32 = 46;
const T_TITLE_H_LABEL_ID: u32 = 47;
const T_TITLE_H_ID: u32 = 48;
const T_TASK_H_LABEL_ID: u32 = 49;
const T_TASK_H_ID: u32 = 50;
const T_BORDER_ON_LABEL_ID: u32 = 51;
const T_BORDER_ON_ID: u32 = 52;
const T_BORDER_OFF_LABEL_ID: u32 = 53;
const T_BORDER_OFF_ID: u32 = 54;
const T_TITLE_ON_LABEL_ID: u32 = 55;
const T_TITLE_ON_ID: u32 = 56;
const T_TITLE_OFF_LABEL_ID: u32 = 57;
const T_TITLE_OFF_ID: u32 = 58;
const T_TITLE_FG_LABEL_ID: u32 = 59;
const T_TITLE_FG_ID: u32 = 60;
const T_TASKBAR_BG_LABEL_ID: u32 = 61;
const T_TASKBAR_BG_ID: u32 = 62;
const T_TASKBAR_FG_LABEL_ID: u32 = 63;
const T_TASKBAR_FG_ID: u32 = 64;
const T_CONTROL_BG_LABEL_ID: u32 = 65;
const T_CONTROL_BG_ID: u32 = 66;
const T_CONTROL_FG_LABEL_ID: u32 = 67;
const T_CONTROL_FG_ID: u32 = 68;

// Apps and About page controls.
const APPS_HINT_ID: u32 = 70;
const APPS_LIST_ID: u32 = 71;
const APPS_ALLOW_ID: u32 = 72;
const APPS_DENY_ID: u32 = 73;
const APPS_NETWORK_ID: u32 = 74;
const ABOUT_1_ID: u32 = 80;
const ABOUT_2_ID: u32 = 81;
const ABOUT_3_ID: u32 = 82;
const ABOUT_4_ID: u32 = 83;
const ABOUT_5_ID: u32 = 84;

const DISPLAY_IDS: [u32; 20] = [
    MODE_LABEL_ID,
    GRAY_ID,
    COLOR_ID,
    DARK_LABEL_ID,
    DARK_ID,
    MID_LABEL_ID,
    MID_ID,
    LIGHT_LABEL_ID,
    LIGHT_ID,
    TEST_LABEL_ID,
    SIZE_LABEL_ID,
    WIDTH_ID,
    X_LABEL_ID,
    HEIGHT_ID,
    SCALE_LABEL_ID,
    SCALE_ID,
    NOW_LABEL_ID,
    FULLSCREEN_ID,
    PRESETS_ID,
    PRESETS_LABEL_ID,
];

const THEME_IDS: [u32; 29] = [
    THEME_LABEL_ID,
    THEME_NOW_ID,
    THEME_LIST_ID,
    T_DESKTOP_LABEL_ID,
    T_DESKTOP_ID,
    T_BORDER_LABEL_ID,
    T_BORDER_ID,
    T_TITLE_H_LABEL_ID,
    T_TITLE_H_ID,
    T_TASK_H_LABEL_ID,
    T_TASK_H_ID,
    T_BORDER_ON_LABEL_ID,
    T_BORDER_ON_ID,
    T_BORDER_OFF_LABEL_ID,
    T_BORDER_OFF_ID,
    T_TITLE_ON_LABEL_ID,
    T_TITLE_ON_ID,
    T_TITLE_OFF_LABEL_ID,
    T_TITLE_OFF_ID,
    T_TITLE_FG_LABEL_ID,
    T_TITLE_FG_ID,
    T_TASKBAR_BG_LABEL_ID,
    T_TASKBAR_BG_ID,
    T_TASKBAR_FG_LABEL_ID,
    T_TASKBAR_FG_ID,
    T_CONTROL_BG_LABEL_ID,
    T_CONTROL_BG_ID,
    T_CONTROL_FG_LABEL_ID,
    T_CONTROL_FG_ID,
];

const APPS_IDS: [u32; 5] = [
    APPS_HINT_ID,
    APPS_LIST_ID,
    APPS_ALLOW_ID,
    APPS_DENY_ID,
    APPS_NETWORK_ID,
];
const ABOUT_IDS: [u32; 5] = [ABOUT_1_ID, ABOUT_2_ID, ABOUT_3_ID, ABOUT_4_ID, ABOUT_5_ID];

const STRIP_X: i32 = 12;
const STRIP_Y: i32 = PAGE_Y as i32 + 126;
const STRIP_BAND_W: i32 = 16;
const STRIP_H: u32 = 14;
const SWATCH_X: i32 = 340;
const SWATCH_Y: i32 = PAGE_Y as i32 + 126;
const SWATCH_W: u32 = 16;
const SWATCH_H: u32 = 16;
const SWATCH_GAP: i32 = 4;
const SWATCH_COLORS: [u32; 6] = [0xff0000, 0xffff00, 0x00ff00, 0x00ffff, 0x0000ff, 0xff00ff];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Display,
    Theme,
    Apps,
    About,
}

impl Page {
    fn title(self) -> &'static [u8] {
        match self {
            Page::Display => b"Display",
            Page::Theme => b"Desktop & Theme",
            Page::Apps => b"Apps",
            Page::About => b"About",
        }
    }
}

struct App {
    page: Page,
    saved: Settings,
    pending: Settings,
    presets: [(u32, u32, u32, bool); MAX_PRESETS],
    preset_count: usize,
    themes: [[u8; settings::THEME_NAME_MAX]; MAX_THEMES],
    theme_lens: [usize; MAX_THEMES],
    theme_count: usize,
    app_ids: [[u8; 64]; MAX_APP_ROWS],
    app_id_lens: [usize; MAX_APP_ROWS],
    app_bits: [u32; MAX_APP_ROWS],
    app_trusted: [bool; MAX_APP_ROWS],
    app_count: usize,
    app_selected: Option<usize>,
}

impl App {
    const fn new() -> Self {
        Self {
            page: Page::Display,
            saved: Settings::default(),
            pending: Settings::default(),
            presets: [(0, 0, 1, false); MAX_PRESETS],
            preset_count: 0,
            themes: [[0; settings::THEME_NAME_MAX]; MAX_THEMES],
            theme_lens: [0; MAX_THEMES],
            theme_count: 0,
            app_ids: [[0; 64]; MAX_APP_ROWS],
            app_id_lens: [0; MAX_APP_ROWS],
            app_bits: [0; MAX_APP_ROWS],
            app_trusted: [false; MAX_APP_ROWS],
            app_count: 0,
            app_selected: None,
        }
    }
}

static APP: StaticCell<App> = StaticCell::new(App::new());
static RAW_BUF: StaticCell<[u8; LIST_BYTES]> = StaticCell::new([0; LIST_BYTES]);
static LIST_BUF: StaticCell<[u32; LIST_WORDS]> = StaticCell::new([0; LIST_WORDS]);
static PERM_READ: StaticCell<[u8; PERM_BYTES]> = StaticCell::new([0; PERM_BYTES]);
static PERM_WRITE: StaticCell<[u8; PERM_BYTES]> = StaticCell::new([0; PERM_BYTES]);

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

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn set_status(window: &Window, message: &[u8]) {
    let _ = window.control_set_text(STATUS_ID, message);
}

fn show_number(window: &Window, id: u32, value: u32) {
    let mut digits = [0u8; 10];
    let len = settings::format_u32(value, &mut digits);
    let _ = window.control_set_text(id, &digits[..len]);
}

fn show_color_hex(window: &Window, id: u32, rgb: u32) {
    let mut hex = [0u8; 6];
    settings::format_hex_color(rgb, &mut hex);
    let _ = window.control_set_text(id, &hex);
}

fn show_color_value(window: &Window, id: u32, color: u32) {
    let mut text = [0u8; 10];
    let len = format_color_value(color, &mut text);
    let _ = window.control_set_text(id, &text[..len]);
}

fn show_mode(window: &Window, mode: u32) {
    if mode == DISPLAY_MODE_COLOR {
        let _ = window.control_set_checked(COLOR_ID, true);
        let _ = window.control_set_checked(GRAY_ID, false);
    } else {
        let _ = window.control_set_checked(GRAY_ID, true);
        let _ = window.control_set_checked(COLOR_ID, false);
    }
}

fn show_theme_now(window: &Window, pending: &Settings) {
    let mut buf = [0u8; 96];
    buf[..7].copy_from_slice(b"Theme: ");
    let mut len = 7usize;
    let name = pending.theme_name();
    if name.is_empty() {
        buf[len..len + 4].copy_from_slice(b"none");
        len += 4;
    } else {
        let count = name.len().min(buf.len() - len);
        buf[len..len + count].copy_from_slice(&name[..count]);
        len += count;
    }
    let _ = window.control_set_text(THEME_NOW_ID, &buf[..len]);
}

fn show_display(window: &Window, pending: &Settings) {
    show_mode(window, pending.mode);
    show_color_hex(window, DARK_ID, pending.dark);
    match pending.mid {
        Some(mid) => show_color_hex(window, MID_ID, mid),
        None => {
            let _ = window.control_set_text(MID_ID, b"");
        }
    }
    show_color_hex(window, LIGHT_ID, pending.light);
    show_number(window, WIDTH_ID, pending.width);
    show_number(window, HEIGHT_ID, pending.height);
    show_number(window, SCALE_ID, pending.scale);
    let _ = window.control_set_checked(FULLSCREEN_ID, pending.fullscreen);
}

fn show_theme_fields(window: &Window, pending: &Settings) {
    show_color_value(window, T_DESKTOP_ID, pending.theme.desktop);
    show_number(window, T_BORDER_ID, pending.theme.border_w);
    show_number(window, T_TITLE_H_ID, pending.theme.title_h);
    show_number(window, T_TASK_H_ID, pending.theme.taskbar_h);
    show_color_value(window, T_BORDER_ON_ID, pending.theme.border_on);
    show_color_value(window, T_BORDER_OFF_ID, pending.theme.border_off);
    show_color_value(window, T_TITLE_ON_ID, pending.theme.title_on);
    show_color_value(window, T_TITLE_OFF_ID, pending.theme.title_off);
    show_color_value(window, T_TITLE_FG_ID, pending.theme.title_fg);
    show_color_value(window, T_TASKBAR_BG_ID, pending.theme.taskbar_bg);
    show_color_value(window, T_TASKBAR_FG_ID, pending.theme.taskbar_fg);
    show_color_value(window, T_CONTROL_BG_ID, pending.theme.control_bg);
    show_color_value(window, T_CONTROL_FG_ID, pending.theme.control_fg);
    show_theme_now(window, pending);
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
    let _ = window.control_set_text(NOW_LABEL_ID, &buf[..len]);
}

/// Ask the host for one number from `info_text`, or `None`.
fn host_number(name: &[u8]) -> Option<u32> {
    let mut buf = [0u8; 64];
    let text = query(name, &mut buf);
    settings::parse_u32(text)
}

fn host_fullscreen() -> bool {
    host_number(b"host.fullscreen").unwrap_or(0) != 0
}

/// Fill the preset list from the host screen size. Fullscreen presets use the
/// screen size divided by the scale; Window 75% presets use 75% of the screen
/// size divided by the scale. A preset shows only when the guest size is at
/// least 640x360.
fn build_presets(app: &mut App) {
    app.preset_count = 0;
    let screen_w = host_number(b"host.width").unwrap_or(0);
    let screen_h = host_number(b"host.height").unwrap_or(0);
    if screen_w == 0 || screen_h == 0 {
        return;
    }
    for &(fullscreen, percent) in &[(true, 100u32), (false, 75u32)] {
        for scale in 1..=4u32 {
            let width = (screen_w * percent / 100) / scale;
            let height = (screen_h * percent / 100) / scale;
            if width < settings::MIN_WIDTH
                || height < settings::MIN_HEIGHT
                || width > settings::MAX_WIDTH
                || height > settings::MAX_HEIGHT
                || app.preset_count >= MAX_PRESETS
            {
                continue;
            }
            app.presets[app.preset_count] = (width, height, scale, fullscreen);
            app.preset_count += 1;
        }
    }
}

fn push_decimal(dst: &mut [u8], len: &mut usize, value: u32) {
    let mut digits = [0u8; 10];
    let count = settings::format_u32(value, &mut digits);
    push_bytes(dst, len, &digits[..count]);
}

fn show_presets(window: &Window, app: &App) {
    let _ = window.control_list_clear(PRESETS_ID);
    for index in 0..app.preset_count {
        let (width, height, scale, fullscreen) = app.presets[index];
        let mut buf = [0u8; 64];
        let mut len = 0usize;
        if fullscreen {
            push_bytes(&mut buf, &mut len, b"Fullscreen ");
        } else {
            push_bytes(&mut buf, &mut len, b"Window 75% ");
        }
        push_decimal(&mut buf, &mut len, scale);
        push_bytes(&mut buf, &mut len, b"x - ");
        push_decimal(&mut buf, &mut len, width);
        push_bytes(&mut buf, &mut len, b"x");
        push_decimal(&mut buf, &mut len, height);
        let _ = window.control_list_add(PRESETS_ID, &buf[..len]);
    }
}

fn create_bottom_bar(window: &Window) {
    let _ = window.control_set(BUTTON, PREVIEW_ID, 12, BAR_Y, 64, 20, b"Preview");
    let _ = window.control_set(BUTTON, KEEP_ID, 84, BAR_Y, 56, 20, b"Apply");
    let _ = window.control_set(BUTTON, REVERT_ID, 148, BAR_Y, 64, 20, b"Revert");
    let _ = window.control_set(BUTTON, RESET_ID, 220, BAR_Y, 56, 20, b"Reset");
    let _ = window.control_set(LABEL, STATUS_ID, 12, STATUS_Y, 456, 16, b"");
}

fn remove_bottom_bar(window: &Window) {
    for id in [PREVIEW_ID, KEEP_ID, REVERT_ID, RESET_ID, STATUS_ID] {
        let _ = window.control_remove(id);
    }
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
    settings::parse_hex_color(trim(&buf[..count]))
}

fn field_color_value(window: &Window, id: u32) -> Option<u32> {
    let mut buf = [0u8; FIELD_BUF];
    let count = field_text(window, id, &mut buf)?;
    parse_color_value(trim(&buf[..count]))
}

fn field_number(window: &Window, id: u32) -> Option<u32> {
    let mut buf = [0u8; FIELD_BUF];
    let count = field_text(window, id, &mut buf)?;
    settings::parse_u32(trim(&buf[..count]))
}

/// Read the Display page fields into `pending`. Returns a message for a bad
/// field and leaves `pending` unchanged.
fn read_display(window: &Window, pending: &mut Settings) -> Result<(), &'static [u8]> {
    const BAD_COLOR: &[u8] = b"bad color (use RRGGBB)";
    let dark = field_color(window, DARK_ID).ok_or(BAD_COLOR)?;
    let light = field_color(window, LIGHT_ID).ok_or(BAD_COLOR)?;
    let mut buf = [0u8; FIELD_BUF];
    let count = field_text(window, MID_ID, &mut buf).ok_or(BAD_COLOR)?;
    let mid_text = trim(&buf[..count]);
    let mid = if mid_text.is_empty() {
        None
    } else {
        Some(settings::parse_hex_color(mid_text).ok_or(BAD_COLOR)?)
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
    let mut next = *pending;
    next.dark = dark;
    next.mid = mid;
    next.light = light;
    next.width = width;
    next.height = height;
    next.scale = scale;
    *pending = next;
    Ok(())
}

/// Read the Desktop & Theme page fields into `pending`. Returns a message for
/// a bad field and leaves `pending` unchanged.
fn read_theme(window: &Window, pending: &mut Settings) -> Result<(), &'static [u8]> {
    const BAD_COLOR: &[u8] = b"bad color (use 0..15 or RRGGBB)";
    const BAD_BORDER: &[u8] = b"bad border width (use 0..4)";
    const BAD_TITLE: &[u8] = b"bad title height (use 16..48)";
    const BAD_TASKBAR: &[u8] = b"bad task bar height (use 16..48)";
    let desktop = field_color_value(window, T_DESKTOP_ID).ok_or(BAD_COLOR)?;
    let border_w = field_number(window, T_BORDER_ID).unwrap_or(u32::MAX);
    if !(settings::MIN_BORDER_W..=settings::MAX_BORDER_W).contains(&border_w) {
        return Err(BAD_BORDER);
    }
    let title_h = field_number(window, T_TITLE_H_ID).unwrap_or(u32::MAX);
    if !(settings::MIN_TITLE_H..=settings::MAX_TITLE_H).contains(&title_h) {
        return Err(BAD_TITLE);
    }
    let taskbar_h = field_number(window, T_TASK_H_ID).unwrap_or(u32::MAX);
    if !(settings::MIN_TASKBAR_H..=settings::MAX_TASKBAR_H).contains(&taskbar_h) {
        return Err(BAD_TASKBAR);
    }
    let border_on = field_color_value(window, T_BORDER_ON_ID).ok_or(BAD_COLOR)?;
    let border_off = field_color_value(window, T_BORDER_OFF_ID).ok_or(BAD_COLOR)?;
    let title_on = field_color_value(window, T_TITLE_ON_ID).ok_or(BAD_COLOR)?;
    let title_off = field_color_value(window, T_TITLE_OFF_ID).ok_or(BAD_COLOR)?;
    let title_fg = field_color_value(window, T_TITLE_FG_ID).ok_or(BAD_COLOR)?;
    let taskbar_bg = field_color_value(window, T_TASKBAR_BG_ID).ok_or(BAD_COLOR)?;
    let taskbar_fg = field_color_value(window, T_TASKBAR_FG_ID).ok_or(BAD_COLOR)?;
    let control_bg = field_color_value(window, T_CONTROL_BG_ID).ok_or(BAD_COLOR)?;
    let control_fg = field_color_value(window, T_CONTROL_FG_ID).ok_or(BAD_COLOR)?;
    let mut next = *pending;
    next.theme.desktop = desktop;
    next.theme.border_w = border_w;
    next.theme.title_h = title_h;
    next.theme.taskbar_h = taskbar_h;
    next.theme.border_on = border_on;
    next.theme.border_off = border_off;
    next.theme.title_on = title_on;
    next.theme.title_off = title_off;
    next.theme.title_fg = title_fg;
    next.theme.taskbar_bg = taskbar_bg;
    next.theme.taskbar_fg = taskbar_fg;
    next.theme.control_bg = control_bg;
    next.theme.control_fg = control_fg;
    *pending = next;
    Ok(())
}

fn read_file(path: &[u8], buf: &mut [u8]) -> Option<usize> {
    let mut stat = [0u8; 8];
    if syscall::file_stat(path, &mut stat) != 0 {
        return None;
    }
    let kind = read_u32(&stat, 0);
    let size = read_u32(&stat, 4) as usize;
    if kind != 1 || size > buf.len() {
        return None;
    }
    let fd = syscall::file_open(path, false);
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
    Some(total)
}

fn load_settings() -> Option<Settings> {
    let mut buf = [0u8; SETTINGS_MAX];
    let len = read_file(SETTINGS_PATH, &mut buf)?;
    settings::parse(&buf[..len])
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

/// Redraw the window background. On the Display page it also draws the
/// 16-band palette strip and the fixed RGB swatches. In color mode the strip
/// shows the pending palette directly; in gray mode it shows gray levels so
/// the screen ramp (saved or previewed) supplies the colors. The swatches
/// always use direct RGB.
fn render(list: &mut DrawList, handle: u32, app: &App, mode: u32) {
    list.begin(handle);
    list.fill(0, 0, WIN_W as u32, WIN_H as u32, gray(15));
    if app.page == Page::Display {
        let ramp = app.pending.ramp();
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
    }
    if list.submit().is_err() {
        syscall::exit(1);
    }
}

fn remove_page_controls(window: &Window, page: Page) {
    let ids: &[u32] = match page {
        Page::Display => &DISPLAY_IDS,
        Page::Theme => &THEME_IDS,
        Page::Apps => &APPS_IDS,
        Page::About => &ABOUT_IDS,
    };
    for &id in ids {
        let _ = window.control_remove(id);
    }
}

fn create_display_page(window: &Window, app: &mut App) {
    build_presets(app);
    let y = PAGE_Y;
    let _ = window.control_set(LABEL, MODE_LABEL_ID, 12, y + 2, 120, 16, b"Screen mode");
    let _ = window.control_set(RADIO, GRAY_ID, 12, y + 20, 64, 16, b"Gray");
    let _ = window.control_set(RADIO, COLOR_ID, 84, y + 20, 64, 16, b"Color");
    let _ = window.control_set_group(GRAY_ID, MODE_GROUP);
    let _ = window.control_set_group(COLOR_ID, MODE_GROUP);
    let _ = window.control_set(LABEL, DARK_LABEL_ID, 12, y + 44, 36, 16, b"Dark");
    let _ = window.control_set(TEXT_FIELD, DARK_ID, 58, y + 42, 94, 18, b"");
    let _ = window.control_set(LABEL, MID_LABEL_ID, 12, y + 66, 36, 16, b"Mid");
    let _ = window.control_set(TEXT_FIELD, MID_ID, 58, y + 64, 94, 18, b"");
    let _ = window.control_set(LABEL, LIGHT_LABEL_ID, 12, y + 88, 40, 16, b"Light");
    let _ = window.control_set(TEXT_FIELD, LIGHT_ID, 58, y + 86, 94, 18, b"");
    let _ = window.control_set(LABEL, PRESETS_LABEL_ID, 176, y + 2, 200, 16, b"Size presets");
    let _ = window.control_set(LIST, PRESETS_ID, 176, y + 20, 292, 100, b"");
    show_presets(window, app);
    let _ = window.control_set(LABEL, TEST_LABEL_ID, 272, y + 127, 64, 16, b"Colors");
    let _ = window.control_set(LABEL, SIZE_LABEL_ID, 12, y + 150, 32, 16, b"Size");
    let _ = window.control_set(TEXT_FIELD, WIDTH_ID, 46, y + 146, 48, 18, b"");
    let _ = window.control_set(LABEL, X_LABEL_ID, 98, y + 150, 10, 16, b"x");
    let _ = window.control_set(TEXT_FIELD, HEIGHT_ID, 110, y + 146, 48, 18, b"");
    let _ = window.control_set(LABEL, SCALE_LABEL_ID, 164, y + 150, 40, 16, b"Scale");
    let _ = window.control_set(TEXT_FIELD, SCALE_ID, 206, y + 146, 32, 18, b"");
    let _ = window.control_set(CHECKBOX, FULLSCREEN_ID, 252, y + 146, 110, 20, b"Fullscreen");
    let _ = window.control_set(LABEL, NOW_LABEL_ID, 12, y + 172, 240, 16, b"");
    show_display(window, &app.pending);
    show_active(window);
}

fn refresh_themes(app: &mut App, raw: &mut [u8; LIST_BYTES]) {
    app.theme_count = 0;
    let result = syscall::file_list(b"themes", raw);
    if is_error(result) {
        return;
    }
    let raw_len = result as usize;
    let mut offset = 0usize;
    while offset + 12 <= raw_len {
        let name_len = read_u32(raw, offset) as usize;
        let kind = read_u32(raw, offset + 4);
        let record = 12 + (name_len + 3) / 4 * 4;
        if name_len == 0 || offset + record > raw_len {
            break;
        }
        let name = &raw[offset + 12..offset + 12 + name_len];
        offset += record;
        if kind != 2 || name.len() > settings::THEME_NAME_MAX {
            continue;
        }
        if !settings::valid_theme_name(name) {
            continue;
        }
        if app.theme_count >= MAX_THEMES {
            break;
        }
        let index = app.theme_count;
        app.themes[index][..name.len()].copy_from_slice(name);
        app.theme_lens[index] = name.len();
        app.theme_count += 1;
    }
}

fn create_theme_page(window: &Window, app: &mut App, raw: &mut [u8; LIST_BYTES]) {
    refresh_themes(app, raw);
    let y = PAGE_Y;
    let _ = window.control_set(LABEL, THEME_LABEL_ID, 12, y + 2, 120, 16, b"Theme folder");
    let _ = window.control_set(LABEL, THEME_NOW_ID, 176, y + 2, 252, 16, b"");
    let _ = window.control_set(LIST, THEME_LIST_ID, 12, y + 20, 150, 84, b"");
    let _ = window.control_list_add(THEME_LIST_ID, b"(none)");
    for index in 0..app.theme_count {
        let len = app.theme_lens[index];
        let _ = window.control_list_add(THEME_LIST_ID, &app.themes[index][..len]);
    }
    let label_x = 176u16;
    let field_x = 264u16;
    let _ = window.control_set(
        LABEL,
        T_DESKTOP_LABEL_ID,
        label_x,
        y + 20,
        80,
        16,
        b"Desktop",
    );
    let _ = window.control_set(TEXT_FIELD, T_DESKTOP_ID, field_x, y + 18, 72, 18, b"");
    let _ = window.control_set(LABEL, T_BORDER_LABEL_ID, label_x, y + 42, 80, 16, b"Border");
    let _ = window.control_set(TEXT_FIELD, T_BORDER_ID, field_x, y + 40, 72, 18, b"");
    let _ = window.control_set(
        LABEL,
        T_TITLE_H_LABEL_ID,
        label_x,
        y + 64,
        80,
        16,
        b"Title bar",
    );
    let _ = window.control_set(TEXT_FIELD, T_TITLE_H_ID, field_x, y + 62, 72, 18, b"");
    let _ = window.control_set(
        LABEL,
        T_TASK_H_LABEL_ID,
        label_x,
        y + 86,
        80,
        16,
        b"Task bar",
    );
    let _ = window.control_set(TEXT_FIELD, T_TASK_H_ID, field_x, y + 84, 72, 18, b"");
    let colors: [(u32, u32, &[u8], u16, u16); 9] = [
        (
            T_BORDER_ON_LABEL_ID,
            T_BORDER_ON_ID,
            b"Border on",
            12,
            y + 106,
        ),
        (
            T_BORDER_OFF_LABEL_ID,
            T_BORDER_OFF_ID,
            b"Border off",
            156,
            y + 106,
        ),
        (
            T_TITLE_ON_LABEL_ID,
            T_TITLE_ON_ID,
            b"Title on",
            300,
            y + 106,
        ),
        (
            T_TITLE_OFF_LABEL_ID,
            T_TITLE_OFF_ID,
            b"Title off",
            12,
            y + 130,
        ),
        (
            T_TITLE_FG_LABEL_ID,
            T_TITLE_FG_ID,
            b"Title fg",
            156,
            y + 130,
        ),
        (
            T_TASKBAR_BG_LABEL_ID,
            T_TASKBAR_BG_ID,
            b"Task bg",
            300,
            y + 130,
        ),
        (
            T_TASKBAR_FG_LABEL_ID,
            T_TASKBAR_FG_ID,
            b"Task fg",
            12,
            y + 154,
        ),
        (
            T_CONTROL_BG_LABEL_ID,
            T_CONTROL_BG_ID,
            b"Ctrl bg",
            156,
            y + 154,
        ),
        (
            T_CONTROL_FG_LABEL_ID,
            T_CONTROL_FG_ID,
            b"Ctrl fg",
            300,
            y + 154,
        ),
    ];
    for (label_id, field_id, label, x, row) in colors {
        let _ = window.control_set(LABEL, label_id, x, row, 76, 16, label);
        let _ = window.control_set(
            TEXT_FIELD,
            field_id,
            x + 78,
            row.saturating_sub(2),
            58,
            18,
            b"",
        );
    }
    show_theme_fields(window, &app.pending);
}

/// Append bytes up to the buffer length.
fn push_bytes(dst: &mut [u8], len: &mut usize, src: &[u8]) {
    let room = dst.len().saturating_sub(*len);
    let count = src.len().min(room);
    dst[*len..*len + count].copy_from_slice(&src[..count]);
    *len += count;
}

/// Longest prefix of `bytes` up to `max` bytes that ends on a UTF-8 boundary.
fn truncate_utf8(bytes: &[u8], max: usize) -> &[u8] {
    let mut end = bytes.len().min(max);
    while end > 0 && end < bytes.len() && (bytes[end] & 0xc0) == 0x80 {
        end -= 1;
    }
    &bytes[..end]
}

fn manifest_value<'a>(text: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    for line in text.split(|&byte| byte == b'\n') {
        let line = trim(line);
        let Some(eq) = line.iter().position(|&byte| byte == b'=') else {
            continue;
        };
        if trim(&line[..eq]) == key {
            return Some(trim(&line[eq + 1..]));
        }
    }
    None
}

/// Capability bit of one name, or `None` for an unknown name.
fn perm_bit(name: &[u8]) -> Option<u32> {
    match name {
        b"files" => Some(1),
        b"share" => Some(2),
        b"clipboard" => Some(4),
        b"network" => Some(8),
        b"sound" => Some(16),
        b"install" => Some(32),
        _ => None,
    }
}

/// Parse a comma-separated permission list. An empty list gives 0; a bad
/// name gives `None`.
fn perm_bits(text: &[u8]) -> Option<u32> {
    let text = trim(text);
    if text.is_empty() {
        return Some(0);
    }
    let mut bits = 0u32;
    for name in text.split(|&byte| byte == b',') {
        bits |= perm_bit(trim(name))?;
    }
    Some(bits)
}

/// Write the comma-separated permission names of `bits` into `out`.
fn perm_names(bits: u32, out: &mut [u8]) -> usize {
    const NAMES: [&[u8]; 6] = [
        b"files",
        b"share",
        b"clipboard",
        b"network",
        b"sound",
        b"install",
    ];
    let mut len = 0usize;
    for (index, &name) in NAMES.iter().enumerate() {
        if bits & (1 << index) == 0 {
            continue;
        }
        if len > 0 && len < out.len() {
            out[len] = b',';
            len += 1;
        }
        let count = name.len().min(out.len().saturating_sub(len));
        out[len..len + count].copy_from_slice(&name[..count]);
        len += count;
    }
    len
}

/// True when `id` is a trusted stock app id. Trusted apps need no answer.
fn trusted_app(id: &[u8]) -> bool {
    matches!(
        id,
        b"balls"
            | b"breakout"
            | b"controls"
            | b"draw"
            | b"editor"
            | b"files"
            | b"monitor"
            | b"settings"
            | b"shell"
            | b"theme-edit"
    )
}

/// Answer bits for `id` in the permissions text, or `None` when the id has
/// no line.
fn answer_in(text: &[u8], id: &[u8]) -> Option<u32> {
    for line in text.split(|&byte| byte == b'\n') {
        let line = trim(line);
        if line.is_empty() {
            continue;
        }
        let Some(eq) = line.iter().position(|&byte| byte == b'=') else {
            continue;
        };
        if trim(&line[..eq]) == id {
            return Some(perm_bits(&line[eq + 1..]).unwrap_or(0));
        }
    }
    None
}

/// Write the `permissions` file with a new answer for app `id`: keep every
/// other line, drop old lines for `id` and add one new line with `bits`.
fn save_permissions_answer(id: &[u8], bits: u32) -> bool {
    let read = unsafe { &mut *PERM_READ.get() };
    let write = unsafe { &mut *PERM_WRITE.get() };
    let old_len = read_file(PERMISSIONS_PATH, read).unwrap_or(0);
    let old = &read[..old_len];
    let mut len = 0usize;
    for line in old.split(|&byte| byte == b'\n') {
        let line = trim(line);
        if line.is_empty() {
            continue;
        }
        let Some(eq) = line.iter().position(|&byte| byte == b'=') else {
            continue;
        };
        if trim(&line[..eq]) == id {
            continue;
        }
        if len + line.len() + 1 > write.len() {
            return false;
        }
        push_bytes(write, &mut len, line);
        write[len] = b'\n';
        len += 1;
    }
    let mut names = [0u8; 64];
    let names_len = perm_names(bits, &mut names);
    if len + id.len() + 2 + names_len > write.len() {
        return false;
    }
    push_bytes(write, &mut len, id);
    push_bytes(write, &mut len, b"=");
    push_bytes(write, &mut len, &names[..names_len]);
    write[len] = b'\n';
    len += 1;
    if syscall::file_create(PERMISSIONS_PATH) != 0 {
        return false;
    }
    let fd = syscall::file_open(PERMISSIONS_PATH, true);
    if is_error(fd) {
        return false;
    }
    let mut offset = 0usize;
    while offset < len {
        let count = syscall::file_write(fd, &write[offset..len]);
        if is_error(count) || count == 0 {
            let _ = syscall::file_close(fd);
            return false;
        }
        offset += count as usize;
    }
    syscall::file_close(fd) == 0
}

/// Fill the Apps list from the saved app rows and the `permissions` file.
fn refresh_apps_list(window: &Window, app: &App) {
    let _ = window.control_list_clear(APPS_LIST_ID);
    let read = unsafe { &mut *PERM_READ.get() };
    let text_len = read_file(PERMISSIONS_PATH, read).unwrap_or(0);
    let text = &read[..text_len];
    for index in 0..app.app_count {
        let id = &app.app_ids[index][..app.app_id_lens[index]];
        let mut item = [0u8; 256];
        let mut item_len = 0usize;
        push_bytes(&mut item, &mut item_len, id);
        push_bytes(&mut item, &mut item_len, b": asks ");
        if app.app_bits[index] == 0 {
            push_bytes(&mut item, &mut item_len, b"none");
        } else {
            let mut names = [0u8; 64];
            let names_len = perm_names(app.app_bits[index], &mut names);
            push_bytes(&mut item, &mut item_len, &names[..names_len]);
        }
        push_bytes(&mut item, &mut item_len, b"; ");
        if app.app_trusted[index] {
            push_bytes(&mut item, &mut item_len, b"trusted");
        } else {
            match answer_in(text, id) {
                None => push_bytes(&mut item, &mut item_len, b"no answer"),
                Some(0) => push_bytes(&mut item, &mut item_len, b"denied"),
                Some(bits) => {
                    let mut names = [0u8; 64];
                    let names_len = perm_names(bits, &mut names);
                    push_bytes(&mut item, &mut item_len, b"allowed ");
                    push_bytes(&mut item, &mut item_len, &names[..names_len]);
                }
            }
        }
        let _ = window.control_list_add(APPS_LIST_ID, truncate_utf8(&item[..item_len], 255));
    }
    if app.app_count == 0 {
        let _ = window.control_list_add(APPS_LIST_ID, b"(no apps)");
    }
}

fn create_apps_page(window: &Window, app: &mut App, raw: &mut [u8; LIST_BYTES]) {
    app.app_count = 0;
    app.app_selected = None;
    let _ = window.control_set(
        LABEL,
        APPS_HINT_ID,
        12,
        PAGE_Y + 2,
        416,
        16,
        b"Select an app, then Allow or Deny its permissions",
    );
    let _ = window.control_set(LIST, APPS_LIST_ID, 12, PAGE_Y + 22, 416, 130, b"");
    let _ = window.control_set(BUTTON, APPS_ALLOW_ID, 12, PAGE_Y + 158, 64, 20, b"Allow");
    let _ = window.control_set(BUTTON, APPS_DENY_ID, 84, PAGE_Y + 158, 64, 20, b"Deny");
    let _ = window.control_set(
        CHECKBOX,
        APPS_NETWORK_ID,
        160,
        PAGE_Y + 158,
        260,
        20,
        b"Allow network access (all apps)",
    );
    let _ = window.control_set_checked(APPS_NETWORK_ID, app.pending.network);
    let result = syscall::file_list(b"apps", raw);
    if is_error(result) {
        let _ = window.control_list_add(APPS_LIST_ID, b"(cannot list apps)");
        return;
    }
    let raw_len = result as usize;
    let mut offset = 0usize;
    while offset + 12 <= raw_len {
        let name_len = read_u32(raw, offset) as usize;
        let kind = read_u32(raw, offset + 4);
        let record = 12 + (name_len + 3) / 4 * 4;
        if name_len == 0 || offset + record > raw_len {
            break;
        }
        let name = &raw[offset + 12..offset + 12 + name_len];
        offset += record;
        if kind != 2 || name.len() > 64 {
            continue;
        }
        if app.app_count >= MAX_APP_ROWS {
            break;
        }
        let mut path = [0u8; 128];
        let mut path_len = 0usize;
        push_bytes(&mut path, &mut path_len, b"apps/");
        push_bytes(&mut path, &mut path_len, name);
        push_bytes(&mut path, &mut path_len, b"/manifest");
        let mut manifest = [0u8; 512];
        let manifest_len = read_file(&path[..path_len], &mut manifest).unwrap_or(0);
        let text = &manifest[..manifest_len];
        let perm = manifest_value(text, b"perm")
            .and_then(perm_bits)
            .unwrap_or(0);
        let index = app.app_count;
        let len = name.len().min(64);
        app.app_ids[index][..len].copy_from_slice(&name[..len]);
        app.app_id_lens[index] = len;
        app.app_bits[index] = perm;
        app.app_trusted[index] = trusted_app(name);
        app.app_count += 1;
    }
    // The host list starts on row 0, so that app is selected first.
    app.app_selected = if app.app_count > 0 { Some(0) } else { None };
    refresh_apps_list(window, app);
}

/// Store a permission answer for the selected app: Allow grants all bits in
/// its manifest `perm`, Deny stores an empty list.
fn answer_selected_app(window: &Window, app: &mut App, allow: bool) {
    let Some(index) = app.app_selected else {
        set_status(window, b"select an app first");
        return;
    };
    if index >= app.app_count {
        set_status(window, b"select an app first");
        return;
    }
    if app.app_trusted[index] {
        set_status(window, b"trusted app needs no answer");
        return;
    }
    let bits = if allow { app.app_bits[index] } else { 0 };
    if allow && bits == 0 {
        set_status(window, b"app asks for nothing");
        return;
    }
    let len = app.app_id_lens[index];
    let mut id = [0u8; 64];
    id[..len].copy_from_slice(&app.app_ids[index][..len]);
    if save_permissions_answer(&id[..len], bits) {
        refresh_apps_list(window, app);
        if allow {
            set_status(window, b"allowed");
        } else {
            set_status(window, b"denied");
        }
    } else {
        set_status(window, b"save failed");
    }
}

fn query<'a>(name: &[u8], out: &'a mut [u8; 64]) -> &'a [u8] {
    let len = syscall::info_text(name, out);
    if is_error(len) {
        b"?"
    } else {
        let len = (len as usize).min(out.len());
        &out[..len]
    }
}

fn set_about_line(window: &Window, id: u32, parts: &[&[u8]]) {
    let mut buf = [0u8; 160];
    let mut len = 0usize;
    for part in parts {
        push_bytes(&mut buf, &mut len, part);
    }
    let _ = window.control_set_text(id, &buf[..len]);
}

fn create_about_page(window: &Window) {
    let y = PAGE_Y;
    let _ = window.control_set(LABEL, ABOUT_1_ID, 12, y + 6, 416, 16, b"");
    let _ = window.control_set(LABEL, ABOUT_2_ID, 12, y + 28, 416, 16, b"");
    let _ = window.control_set(LABEL, ABOUT_3_ID, 12, y + 50, 416, 16, b"");
    let _ = window.control_set(LABEL, ABOUT_4_ID, 12, y + 72, 416, 16, b"");
    let _ = window.control_set(LABEL, ABOUT_5_ID, 12, y + 94, 416, 16, b"");
    let mut version_buf = [0u8; 64];
    let version = query(b"sver.version", &mut version_buf);
    set_about_line(window, ABOUT_1_ID, &[b"seVer version: ", version]);
    let mut width_buf = [0u8; 64];
    let mut height_buf = [0u8; 64];
    let mut scale_buf = [0u8; 64];
    let mut mode_buf = [0u8; 64];
    let width = query(b"screen.width", &mut width_buf);
    let height = query(b"screen.height", &mut height_buf);
    let scale = query(b"screen.scale", &mut scale_buf);
    let mode = query(b"screen.mode", &mut mode_buf);
    set_about_line(
        window,
        ABOUT_2_ID,
        &[
            b"Screen: ",
            width,
            b"x",
            height,
            b" x",
            scale,
            b" (",
            mode,
            b")",
        ],
    );
    let mut ram_buf = [0u8; 64];
    let ram = query(b"ram.total", &mut ram_buf);
    set_about_line(window, ABOUT_3_ID, &[b"RAM: ", ram, b" bytes"]);
    let mut procs_buf = [0u8; 64];
    let procs = query(b"process.max", &mut procs_buf);
    set_about_line(window, ABOUT_4_ID, &[b"Process slots: ", procs]);
    let mut host_w_buf = [0u8; 64];
    let mut host_h_buf = [0u8; 64];
    let host_w = query(b"host.width", &mut host_w_buf);
    let host_h = query(b"host.height", &mut host_h_buf);
    set_about_line(
        window,
        ABOUT_5_ID,
        &[b"Host screen: ", host_w, b"x", host_h],
    );
}

fn create_page(window: &Window, app: &mut App, raw: &mut [u8; LIST_BYTES]) {
    match app.page {
        Page::Display => create_display_page(window, app),
        Page::Theme => create_theme_page(window, app, raw),
        Page::Apps => create_apps_page(window, app, raw),
        Page::About => create_about_page(window),
    }
    let _ = window.control_set_text(HEADING_ID, app.page.title());
}

fn select_theme(window: &Window, app: &mut App, index: u32) {
    if index == 0 {
        let _ = app.pending.set_theme_name(b"");
    } else {
        let position = (index - 1) as usize;
        if position < app.theme_count {
            let len = app.theme_lens[position];
            let mut name = [0u8; settings::THEME_NAME_MAX];
            name[..len].copy_from_slice(&app.themes[position][..len]);
            let _ = app.pending.set_theme_name(&name[..len]);
        }
    }
    show_theme_now(window, &app.pending);
}

fn copy_display(dst: &mut Settings, src: &Settings) {
    dst.mode = src.mode;
    dst.dark = src.dark;
    dst.mid = src.mid;
    dst.light = src.light;
    dst.width = src.width;
    dst.height = src.height;
    dst.scale = src.scale;
    dst.fullscreen = src.fullscreen;
}

fn copy_theme(dst: &mut Settings, src: &Settings) {
    dst.theme = src.theme;
    dst.theme_name = src.theme_name;
    dst.theme_name_len = src.theme_name_len;
}

fn copy_apps(dst: &mut Settings, src: &Settings) {
    dst.network = src.network;
}

fn do_preview(window: &Window, app: &mut App) {
    match app.page {
        Page::Display => {
            if let Err(message) = read_display(window, &mut app.pending) {
                set_status(window, message);
                return;
            }
            let pending = app.pending;
            let ramp = pending.ramp();
            let result = syscall::display_preview(
                &ramp,
                pending.width,
                pending.height,
                pending.scale,
                pending.mode,
                pending.fullscreen,
            );
            if result == 0 {
                show_active(window);
                set_status(window, b"preview (reverts after 10 s)");
            } else if result == ERR_NO_FIT {
                set_status(window, b"does not fit on this screen");
            } else {
                set_status(window, b"preview failed");
            }
        }
        Page::Theme => {
            if let Err(message) = read_theme(window, &mut app.pending) {
                set_status(window, message);
                return;
            }
            let pending = app.pending;
            match window.theme_preview(&pending.theme.to_words(), pending.theme_name()) {
                Ok(()) => set_status(window, b"preview (reverts after 10 s)"),
                Err(_) => set_status(window, b"preview failed"),
            }
        }
        Page::Apps => set_status(window, b"nothing to preview"),
        Page::About => {}
    }
}

fn do_apply(window: &Window, app: &mut App) {
    match app.page {
        Page::Display => {
            if let Err(message) = read_display(window, &mut app.pending) {
                set_status(window, message);
                return;
            }
            let pending = app.pending;
            let geometry =
                syscall::display_set_geometry(pending.width, pending.height, pending.scale);
            if geometry == ERR_NO_FIT {
                set_status(window, b"does not fit on this screen");
                return;
            }
            if geometry != 0 {
                set_status(window, b"apply failed");
                return;
            }
            if syscall::display_set_fullscreen(pending.fullscreen) != 0 {
                set_status(window, b"apply failed");
                return;
            }
            let mode_result = syscall::display_set_mode(pending.mode);
            let ramp = pending.ramp();
            let ramp_result = syscall::display_set_ramp(&ramp);
            if mode_result == 0 && ramp_result == 0 {
                copy_display(&mut app.saved, &pending);
                show_active(window);
                if save_settings(&app.saved) {
                    set_status(window, b"saved");
                } else {
                    set_status(window, b"applied, save failed");
                }
            } else {
                set_status(window, b"apply failed");
            }
        }
        Page::Theme => {
            if let Err(message) = read_theme(window, &mut app.pending) {
                set_status(window, message);
                return;
            }
            let pending = app.pending;
            if window
                .theme_set(&pending.theme.to_words(), pending.theme_name())
                .is_ok()
            {
                copy_theme(&mut app.saved, &pending);
                if save_settings(&app.saved) {
                    set_status(window, b"saved");
                } else {
                    set_status(window, b"applied, save failed");
                }
            } else {
                set_status(window, b"apply failed");
            }
        }
        Page::Apps => {
            app.pending.network = window
                .control_get_checked(APPS_NETWORK_ID)
                .unwrap_or(app.pending.network);
            copy_apps(&mut app.saved, &app.pending);
            if save_settings(&app.saved) {
                set_status(window, b"saved");
            } else {
                set_status(window, b"save failed");
            }
        }
        Page::About => {}
    }
}

fn do_revert(window: &Window, app: &mut App) {
    let saved = app.saved;
    match app.page {
        Page::Display => {
            copy_display(&mut app.pending, &saved);
            let _ = syscall::display_set_geometry(saved.width, saved.height, saved.scale);
            let _ = syscall::display_set_fullscreen(saved.fullscreen);
            let _ = syscall::display_set_mode(saved.mode);
            let ramp = saved.ramp();
            let _ = syscall::display_set_ramp(&ramp);
            show_display(window, &app.pending);
            show_active(window);
            set_status(window, b"reverted");
        }
        Page::Theme => {
            copy_theme(&mut app.pending, &saved);
            let _ = window.theme_set(&saved.theme.to_words(), saved.theme_name());
            show_theme_fields(window, &app.pending);
            set_status(window, b"reverted");
        }
        Page::Apps => {
            copy_apps(&mut app.pending, &saved);
            let _ = window.control_set_checked(APPS_NETWORK_ID, app.pending.network);
            set_status(window, b"reverted");
        }
        Page::About => {}
    }
}

fn do_reset(window: &Window, app: &mut App) {
    let defaults = Settings::default();
    match app.page {
        Page::Display => {
            copy_display(&mut app.pending, &defaults);
            show_display(window, &app.pending);
        }
        Page::Theme => {
            copy_theme(&mut app.pending, &defaults);
            show_theme_fields(window, &app.pending);
        }
        Page::Apps => {
            copy_apps(&mut app.pending, &defaults);
            let _ = window.control_set_checked(APPS_NETWORK_ID, app.pending.network);
        }
        Page::About => {}
    }
    set_status(window, b"defaults (not applied)");
}

fn is_display_field(control: u32) -> bool {
    matches!(
        control,
        DARK_ID | MID_ID | LIGHT_ID | WIDTH_ID | HEIGHT_ID | SCALE_ID
    )
}

fn is_theme_field(control: u32) -> bool {
    matches!(
        control,
        T_DESKTOP_ID
            | T_BORDER_ID
            | T_TITLE_H_ID
            | T_TASK_H_ID
            | T_BORDER_ON_ID
            | T_BORDER_OFF_ID
            | T_TITLE_ON_ID
            | T_TITLE_OFF_ID
            | T_TITLE_FG_ID
            | T_TASKBAR_BG_ID
            | T_TASKBAR_FG_ID
            | T_CONTROL_BG_ID
            | T_CONTROL_FG_ID
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let app = unsafe { &mut *APP.get() };
    let raw = unsafe { &mut *RAW_BUF.get() };
    let mut list = DrawList::new(unsafe { &mut *LIST_BUF.get() });
    let window = match Window::create(WIN_W, WIN_H, b"Settings") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    let handle = window.handle();

    // Page buttons, heading and shared action bar.
    let _ = window.control_set(BUTTON, PAGE_DISPLAY_ID, 12, 8, 76, 20, b"Display");
    let _ = window.control_set(BUTTON, PAGE_THEME_ID, 92, 8, 140, 20, b"Desktop & Theme");
    let _ = window.control_set(BUTTON, PAGE_APPS_ID, 236, 8, 60, 20, b"Apps");
    let _ = window.control_set(BUTTON, PAGE_ABOUT_ID, 300, 8, 64, 20, b"About");
    let _ = window.control_set(LABEL, HEADING_ID, 12, 38, 300, 16, b"Display");
    create_bottom_bar(&window);

    let saved = load_settings().unwrap_or(Settings::default());
    app.saved = saved;
    app.pending = saved;
    app.pending.fullscreen = host_fullscreen();
    app.page = Page::Display;
    create_page(&window, app, raw);
    set_status(&window, b"ready");
    render(&mut list, handle, app, current_mode());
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
                    changed = true;
                    match control {
                        PAGE_DISPLAY_ID | PAGE_THEME_ID | PAGE_APPS_ID | PAGE_ABOUT_ID => {
                            let page = match control {
                                PAGE_THEME_ID => Page::Theme,
                                PAGE_APPS_ID => Page::Apps,
                                PAGE_ABOUT_ID => Page::About,
                                _ => Page::Display,
                            };
                            if page != app.page {
                                let old = app.page;
                                remove_page_controls(&window, old);
                                app.page = page;
                                if page == Page::About {
                                    remove_bottom_bar(&window);
                                } else if old == Page::About {
                                    create_bottom_bar(&window);
                                }
                                if page == Page::Display {
                                    app.pending.fullscreen = host_fullscreen();
                                }
                                create_page(&window, app, raw);
                                set_status(&window, b"ready");
                            }
                            redraw = true;
                        }
                        PREVIEW_ID => {
                            do_preview(&window, app);
                            redraw = true;
                        }
                        KEEP_ID => {
                            do_apply(&window, app);
                            redraw = true;
                        }
                        REVERT_ID => {
                            do_revert(&window, app);
                            redraw = true;
                        }
                        RESET_ID => {
                            do_reset(&window, app);
                            redraw = true;
                        }
                        APPS_ALLOW_ID => {
                            if app.page == Page::Apps {
                                answer_selected_app(&window, app, true);
                                redraw = true;
                            }
                        }
                        APPS_DENY_ID => {
                            if app.page == Page::Apps {
                                answer_selected_app(&window, app, false);
                                redraw = true;
                            }
                        }
                        _ => {}
                    }
                }
                Ok(Some(Event::Change { control, .. })) => {
                    if control == GRAY_ID || control == COLOR_ID {
                        app.pending.mode = if control == COLOR_ID {
                            DISPLAY_MODE_COLOR
                        } else {
                            DISPLAY_MODE_GRAY
                        };
                        show_mode(&window, app.pending.mode);
                        set_status(&window, b"mode not applied");
                        redraw = true;
                        changed = true;
                    } else if control == FULLSCREEN_ID {
                        app.pending.fullscreen = window
                            .control_get_checked(FULLSCREEN_ID)
                            .unwrap_or(false);
                        set_status(&window, b"changed (not applied)");
                        redraw = true;
                        changed = true;
                    } else if is_display_field(control) {
                        match read_display(&window, &mut app.pending) {
                            Ok(()) => set_status(&window, b"changed (not applied)"),
                            Err(message) => set_status(&window, message),
                        }
                        redraw = true;
                        changed = true;
                    } else if is_theme_field(control) {
                        match read_theme(&window, &mut app.pending) {
                            Ok(()) => set_status(&window, b"changed (not applied)"),
                            Err(message) => set_status(&window, message),
                        }
                        redraw = true;
                        changed = true;
                    } else if control == APPS_NETWORK_ID {
                        app.pending.network = window
                            .control_get_checked(APPS_NETWORK_ID)
                            .unwrap_or(false);
                        set_status(&window, b"network changed (not saved)");
                        redraw = true;
                        changed = true;
                    }
                }
                Ok(Some(Event::Select { control, data })) => {
                    if control == PRESETS_ID {
                        let index = data as usize;
                        if index < app.preset_count {
                            let (width, height, scale, fullscreen) = app.presets[index];
                            app.pending.width = width;
                            app.pending.height = height;
                            app.pending.scale = scale;
                            app.pending.fullscreen = fullscreen;
                            show_display(&window, &app.pending);
                            let mut msg = [0u8; 64];
                            let mut len = 0usize;
                            push_bytes(&mut msg, &mut len, b"preset ");
                            push_decimal(&mut msg, &mut len, width);
                            push_bytes(&mut msg, &mut len, b"x");
                            push_decimal(&mut msg, &mut len, height);
                            push_bytes(&mut msg, &mut len, b" at ");
                            push_decimal(&mut msg, &mut len, scale);
                            push_bytes(&mut msg, &mut len, b"x (not applied)");
                            set_status(&window, &msg[..len]);
                            redraw = true;
                            changed = true;
                        }
                    } else if control == THEME_LIST_ID {
                        select_theme(&window, app, data);
                        set_status(&window, b"theme changed (not applied)");
                        changed = true;
                    } else if control == APPS_LIST_ID {
                        let index = data as usize;
                        if index < app.app_count {
                            app.app_selected = Some(index);
                            let mut message = [0u8; 96];
                            let mut message_len = 0usize;
                            push_bytes(&mut message, &mut message_len, b"selected ");
                            let len = app.app_id_lens[index];
                            push_bytes(&mut message, &mut message_len, &app.app_ids[index][..len]);
                            set_status(&window, &message[..message_len]);
                        }
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => syscall::exit(1),
            }
        }
        if redraw {
            render(&mut list, handle, app, current_mode());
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

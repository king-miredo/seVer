//! Draw app.
//!
//! Edits SVI1 images up to 255x255 with pencil, line, rectangle, flood fill
//! and color pick tools, 16-tone or RGB palettes, 8 undo steps and zoom from
//! 1x to 16x. It uses the shared `sver_sdk::paint` core.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use sver_sdk::abi::DISPLAY_MODE_COLOR;
use sver_sdk::abi::draw::gray;
use sver_sdk::abi::input::{
    event_character, event_code, event_flags, key_code, key_flag, mouse_button,
};
use sver_sdk::abi::syscall::{
    self, DIALOG_BUTTON_CANCEL, DIALOG_BUTTON_NO, DIALOG_BUTTON_OK, DIALOG_BUTTON_YES,
    ERR_NOT_FOUND, FILE_DIALOG_OPEN, FILE_DIALOG_SAVE, is_error,
};
use sver_sdk::abi::ui::anchor;
use sver_sdk::abi::ui::control_kind::{BUTTON, LABEL, RADIO, ROW};
use sver_sdk::paint::{Canvas, DEFAULT_SIDE, FORMAT_GRAY, FORMAT_RGB, MAX_FILE_BYTES, Undo};
use sver_sdk::{ControlDesc, DrawList, Event, StaticCell, Window, entry};

entry!();

const WIN_W: u16 = 480;
const WIN_H: u16 = 300;
const MIN_W: u16 = 400;
const MIN_H: u16 = 240;
const PATH_MAX: usize = 256;
const STATUS_MAX: usize = 40;
/// 28 KiB draw-list buffer: 4 KiB ops and 24 KiB data.
const LIST_WORDS_PAINT: usize = 7168;

const STATUS_ID: u32 = 1;
const TOOL_ROW_ID: u32 = 20;
const BOTTOM_ROW_ID: u32 = 21;

const PENCIL_ID: u32 = 100;
const LINE_ID: u32 = 101;
const RECT_ID: u32 = 102;
const FILL_ID: u32 = 103;
const PICK_ID: u32 = 104;
const UNDO_ID: u32 = 105;
const REDO_ID: u32 = 106;
const COLOR_ID: u32 = 107;
const ZOOM_OUT_ID: u32 = 108;
const ZOOM_IN_ID: u32 = 109;

const MENU_NEW_GRAY: u32 = 1;
const MENU_NEW_RGB: u32 = 2;
const MENU_OPEN: u32 = 3;
const MENU_SAVE: u32 = 4;
const MENU_SAVE_AS: u32 = 5;
const MENU_CLOSE: u32 = 6;
const MENU_UNDO: u32 = 7;
const MENU_REDO: u32 = 8;
const MENU_ZOOM_IN: u32 = 9;
const MENU_ZOOM_OUT: u32 = 10;
const MENU_ZOOM_RESET: u32 = 11;

const VIEW_X: i32 = 4;
const VIEW_Y: i32 = 28;
const VIEW_RESERVE_BOTTOM: i32 = 48;
const WHEEL_STEP: i32 = 32;
const ZOOM_LEVELS: [i32; 5] = [1, 2, 4, 8, 16];

const PALETTE_X: i32 = 4;
const PALETTE_SWATCH: i32 = 12;
const PALETTE_GAP: i32 = 2;
const PALETTE_BAR_Y: i32 = 48;
const PALETTE_BAR_H: i32 = 24;
const PALETTE_SWATCH_Y: i32 = 6;

const PALETTE: [u32; 16] = [
    0x000000, 0x0000aa, 0x00aa00, 0x00aaaa, 0xaa0000, 0xaa00aa, 0xaa5500, 0xaaaaaa, 0x555555,
    0x5555ff, 0x55ff55, 0x55ffff, 0xff5555, 0xff55ff, 0xffff55, 0xffffff,
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Pencil,
    Line,
    Rect,
    Fill,
    Pick,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Active {
    None,
    Pencil,
    Line,
    Rect,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    None,
    Close,
    NewGray,
    NewRgb,
    Open,
}

struct App {
    canvas: Option<Canvas>,
    undo: Undo,
    width: u32,
    height: u32,
    path: [u8; PATH_MAX],
    path_len: usize,
    status: [u8; STATUS_MAX],
    status_len: usize,
    changed: bool,
    dialog: u32,
    confirm_open: bool,
    picker_open: bool,
    pending_action: Action,
    tool: Tool,
    active: Active,
    original: Option<Vec<u32>>,
    stroke_start: (i32, i32),
    stroke_last: (i32, i32),
    stroke_changed: bool,
    mouse_buttons: u32,
    panning: bool,
    pan_last: (i32, i32),
    zoom_index: usize,
    scroll_x: i32,
    scroll_y: i32,
    color_gray: u32,
    color_rgb: u32,
    full_redraw: bool,
}

impl App {
    const fn new() -> Self {
        Self {
            canvas: None,
            undo: Undo::new(),
            width: WIN_W as u32,
            height: WIN_H as u32,
            path: [0; PATH_MAX],
            path_len: 0,
            status: [0; STATUS_MAX],
            status_len: 0,
            changed: false,
            dialog: 0,
            confirm_open: false,
            picker_open: false,
            pending_action: Action::None,
            tool: Tool::Pencil,
            active: Active::None,
            original: None,
            stroke_start: (0, 0),
            stroke_last: (0, 0),
            stroke_changed: false,
            mouse_buttons: 0,
            panning: false,
            pan_last: (0, 0),
            zoom_index: 0,
            scroll_x: 0,
            scroll_y: 0,
            color_gray: 15,
            color_rgb: 0x00ff_ffff,
            full_redraw: true,
        }
    }

    fn canvas(&self) -> &Canvas {
        self.canvas.as_ref().expect("canvas")
    }

    fn canvas_mut(&mut self) -> &mut Canvas {
        self.canvas.as_mut().expect("canvas")
    }

    fn zoom(&self) -> i32 {
        ZOOM_LEVELS[self.zoom_index]
    }

    fn view_rect(&self) -> (i32, i32, u32, u32) {
        let vw = self.width.saturating_sub((VIEW_X * 2) as u32);
        let vh = self
            .height
            .saturating_sub((VIEW_Y + VIEW_RESERVE_BOTTOM) as u32);
        (VIEW_X, VIEW_Y, vw, vh)
    }

    fn image_origin(&self, view: (i32, i32, u32, u32), zoom: i32) -> (i32, i32) {
        let canvas = self.canvas();
        let drawn_w = canvas.width as i32 * zoom;
        let drawn_h = canvas.height as i32 * zoom;
        let (vx, vy, vw, vh) = view;
        let ox = if drawn_w <= vw as i32 {
            vx + ((vw as i32 - drawn_w) / 2)
        } else {
            vx - self.scroll_x
        };
        let oy = if drawn_h <= vh as i32 {
            vy + ((vh as i32 - drawn_h) / 2)
        } else {
            vy - self.scroll_y
        };
        (ox, oy)
    }

    fn clamp_scroll(&mut self) {
        let view = self.view_rect();
        let zoom = self.zoom();
        let canvas = self.canvas();
        let max_x = (canvas.width as i32 * zoom - view.2 as i32).max(0);
        let max_y = (canvas.height as i32 * zoom - view.3 as i32).max(0);
        self.scroll_x = self.scroll_x.clamp(0, max_x);
        self.scroll_y = self.scroll_y.clamp(0, max_y);
    }

    fn visible_source(
        &self,
        view: (i32, i32, u32, u32),
        zoom: i32,
        origin: (i32, i32),
    ) -> Option<(u32, u32, u32, u32)> {
        let canvas = self.canvas();
        let (vx, vy, vw, vh) = view;
        let (ox, oy) = origin;
        let img_x0 = ox;
        let img_y0 = oy;
        let img_x1 = ox + canvas.width as i32 * zoom;
        let img_y1 = oy + canvas.height as i32 * zoom;
        let x0 = vx.max(img_x0);
        let y0 = vy.max(img_y0);
        let x1 = (vx + vw as i32).min(img_x1);
        let y1 = (vy + vh as i32).min(img_y1);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let sx0 = ((x0 - ox) / zoom).clamp(0, canvas.width as i32 - 1) as u32;
        let sy0 = ((y0 - oy) / zoom).clamp(0, canvas.height as i32 - 1) as u32;
        let sx1 = ((x1 - ox + zoom - 1) / zoom).clamp(0, canvas.width as i32) as u32;
        let sy1 = ((y1 - oy + zoom - 1) / zoom).clamp(0, canvas.height as i32) as u32;
        if sx1 <= sx0 || sy1 <= sy0 {
            return None;
        }
        Some((sx0, sy0, sx1 - sx0, sy1 - sy0))
    }

    fn pixel_at(&self, x: i32, y: i32, clamp: bool) -> Option<(i32, i32)> {
        let view = self.view_rect();
        let zoom = self.zoom();
        let (ox, oy) = self.image_origin(view, zoom);
        let canvas = self.canvas();
        let drawn_w = canvas.width as i32 * zoom;
        let drawn_h = canvas.height as i32 * zoom;
        let rx = x - ox;
        let ry = y - oy;
        if !clamp && (rx < 0 || ry < 0 || rx >= drawn_w || ry >= drawn_h) {
            return None;
        }
        let px = rx.clamp(0, drawn_w - 1) / zoom;
        let py = ry.clamp(0, drawn_h - 1) / zoom;
        Some((px, py))
    }

    fn in_view(&self, x: i32, y: i32) -> bool {
        let (vx, vy, vw, vh) = self.view_rect();
        x >= vx && y >= vy && x < vx + vw as i32 && y < vy + vh as i32
    }

    fn set_status(&mut self, message: &[u8]) {
        let take = message.len().min(STATUS_MAX);
        self.status[..take].copy_from_slice(&message[..take]);
        self.status_len = take;
    }

    fn clear_status(&mut self) {
        self.status_len = 0;
    }

    fn show_status(&self, window: &Window) {
        let mut buf = [0u8; 255];
        let mut len = 0usize;
        if self.path_len > 0 {
            // Show the file name (the part after the last slash), so the
            // size, format and message stay inside the label.
            let path = &self.path[..self.path_len];
            let name = match path.iter().rposition(|&b| b == b'/') {
                Some(index) => &path[index + 1..],
                None => path,
            };
            push_bytes(&mut buf, &mut len, &name[..name.len().min(28)]);
        } else {
            push_bytes(&mut buf, &mut len, b"untitled");
        }
        push_bytes(&mut buf, &mut len, b" ");
        let (width, height, format) = {
            let canvas = self.canvas();
            (canvas.width, canvas.height, canvas.format)
        };
        push_decimal(&mut buf, &mut len, width);
        push_bytes(&mut buf, &mut len, b"x");
        push_decimal(&mut buf, &mut len, height);
        push_bytes(
            &mut buf,
            &mut len,
            if format == FORMAT_GRAY {
                b" gray"
            } else {
                b" RGB"
            },
        );
        if self.status_len > 0 {
            push_bytes(&mut buf, &mut len, b" - ");
            push_bytes(&mut buf, &mut len, &self.status[..self.status_len]);
        }
        let _ = window.control_set_text(STATUS_ID, &buf[..len]);
    }

    fn display_format() -> u8 {
        if syscall::display_get_mode() == DISPLAY_MODE_COLOR {
            FORMAT_RGB
        } else {
            FORMAT_GRAY
        }
    }

    fn current_color(&self) -> u32 {
        if self.canvas().format == FORMAT_GRAY {
            self.color_gray & 0x0f
        } else {
            self.color_rgb & 0x00ff_ffff
        }
    }

    fn new_canvas(&mut self, format: u8, path: Option<&[u8]>) {
        self.cancel_stroke();
        let fill = if format == FORMAT_GRAY {
            15
        } else {
            0x00ff_ffff
        };
        self.canvas = Canvas::new(DEFAULT_SIDE, DEFAULT_SIDE, format, fill);
        self.undo.clear();
        self.changed = false;
        self.active = Active::None;
        self.original = None;
        self.zoom_index = 0;
        self.scroll_x = 0;
        self.scroll_y = 0;
        self.path_len = 0;
        if let Some(path) = path {
            let take = path.len().min(PATH_MAX - 1);
            self.path[..take].copy_from_slice(&path[..take]);
            self.path_len = take;
        }
        self.set_status(b"new");
    }

    fn init_launch(&mut self) {
        let mut arg = [0u8; PATH_MAX];
        let count = syscall::app_arg(&mut arg);
        if is_error(count) || count == 0 {
            let format = Self::display_format();
            self.new_canvas(format, None);
            return;
        }
        let n = (count as usize).min(PATH_MAX - 1);
        let path = &arg[..n];
        let mut stat = [0u8; 8];
        let result = syscall::file_stat(path, &mut stat);
        if result == ERR_NOT_FOUND {
            let format = Self::display_format();
            self.new_canvas(format, Some(path));
            return;
        }
        if result == 0 {
            if let Err(message) = self.load_path(path) {
                let format = Self::display_format();
                self.new_canvas(format, None);
                self.set_status(message);
            }
            return;
        }
        let format = Self::display_format();
        self.new_canvas(format, None);
        self.set_status(b"open failed");
    }

    fn load_path(&mut self, path: &[u8]) -> Result<(), &'static [u8]> {
        if path.is_empty() || path.len() >= PATH_MAX {
            return Err(b"open failed");
        }
        let mut stat = [0u8; 8];
        if syscall::file_stat(path, &mut stat) != 0 {
            return Err(b"open failed");
        }
        let kind = u32::from_le_bytes([stat[0], stat[1], stat[2], stat[3]]);
        let size = u32::from_le_bytes([stat[4], stat[5], stat[6], stat[7]]) as usize;
        if kind != 1 {
            return Err(b"not a file");
        }
        if size < 8 || size > MAX_FILE_BYTES {
            return Err(b"bad image");
        }
        let fd = syscall::file_open(path, false);
        if is_error(fd) {
            return Err(b"open failed");
        }
        let mut bytes = Vec::with_capacity(size);
        let mut chunk = [0u8; 4096];
        loop {
            let count = syscall::file_read(fd, &mut chunk);
            if is_error(count) {
                let _ = syscall::file_close(fd);
                return Err(b"read failed");
            }
            if count == 0 {
                break;
            }
            let take = count as usize;
            if bytes.len() + take > MAX_FILE_BYTES {
                let _ = syscall::file_close(fd);
                return Err(b"bad image");
            }
            bytes.extend_from_slice(&chunk[..take]);
        }
        let _ = syscall::file_close(fd);
        if bytes.len() != size {
            return Err(b"read failed");
        }
        let canvas = match Canvas::from_svi(&bytes) {
            Some(canvas) => canvas,
            None => return Err(b"bad image"),
        };
        self.canvas = Some(canvas);
        self.path[..path.len()].copy_from_slice(path);
        self.path_len = path.len();
        self.undo.clear();
        self.changed = false;
        self.active = Active::None;
        self.original = None;
        self.zoom_index = 0;
        self.scroll_x = 0;
        self.scroll_y = 0;
        self.set_status(b"opened");
        Ok(())
    }

    fn write_current(&mut self) -> bool {
        if self.path_len == 0 {
            self.set_status(b"save failed");
            return false;
        }
        let bytes = self.canvas().to_svi();
        let path = &self.path[..self.path_len];
        if syscall::file_create(path) != 0 {
            self.set_status(b"save failed");
            return false;
        }
        let fd = syscall::file_open(path, true);
        if is_error(fd) {
            self.set_status(b"save failed");
            return false;
        }
        let mut offset = 0usize;
        while offset < bytes.len() {
            let count = syscall::file_write(fd, &bytes[offset..]);
            if is_error(count) || count == 0 {
                let _ = syscall::file_close(fd);
                self.set_status(b"save failed");
                return false;
            }
            offset += count as usize;
        }
        if syscall::file_close(fd) != 0 {
            self.set_status(b"save failed");
            return false;
        }
        self.changed = false;
        self.set_status(b"saved");
        true
    }

    fn begin_file_dialog(&mut self, window: &Window, kind: u32) {
        if self.dialog != 0 {
            return;
        }
        let title = if kind == FILE_DIALOG_OPEN {
            &b"Open file"[..]
        } else {
            &b"Save file"[..]
        };
        if window.file_dialog(kind, title, b"").is_ok() {
            self.dialog = kind;
            if kind == FILE_DIALOG_OPEN {
                self.set_status(b"choose a file");
            } else {
                self.set_status(b"choose a name");
            }
        } else {
            self.set_status(b"dialog failed");
        }
    }

    fn request_save(&mut self, window: &Window, save_as: bool) -> bool {
        if save_as || self.path_len == 0 {
            self.begin_file_dialog(window, FILE_DIALOG_SAVE);
        } else {
            self.write_current();
        }
        true
    }

    fn run_action(&mut self, window: &Window, action: Action) {
        match action {
            Action::None => {}
            Action::Close => syscall::exit(0),
            Action::NewGray => {
                if self.dialog != 0 {
                    return;
                }
                self.new_canvas(FORMAT_GRAY, None);
            }
            Action::NewRgb => {
                if self.dialog != 0 {
                    return;
                }
                self.new_canvas(FORMAT_RGB, None);
            }
            Action::Open => self.begin_file_dialog(window, FILE_DIALOG_OPEN),
        }
    }

    fn request_action(&mut self, window: &Window, action: Action) -> bool {
        if action == Action::None {
            return false;
        }
        if action == Action::NewRgb && syscall::display_get_mode() != DISPLAY_MODE_COLOR {
            let _ = window.alert(b"New RGB", b"RGB images need color mode.");
            self.set_status(b"need color mode");
            return true;
        }
        if self.changed {
            if self.confirm_open {
                return false;
            }
            self.pending_action = action;
            self.confirm_open = true;
            let buttons = DIALOG_BUTTON_YES | DIALOG_BUTTON_NO | DIALOG_BUTTON_CANCEL;
            if window
                .confirm(b"Save changes", b"Save changes first?", buttons)
                .is_err()
            {
                self.confirm_open = false;
                self.pending_action = Action::None;
                self.set_status(b"dialog failed");
            }
            return true;
        }
        self.run_action(window, action);
        true
    }

    fn on_file_dialog(&mut self, window: &Window, chosen: bool) -> bool {
        let kind = self.dialog;
        self.dialog = 0;
        if kind == 0 {
            return false;
        }
        if !chosen {
            self.clear_status();
            self.pending_action = Action::None;
            return true;
        }
        let mut path = [0u8; PATH_MAX];
        let count = match window.file_dialog_path(&mut path) {
            Ok(count) if count > 0 && count < PATH_MAX => count,
            _ => {
                self.set_status(b"path failed");
                self.pending_action = Action::None;
                return true;
            }
        };
        if kind == FILE_DIALOG_OPEN {
            self.pending_action = Action::None;
            match self.load_path(&path[..count]) {
                Ok(()) => {}
                Err(message) => self.set_status(message),
            }
            return true;
        }
        // Save dialog.
        self.path[..count].copy_from_slice(&path[..count]);
        self.path_len = count;
        let saved = self.write_current();
        if saved {
            let action = self.pending_action;
            self.pending_action = Action::None;
            self.run_action(window, action);
        } else {
            self.pending_action = Action::None;
        }
        true
    }

    fn on_dialog(&mut self, window: &Window, button: u32, color: u32) -> bool {
        if self.confirm_open {
            self.confirm_open = false;
            let action = self.pending_action;
            self.pending_action = Action::None;
            match button {
                DIALOG_BUTTON_YES => {
                    if self.path_len > 0 {
                        if self.write_current() {
                            self.run_action(window, action);
                        }
                        true
                    } else {
                        self.pending_action = action;
                        self.begin_file_dialog(window, FILE_DIALOG_SAVE);
                        true
                    }
                }
                DIALOG_BUTTON_NO => {
                    self.run_action(window, action);
                    true
                }
                _ => true,
            }
        } else if self.picker_open {
            self.picker_open = false;
            if button == DIALOG_BUTTON_OK {
                if self.canvas().format == FORMAT_GRAY {
                    self.color_gray = color & 0x0f;
                } else {
                    self.color_rgb = color & 0x00ff_ffff;
                }
                return true;
            }
            false
        } else {
            false
        }
    }

    fn begin_picker(&mut self, window: &Window) -> bool {
        if self.picker_open {
            return false;
        }
        let format = self.canvas().format;
        let result = if format == FORMAT_GRAY {
            window.gray_picker(b"Color", b"Pick a gray level", self.color_gray)
        } else {
            window.rgb_picker(
                b"Color",
                b"Pick a color",
                0x8000_0000 | (self.color_rgb & 0x00ff_ffff),
            )
        };
        if result.is_ok() {
            self.picker_open = true;
            false
        } else {
            self.set_status(b"dialog failed");
            true
        }
    }

    fn select_swatch(&mut self, index: usize) -> bool {
        if index >= 16 {
            return false;
        }
        if self.canvas().format == FORMAT_GRAY {
            self.color_gray = index as u32;
        } else {
            self.color_rgb = PALETTE[index];
        }
        true
    }

    fn click_palette(&mut self, x: i32, y: i32) -> bool {
        let bar_y = self.height as i32 - PALETTE_BAR_Y;
        let sy = bar_y + PALETTE_SWATCH_Y;
        if y < sy || y >= sy + PALETTE_SWATCH {
            return false;
        }
        let rel = x - PALETTE_X;
        if rel < 0 {
            return false;
        }
        let step = PALETTE_SWATCH + PALETTE_GAP;
        let index = (rel / step) as usize;
        if index >= 16 {
            return false;
        }
        let sx = PALETTE_X + index as i32 * step;
        if x >= sx + PALETTE_SWATCH {
            return false;
        }
        self.select_swatch(index)
    }

    fn apply_shape(&mut self, ex: i32, ey: i32) -> bool {
        let active = self.active;
        let start = self.stroke_start;
        let color = self.current_color();
        let canvas = self.canvas.as_mut().expect("canvas");
        let original = match self.original.as_ref() {
            Some(original) => original,
            None => return false,
        };
        canvas.pixels.copy_from_slice(original);
        match active {
            Active::Line => canvas.line(start.0, start.1, ex, ey, color),
            Active::Rect => canvas.rect(start.0, start.1, ex, ey, color),
            _ => false,
        }
    }

    fn cancel_stroke(&mut self) -> bool {
        if self.active == Active::None {
            return false;
        }
        let changed = self.stroke_changed;
        if changed {
            if let Some(original) = self.original.take() {
                self.canvas_mut().pixels.copy_from_slice(&original);
            }
        } else {
            self.original = None;
        }
        self.active = Active::None;
        self.stroke_changed = false;
        changed
    }

    fn handle_press(&mut self, x: i32, y: i32) -> bool {
        if self.click_palette(x, y) {
            return true;
        }
        if !self.in_view(x, y) {
            return false;
        }
        let (px, py) = match self.pixel_at(x, y, false) {
            Some(point) => point,
            None => return false,
        };
        let color = self.current_color();
        match self.tool {
            Tool::Pick => {
                let value = match self.canvas().pick(px, py) {
                    Some(value) => value,
                    None => return false,
                };
                if self.canvas().format == FORMAT_GRAY {
                    self.color_gray = value & 0x0f;
                } else {
                    self.color_rgb = value & 0x00ff_ffff;
                }
                true
            }
            Tool::Fill => {
                let original = self.canvas().pixels.clone();
                if self.canvas_mut().fill(px, py, color) {
                    self.undo.push(original);
                    self.changed = true;
                    self.set_status(b"modified");
                    true
                } else {
                    false
                }
            }
            Tool::Pencil => {
                let original = self.canvas().pixels.clone();
                self.original = Some(original);
                self.active = Active::Pencil;
                self.stroke_start = (px, py);
                self.stroke_last = (px, py);
                self.stroke_changed = self.canvas_mut().set_pixel(px, py, color);
                self.stroke_changed
            }
            Tool::Line | Tool::Rect => {
                let original = self.canvas().pixels.clone();
                self.original = Some(original);
                self.active = if self.tool == Tool::Line {
                    Active::Line
                } else {
                    Active::Rect
                };
                self.stroke_start = (px, py);
                self.stroke_last = (px, py);
                self.stroke_changed = self.apply_shape(px, py);
                self.stroke_changed
            }
        }
    }

    fn handle_drag(&mut self, x: i32, y: i32) -> bool {
        if self.active == Active::None {
            return false;
        }
        let (px, py) = match self.pixel_at(x, y, true) {
            Some(point) => point,
            None => return false,
        };
        match self.active {
            Active::Pencil => {
                if (px, py) == self.stroke_last {
                    return false;
                }
                let color = self.current_color();
                let last = self.stroke_last;
                let changed = self.canvas_mut().line(last.0, last.1, px, py, color);
                if changed {
                    self.stroke_changed = true;
                }
                self.stroke_last = (px, py);
                changed
            }
            Active::Line | Active::Rect => {
                if (px, py) == self.stroke_last {
                    return false;
                }
                self.stroke_last = (px, py);
                self.stroke_changed = self.apply_shape(px, py);
                true
            }
            Active::None => false,
        }
    }

    fn handle_release(&mut self) -> bool {
        if self.active == Active::None {
            return false;
        }
        let active = self.active;
        let changed = self.stroke_changed;
        let original = self.original.take();
        if (active == Active::Line || active == Active::Rect) && !changed {
            if let Some(original) = original.as_ref() {
                self.canvas_mut().pixels.copy_from_slice(original);
            }
        }
        self.active = Active::None;
        self.stroke_changed = false;
        if changed {
            if let Some(original) = original {
                self.undo.push(original);
            }
            self.changed = true;
            self.set_status(b"modified");
            true
        } else {
            false
        }
    }

    fn handle_mouse(&mut self, x: i32, y: i32, buttons: u32) -> bool {
        let left_now = buttons & mouse_button::LEFT != 0;
        let left_prev = self.mouse_buttons & mouse_button::LEFT != 0;
        let pan_mask = mouse_button::RIGHT | mouse_button::MIDDLE;
        let pan_now = buttons & pan_mask != 0;
        let pan_prev = self.mouse_buttons & pan_mask != 0;
        let mut redraw = false;

        if pan_now {
            if !pan_prev && self.in_view(x, y) {
                self.panning = true;
                self.pan_last = (x, y);
            }
            if self.panning {
                let dx = x - self.pan_last.0;
                let dy = y - self.pan_last.1;
                self.pan_last = (x, y);
                if dx != 0 || dy != 0 {
                    let old_x = self.scroll_x;
                    let old_y = self.scroll_y;
                    self.scroll_x -= dx;
                    self.scroll_y -= dy;
                    self.clamp_scroll();
                    if self.scroll_x != old_x || self.scroll_y != old_y {
                        redraw = true;
                    }
                }
            }
        } else {
            self.panning = false;
        }

        if left_now && !left_prev {
            if self.handle_press(x, y) {
                redraw = true;
            }
        } else if left_now && left_prev {
            if self.handle_drag(x, y) {
                redraw = true;
            }
        } else if !left_now && left_prev {
            if self.handle_release() {
                redraw = true;
            }
        }
        self.mouse_buttons = buttons;
        redraw
    }

    fn handle_wheel(&mut self, x: i32, y: i32, delta: i32) -> bool {
        if delta == 0 || !self.in_view(x, y) {
            return false;
        }
        let old = self.scroll_y;
        self.scroll_y -= delta * WHEEL_STEP;
        self.clamp_scroll();
        self.scroll_y != old
    }

    fn set_zoom_index(&mut self, index: usize) -> bool {
        if index == self.zoom_index || index >= ZOOM_LEVELS.len() {
            return false;
        }
        let view = self.view_rect();
        let old_zoom = self.zoom();
        let (ox, oy) = self.image_origin(view, old_zoom);
        let cx = view.0 + view.2 as i32 / 2;
        let cy = view.1 + view.3 as i32 / 2;
        let sx16 = (cx - ox) as i64 * 16 / old_zoom as i64;
        let sy16 = (cy - oy) as i64 * 16 / old_zoom as i64;
        let new_zoom = ZOOM_LEVELS[index];
        let new_ox = cx as i64 - sx16 * new_zoom as i64 / 16;
        let new_oy = cy as i64 - sy16 * new_zoom as i64 / 16;
        self.zoom_index = index;
        self.scroll_x = view.0 - new_ox as i32;
        self.scroll_y = view.1 - new_oy as i32;
        self.clamp_scroll();
        true
    }

    fn zoom_in(&mut self) -> bool {
        if self.zoom_index + 1 < ZOOM_LEVELS.len() {
            self.set_zoom_index(self.zoom_index + 1)
        } else {
            false
        }
    }

    fn zoom_out(&mut self) -> bool {
        if self.zoom_index > 0 {
            self.set_zoom_index(self.zoom_index - 1)
        } else {
            false
        }
    }

    fn reset_zoom(&mut self) -> bool {
        let changed = self.zoom_index != 0 || self.scroll_x != 0 || self.scroll_y != 0;
        self.zoom_index = 0;
        self.scroll_x = 0;
        self.scroll_y = 0;
        changed
    }

    fn undo(&mut self) -> bool {
        if self.active != Active::None {
            return false;
        }
        let canvas = self.canvas.as_mut().expect("canvas");
        if self.undo.undo(&mut canvas.pixels) {
            self.changed = true;
            self.set_status(b"undo");
        } else {
            self.set_status(b"nothing to undo");
        }
        true
    }

    fn redo(&mut self) -> bool {
        if self.active != Active::None {
            return false;
        }
        let canvas = self.canvas.as_mut().expect("canvas");
        if self.undo.redo(&mut canvas.pixels) {
            self.changed = true;
            self.set_status(b"redo");
        } else {
            self.set_status(b"nothing to redo");
        }
        true
    }

    fn on_tool_change(&mut self, control: u32, data: u32) -> bool {
        if data == 0 {
            return false;
        }
        let tool = match control {
            PENCIL_ID => Tool::Pencil,
            LINE_ID => Tool::Line,
            RECT_ID => Tool::Rect,
            FILL_ID => Tool::Fill,
            PICK_ID => Tool::Pick,
            _ => return false,
        };
        self.tool = tool;
        false
    }

    fn on_button(&mut self, window: &Window, control: u32) -> bool {
        match control {
            UNDO_ID => self.undo(),
            REDO_ID => self.redo(),
            COLOR_ID => self.begin_picker(window),
            ZOOM_IN_ID => self.zoom_in(),
            ZOOM_OUT_ID => self.zoom_out(),
            _ => false,
        }
    }

    fn on_menu(&mut self, window: &Window, id: u32) -> bool {
        match id {
            MENU_NEW_GRAY => self.request_action(window, Action::NewGray),
            MENU_NEW_RGB => self.request_action(window, Action::NewRgb),
            MENU_OPEN => self.request_action(window, Action::Open),
            MENU_SAVE => self.request_save(window, false),
            MENU_SAVE_AS => self.request_save(window, true),
            MENU_CLOSE => self.request_action(window, Action::Close),
            MENU_UNDO => self.undo(),
            MENU_REDO => self.redo(),
            MENU_ZOOM_IN => self.zoom_in(),
            MENU_ZOOM_OUT => self.zoom_out(),
            MENU_ZOOM_RESET => self.reset_zoom(),
            _ => false,
        }
    }

    fn on_key(&mut self, window: &Window, event: u32) -> bool {
        let flags = event_flags(event);
        if flags & key_flag::RELEASED != 0 {
            return false;
        }
        if event_code(event) == key_code::ESCAPE {
            if self.active != Active::None {
                let changed = self.cancel_stroke();
                self.clear_status();
                return changed;
            }
            return false;
        }
        if flags & key_flag::CTRL == 0 {
            return false;
        }
        let character = event_character(event);
        match character {
            c if c == b'z' as u32 || c == b'Z' as u32 => {
                if flags & key_flag::SHIFT != 0 {
                    self.redo()
                } else {
                    self.undo()
                }
            }
            c if c == b'y' as u32 || c == b'Y' as u32 => self.redo(),
            c if c == b's' as u32 || c == b'S' as u32 => {
                self.request_save(window, flags & key_flag::SHIFT != 0)
            }
            c if c == b'o' as u32 || c == b'O' as u32 => self.request_action(window, Action::Open),
            c if c == b'=' as u32 || c == b'+' as u32 => self.zoom_in(),
            c if c == b'-' as u32 || c == b'_' as u32 => self.zoom_out(),
            c if c == b'0' as u32 => self.reset_zoom(),
            _ => false,
        }
    }

    fn on_resize(&mut self, width: u32, height: u32) -> bool {
        self.width = width;
        self.height = height;
        // The host clears the client surface on resize.
        self.full_redraw = true;
        let cancelled = self.cancel_stroke();
        self.clamp_scroll();
        cancelled
    }

    fn draw_palette(&self, list: &mut DrawList) {
        let bar_y = self.height as i32 - PALETTE_BAR_Y;
        let bar_h = PALETTE_BAR_H as u32;
        list.fill(0, bar_y, self.width, bar_h, gray(14));
        list.fill(0, bar_y, self.width, 1, gray(8));
        let canvas = self.canvas();
        let selected = if canvas.format == FORMAT_GRAY {
            Some((self.color_gray & 0x0f) as usize)
        } else {
            PALETTE.iter().position(|&color| color == self.color_rgb)
        };
        let sy = bar_y + PALETTE_SWATCH_Y;
        let step = PALETTE_SWATCH + PALETTE_GAP;
        for index in 0..16usize {
            let sx = PALETTE_X + index as i32 * step;
            let color = if canvas.format == FORMAT_GRAY {
                gray(index as u8)
            } else {
                0x8000_0000 | PALETTE[index]
            };
            if selected == Some(index) {
                list.fill(sx - 1, sy - 1, 14, 14, gray(0));
            } else {
                list.fill(sx, sy, 12, 12, gray(0));
            }
            list.fill(sx + 1, sy + 1, 10, 10, color);
        }
        if canvas.format == FORMAT_RGB && selected.is_none() {
            let word = 0x8000_0000 | (self.color_rgb & 0x00ff_ffff);
            list.fill(2, bar_y + 2, 226, 2, word);
            list.fill(2, bar_y + 20, 226, 2, word);
            list.fill(2, bar_y + 4, 2, 16, word);
            list.fill(226, bar_y + 4, 2, 16, word);
        }
    }

    fn draw(&mut self, window: &Window, list: &mut DrawList) -> bool {
        let handle = window.handle();
        self.clamp_scroll();
        // Clear the whole window only for the first frame and after a resize.
        // Other redraws keep the static areas and repaint just the view.
        if self.full_redraw {
            list.begin(handle);
            list.fill(0, 0, self.width, self.height, gray(15));
            if list.submit().is_err() {
                return false;
            }
            self.full_redraw = false;
        }
        let view = self.view_rect();
        let zoom = self.zoom();
        let origin = self.image_origin(view, zoom);
        let (ox, oy) = origin;
        let (vx, vy, vw, vh) = view;
        let white = gray(15);
        let visible = self.visible_source(view, zoom, origin);
        // Draw the image first, so a redraw never shows a blank frame.
        if let Some((sx, sy, sw, sh)) = visible {
            let ok = self
                .canvas()
                .for_each_strip(sx, sy, sw, sh, |x, y, w, h, data, format| {
                    list.begin(handle);
                    list.clip(vx, vy, vw, vh);
                    list.image_blit(
                        ox + x as i32 * zoom,
                        oy + y as i32 * zoom,
                        w,
                        h,
                        data,
                        format,
                        zoom as u32,
                    );
                    list.submit().is_ok()
                });
            if !ok {
                return false;
            }
        }
        // Fill the view around the visible image, not the whole window.
        list.begin(handle);
        if let Some((sx, sy, sw, sh)) = visible {
            let view_right = vx + vw as i32;
            let view_bottom = vy + vh as i32;
            let ix0 = (ox + sx as i32 * zoom).clamp(vx, view_right);
            let iy0 = (oy + sy as i32 * zoom).clamp(vy, view_bottom);
            let ix1 = (ox + (sx + sw) as i32 * zoom).clamp(vx, view_right);
            let iy1 = (oy + (sy + sh) as i32 * zoom).clamp(vy, view_bottom);
            let middle_h = (iy1 - iy0) as u32;
            list.fill(vx, vy, vw, (iy0 - vy) as u32, white);
            list.fill(vx, iy1, vw, (view_bottom - iy1) as u32, white);
            list.fill(vx, iy0, (ix0 - vx) as u32, middle_h, white);
            list.fill(ix1, iy0, (view_right - ix1) as u32, middle_h, white);
        } else {
            list.fill(vx, vy, vw, vh, white);
        }
        if list.submit().is_err() {
            return false;
        }
        // Border around the visible image, clipped to the view.
        list.begin(handle);
        list.clip(vx, vy, vw, vh);
        let canvas = self.canvas();
        let drawn_w = canvas.width as i32 * zoom;
        let drawn_h = canvas.height as i32 * zoom;
        list.fill(ox - 1, oy - 1, (drawn_w + 2) as u32, 1, gray(0));
        list.fill(ox - 1, oy + drawn_h, (drawn_w + 2) as u32, 1, gray(0));
        list.fill(ox - 1, oy, 1, drawn_h as u32, gray(0));
        list.fill(ox + drawn_w, oy, 1, drawn_h as u32, gray(0));
        if list.submit().is_err() {
            return false;
        }
        // Palette row and swatches.
        list.begin(handle);
        self.draw_palette(list);
        list.submit().is_ok()
    }
}

fn push_bytes(buf: &mut [u8], len: &mut usize, bytes: &[u8]) {
    let room = buf.len().saturating_sub(*len);
    let take = bytes.len().min(room);
    buf[*len..*len + take].copy_from_slice(&bytes[..take]);
    *len += take;
}

fn push_decimal(buf: &mut [u8], len: &mut usize, mut value: u32) {
    let mut digits = [0u8; 10];
    let mut count = 0usize;
    loop {
        digits[count] = b'0' + (value % 10) as u8;
        count += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    for index in (0..count).rev() {
        push_bytes(buf, len, &digits[index..index + 1]);
    }
}

fn push_u32(buf: &mut [u8], len: &mut usize, value: u32) {
    push_bytes(buf, len, &value.to_le_bytes());
}

fn add_menu(buf: &mut [u8], len: &mut usize, title: &[u8], items: &[(u32, &[u8])]) {
    push_u32(buf, len, title.len() as u32);
    push_bytes(buf, len, title);
    push_u32(buf, len, items.len() as u32);
    for &(id, label) in items {
        push_u32(buf, len, id);
        push_u32(buf, len, label.len() as u32);
        push_bytes(buf, len, label);
    }
}

fn build_menubar(buf: &mut [u8]) -> usize {
    let mut len = 0usize;
    push_u32(buf, &mut len, 3);
    add_menu(
        buf,
        &mut len,
        b"File",
        &[
            (MENU_NEW_GRAY, &b"New gray"[..]),
            (MENU_NEW_RGB, &b"New RGB"[..]),
            (MENU_OPEN, &b"Open"[..]),
            (MENU_SAVE, &b"Save"[..]),
            (MENU_SAVE_AS, &b"Save as"[..]),
            (MENU_CLOSE, &b"Close"[..]),
        ],
    );
    add_menu(
        buf,
        &mut len,
        b"Edit",
        &[(MENU_UNDO, &b"Undo"[..]), (MENU_REDO, &b"Redo"[..])],
    );
    add_menu(
        buf,
        &mut len,
        b"View",
        &[
            (MENU_ZOOM_IN, &b"Zoom in"[..]),
            (MENU_ZOOM_OUT, &b"Zoom out"[..]),
            (MENU_ZOOM_RESET, &b"100%"[..]),
        ],
    );
    len
}

fn setup_controls(window: &Window) {
    // Tool row across the top.
    let row_anchors = anchor::LEFT | anchor::RIGHT | anchor::TOP;
    let _ = window.control_set_desc(
        ControlDesc::anchored(ROW, TOOL_ROW_ID, 4, 4, WIN_W - 8, 20, row_anchors),
        b"",
    );
    let tools: [(u32, u16, &[u8]); 5] = [
        (PENCIL_ID, 68, b"Pencil"),
        (LINE_ID, 52, b"Line"),
        (RECT_ID, 52, b"Rect"),
        (FILL_ID, 52, b"Fill"),
        (PICK_ID, 52, b"Pick"),
    ];
    for (id, w, label) in tools {
        let _ = window.control_set_desc(ControlDesc::child(RADIO, id, w, 20, TOOL_ROW_ID), label);
        let _ = window.control_set_group(id, 1);
    }
    let _ = window.control_set_desc(
        ControlDesc::child(BUTTON, UNDO_ID, 44, 20, TOOL_ROW_ID),
        b"Undo",
    );
    let _ = window.control_set_desc(
        ControlDesc::child(BUTTON, REDO_ID, 44, 20, TOOL_ROW_ID),
        b"Redo",
    );

    // Bottom-right button row: Color, Zoom -, Zoom +.
    let mut bottom = ControlDesc::container(
        ROW,
        BOTTOM_ROW_ID,
        WIN_W - 4 - 168,
        WIN_H - PALETTE_BAR_Y as u16,
        168,
        20,
        0,
        4,
    );
    bottom.anchors = anchor::RIGHT | anchor::BOTTOM;
    let _ = window.control_set_desc(bottom, b"");
    let _ = window.control_set_desc(
        ControlDesc::child(BUTTON, COLOR_ID, 48, 20, BOTTOM_ROW_ID),
        b"Color",
    );
    let _ = window.control_set_desc(
        ControlDesc::child(BUTTON, ZOOM_OUT_ID, 56, 20, BOTTOM_ROW_ID),
        b"Zoom -",
    );
    let _ = window.control_set_desc(
        ControlDesc::child(BUTTON, ZOOM_IN_ID, 56, 20, BOTTOM_ROW_ID),
        b"Zoom +",
    );

    // Status label along the bottom.
    let status_anchors = anchor::LEFT | anchor::RIGHT | anchor::BOTTOM;
    let _ = window.control_set_desc(
        ControlDesc::anchored(
            LABEL,
            STATUS_ID,
            4,
            WIN_H - 20,
            WIN_W - 8,
            16,
            status_anchors,
        ),
        b"",
    );
    let _ = window.control_set_checked(PENCIL_ID, true);
}

static APP: StaticCell<App> = StaticCell::new(App::new());
static LIST_BUF: StaticCell<[u32; LIST_WORDS_PAINT]> = StaticCell::new([0; LIST_WORDS_PAINT]);

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let app = unsafe { &mut *APP.get() };
    let mut list = DrawList::with_buffer(unsafe { &mut *LIST_BUF.get() });
    let window = match Window::create_resizable(WIN_W, WIN_H, MIN_W, MIN_H, b"Draw") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    let mut menubar = [0u8; 512];
    let menubar_len = build_menubar(&mut menubar);
    let _ = window.set_menubar(&menubar[..menubar_len]);
    setup_controls(&window);
    if let Ok((width, height)) = window.size() {
        app.width = width as u32;
        app.height = height as u32;
    }
    app.init_launch();
    app.show_status(&window);
    if !app.draw(&window, &mut list) || window.present().is_err() {
        syscall::exit(1);
    }

    loop {
        let mut changed = false;
        loop {
            match window.next_event() {
                Ok(Some(Event::Close)) => {
                    app.request_action(&window, Action::Close);
                    changed = true;
                }
                Ok(Some(Event::Resize { width, height })) => {
                    app.on_resize(width, height);
                    app.show_status(&window);
                    changed = true;
                }
                Ok(Some(Event::Mouse { x, y, buttons })) => {
                    if app.handle_mouse(x, y, buttons) {
                        app.show_status(&window);
                        changed = true;
                    }
                }
                Ok(Some(Event::Wheel { x, y, delta })) => {
                    if app.handle_wheel(x, y, delta) {
                        changed = true;
                    }
                }
                Ok(Some(Event::Change { control, data })) => {
                    if app.on_tool_change(control, data) {
                        changed = true;
                    }
                }
                Ok(Some(Event::Press { control, .. })) => {
                    if app.on_button(&window, control) {
                        app.show_status(&window);
                        changed = true;
                    }
                }
                Ok(Some(Event::Key(word))) => {
                    if app.on_key(&window, word) {
                        app.show_status(&window);
                        changed = true;
                    }
                }
                Ok(Some(Event::Menu { id })) => {
                    if app.on_menu(&window, id) {
                        app.show_status(&window);
                        changed = true;
                    }
                }
                Ok(Some(Event::FileDialog { chosen })) => {
                    if app.on_file_dialog(&window, chosen) {
                        app.show_status(&window);
                        changed = true;
                    }
                }
                Ok(Some(Event::Dialog { button, color })) => {
                    if app.on_dialog(&window, button, color) {
                        app.show_status(&window);
                        changed = true;
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => syscall::exit(1),
            }
        }
        if changed {
            if !app.draw(&window, &mut list) || window.present().is_err() {
                syscall::exit(1);
            }
        }
        if window.wait_event().is_err() {
            syscall::exit(1);
        }
    }
}

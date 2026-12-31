//! Theme Editor app.
//!
//! Edits seVer bitmap themes: the manifest and the four SVI1 art files
//! (`focus`, `unfocused`, `close_focus`, `close_unfocused`). It shares the
//! drawing core in `sver_sdk::paint` with Draw and adds theme rules, a split
//! guide and live preview.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use sver_sdk::abi::DISPLAY_MODE_COLOR;
use sver_sdk::abi::draw::gray;
use sver_sdk::abi::input::{
    event_character, event_code, event_flags, key_code, key_flag, mouse_button,
};
use sver_sdk::abi::settings::{
    PREVIEW_SECONDS, SETTINGS_MAX, Settings, format_u32, parse as parse_settings, parse_u32,
    valid_theme_name,
};
use sver_sdk::abi::syscall::{
    self, DIALOG_BUTTON_CANCEL, DIALOG_BUTTON_NO, DIALOG_BUTTON_OK, DIALOG_BUTTON_YES, is_error,
};
use sver_sdk::abi::ui::anchor;
use sver_sdk::abi::ui::control_kind::{BUTTON, LABEL, RADIO, ROW, TEXT_FIELD};
use sver_sdk::paint::{Canvas, FORMAT_GRAY, FORMAT_RGB, Undo};
use sver_sdk::{ControlDesc, DrawList, Event, StaticCell, Window, entry};

entry!();

const WIN_W: u16 = 560;
const WIN_H: u16 = 310;
const MIN_W: u16 = 480;
const MIN_H: u16 = 280;
const PATH_MAX: usize = 256;
const STATUS_MAX: usize = 64;
const THEME_ID_MAX: usize = 63;
const NAME_MAX: usize = 64;
const MANIFEST_MAX: usize = 512;
const THEME_MAX_SIDE: u32 = 128;
const CLOSE_MAX_HEIGHT: u32 = 42;
const MAX_IMAGE_FILE: usize = 8 + (THEME_MAX_SIDE as usize * THEME_MAX_SIDE as usize * 4);
/// 28 KiB draw-list buffer: 4 KiB ops and 24 KiB data.
const LIST_WORDS_PAINT: usize = 7168;

const PANEL_W: u16 = 172;

const STATUS_ID: u32 = 1;
const ART_ROW_ID: u32 = 20;
const TOOL_ROW_ID: u32 = 21;
const BOTTOM_ROW_ID: u32 = 22;

const ART_FOCUS_ID: u32 = 30;
const ART_UNFOCUSED_ID: u32 = 31;
const ART_CLOSE_FOCUS_ID: u32 = 32;
const ART_CLOSE_UNFOCUSED_ID: u32 = 33;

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
const FIELD_X_ID: u32 = 110;
const FIELD_Y_ID: u32 = 111;
const FIELD_W_ID: u32 = 112;
const FIELD_H_ID: u32 = 113;
const APPLY_ID: u32 = 114;
const FACTS_ID: u32 = 115;
const PREVIEW_ID: u32 = 120;
const STOP_PREVIEW_ID: u32 = 121;
const PREVIEW_DIALOG_ID: u32 = 122;

const MENU_NEW_THEME: u32 = 1;
const MENU_OPEN_THEME: u32 = 2;
const MENU_SAVE: u32 = 3;
const MENU_SAVE_AS: u32 = 4;
const MENU_CLOSE: u32 = 5;
const MENU_UNDO: u32 = 6;
const MENU_REDO: u32 = 7;
const MENU_ZOOM_IN: u32 = 8;
const MENU_ZOOM_OUT: u32 = 9;
const MENU_ZOOM_RESET: u32 = 10;
const MENU_GUIDE: u32 = 11;
const MENU_COPY: u32 = 12;

const VIEW_X: i32 = 4;
const VIEW_Y: i32 = 52;
const VIEW_BOTTOM_GAP: i32 = 76;
const WHEEL_STEP: i32 = 32;
const ZOOM_LEVELS: [i32; 5] = [1, 2, 4, 8, 16];

const PALETTE_X: i32 = 4;
const PALETTE_SWATCH: i32 = 12;
const PALETTE_GAP: i32 = 2;
const PALETTE_BAR_Y: i32 = 72;
const PALETTE_BAR_H: i32 = 24;
const PALETTE_SWATCH_Y: i32 = 6;

const DIALOG_NONE: u32 = 0;
const DIALOG_CONFIRM: u32 = 1;
const DIALOG_PICKER: u32 = 2;
const DIALOG_MESSAGE: u32 = 3;

const FILE_DIALOG_NONE: u32 = 0;
const FILE_DIALOG_OPEN_THEME: u32 = 1;
const FILE_DIALOG_SAVE: u32 = 2;
const FILE_DIALOG_NEW: u32 = 3;

const ART_NAMES: [&[u8]; 4] = [b"focus", b"unfocused", b"close focus", b"close unfocused"];
const ART_DEFAULT_NAMES: [&[u8]; 4] = [
    b"focus.svi",
    b"unfocused.svi",
    b"close_focus.svi",
    b"close_unfocused.svi",
];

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
    NewTheme,
    Open,
}

struct ParsedTheme {
    names: [[u8; NAME_MAX]; 4],
    lens: [usize; 4],
    inner: [u32; 4],
}

struct App {
    canvas: [Option<Canvas>; 4],
    undo: [Undo; 4],
    zoom_index: [usize; 4],
    scroll_x: [i32; 4],
    scroll_y: [i32; 4],
    art: usize,
    theme_id: [u8; THEME_ID_MAX],
    theme_id_len: usize,
    names: [[u8; NAME_MAX]; 4],
    name_lens: [usize; 4],
    inner: [u32; 4],
    width: u32,
    height: u32,
    status: [u8; STATUS_MAX],
    status_len: usize,
    changed: bool,
    guide_on: bool,
    dialog: u32,
    pending_action: Action,
    file_dialog: u32,
    previewing: bool,
    preview_deadline: u64,
    tool: Tool,
    active: Active,
    original: Option<Vec<u32>>,
    stroke_start: (i32, i32),
    stroke_last: (i32, i32),
    stroke_changed: bool,
    mouse_buttons: u32,
    panning: bool,
    pan_last: (i32, i32),
    color_gray: u32,
    color_rgb: u32,
    full_redraw: bool,
}

impl App {
    const fn new() -> Self {
        Self {
            canvas: [None, None, None, None],
            undo: [const { Undo::new() }; 4],
            zoom_index: [0; 4],
            scroll_x: [0; 4],
            scroll_y: [0; 4],
            art: 0,
            theme_id: [0; THEME_ID_MAX],
            theme_id_len: 0,
            names: [[0; NAME_MAX]; 4],
            name_lens: [0; 4],
            inner: [4, 16, 56, 28],
            width: WIN_W as u32,
            height: WIN_H as u32,
            status: [0; STATUS_MAX],
            status_len: 0,
            changed: false,
            guide_on: true,
            dialog: DIALOG_NONE,
            pending_action: Action::None,
            file_dialog: FILE_DIALOG_NONE,
            previewing: false,
            preview_deadline: 0,
            tool: Tool::Pencil,
            active: Active::None,
            original: None,
            stroke_start: (0, 0),
            stroke_last: (0, 0),
            stroke_changed: false,
            mouse_buttons: 0,
            panning: false,
            pan_last: (0, 0),
            color_gray: 15,
            color_rgb: 0x00ff_ffff,
            full_redraw: true,
        }
    }

    fn canvas(&self) -> &Canvas {
        self.canvas[self.art].as_ref().expect("canvas")
    }

    fn canvas_mut(&mut self) -> &mut Canvas {
        self.canvas[self.art].as_mut().expect("canvas")
    }

    fn zoom(&self) -> i32 {
        ZOOM_LEVELS[self.zoom_index[self.art]]
    }

    fn view_rect(&self) -> (i32, i32, u32, u32) {
        let vw = self.width.saturating_sub((PANEL_W as u32) + 12);
        let vh = self
            .height
            .saturating_sub((VIEW_Y + VIEW_BOTTOM_GAP) as u32);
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
            vx - self.scroll_x[self.art]
        };
        let oy = if drawn_h <= vh as i32 {
            vy + ((vh as i32 - drawn_h) / 2)
        } else {
            vy - self.scroll_y[self.art]
        };
        (ox, oy)
    }

    fn clamp_scroll(&mut self) {
        let view = self.view_rect();
        let zoom = self.zoom();
        let art = self.art;
        let canvas = self.canvas();
        let max_x = (canvas.width as i32 * zoom - view.2 as i32).max(0);
        let max_y = (canvas.height as i32 * zoom - view.3 as i32).max(0);
        self.scroll_x[art] = self.scroll_x[art].clamp(0, max_x);
        self.scroll_y[art] = self.scroll_y[art].clamp(0, max_y);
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
        let img_x1 = ox + canvas.width as i32 * zoom;
        let img_y1 = oy + canvas.height as i32 * zoom;
        let x0 = vx.max(ox);
        let y0 = vy.max(oy);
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
        if self.theme_id_len > 0 {
            let take = self.theme_id_len.min(24);
            push_bytes(&mut buf, &mut len, &self.theme_id[..take]);
        } else {
            push_bytes(&mut buf, &mut len, b"untitled");
        }
        push_bytes(&mut buf, &mut len, b" ");
        push_bytes(&mut buf, &mut len, ART_NAMES[self.art]);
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

    fn show_error(&mut self, window: &Window, title: &[u8], message: &'static [u8]) {
        let _ = window.alert(title, message);
        self.set_status(message);
    }

    fn reset_defaults(&mut self) {
        let format = Self::display_format();
        let fill = if format == FORMAT_GRAY {
            15
        } else {
            0x00ff_ffff
        };
        let sizes: [(u32, u32); 4] = [(64, 48), (64, 48), (36, 12), (36, 12)];
        for (index, &(width, height)) in sizes.iter().enumerate() {
            self.canvas[index] = Canvas::new(width, height, format, fill);
            self.undo[index].clear();
            self.zoom_index[index] = 0;
            self.scroll_x[index] = 0;
            self.scroll_y[index] = 0;
            let name = ART_DEFAULT_NAMES[index];
            self.names[index][..name.len()].copy_from_slice(name);
            self.name_lens[index] = name.len();
        }
        self.inner = [4, 16, 56, 28];
        self.art = 0;
        self.active = Active::None;
        self.original = None;
        self.stroke_changed = false;
        self.panning = false;
        self.changed = false;
        self.theme_id = [0; THEME_ID_MAX];
        self.theme_id_len = 0;
    }

    fn theme_id_from_arg(path: &[u8]) -> Option<&[u8]> {
        let rest = path.strip_prefix(b"themes/")?;
        let mut parts = rest.split(|&byte| byte == b'/');
        let id = parts.next()?;
        if !valid_theme_name(id) {
            return None;
        }
        match parts.next() {
            None => Some(id),
            Some(name) => {
                if name.is_empty() || parts.next().is_some() {
                    None
                } else {
                    Some(id)
                }
            }
        }
    }

    fn read_settings_theme() -> Option<([u8; THEME_ID_MAX], usize)> {
        let bytes = read_file(b"settings", SETTINGS_MAX).ok()?;
        for raw in bytes.split(|&byte| byte == b'\n') {
            let line = trim_bytes(raw);
            if line.is_empty() || line[0] == b'#' {
                continue;
            }
            let Some(eq) = line.iter().position(|&byte| byte == b'=') else {
                continue;
            };
            let key = trim_bytes(&line[..eq]);
            let value = trim_bytes(&line[eq + 1..]);
            if key == b"theme" {
                if !valid_theme_name(value) {
                    return None;
                }
                let mut id = [0u8; THEME_ID_MAX];
                id[..value.len()].copy_from_slice(value);
                return Some((id, value.len()));
            }
        }
        None
    }

    fn init_launch(&mut self) {
        self.reset_defaults();
        let mut arg = [0u8; PATH_MAX];
        let count = syscall::app_arg(&mut arg);
        if !is_error(count) && count > 0 {
            let n = (count as usize).min(PATH_MAX - 1);
            let mut id = [0u8; THEME_ID_MAX];
            let id_len = match Self::theme_id_from_arg(&arg[..n]) {
                Some(slice) => {
                    id[..slice.len()].copy_from_slice(slice);
                    slice.len()
                }
                None => {
                    self.set_status(b"bad theme path");
                    return;
                }
            };
            if let Err(message) = self.load_theme(&id[..id_len]) {
                self.reset_defaults();
                self.set_status(message);
            }
            return;
        }
        if let Some((id, id_len)) = Self::read_settings_theme() {
            if let Err(message) = self.load_theme(&id[..id_len]) {
                self.reset_defaults();
                self.set_status(message);
            }
        }
    }

    fn load_theme(&mut self, id: &[u8]) -> Result<(), &'static [u8]> {
        if !valid_theme_name(id) {
            return Err(b"bad theme id");
        }
        let mut base = [0u8; PATH_MAX];
        let base_len = base_path(id, &mut base).ok_or(&b"bad theme id"[..])?;
        let mut path = [0u8; PATH_MAX];
        let manifest_len =
            join_path(&base[..base_len], b"manifest", &mut path).ok_or(&b"bad manifest"[..])?;
        let bytes =
            read_file(&path[..manifest_len], MANIFEST_MAX).map_err(|_| &b"bad manifest"[..])?;
        let parsed = parse_manifest(&bytes)?;
        let mut new_canvases: [Option<Canvas>; 4] = [None, None, None, None];
        let mut sizes = [(0u32, 0u32); 4];
        for index in 0..4 {
            let file_name = &parsed.names[index][..parsed.lens[index]];
            let file_len =
                join_path(&base[..base_len], file_name, &mut path).ok_or(&b"bad manifest"[..])?;
            let data =
                read_file(&path[..file_len], MAX_IMAGE_FILE).map_err(|_| &b"bad image"[..])?;
            let canvas = Canvas::from_svi(&data).ok_or(&b"bad image"[..])?;
            if canvas.width > THEME_MAX_SIDE || canvas.height > THEME_MAX_SIDE {
                return Err(b"image is too large");
            }
            sizes[index] = (canvas.width, canvas.height);
            new_canvases[index] = Some(canvas);
        }
        if sizes[0] != sizes[1] {
            return Err(b"frames must match");
        }
        let [ix, iy, iw, ih] = parsed.inner;
        if !(16..=48).contains(&iy) {
            return Err(b"title bar height must be 16 to 48");
        }
        if iw == 0
            || ih == 0
            || ix.checked_add(iw).is_none_or(|end| end > sizes[0].0)
            || iy.checked_add(ih).is_none_or(|end| end > sizes[0].1)
        {
            return Err(b"inner rectangle must fit the image");
        }
        for index in 2..4 {
            let (width, height) = sizes[index];
            if height == 0 || height > CLOSE_MAX_HEIGHT || width != height * 3 {
                return Err(b"close art must be 3 equal cells");
            }
        }
        self.stop_preview_quiet();
        self.canvas = new_canvases;
        for index in 0..4 {
            self.undo[index].clear();
            self.zoom_index[index] = 0;
            self.scroll_x[index] = 0;
            self.scroll_y[index] = 0;
        }
        self.names = parsed.names;
        self.name_lens = parsed.lens;
        self.inner = parsed.inner;
        self.theme_id = [0; THEME_ID_MAX];
        self.theme_id[..id.len()].copy_from_slice(id);
        self.theme_id_len = id.len();
        self.art = 0;
        self.active = Active::None;
        self.original = None;
        self.stroke_changed = false;
        self.panning = false;
        self.changed = false;
        self.set_status(b"opened");
        Ok(())
    }

    fn validate_theme(&self) -> Result<(), &'static [u8]> {
        for index in 0..4 {
            let canvas = self.canvas[index].as_ref().expect("canvas");
            if canvas.width == 0
                || canvas.height == 0
                || canvas.width > THEME_MAX_SIDE
                || canvas.height > THEME_MAX_SIDE
            {
                return Err(b"image is too large");
            }
        }
        let focus = self.canvas[0].as_ref().expect("canvas");
        let unfocused = self.canvas[1].as_ref().expect("canvas");
        if focus.width != unfocused.width || focus.height != unfocused.height {
            return Err(b"frames must match");
        }
        let [x, y, w, h] = self.inner;
        if !(16..=48).contains(&y) {
            return Err(b"title bar height must be 16 to 48");
        }
        if w == 0
            || h == 0
            || x.checked_add(w).is_none_or(|end| end > focus.width)
            || y.checked_add(h).is_none_or(|end| end > focus.height)
        {
            return Err(b"inner rectangle must fit the image");
        }
        for index in 2..4 {
            let close = self.canvas[index].as_ref().expect("canvas");
            if close.height == 0
                || close.height > CLOSE_MAX_HEIGHT
                || close.width != close.height * 3
            {
                return Err(b"close art must be 3 equal cells");
            }
        }
        Ok(())
    }

    fn build_manifest(&self, out: &mut [u8; MANIFEST_MAX]) -> Option<usize> {
        let mut len = 0usize;
        let mut ok = true;
        for index in 0..2 {
            let key: &[u8] = if index == 0 {
                b"frame_focus="
            } else {
                b"frame_unfocused="
            };
            ok &= push_part(out, &mut len, key);
            ok &= push_part(out, &mut len, &self.names[index][..self.name_lens[index]]);
            ok &= push_part(out, &mut len, b" ");
            for (slot, &value) in self.inner.iter().enumerate() {
                if slot > 0 {
                    ok &= push_part(out, &mut len, b",");
                }
                ok &= push_number(out, &mut len, value);
            }
            ok &= push_part(out, &mut len, b"\n");
        }
        for index in 2..4 {
            let key: &[u8] = if index == 2 {
                b"close_focus="
            } else {
                b"close_unfocused="
            };
            ok &= push_part(out, &mut len, key);
            ok &= push_part(out, &mut len, &self.names[index][..self.name_lens[index]]);
            ok &= push_part(out, &mut len, b"\n");
        }
        if ok { Some(len) } else { None }
    }

    fn write_theme(&self, id: &[u8]) -> Result<(), &'static [u8]> {
        self.validate_theme()?;
        let mut manifest = [0u8; MANIFEST_MAX];
        let manifest_len = self
            .build_manifest(&mut manifest)
            .ok_or(&b"bad manifest"[..])?;
        let mut base = [0u8; PATH_MAX];
        let base_len = base_path(id, &mut base).ok_or(&b"bad theme id"[..])?;
        let mut path = [0u8; PATH_MAX];
        let path_len =
            join_path(&base[..base_len], b"manifest", &mut path).ok_or(&b"bad manifest"[..])?;
        if !write_file(&path[..path_len], &manifest[..manifest_len]) {
            return Err(b"save failed");
        }
        for index in 0..4 {
            let name = &self.names[index][..self.name_lens[index]];
            let len = join_path(&base[..base_len], name, &mut path).ok_or(&b"bad manifest"[..])?;
            let bytes = self.canvas[index].as_ref().expect("canvas").to_svi();
            if !write_file(&path[..len], &bytes) {
                return Err(b"save failed");
            }
        }
        Ok(())
    }

    fn saved_theme() -> ([u32; 16], [u8; THEME_ID_MAX], usize) {
        let defaults = Settings::default();
        let parsed = read_file(b"settings", SETTINGS_MAX)
            .ok()
            .and_then(|bytes| parse_settings(&bytes));
        let settings = match parsed {
            Some(settings) => settings,
            None => defaults,
        };
        let words = settings.theme.to_words();
        let mut id = [0u8; THEME_ID_MAX];
        let name = settings.theme_name();
        let id_len = name.len().min(THEME_ID_MAX);
        id[..id_len].copy_from_slice(&name[..id_len]);
        (words, id, id_len)
    }

    fn stop_preview_quiet(&mut self) {
        if !self.previewing {
            return;
        }
        let (words, saved_id, saved_len) = Self::saved_theme();
        let _ = syscall::theme_set(&words, &saved_id[..saved_len]);
        self.previewing = false;
    }

    fn start_preview(&mut self, window: &Window) -> bool {
        if self.theme_id_len == 0 {
            self.show_error(window, b"Preview", b"save the theme first");
            return true;
        }
        let id = self.theme_id;
        let id_len = self.theme_id_len;
        if let Err(message) = self.write_theme(&id[..id_len]) {
            self.show_error(window, b"Preview", message);
            return true;
        }
        self.changed = false;
        let (words, _, _) = Self::saved_theme();
        match window.theme_preview(&words, &id[..id_len]) {
            Ok(()) => {
                self.previewing = true;
                let now = sver_sdk::clock_millis().unwrap_or(0);
                self.preview_deadline = now + PREVIEW_SECONDS * 1000;
                self.set_status(b"previewing");
            }
            Err(_) => self.set_status(b"preview failed"),
        }
        true
    }

    fn stop_preview(&mut self, window: &Window) -> bool {
        let (words, saved_id, saved_len) = Self::saved_theme();
        let result = window.theme_set(&words, &saved_id[..saved_len]);
        self.previewing = false;
        if result.is_ok() {
            self.set_status(b"preview stopped");
        } else {
            self.set_status(b"preview failed");
        }
        true
    }

    fn preview_dialog(&mut self, window: &Window) -> bool {
        if self.dialog != DIALOG_NONE || self.file_dialog != FILE_DIALOG_NONE {
            return false;
        }
        if window
            .alert(b"Preview dialog", b"This is the dialog frame.")
            .is_ok()
        {
            self.dialog = DIALOG_MESSAGE;
            self.set_status(b"dialog shown");
        } else {
            self.set_status(b"dialog failed");
        }
        true
    }

    fn begin_file_dialog(&mut self, window: &Window, state: u32, title: &[u8]) {
        if self.file_dialog != FILE_DIALOG_NONE || self.dialog != DIALOG_NONE {
            return;
        }
        let host_kind = if state == FILE_DIALOG_OPEN_THEME {
            syscall::FILE_DIALOG_OPEN
        } else {
            syscall::FILE_DIALOG_SAVE
        };
        if window.file_dialog(host_kind, title, b"themes").is_ok() {
            self.file_dialog = state;
            self.set_status(b"choose a theme");
        } else {
            self.set_status(b"dialog failed");
        }
    }

    fn begin_picker(&mut self, window: &Window) -> bool {
        if self.dialog != DIALOG_NONE || self.file_dialog != FILE_DIALOG_NONE {
            return false;
        }
        let result = if self.canvas().format == FORMAT_GRAY {
            window.gray_picker(b"Color", b"Pick a gray level", self.color_gray)
        } else {
            window.rgb_picker(
                b"Color",
                b"Pick a color",
                0x8000_0000 | (self.color_rgb & 0x00ff_ffff),
            )
        };
        if result.is_ok() {
            self.dialog = DIALOG_PICKER;
            false
        } else {
            self.set_status(b"dialog failed");
            true
        }
    }

    fn show_fields(&self, window: &Window) {
        let ids = [FIELD_X_ID, FIELD_Y_ID, FIELD_W_ID, FIELD_H_ID];
        for index in 0..4 {
            let mut digits = [0u8; 10];
            let count = format_u32(self.inner[index], &mut digits);
            let _ = window.control_set_text(ids[index], &digits[..count]);
        }
    }

    fn show_facts(&self, window: &Window) {
        let mut buf = [0u8; 64];
        let mut len = 0usize;
        let canvas = self.canvas();
        if self.art < 2 {
            let [x, y, w, h] = self.inner;
            let right = canvas.width.saturating_sub(x.saturating_add(w));
            let bottom = canvas.height.saturating_sub(y.saturating_add(h));
            push_decimal(&mut buf, &mut len, canvas.width);
            push_bytes(&mut buf, &mut len, b"x");
            push_decimal(&mut buf, &mut len, canvas.height);
            push_bytes(&mut buf, &mut len, b" ");
            push_decimal(&mut buf, &mut len, x);
            push_bytes(&mut buf, &mut len, b"/");
            push_decimal(&mut buf, &mut len, y);
            push_bytes(&mut buf, &mut len, b"/");
            push_decimal(&mut buf, &mut len, right);
            push_bytes(&mut buf, &mut len, b"/");
            push_decimal(&mut buf, &mut len, bottom);
        } else {
            push_decimal(&mut buf, &mut len, canvas.width);
            push_bytes(&mut buf, &mut len, b"x");
            push_decimal(&mut buf, &mut len, canvas.height);
            push_bytes(&mut buf, &mut len, b" cell ");
            push_decimal(&mut buf, &mut len, canvas.height);
        }
        let _ = window.control_set_text(FACTS_ID, &buf[..len]);
    }

    fn apply_fields(&mut self, window: &Window) -> bool {
        if self.art >= 2 {
            self.set_status(b"select a frame");
            return true;
        }
        let ids = [FIELD_X_ID, FIELD_Y_ID, FIELD_W_ID, FIELD_H_ID];
        let mut values = [0u32; 4];
        for index in 0..4 {
            let mut buf = [0u8; 32];
            let count = match window.control_get_text(ids[index], &mut buf) {
                Ok(count) if count > 0 && count < buf.len() => count,
                _ => {
                    self.set_status(b"inner rectangle must fit the image");
                    return true;
                }
            };
            match parse_u32(&buf[..count]) {
                Some(value) => values[index] = value,
                None => {
                    self.set_status(b"inner rectangle must fit the image");
                    return true;
                }
            }
        }
        let [x, y, w, h] = values;
        if !(16..=48).contains(&y) {
            self.set_status(b"title bar height must be 16 to 48");
            return true;
        }
        let (frame_w, frame_h) = {
            let canvas = self.canvas();
            (canvas.width, canvas.height)
        };
        if w == 0
            || h == 0
            || x.checked_add(w).is_none_or(|end| end > frame_w)
            || y.checked_add(h).is_none_or(|end| end > frame_h)
        {
            self.set_status(b"inner rectangle must fit the image");
            return true;
        }
        if self.inner != values {
            self.inner = values;
            self.changed = true;
            self.set_status(b"modified");
            self.show_facts(window);
        } else {
            self.set_status(b"inner rectangle set");
        }
        true
    }

    fn switch_art(&mut self, index: usize, window: &Window) -> bool {
        if index == self.art || index >= 4 {
            return false;
        }
        self.cancel_stroke();
        self.art = index;
        if index < 2 {
            self.show_fields(window);
        }
        self.show_facts(window);
        true
    }

    fn select_art_radio(&self, window: &Window) {
        let ids = [
            ART_FOCUS_ID,
            ART_UNFOCUSED_ID,
            ART_CLOSE_FOCUS_ID,
            ART_CLOSE_UNFOCUSED_ID,
        ];
        let _ = window.control_set_checked(ids[self.art], true);
    }

    fn request_save(&mut self, window: &Window, save_as: bool) -> bool {
        if save_as || self.theme_id_len == 0 {
            self.begin_file_dialog(window, FILE_DIALOG_SAVE, b"Save theme");
            return true;
        }
        let id = self.theme_id;
        let id_len = self.theme_id_len;
        match self.write_theme(&id[..id_len]) {
            Ok(()) => {
                self.changed = false;
                self.set_status(b"saved");
            }
            Err(message) => self.show_error(window, b"Save theme", message),
        }
        true
    }

    fn run_action(&mut self, window: &Window, action: Action) {
        match action {
            Action::None => {}
            Action::Close => syscall::exit(0),
            Action::NewTheme => self.begin_file_dialog(window, FILE_DIALOG_NEW, b"New theme"),
            Action::Open => self.begin_file_dialog(window, FILE_DIALOG_OPEN_THEME, b"Open theme"),
        }
    }

    fn request_action(&mut self, window: &Window, action: Action) -> bool {
        if action == Action::None {
            return false;
        }
        if self.changed {
            if self.dialog != DIALOG_NONE || self.file_dialog != FILE_DIALOG_NONE {
                return false;
            }
            self.pending_action = action;
            self.dialog = DIALOG_CONFIRM;
            let buttons = DIALOG_BUTTON_YES | DIALOG_BUTTON_NO | DIALOG_BUTTON_CANCEL;
            if window
                .confirm(b"Save changes", b"Save changes first?", buttons)
                .is_err()
            {
                self.dialog = DIALOG_NONE;
                self.pending_action = Action::None;
                self.set_status(b"dialog failed");
            }
            return true;
        }
        self.run_action(window, action);
        true
    }

    fn on_file_dialog(&mut self, window: &Window, chosen: bool) -> bool {
        let kind = self.file_dialog;
        self.file_dialog = FILE_DIALOG_NONE;
        if kind == FILE_DIALOG_NONE {
            return false;
        }
        if !chosen {
            self.pending_action = Action::None;
            self.clear_status();
            return true;
        }
        let mut path = [0u8; PATH_MAX];
        let count = match window.file_dialog_path(&mut path) {
            Ok(count) if count > 0 && count < PATH_MAX => count,
            _ => {
                self.pending_action = Action::None;
                self.set_status(b"path failed");
                return true;
            }
        };
        let id = match Self::theme_id_from_arg(&path[..count]) {
            Some(id) if !id.is_empty() && id.len() <= THEME_ID_MAX => {
                let mut buf = [0u8; THEME_ID_MAX];
                buf[..id.len()].copy_from_slice(id);
                (buf, id.len())
            }
            _ => {
                self.pending_action = Action::None;
                let title = match kind {
                    FILE_DIALOG_OPEN_THEME => &b"Open theme"[..],
                    FILE_DIALOG_NEW => &b"New theme"[..],
                    _ => &b"Save theme"[..],
                };
                self.show_error(window, title, b"bad theme path");
                return true;
            }
        };
        let (id, id_len) = id;
        if kind == FILE_DIALOG_OPEN_THEME {
            self.pending_action = Action::None;
            match self.load_theme(&id[..id_len]) {
                Ok(()) => {
                    self.show_fields(window);
                    self.show_facts(window);
                    self.select_art_radio(window);
                }
                Err(message) => self.show_error(window, b"Open theme", message),
            }
            return true;
        }
        let title: &[u8] = if kind == FILE_DIALOG_NEW {
            b"New theme"
        } else {
            b"Save theme"
        };
        if let Err(message) = ensure_folder(&id[..id_len]) {
            self.pending_action = Action::None;
            self.show_error(window, title, message);
            return true;
        }
        if kind == FILE_DIALOG_NEW {
            self.stop_preview_quiet();
            self.reset_defaults();
            self.theme_id[..id_len].copy_from_slice(&id[..id_len]);
            self.theme_id_len = id_len;
            match self.write_theme(&id[..id_len]) {
                Ok(()) => {
                    self.changed = false;
                    self.set_status(b"new");
                    self.show_fields(window);
                    self.show_facts(window);
                    self.select_art_radio(window);
                }
                Err(message) => self.show_error(window, title, message),
            }
            self.pending_action = Action::None;
            return true;
        }
        match self.write_theme(&id[..id_len]) {
            Ok(()) => {
                self.theme_id = [0; THEME_ID_MAX];
                self.theme_id[..id_len].copy_from_slice(&id[..id_len]);
                self.theme_id_len = id_len;
                self.changed = false;
                self.set_status(b"saved");
                let action = self.pending_action;
                self.pending_action = Action::None;
                self.run_action(window, action);
            }
            Err(message) => {
                self.pending_action = Action::None;
                self.show_error(window, title, message);
            }
        }
        true
    }

    fn on_dialog(&mut self, window: &Window, button: u32, color: u32) -> bool {
        match self.dialog {
            DIALOG_CONFIRM => {
                self.dialog = DIALOG_NONE;
                let action = self.pending_action;
                self.pending_action = Action::None;
                match button {
                    DIALOG_BUTTON_YES => {
                        if self.theme_id_len > 0 {
                            let id = self.theme_id;
                            let id_len = self.theme_id_len;
                            match self.write_theme(&id[..id_len]) {
                                Ok(()) => {
                                    self.changed = false;
                                    self.set_status(b"saved");
                                    self.run_action(window, action);
                                }
                                Err(message) => self.show_error(window, b"Save theme", message),
                            }
                        } else {
                            self.pending_action = action;
                            self.begin_file_dialog(window, FILE_DIALOG_SAVE, b"Save theme");
                        }
                        true
                    }
                    DIALOG_BUTTON_NO => {
                        self.run_action(window, action);
                        true
                    }
                    _ => true,
                }
            }
            DIALOG_PICKER => {
                self.dialog = DIALOG_NONE;
                if button == DIALOG_BUTTON_OK {
                    if self.canvas().format == FORMAT_GRAY {
                        self.color_gray = color & 0x0f;
                    } else {
                        self.color_rgb = color & 0x00ff_ffff;
                    }
                    true
                } else {
                    false
                }
            }
            DIALOG_MESSAGE => {
                self.dialog = DIALOG_NONE;
                self.clear_status();
                true
            }
            _ => false,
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
        let art = self.art;
        let canvas = self.canvas[art].as_mut().expect("canvas");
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
                    let art = self.art;
                    self.undo[art].push(original);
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
                let art = self.art;
                self.undo[art].push(original);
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
                    let art = self.art;
                    let old_x = self.scroll_x[art];
                    let old_y = self.scroll_y[art];
                    self.scroll_x[art] -= dx;
                    self.scroll_y[art] -= dy;
                    self.clamp_scroll();
                    if self.scroll_x[art] != old_x || self.scroll_y[art] != old_y {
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
        let art = self.art;
        let old = self.scroll_y[art];
        self.scroll_y[art] -= delta * WHEEL_STEP;
        self.clamp_scroll();
        self.scroll_y[art] != old
    }

    fn set_zoom_index(&mut self, index: usize) -> bool {
        if index == self.zoom_index[self.art] || index >= ZOOM_LEVELS.len() {
            return false;
        }
        let view = self.view_rect();
        let art = self.art;
        let old_zoom = self.zoom();
        let (ox, oy) = self.image_origin(view, old_zoom);
        let cx = view.0 + view.2 as i32 / 2;
        let cy = view.1 + view.3 as i32 / 2;
        let sx16 = (cx - ox) as i64 * 16 / old_zoom as i64;
        let sy16 = (cy - oy) as i64 * 16 / old_zoom as i64;
        let new_zoom = ZOOM_LEVELS[index];
        let new_ox = cx as i64 - sx16 * new_zoom as i64 / 16;
        let new_oy = cy as i64 - sy16 * new_zoom as i64 / 16;
        self.zoom_index[art] = index;
        self.scroll_x[art] = view.0 - new_ox as i32;
        self.scroll_y[art] = view.1 - new_oy as i32;
        self.clamp_scroll();
        true
    }

    fn zoom_in(&mut self) -> bool {
        let index = self.zoom_index[self.art];
        if index + 1 < ZOOM_LEVELS.len() {
            self.set_zoom_index(index + 1)
        } else {
            false
        }
    }

    fn zoom_out(&mut self) -> bool {
        let index = self.zoom_index[self.art];
        if index > 0 {
            self.set_zoom_index(index - 1)
        } else {
            false
        }
    }

    fn reset_zoom(&mut self) -> bool {
        let art = self.art;
        let changed =
            self.zoom_index[art] != 0 || self.scroll_x[art] != 0 || self.scroll_y[art] != 0;
        self.zoom_index[art] = 0;
        self.scroll_x[art] = 0;
        self.scroll_y[art] = 0;
        changed
    }

    fn undo(&mut self) -> bool {
        if self.active != Active::None {
            return false;
        }
        let art = self.art;
        let changed = {
            let canvas = self.canvas[art].as_mut().expect("canvas");
            self.undo[art].undo(&mut canvas.pixels)
        };
        if changed {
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
        let art = self.art;
        let changed = {
            let canvas = self.canvas[art].as_mut().expect("canvas");
            self.undo[art].redo(&mut canvas.pixels)
        };
        if changed {
            self.changed = true;
            self.set_status(b"redo");
        } else {
            self.set_status(b"nothing to redo");
        }
        true
    }

    fn copy_to_other(&mut self) -> bool {
        if self.active != Active::None {
            return false;
        }
        let from = self.art;
        let to = from ^ 1;
        let (width, height, format, pixels) = {
            let canvas = self.canvas[from].as_ref().expect("canvas");
            (
                canvas.width,
                canvas.height,
                canvas.format,
                canvas.pixels.clone(),
            )
        };
        let same_shape = {
            let canvas = self.canvas[to].as_ref().expect("canvas");
            canvas.width == width && canvas.height == height && canvas.format == format
        };
        if same_shape && self.canvas[to].as_ref().expect("canvas").pixels == pixels {
            self.set_status(b"art is the same");
            return true;
        }
        if same_shape {
            let target = self.canvas[to].as_mut().expect("canvas");
            let old = target.pixels.clone();
            target.pixels.copy_from_slice(&pixels);
            self.undo[to].push(old);
        } else {
            self.canvas[to] = Canvas::new(width, height, format, 0);
            let target = self.canvas[to].as_mut().expect("canvas");
            target.pixels = pixels;
            self.undo[to].clear();
        }
        self.changed = true;
        self.set_status(match to {
            0 => b"copied to focus",
            1 => b"copied to unfocused",
            2 => b"copied to close focus",
            _ => b"copied to close unfocused",
        });
        true
    }

    fn on_change(&mut self, window: &Window, control: u32, data: u32) -> bool {
        if data == 0 {
            return false;
        }
        match control {
            ART_FOCUS_ID => self.switch_art(0, window),
            ART_UNFOCUSED_ID => self.switch_art(1, window),
            ART_CLOSE_FOCUS_ID => self.switch_art(2, window),
            ART_CLOSE_UNFOCUSED_ID => self.switch_art(3, window),
            PENCIL_ID => {
                self.tool = Tool::Pencil;
                false
            }
            LINE_ID => {
                self.tool = Tool::Line;
                false
            }
            RECT_ID => {
                self.tool = Tool::Rect;
                false
            }
            FILL_ID => {
                self.tool = Tool::Fill;
                false
            }
            PICK_ID => {
                self.tool = Tool::Pick;
                false
            }
            _ => false,
        }
    }

    fn on_button(&mut self, window: &Window, control: u32) -> bool {
        match control {
            UNDO_ID => self.undo(),
            REDO_ID => self.redo(),
            COLOR_ID => self.begin_picker(window),
            ZOOM_IN_ID => self.zoom_in(),
            ZOOM_OUT_ID => self.zoom_out(),
            APPLY_ID => self.apply_fields(window),
            PREVIEW_ID => self.start_preview(window),
            STOP_PREVIEW_ID => self.stop_preview(window),
            PREVIEW_DIALOG_ID => self.preview_dialog(window),
            _ => false,
        }
    }

    fn on_menu(&mut self, window: &Window, id: u32) -> bool {
        match id {
            MENU_NEW_THEME => self.request_action(window, Action::NewTheme),
            MENU_OPEN_THEME => self.request_action(window, Action::Open),
            MENU_SAVE => self.request_save(window, false),
            MENU_SAVE_AS => self.request_save(window, true),
            MENU_CLOSE => self.request_action(window, Action::Close),
            MENU_UNDO => self.undo(),
            MENU_REDO => self.redo(),
            MENU_COPY => self.copy_to_other(),
            MENU_ZOOM_IN => self.zoom_in(),
            MENU_ZOOM_OUT => self.zoom_out(),
            MENU_ZOOM_RESET => self.reset_zoom(),
            MENU_GUIDE => {
                self.guide_on = !self.guide_on;
                self.set_status(if self.guide_on {
                    b"guide on"
                } else {
                    b"guide off"
                });
                true
            }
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
            c if c == b'n' as u32 || c == b'N' as u32 => {
                self.request_action(window, Action::NewTheme)
            }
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
        // Split guide over the image only.
        if self.guide_on {
            let ix0 = ox.max(vx);
            let iy0 = oy.max(vy);
            let ix1 = (ox + drawn_w).min(vx + vw as i32);
            let iy1 = (oy + drawn_h).min(vy + vh as i32);
            if ix1 > ix0 && iy1 > iy0 {
                list.begin(handle);
                list.clip(ix0, iy0, (ix1 - ix0) as u32, (iy1 - iy0) as u32);
                if self.art < 2 {
                    let [ix, iy, iw, ih] = self.inner;
                    let xs = [ox + ix as i32 * zoom, ox + (ix + iw) as i32 * zoom];
                    let ys = [oy + iy as i32 * zoom, oy + (iy + ih) as i32 * zoom];
                    for sx in xs {
                        list.fill(sx, vy, 1, vh, gray(0));
                        list.fill(sx + 1, vy, 1, vh, gray(15));
                    }
                    for sy in ys {
                        list.fill(vx, sy, vw, 1, gray(0));
                        list.fill(vx, sy + 1, vw, 1, gray(15));
                    }
                } else {
                    let cell = canvas.height as i32;
                    let xs = [ox + cell * zoom, ox + cell * 2 * zoom];
                    for sx in xs {
                        list.fill(sx, vy, 1, vh, gray(0));
                        list.fill(sx + 1, vy, 1, vh, gray(15));
                    }
                }
                if list.submit().is_err() {
                    return false;
                }
            }
        }
        // Palette bar and swatches.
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

fn push_part(out: &mut [u8], len: &mut usize, bytes: &[u8]) -> bool {
    if *len + bytes.len() > out.len() {
        return false;
    }
    out[*len..*len + bytes.len()].copy_from_slice(bytes);
    *len += bytes.len();
    true
}

fn push_number(out: &mut [u8], len: &mut usize, value: u32) -> bool {
    let mut digits = [0u8; 10];
    let count = format_u32(value, &mut digits);
    push_part(out, len, &digits[..count])
}

fn push_u32(buf: &mut [u8], len: &mut usize, value: u32) {
    push_bytes(buf, len, &value.to_le_bytes());
}

fn trim_bytes(mut bytes: &[u8]) -> &[u8] {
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

fn next_token<'a>(value: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    while *pos < value.len() && (value[*pos] == b' ' || value[*pos] == b'\t') {
        *pos += 1;
    }
    if *pos >= value.len() {
        return None;
    }
    let start = *pos;
    while *pos < value.len() && value[*pos] != b' ' && value[*pos] != b'\t' {
        *pos += 1;
    }
    Some(&value[start..*pos])
}

fn store_name(out: &mut [u8; NAME_MAX], len: &mut usize, name: &[u8]) -> bool {
    if name.is_empty()
        || name.len() > NAME_MAX
        || name == b"."
        || name == b".."
        || name.iter().any(|&byte| byte == b'/' || byte == 0)
    {
        return false;
    }
    out[..name.len()].copy_from_slice(name);
    *len = name.len();
    true
}

fn parse_rect(rect: &[u8]) -> Option<[u32; 4]> {
    let mut values = [0u32; 4];
    let mut count = 0usize;
    for part in rect.split(|&byte| byte == b',') {
        if count >= 4 {
            return None;
        }
        values[count] = parse_u32(part)?;
        count += 1;
    }
    if count != 4 {
        return None;
    }
    Some(values)
}

fn parse_manifest(bytes: &[u8]) -> Result<ParsedTheme, &'static [u8]> {
    if bytes.len() > MANIFEST_MAX || core::str::from_utf8(bytes).is_err() {
        return Err(b"bad manifest");
    }
    let mut names = [[0u8; NAME_MAX]; 4];
    let mut lens = [0usize; 4];
    let mut seen = [false; 4];
    let mut frames = [None, None];
    for raw in bytes.split(|&byte| byte == b'\n') {
        let line = trim_bytes(raw);
        if line.is_empty() || line[0] == b'#' {
            continue;
        }
        let eq = line
            .iter()
            .position(|&byte| byte == b'=')
            .ok_or(&b"bad manifest"[..])?;
        let key = trim_bytes(&line[..eq]);
        let value = trim_bytes(&line[eq + 1..]);
        let index = if key == b"frame_focus" {
            0
        } else if key == b"frame_unfocused" {
            1
        } else if key == b"close_focus" {
            2
        } else if key == b"close_unfocused" {
            3
        } else {
            return Err(b"bad manifest");
        };
        if seen[index] {
            return Err(b"bad manifest");
        }
        seen[index] = true;
        let mut pos = 0usize;
        if index < 2 {
            let file = next_token(value, &mut pos).ok_or(&b"bad manifest"[..])?;
            let rect = next_token(value, &mut pos).ok_or(&b"bad manifest"[..])?;
            if next_token(value, &mut pos).is_some() {
                return Err(b"bad manifest");
            }
            if !store_name(&mut names[index], &mut lens[index], file) {
                return Err(b"bad manifest");
            }
            frames[index] = Some(parse_rect(rect).ok_or(&b"bad manifest"[..])?);
        } else {
            let file = next_token(value, &mut pos).ok_or(&b"bad manifest"[..])?;
            if next_token(value, &mut pos).is_some() {
                return Err(b"bad manifest");
            }
            if !store_name(&mut names[index], &mut lens[index], file) {
                return Err(b"bad manifest");
            }
        }
    }
    if !seen.iter().all(|&value| value) {
        return Err(b"bad manifest");
    }
    let inner = frames[0].ok_or(&b"bad manifest"[..])?;
    let other = frames[1].ok_or(&b"bad manifest"[..])?;
    if inner != other {
        return Err(b"frames must match");
    }
    Ok(ParsedTheme { names, lens, inner })
}

fn base_path(id: &[u8], out: &mut [u8; PATH_MAX]) -> Option<usize> {
    if !valid_theme_name(id) {
        return None;
    }
    let mut len = 0usize;
    if !push_part(out, &mut len, b"themes/") || !push_part(out, &mut len, id) {
        return None;
    }
    Some(len)
}

fn join_path(base: &[u8], name: &[u8], out: &mut [u8; PATH_MAX]) -> Option<usize> {
    let mut len = 0usize;
    if !push_part(out, &mut len, base)
        || !push_part(out, &mut len, b"/")
        || !push_part(out, &mut len, name)
    {
        return None;
    }
    Some(len)
}

fn read_file(path: &[u8], max: usize) -> Result<Vec<u8>, ()> {
    let mut stat = [0u8; 8];
    if syscall::file_stat(path, &mut stat) != 0 {
        return Err(());
    }
    let kind = u32::from_le_bytes([stat[0], stat[1], stat[2], stat[3]]);
    let size = u32::from_le_bytes([stat[4], stat[5], stat[6], stat[7]]) as usize;
    if kind != 1 || size > max {
        return Err(());
    }
    let fd = syscall::file_open(path, false);
    if is_error(fd) {
        return Err(());
    }
    let mut bytes = Vec::with_capacity(size);
    let mut chunk = [0u8; 4096];
    loop {
        let count = syscall::file_read(fd, &mut chunk);
        if is_error(count) {
            let _ = syscall::file_close(fd);
            return Err(());
        }
        if count == 0 {
            break;
        }
        let take = count as usize;
        if bytes.len() + take > max {
            let _ = syscall::file_close(fd);
            return Err(());
        }
        bytes.extend_from_slice(&chunk[..take]);
    }
    if syscall::file_close(fd) != 0 {
        return Err(());
    }
    if bytes.len() != size {
        return Err(());
    }
    Ok(bytes)
}

fn write_file(path: &[u8], bytes: &[u8]) -> bool {
    if syscall::file_create(path) != 0 {
        return false;
    }
    let fd = syscall::file_open(path, true);
    if is_error(fd) {
        return false;
    }
    let mut offset = 0usize;
    while offset < bytes.len() {
        let count = syscall::file_write(fd, &bytes[offset..]);
        if is_error(count) || count == 0 {
            let _ = syscall::file_close(fd);
            return false;
        }
        offset += count as usize;
    }
    syscall::file_close(fd) == 0
}

fn stat_kind(stat: &[u8; 8]) -> u32 {
    u32::from_le_bytes([stat[0], stat[1], stat[2], stat[3]])
}

fn ensure_folder(id: &[u8]) -> Result<(), &'static [u8]> {
    let mut stat = [0u8; 8];
    if syscall::file_stat(b"themes", &mut stat) != 0 {
        if syscall::file_mkdir(b"themes") != 0 && syscall::file_stat(b"themes", &mut stat) != 0 {
            return Err(b"cannot make folder");
        }
    }
    let mut path = [0u8; PATH_MAX];
    let len = base_path(id, &mut path).ok_or(&b"bad theme id"[..])?;
    if syscall::file_stat(&path[..len], &mut stat) == 0 {
        if stat_kind(&stat) == 2 {
            return Ok(());
        }
        return Err(b"not a folder");
    }
    if syscall::file_mkdir(&path[..len]) == 0 {
        Ok(())
    } else {
        Err(b"cannot make folder")
    }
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
            (MENU_NEW_THEME, &b"New theme"[..]),
            (MENU_OPEN_THEME, &b"Open theme"[..]),
            (MENU_SAVE, &b"Save"[..]),
            (MENU_SAVE_AS, &b"Save as"[..]),
            (MENU_CLOSE, &b"Close"[..]),
        ],
    );
    add_menu(
        buf,
        &mut len,
        b"Edit",
        &[
            (MENU_UNDO, &b"Undo"[..]),
            (MENU_REDO, &b"Redo"[..]),
            (MENU_COPY, &b"Copy to other variant"[..]),
        ],
    );
    add_menu(
        buf,
        &mut len,
        b"View",
        &[
            (MENU_ZOOM_IN, &b"Zoom in"[..]),
            (MENU_ZOOM_OUT, &b"Zoom out"[..]),
            (MENU_ZOOM_RESET, &b"100%"[..]),
            (MENU_GUIDE, &b"Show split guide"[..]),
        ],
    );
    len
}

fn setup_controls(window: &Window) {
    let full_row = anchor::LEFT | anchor::RIGHT | anchor::TOP;
    let _ = window.control_set_desc(
        ControlDesc::anchored(ROW, ART_ROW_ID, 4, 4, WIN_W - 8, 20, full_row),
        b"",
    );
    let arts: [(u32, u16, &[u8]); 4] = [
        (ART_FOCUS_ID, 64, b"Focus"),
        (ART_UNFOCUSED_ID, 96, b"Unfocused"),
        (ART_CLOSE_FOCUS_ID, 112, b"Close focus"),
        (ART_CLOSE_UNFOCUSED_ID, 144, b"Close unfocused"),
    ];
    for (id, w, label) in arts {
        let _ = window.control_set_desc(ControlDesc::child(RADIO, id, w, 20, ART_ROW_ID), label);
        let _ = window.control_set_group(id, 1);
    }

    let _ = window.control_set_desc(
        ControlDesc::anchored(ROW, TOOL_ROW_ID, 4, 28, WIN_W - 8, 20, full_row),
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
        let _ = window.control_set_group(id, 2);
    }
    let _ = window.control_set_desc(
        ControlDesc::child(BUTTON, UNDO_ID, 44, 20, TOOL_ROW_ID),
        b"Undo",
    );
    let _ = window.control_set_desc(
        ControlDesc::child(BUTTON, REDO_ID, 44, 20, TOOL_ROW_ID),
        b"Redo",
    );

    // Right panel: inner rectangle fields, Apply and facts.
    let panel_anchor = anchor::RIGHT | anchor::TOP;
    let x0 = WIN_W - PANEL_W - 4;
    let labels: [(u32, u16, u16, &[u8]); 4] = [
        (FIELD_X_ID, 10, 58, b"X"),
        (FIELD_Y_ID, 92, 58, b"Y"),
        (FIELD_W_ID, 10, 86, b"W"),
        (FIELD_H_ID, 92, 86, b"H"),
    ];
    for (field_id, dx, y, label) in labels {
        let label_id = field_id + 30;
        let _ = window.control_set_desc(
            ControlDesc::anchored(LABEL, label_id, x0 + dx, y, 10, 16, panel_anchor),
            label,
        );
        let _ = window.control_set_desc(
            ControlDesc::anchored(
                TEXT_FIELD,
                field_id,
                x0 + dx + 14,
                y - 2,
                56,
                20,
                panel_anchor,
            ),
            b"",
        );
    }
    let _ = window.control_set_desc(
        ControlDesc::anchored(BUTTON, APPLY_ID, x0 + 10, 110, 68, 20, panel_anchor),
        b"Apply",
    );
    let _ = window.control_set_desc(
        ControlDesc::anchored(LABEL, FACTS_ID, x0 + 8, 138, 156, 16, panel_anchor),
        b"",
    );

    // Bottom button row.
    let mut row = ControlDesc::container(ROW, BOTTOM_ROW_ID, 4, WIN_H - 46, WIN_W - 8, 20, 0, 2);
    row.anchors = anchor::LEFT | anchor::RIGHT | anchor::BOTTOM;
    let _ = window.control_set_desc(row, b"");
    let buttons: [(u32, u16, &[u8]); 6] = [
        (COLOR_ID, 48, b"Color"),
        (ZOOM_OUT_ID, 56, b"Zoom -"),
        (ZOOM_IN_ID, 56, b"Zoom +"),
        (PREVIEW_ID, 64, b"Preview"),
        (STOP_PREVIEW_ID, 104, b"Stop preview"),
        (PREVIEW_DIALOG_ID, 120, b"Preview dialog"),
    ];
    for (id, w, label) in buttons {
        let _ =
            window.control_set_desc(ControlDesc::child(BUTTON, id, w, 20, BOTTOM_ROW_ID), label);
    }

    // Status label along the bottom.
    let status_anchors = anchor::LEFT | anchor::RIGHT | anchor::BOTTOM;
    let _ = window.control_set_desc(
        ControlDesc::anchored(
            LABEL,
            STATUS_ID,
            4,
            WIN_H - 22,
            WIN_W - 8,
            16,
            status_anchors,
        ),
        b"",
    );
    let _ = window.control_set_checked(ART_FOCUS_ID, true);
    let _ = window.control_set_checked(PENCIL_ID, true);
}

static APP: StaticCell<App> = StaticCell::new(App::new());
static LIST_BUF: StaticCell<[u32; LIST_WORDS_PAINT]> = StaticCell::new([0; LIST_WORDS_PAINT]);

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let app = unsafe { &mut *APP.get() };
    let mut list = DrawList::with_buffer(unsafe { &mut *LIST_BUF.get() });
    let window = match Window::create_resizable(WIN_W, WIN_H, MIN_W, MIN_H, b"Theme Editor") {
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
    app.show_fields(&window);
    app.show_facts(&window);
    app.select_art_radio(&window);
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
                    if app.on_change(&window, control, data) {
                        app.show_status(&window);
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
        if app.previewing {
            if let Ok(now) = sver_sdk::clock_millis() {
                if now >= app.preview_deadline {
                    app.previewing = false;
                    app.set_status(b"preview ended");
                    app.show_status(&window);
                    changed = true;
                }
            }
        }
        if changed {
            if !app.draw(&window, &mut list) || window.present().is_err() {
                syscall::exit(1);
            }
        }
        if app.previewing {
            let wait = match sver_sdk::clock_millis() {
                Ok(now) if now < app.preview_deadline => {
                    (app.preview_deadline - now).min(1000) as u32
                }
                _ => 1,
            };
            if window.wait_event_timeout(wait.max(1)).is_err() {
                syscall::exit(1);
            }
        } else if window.wait_event().is_err() {
            syscall::exit(1);
        }
    }
}

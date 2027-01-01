//! Host UI service: windows, chrome, task bar, input and compositing.
//!
//! The service runs in the runner between VM chunks. It drains the guest's
//! request ring, owns the window table and client surfaces, draws the desktop,
//! windows and task bar through the VM draw engine, and writes input and
//! window events into the guest's event ring. The guest kernel keeps only the
//! app-facing syscalls and ownership checks.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::perm::Permissions;
use crate::theme::{CloseArt, FrameArt, MANIFEST_MAX, MAX_IMAGE_BYTES, SviImage, parse_manifest};
use sver_vm::app::{PERMISSIONS_FILE, PERMISSIONS_MAX, perm};
use sver_vm::clip;
use sver_vm::draw::{self, LIST_MAGIC, LIST_VERSION, NO_SURFACE, SCREEN_SURFACE, op};
use sver_vm::file::FILE_PATH_MAX;
use sver_vm::info;
use sver_vm::input::{event_character, event_code, event_flags, key_code, key_flag, mouse_button};
use sver_vm::settings::Theme as AbiTheme;
use sver_vm::syscall::{
    DIALOG_ALERT, DIALOG_BUTTON_CANCEL, DIALOG_BUTTON_NO, DIALOG_BUTTON_OK, DIALOG_BUTTON_YES,
    DIALOG_CONFIRM, DIALOG_GRAY_PICKER, DIALOG_RGB_PICKER, ERR_BAD_COMMAND, ERR_BAD_WINDOW,
    ERR_DENIED, ERR_IO, ERR_NO_SPACE, ERR_NOT_FOUND, ERR_TOO_SMALL, FILE_DIALOG_OPEN,
    FILE_DIALOG_SAVE, WINDOW_EVENT_CHANGE, WINDOW_EVENT_CLOSE, WINDOW_EVENT_DIALOG,
    WINDOW_EVENT_FILE_DIALOG, WINDOW_EVENT_INPUT, WINDOW_EVENT_KEY, WINDOW_EVENT_MENU,
    WINDOW_EVENT_MOUSE, WINDOW_EVENT_PAGE, WINDOW_EVENT_PRESS, WINDOW_EVENT_RESIZE,
    WINDOW_EVENT_SCROLL, WINDOW_EVENT_SELECT, WINDOW_EVENT_WHEEL,
};
use sver_vm::ui::{
    APP_ENTRY_ID_MAX, APP_ENTRY_ID_OFFSET, APP_ENTRY_NAME_MAX, APP_ENTRY_NAME_OFFSET,
    APP_TABLE_MAX, CONTROL_ID_MAX, CONTROL_MAX, CONTROL_SET_ANCHORS_WORD, CONTROL_SET_PADDING_WORD,
    CONTROL_SET_PARENT_WORD, CONTROL_SET_PAGE_WORD, CONTROL_SET_SPACING_WORD, CONTROL_TEXT_MAX,
    DIALOG_MESSAGE_MAX, DIALOG_TITLE_MAX, EVENT_SLOTS, EVENT_WORDS, FILE_DIALOG_TITLE_MAX,
    FRAME_MARGIN_MS, LIST_ITEMS_MAX, MENUBAR_BYTES_MAX, MENUBAR_ITEM_TEXT_MAX, MENUBAR_ITEMS_MAX,
    MENUBAR_MENUS_MAX, MENUBAR_TITLE_MAX, NO_APP, PAGE_MAX, PAGE_TITLE_MAX, REQUEST_APP_WORD,
    REQUEST_HEADER_WORDS, REQUEST_SLOTS,
    REQUEST_TITLE_MAX, REQUEST_WORDS, RING_READ, RING_REPLY_TOKEN, RING_REPLY_VALUE, RING_WRITE,
    SET_THEME_ID_WORD, TERMINAL_HISTORY_MAX, TERMINAL_LINE_MAX, TERMINAL_TEXT_MAX,
    TEXT_AREA_TEXT_MAX, UI_APP_TABLE, UI_EVENT_RING, UI_REQUEST_RING, anchor,
    app_table_entry_offset, control_flag, control_kind, event_slot_offset, request,
    request_slot_offset, system_event, terminal_mode, text_mode, window_resize,
};
use sver_vm::{Bus, FileKind, HOST_DISPLAY_HEIGHT, HOST_DISPLAY_WIDTH};

const MAX_WINDOWS: usize = 32;
const TITLE_MAX: usize = 31;
const MENUBAR_H: u32 = 16;
const MENUBAR_TITLE_PAD: u32 = 4;
/// Horizontal padding on each side of a tab label, in pixels.
const TAB_PAD: u32 = 6;
/// Height of the accent line at the bottom of the active tab, in pixels.
const TAB_ACCENT_H: u32 = 2;
const TASKBAR_PAD: i32 = 4;
const TASKBAR_GAP: i32 = 2;
const TASKBAR_BUTTON_MAX: i32 = 96;
const TASKBAR_APPS_W: i32 = 48;
const CLOCK_WIDTH: i32 = 40;
const MENU_ROW_H: u32 = 16;
const MENU_PAD_X: u32 = 4;
const MENU_MIN_W: u32 = 64;
const MENU_ICON_W: u32 = 16;
const MENU_ARROW_W: u32 = 10;
/// App categories in `seVer` menu and launcher order.
const CATEGORY_COUNT: usize = 6;
const CATEGORY_OTHER: u8 = 5;
const CATEGORY_NAMES: [&[u8]; CATEGORY_COUNT] = [
    b"Games", b"Tools", b"System", b"Media", b"Network", b"Other",
];
/// Recent apps kept in host memory only.
const RECENT_MAX: usize = 5;
const LAUNCHER_W: i32 = 360;
const LAUNCHER_TOP: i32 = 24;
const LAUNCHER_PAD: u32 = 4;
const LAUNCHER_FIELD_H: u32 = 20;
const LAUNCHER_APP_ROW_H: u32 = 20;
const LAUNCHER_HEADER_H: u32 = 16;
const LAUNCHER_VISIBLE_H: u32 = 240;
const LAUNCHER_QUERY_MAX: usize = 64;
const NOTICE_W: u32 = 320;
const NOTICE_H: u32 = 112;
const NOTICE_BUTTON_W: u32 = 64;
const NOTICE_BUTTON_H: u32 = 20;
const NOTICE_PAD: u32 = 8;
/// Time the host waits for apps to close on Quit before it forces exit.
const QUIT_GRACE_MS: u64 = 500;
const LIST_ROW_H: u32 = 16;
const TEXT_AREA_ROW_H: u32 = 16;
const TEXT_AREA_PAD: u32 = 4;
const SCROLLBAR_W: u32 = 12;
const SCROLLBAR_BTN_H: u32 = 12;
const SCROLLBAR_MIN_THUMB: u32 = 8;
const SCROLL_STEP: u32 = 16;
/// Rows scrolled by one mouse wheel notch.
const WHEEL_STEP: usize = 3;
/// Width and height of the window grab area that stays on screen.
const WINDOW_GRAB: i32 = 24;
const DIALOG_W: u32 = 240;
const DIALOG_PAD: u32 = 8;
const DIALOG_BUTTON_H: u32 = 20;
const DIALOG_BUTTON_GAP: i32 = 8;
const DIALOG_BUTTON_PAD: u32 = 8;
const FILE_DIALOG_W: u32 = 320;
const FILE_DIALOG_PAD: u32 = 8;
const FILE_DIALOG_ROWS: usize = 8;
const FILE_DIALOG_ROW_H: u32 = 16;
const FILE_DIALOG_FIELD_H: u32 = 20;
/// Width of the inner border strip that starts a window resize drag.
const RESIZE_ZONE: i32 = 4;
/// Cascade start position, step and restart shift for new windows.
const CASCADE_X: i32 = 40;
const CASCADE_Y: i32 = 40;
const CASCADE_STEP_X: i32 = 24;
const CASCADE_STEP_Y: i32 = 24;
const CASCADE_RESTART_X: i32 = 16;

/// Geometry of the active bitmap frame, in pixels.
#[derive(Clone, Copy)]
struct FrameGeom {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

/// Loaded bitmap art of the active theme.
#[derive(Clone, Default)]
struct ThemeArt {
    id: Vec<u8>,
    frames: Option<FrameArt>,
    close_focus: Option<CloseArt>,
    close_unfocused: Option<CloseArt>,
}

/// Chrome sizes and colors of the host UI service. The defaults match the
/// classic seVer look.
#[derive(Clone, Copy)]
struct Theme {
    desktop: u32,
    border_w: u32,
    title_h: u32,
    taskbar_h: u32,
    border_on: u32,
    border_off: u32,
    title_on: u32,
    title_off: u32,
    title_fg: u32,
    taskbar_bg: u32,
    taskbar_fg: u32,
    control_bg: u32,
    control_fg: u32,
    /// Fill and text of a task bar button that is not focused or open.
    taskbar_button_bg: u32,
    taskbar_button_fg: u32,
    /// Active frame art geometry, or `None` for the flat frame.
    frame: Option<FrameGeom>,
    /// One close art cell size for each focus state, or 0 for flat fallback.
    close_focus_cell: u32,
    close_unfocused_cell: u32,
}

impl Theme {
    const fn new() -> Self {
        let base = AbiTheme::default();
        Self {
            desktop: base.desktop,
            border_w: base.border_w,
            title_h: base.title_h,
            taskbar_h: base.taskbar_h,
            border_on: base.border_on,
            border_off: base.border_off,
            title_on: base.title_on,
            title_off: base.title_off,
            title_fg: base.title_fg,
            taskbar_bg: base.taskbar_bg,
            taskbar_fg: base.taskbar_fg,
            control_bg: base.control_bg,
            control_fg: base.control_fg,
            taskbar_button_bg: 7,
            taskbar_button_fg: 14,
            frame: None,
            close_focus_cell: 0,
            close_unfocused_cell: 0,
        }
    }

    /// Copy the flat fallback values from a theme descriptor.
    fn apply_abi(&mut self, source: &AbiTheme) {
        self.desktop = source.desktop;
        self.border_w = source.border_w;
        self.title_h = source.title_h;
        self.taskbar_h = source.taskbar_h;
        self.border_on = source.border_on;
        self.border_off = source.border_off;
        self.title_on = source.title_on;
        self.title_off = source.title_off;
        self.title_fg = source.title_fg;
        self.taskbar_bg = source.taskbar_bg;
        self.taskbar_fg = source.taskbar_fg;
        self.control_bg = source.control_bg;
        self.control_fg = source.control_fg;
    }

    /// Left border or corner width, in pixels.
    fn left(&self) -> u32 {
        self.frame.map_or(self.border_w, |frame| frame.left)
    }

    /// Right border or corner width, in pixels.
    fn right(&self) -> u32 {
        self.frame.map_or(self.border_w, |frame| frame.right)
    }

    /// Title bar height, in pixels.
    fn top(&self) -> u32 {
        self.frame.map_or(self.title_h, |frame| frame.top)
    }

    /// Bottom border or corner height, in pixels.
    fn bottom(&self) -> u32 {
        self.frame.map_or(self.border_w, |frame| frame.bottom)
    }

    /// One close art cell size for a focus state, or 0 for the flat close box.
    fn close_cell(&self, focused: bool) -> u32 {
        if focused {
            self.close_focus_cell
        } else {
            self.close_unfocused_cell
        }
    }
}

#[derive(Clone, Copy)]
struct Control {
    used: bool,
    kind: u32,
    /// Flag bits from `control_flag`.
    flags: u32,
    id: u32,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    /// Label for a label or button; placeholder text for a text field.
    text: [u8; CONTROL_TEXT_MAX],
    text_len: usize,
    /// Text field value. Labels and buttons do not use it.
    value: [u8; CONTROL_TEXT_MAX],
    value_len: usize,
    /// Byte index of the caret in a text field value.
    caret: usize,
    /// Byte index of the other end of the text field selection. Equal to
    /// `caret` when there is no selection.
    anchor: usize,
    /// On/off state of a check box or radio.
    checked: bool,
    /// Radio group of a radio. Radios in one window with the same group
    /// number form one group.
    group: u32,
    /// Slider range and current value.
    slider_min: u32,
    slider_max: u32,
    slider_value: u32,
    /// Parent row or column control id, or 0 for a free control.
    parent: u32,
    /// Padding in pixels inside a row or column container.
    padding: u32,
    /// Spacing in pixels between children of a row or column container.
    spacing: u32,
    /// Anchor bits from `anchor`. Applied when the client area changes; stack
    /// children ignore them.
    anchors: u32,
    /// Creation order for stacking and Tab focus. An update keeps the order.
    order: u32,
    /// Page id of the control, or 0 for a shared control that is visible on
    /// every page. A child takes the page of its container.
    page: u32,
}

/// One page of a window. Pages are kept in creation order.
#[derive(Clone, Copy)]
struct Page {
    id: u32,
    title: [u8; PAGE_TITLE_MAX],
    title_len: usize,
}

impl Page {
    const fn empty() -> Self {
        Self {
            id: 0,
            title: [0; PAGE_TITLE_MAX],
            title_len: 0,
        }
    }
}

/// Items, selection and scroll position of one list control.
struct ListItems {
    window: u32,
    control: u32,
    items: Vec<Vec<u8>>,
    selected: usize,
    top: usize,
}

/// Content height and scroll position of one scroll area control.
struct ScrollAreaState {
    window: u32,
    control: u32,
    content_h: u32,
    top: u32,
}

/// Text, caret and scroll position of one multi-line text area control.
struct TextAreaState {
    window: u32,
    control: u32,
    text: Vec<u8>,
    /// Byte index of the caret in `text`.
    caret: usize,
    /// Byte index of the other end of the text area selection. Equal to
    /// `caret` when there is no selection.
    anchor: usize,
    /// First visible line.
    top_line: usize,
}

/// Output, input line, history and view of one terminal control.
struct TerminalState {
    window: u32,
    control: u32,
    /// Committed output bytes.
    output: Vec<u8>,
    /// Editable input line bytes.
    input: Vec<u8>,
    /// Byte index of the caret in `input`.
    caret: usize,
    /// Selection ends in the combined text `output ++ input`. Equal to each
    /// other when there is no selection.
    anchor: usize,
    sel_caret: usize,
    /// Submitted line that the app has not read yet.
    pending: Option<Vec<u8>>,
    /// Non-empty submitted lines, oldest first, at most `TERMINAL_HISTORY_MAX`.
    history: Vec<Vec<u8>>,
    /// Position in `history` while recalling, or `None` for the draft.
    history_pos: Option<usize>,
    /// Input draft saved when recall starts.
    draft: Vec<u8>,
    /// First visible display row.
    top_line: usize,
    /// True when the view follows the bottom of the output.
    follow: bool,
}

impl TerminalState {
    fn new(window: u32, control: u32) -> Self {
        Self {
            window,
            control,
            output: Vec::new(),
            input: Vec::new(),
            caret: 0,
            anchor: 0,
            sel_caret: 0,
            pending: None,
            history: Vec::new(),
            history_pos: None,
            draft: Vec::new(),
            top_line: 0,
            follow: true,
        }
    }

    /// Combined text `output ++ input`.
    fn combined(&self) -> Vec<u8> {
        let mut text = Vec::with_capacity(self.output.len() + self.input.len());
        text.extend_from_slice(&self.output);
        text.extend_from_slice(&self.input);
        text
    }

    fn has_selection(&self) -> bool {
        self.anchor != self.sel_caret
    }

    fn selection(&self) -> (usize, usize) {
        let len = self.output.len() + self.input.len();
        let a = self.anchor.min(len);
        let b = self.sel_caret.min(len);
        (a.min(b), a.max(b))
    }

    fn clear_selection(&mut self) {
        let pos = self.output.len() + self.caret.min(self.input.len());
        self.anchor = pos;
        self.sel_caret = pos;
    }
}

/// One open modal dialog.
struct Dialog {
    window: u32,
    kind: u32,
    buttons: u32,
    title: [u8; DIALOG_TITLE_MAX],
    title_len: usize,
    message: [u8; DIALOG_MESSAGE_MAX],
    message_len: usize,
    /// Focused button index in the dialog's button list.
    focus: usize,
    /// Picker state: gray level 0 to 15, or `0x00RRGGBB`.
    color: u32,
    /// Active RGB slider channel (0 red, 1 green, 2 blue).
    channel: usize,
}

/// One entry in an open file dialog folder list.
struct FileDialogEntry {
    name: String,
    kind: FileKind,
}

/// One open host file dialog.
struct FileDialog {
    window: u32,
    kind: u32,
    title: [u8; DIALOG_TITLE_MAX],
    title_len: usize,
    dir: String,
    entries: Vec<FileDialogEntry>,
    selected: Option<usize>,
    top: usize,
    name: Vec<u8>,
    /// Byte index of the caret in the name field.
    caret: usize,
    /// Byte index of the other end of the name field selection.
    anchor: usize,
    /// True while the overwrite question is shown.
    overwrite: bool,
    /// Focused button of the overwrite question: 0 Yes, 1 No.
    confirm_focus: usize,
    /// Focused button of the dialog: 0 primary, 1 Cancel.
    focus: usize,
}

impl Control {
    const fn empty() -> Self {
        Self {
            used: false,
            kind: 0,
            flags: 0,
            id: 0,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            text: [0; CONTROL_TEXT_MAX],
            text_len: 0,
            value: [0; CONTROL_TEXT_MAX],
            value_len: 0,
            caret: 0,
            anchor: 0,
            checked: false,
            group: 0,
            slider_min: 0,
            slider_max: 100,
            slider_value: 0,
            parent: 0,
            padding: 0,
            spacing: 0,
            anchors: 0,
            order: 0,
            page: 0,
        }
    }
}

/// One item in a window menu bar menu.
#[derive(Clone, Copy)]
struct MenubarItem {
    id: u32,
    label: [u8; MENUBAR_ITEM_TEXT_MAX],
    label_len: u8,
}

impl MenubarItem {
    const fn empty() -> Self {
        Self {
            id: 0,
            label: [0; MENUBAR_ITEM_TEXT_MAX],
            label_len: 0,
        }
    }
}

/// One menu in a window menu bar.
#[derive(Clone, Copy)]
struct MenubarMenu {
    title: [u8; MENUBAR_TITLE_MAX],
    title_len: u8,
    items: [MenubarItem; MENUBAR_ITEMS_MAX],
    item_count: u8,
}

impl MenubarMenu {
    const fn empty() -> Self {
        Self {
            title: [0; MENUBAR_TITLE_MAX],
            title_len: 0,
            items: [MenubarItem::empty(); MENUBAR_ITEMS_MAX],
            item_count: 0,
        }
    }
}

/// The menu bar of one window.
#[derive(Clone, Copy)]
struct Menubar {
    menus: [MenubarMenu; MENUBAR_MENUS_MAX],
    count: u8,
}

impl Menubar {
    const fn empty() -> Self {
        Self {
            menus: [MenubarMenu::empty(); MENUBAR_MENUS_MAX],
            count: 0,
        }
    }

    fn is_empty(&self) -> bool {
        self.count == 0
    }
}

#[derive(Clone, Copy)]
struct Window {
    open: bool,
    owner: u32,
    handle: u32,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    client_w: u32,
    client_h: u32,
    title: [u8; TITLE_MAX],
    title_len: usize,
    z: u32,
    order: u32,
    controls: [Control; CONTROL_MAX],
    focus_control: u32,
    next_control_order: u32,
    /// Pages in creation order. Only the first `page_count` entries are used.
    pages: [Page; PAGE_MAX],
    page_count: usize,
    /// Active page id, or 0 when only shared controls are visible.
    active_page: u32,
    menubar: Menubar,
    /// True when the user can resize the window from its edges.
    resizable: bool,
    /// Minimum client size of a resizable window, in pixels.
    min_w: u32,
    min_h: u32,
    /// App table index for the task bar icon, or `u32::MAX`.
    app_index: u32,
}

impl Window {
    const fn empty() -> Self {
        Self {
            open: false,
            owner: 0,
            handle: 0,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            client_w: 0,
            client_h: 0,
            title: [0; TITLE_MAX],
            title_len: 0,
            z: 0,
            order: 0,
            controls: [Control::empty(); CONTROL_MAX],
            focus_control: 0,
            next_control_order: 0,
            pages: [Page::empty(); PAGE_MAX],
            page_count: 0,
            active_page: 0,
            menubar: Menubar::empty(),
            resizable: false,
            min_w: 0,
            min_h: 0,
            app_index: u32::MAX,
        }
    }

    fn has_menubar(&self) -> bool {
        !self.menubar.is_empty()
    }

    /// Index of page `page` in the page list, or `None` when it does not
    /// exist. Page 0 is shared controls and is not in the list.
    fn page_index(&self, page: u32) -> Option<usize> {
        if page == 0 {
            return None;
        }
        (0..self.page_count).find(|&index| self.pages[index].id == page)
    }

    fn page_exists(&self, page: u32) -> bool {
        self.page_index(page).is_some()
    }

    fn menubar_top(&self, theme: &Theme) -> i32 {
        self.y + theme.top() as i32
    }

    fn client_top(&self, theme: &Theme) -> i32 {
        self.menubar_top(theme)
            + if self.has_menubar() {
                MENUBAR_H as i32
            } else {
                0
            }
    }

    fn client_left(&self, theme: &Theme) -> i32 {
        self.x + theme.left() as i32
    }

    fn outer_width(&self, theme: &Theme) -> u32 {
        self.client_w + theme.left() + theme.right()
    }

    fn outer_height(&self, theme: &Theme) -> u32 {
        self.client_h
            + theme.top()
            + theme.bottom()
            + if self.has_menubar() { MENUBAR_H } else { 0 }
    }

    /// Update the outer size from the client size, menu bar and theme.
    fn sync_outer(&mut self, theme: &Theme) {
        self.w = self.outer_width(theme);
        self.h = self.outer_height(theme);
    }

    /// Flat close box rectangle: a square of the title bar height at the
    /// right end of the title bar.
    fn close_box(&self, theme: &Theme) -> (i32, i32, u32) {
        let size = theme.top();
        (self.x + self.w as i32 - size as i32, self.y, size)
    }

    /// Close box rectangle in screen pixels. Art close cells sit just before
    /// the top right corner and are centered in the title bar; without art, or
    /// when the cell is missing for this state, use the flat close box.
    fn close_rect(&self, theme: &Theme, focused: bool) -> (i32, i32, u32) {
        let size = theme.close_cell(focused);
        if size == 0 {
            return self.close_box(theme);
        }
        let x = self.x + self.w as i32 - theme.right() as i32 - size as i32;
        let y = self.y + (theme.top() as i32 - size as i32) / 2;
        (x, y, size)
    }

    /// True when the pointer is inside the close box.
    fn in_close_box(&self, theme: &Theme, focused: bool, mx: i32, my: i32) -> bool {
        let (x, y, size) = self.close_rect(theme, focused);
        mx >= x && mx < x + size as i32 && my >= y && my < y + size as i32
    }

    /// Resize edges under the pointer: bits from `anchor` (`LEFT`, `RIGHT`,
    /// `TOP`, `BOTTOM`), or 0. Only resizable windows have edge zones. The
    /// zones lie `RESIZE_ZONE` pixels inside the outer rectangle.
    fn resize_edges_at(&self, _theme: &Theme, mx: i32, my: i32) -> u32 {
        if !self.resizable {
            return 0;
        }
        let x = self.x;
        let y = self.y;
        let right = x + self.w as i32;
        let bottom = y + self.h as i32;
        if mx < x || mx >= right || my < y || my >= bottom {
            return 0;
        }
        let mut edges = 0;
        if mx < x + RESIZE_ZONE {
            edges |= anchor::LEFT;
        } else if mx >= right - RESIZE_ZONE {
            edges |= anchor::RIGHT;
        }
        if my < y + RESIZE_ZONE {
            edges |= anchor::TOP;
        } else if my >= bottom - RESIZE_ZONE {
            edges |= anchor::BOTTOM;
        }
        edges
    }

    /// Position, width and visible title byte length of menu bar title `index`.
    /// Titles that do not fit in the window width are clipped.
    fn menubar_title_rect(&self, theme: &Theme, index: usize) -> Option<(i32, u32, usize)> {
        if index >= self.menubar.count as usize {
            return None;
        }
        let mut x = self.client_left(theme);
        let right = x + self.client_w as i32;
        for menu_index in 0..=index {
            let title_len = self.menubar.menus[menu_index].title_len as usize;
            let remaining = right - x;
            if remaining <= 2 * MENUBAR_TITLE_PAD as i32 {
                return None;
            }
            let max_cells = ((remaining - 2 * MENUBAR_TITLE_PAD as i32) / 8) as usize;
            let title = &self.menubar.menus[menu_index].title[..title_len];
            let visible = truncate_utf8_cells(title, max_cells);
            let len = visible.len();
            if len == 0 {
                return None;
            }
            let w = text_cells(visible) as u32 * 8 + 2 * MENUBAR_TITLE_PAD;
            if menu_index == index {
                return Some((x, w, len));
            }
            x += w as i32;
        }
        None
    }

    fn menubar_title_at(&self, theme: &Theme, mx: i32, my: i32) -> Option<usize> {
        let bar_y = self.menubar_top(theme);
        if !self.has_menubar() || my < bar_y || my >= bar_y + MENUBAR_H as i32 {
            return None;
        }
        for index in 0..self.menubar.count as usize {
            if let Some((x, w, _)) = self.menubar_title_rect(theme, index) {
                if mx >= x && mx < x + w as i32 {
                    return Some(index);
                }
            }
        }
        None
    }
}

/// One app from the kernel app table, shown in the `seVer` menu, launcher
/// and task bar. `category` is an index into `CATEGORY_NAMES`; `icon` is the
/// 128 pixel bytes of a valid 16x16 icon, or `None`.
struct AppEntry {
    id: Vec<u8>,
    name: Vec<u8>,
    category: u8,
    icon: Option<Vec<u8>>,
    /// Capability bits the manifest asks for.
    perm: u32,
}

/// Action from a host menu item.
#[derive(Clone, Copy)]
enum MenuAction {
    LaunchApp(usize),
    WindowItem { window: u32, id: u32 },
    About,
    Quit,
}

/// Where an open host popup menu came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuSource {
    Apps,
    Window { window: u32, menu: usize },
}

/// One item in an open host menu. `action` is `None` for a disabled item.
/// `submenu` is empty for a plain item.
#[derive(Clone)]
struct MenuItem {
    label: Vec<u8>,
    action: Option<MenuAction>,
    submenu: Vec<MenuItem>,
}

/// One open host popup menu. Menus are drawn above windows and the task bar.
struct Menu {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    items: Vec<MenuItem>,
    hover: Option<usize>,
    source: MenuSource,
    /// Child menu of the hovered item, and the item index it belongs to.
    submenu: Option<Box<Menu>>,
    submenu_parent: Option<usize>,
}

/// A host dialog that does not belong to a window: About, Quit confirm or a
/// permission request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoticeKind {
    About,
    QuitConfirm,
    Permission,
}

#[derive(Clone, Copy)]
struct Notice {
    kind: NoticeKind,
    /// Focused button index: 0 is OK, Yes or Allow, 1 is No or Deny.
    focus: usize,
}

/// A permission prompt that waits for Allow or Deny.
struct PendingPerm {
    app_id: Vec<u8>,
    app_name: String,
    /// Capability bits the manifest asks for.
    requested: u32,
    /// Key event to replay after Allow (a clipboard shortcut), or 0.
    replay_key: u32,
}

/// Open launcher overlay with its filter text and selection.
struct Launcher {
    query: Vec<u8>,
    /// Selected app row, counted among app rows only.
    selected: usize,
    /// First visible row.
    scroll: usize,
}

/// One row of the launcher list.
enum LauncherRow {
    Header(&'static [u8]),
    App(usize),
    Empty,
}

fn category_from_name(value: &[u8]) -> u8 {
    match value {
        b"game" => 0,
        b"tool" => 1,
        b"system" => 2,
        b"media" => 3,
        b"network" => 4,
        _ => CATEGORY_OTHER,
    }
}

fn valid_icon_name(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= FILE_PATH_MAX
        && value != "."
        && value != ".."
        && !bytes.iter().any(|&byte| byte == b'/' || byte == 0)
}

fn contains_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

fn read_le_u32(data: &[u8], pos: &mut usize) -> Option<u32> {
    let bytes = data.get(*pos..*pos + 4)?;
    *pos += 4;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Parse a `MENUBAR_SET` definition block. An empty block clears the bar.
fn parse_menubar(data: &[u8]) -> Option<Menubar> {
    let mut bar = Menubar::empty();
    if data.is_empty() {
        return Some(bar);
    }
    if data.len() > MENUBAR_BYTES_MAX {
        return None;
    }
    let mut pos = 0usize;
    let menu_count = read_le_u32(data, &mut pos)? as usize;
    if menu_count == 0 || menu_count > MENUBAR_MENUS_MAX {
        return None;
    }
    for menu_index in 0..menu_count {
        let title_len = read_le_u32(data, &mut pos)? as usize;
        if title_len == 0 || title_len > MENUBAR_TITLE_MAX {
            return None;
        }
        let title = data.get(pos..pos + title_len)?;
        if core::str::from_utf8(title).is_err() {
            return None;
        }
        pos += title_len;
        let item_count = read_le_u32(data, &mut pos)? as usize;
        if item_count == 0 || item_count > MENUBAR_ITEMS_MAX {
            return None;
        }
        let menu = &mut bar.menus[menu_index];
        menu.title[..title_len].copy_from_slice(title);
        menu.title_len = title_len as u8;
        menu.item_count = item_count as u8;
        for item_index in 0..item_count {
            let id = read_le_u32(data, &mut pos)?;
            if id == 0 {
                return None;
            }
            let label_len = read_le_u32(data, &mut pos)? as usize;
            if label_len == 0 || label_len > MENUBAR_ITEM_TEXT_MAX {
                return None;
            }
            let label = data.get(pos..pos + label_len)?;
            if core::str::from_utf8(label).is_err() {
                return None;
            }
            pos += label_len;
            let item = &mut menu.items[item_index];
            item.id = id;
            item.label[..label_len].copy_from_slice(label);
            item.label_len = label_len as u8;
        }
    }
    if pos != data.len() {
        return None;
    }
    bar.count = menu_count as u8;
    Some(bar)
}

/// Result of writing a request reply into the request ring header.
struct Reply {
    token: u32,
    value: u32,
}

impl Reply {
    fn none() -> Self {
        Self { token: 0, value: 0 }
    }

    fn value(value: u32) -> Self {
        Self { token: 0, value }
    }
}

/// Host clipboard access for the UI service.
pub trait HostClipboard {
    fn get_text(&mut self) -> Result<String, ()>;
    fn set_text(&mut self, text: &str) -> Result<(), ()>;
}

/// The display clock. Show deadlines sit on a fixed grid: one per frame
/// interval, counted from when the clock starts. A present before a deadline
/// is held to it; a late show advances to the next grid slot without a burst.
/// The draw window for a deadline is the `FRAME_MARGIN_MS` milliseconds before
/// it.
struct FramePace {
    interval: Duration,
    next: Instant,
    due: bool,
}

impl FramePace {
    fn new(interval: Duration) -> Self {
        Self::with_start(interval, Instant::now())
    }

    fn with_start(interval: Duration, start: Instant) -> Self {
        let interval = if interval.is_zero() {
            Duration::from_nanos(1_000_000_000 / 60)
        } else {
            interval
        };
        Self {
            interval,
            next: start + interval,
            due: false,
        }
    }

    fn request(&mut self) {
        self.due = true;
    }

    /// Time until the due frame should be shown, or `None` when no frame is
    /// due.
    fn wait(&self, now: Instant) -> Option<Duration> {
        if !self.due {
            return None;
        }
        Some(self.next.saturating_duration_since(now))
    }

    /// True when the due frame should be shown now.
    fn due_now(&mut self, now: Instant) -> bool {
        if !self.due || now < self.next {
            return false;
        }
        self.due = false;
        self.next = self.grid_after(now);
        true
    }

    /// First deadline on the grid strictly after `time`.
    fn grid_after(&self, time: Instant) -> Instant {
        if self.next > time {
            return self.next;
        }
        let elapsed = time.duration_since(self.next);
        let intervals = elapsed.as_nanos() / self.interval.as_nanos() + 1;
        let intervals = u32::try_from(intervals).unwrap_or(u32::MAX);
        self.next
            .checked_add(self.interval.saturating_mul(intervals))
            .unwrap_or(time + self.interval)
    }

    /// Whole milliseconds to the start of the next draw window that has not
    /// opened yet, rounded up so the caller wakes inside the window and never
    /// draws a second time before it opens. A window that is open now is
    /// skipped.
    fn ms_to_window(&self, now: Instant) -> u32 {
        let margin = Duration::from_millis(u64::from(FRAME_MARGIN_MS));
        let deadline = self.grid_after(now + margin);
        let start = deadline.checked_sub(margin).unwrap_or(now);
        let remaining = start.saturating_duration_since(now);
        let ms = remaining.as_nanos().div_ceil(1_000_000);
        ms.min(u128::from(u32::MAX)) as u32
    }
}

pub struct UiService {
    windows: Vec<Window>,
    lists: Vec<ListItems>,
    scrolls: Vec<ScrollAreaState>,
    text_areas: Vec<TextAreaState>,
    terminals: Vec<TerminalState>,
    dialogs: Vec<Dialog>,
    file_dialogs: Vec<FileDialog>,
    /// Chosen path from the last finished file dialog, per window.
    file_dialog_paths: Vec<(u32, Vec<u8>)>,
    scroll_drag: u32,
    scroll_drag_control: u32,
    scroll_drag_offset: i32,
    /// Window and control of an active slider drag.
    slider_drag: u32,
    slider_drag_control: u32,
    /// Window and channel of an active picker slider drag.
    dialog_drag: u32,
    dialog_drag_channel: usize,
    /// True after the boot settings file was read.
    settings_loaded: bool,
    /// Window and control of a mouse drag that selects text, or 0.
    text_drag: u32,
    text_drag_control: u32,
    clipboard: Option<Box<dyn HostClipboard>>,
    /// Capability answers shared with the VM file bridge.
    permissions: Rc<RefCell<Permissions>>,
    /// Open permission prompt, if any.
    pending_perm: Option<PendingPerm>,
    /// Answer of the last finished permission prompt.
    perm_answered: Option<bool>,
    next_z: u32,
    /// Next cascade position for a new window.
    cascade_x: i32,
    cascade_y: i32,
    /// Horizontal start of the current cascade restart pass.
    cascade_start_x: i32,
    focused: u32,
    drag_handle: u32,
    drag_dx: i32,
    drag_dy: i32,
    /// Chrome sizes and colors.
    theme: Theme,
    /// Loaded bitmap art of the active theme.
    theme_art: ThemeArt,
    /// Window, edges and start geometry of an active resize drag.
    resize_handle: u32,
    resize_edges: u32,
    resize_start_mx: i32,
    resize_start_my: i32,
    resize_start_x: i32,
    resize_start_y: i32,
    resize_start_cw: u32,
    resize_start_ch: u32,
    prev_left: bool,
    prev_x: i32,
    prev_y: i32,
    prev_buttons: u32,
    mouse_capture: u32,
    dirty: bool,
    /// A composited screen has not been shown yet.
    unshown: bool,
    /// Display content revision at the last composite.
    content_revision: u64,
    /// The host UI asked for a frame to be shown after the next service pass.
    present_requested: bool,
    /// The display clock.
    frames: FramePace,
    clock_minute: u32,
    created: u32,
    screen_width: i32,
    screen_height: i32,
    /// Input belongs to the host UI once the guest sets up the UI channel.
    active: bool,
    /// Apps from the kernel app table.
    apps: Vec<AppEntry>,
    app_table_addr: u32,
    apps_loaded: bool,
    /// Apps to start as soon as the app table arrives (`--run`).
    pending_runs: Vec<String>,
    /// Open host popup menu, if any.
    menu: Option<Menu>,
    /// Recent app ids, most recent first (host memory only).
    recent: Vec<Vec<u8>>,
    /// Open launcher overlay, if any.
    launcher: Option<Launcher>,
    /// Open About or Quit confirm dialog, if any.
    notice: Option<Notice>,
    /// Graceful Quit deadline after close events were sent.
    quit_deadline: Option<Instant>,
    /// The host UI asked the runner to exit.
    exit_requested: bool,
    /// Fullscreen state requested by the guest, waiting for the runner poll.
    fullscreen_request: Option<bool>,
}

/// List selection and items in a UI snapshot.
pub struct SnapshotList {
    pub selected: usize,
    pub items: Vec<String>,
}

/// One control in a UI snapshot.
pub struct SnapshotControl {
    pub id: u32,
    pub role: &'static str,
    /// Label, or placeholder text for a text field, list or scroll area.
    pub name: String,
    /// Text field value, or the selected list item.
    pub value: String,
    /// Screen rectangle.
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub focus: bool,
    pub list: Option<SnapshotList>,
    /// Content height and scroll position of a scroll area.
    pub scroll: Option<(u32, u32)>,
    /// Total line count and first visible line of a text area.
    pub text_scroll: Option<(u32, u32)>,
}

/// One open dialog in a UI snapshot.
pub struct SnapshotDialog {
    pub title: String,
    pub message: String,
    pub buttons: Vec<String>,
    /// Label of the focused button.
    pub focus: String,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// One open window in a UI snapshot.
pub struct SnapshotWindow {
    pub handle: u32,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub focus: bool,
    pub controls: Vec<SnapshotControl>,
    pub dialog: Option<SnapshotDialog>,
}

/// One agent action on the control tree.
pub enum UiAction<'a> {
    Focus {
        window: u32,
        control: u32,
    },
    Press {
        window: u32,
        control: u32,
    },
    Key {
        window: u32,
        event: u32,
    },
    SetText {
        window: u32,
        control: u32,
        text: &'a str,
    },
    Select {
        window: u32,
        control: u32,
        index: usize,
    },
    Answer {
        window: u32,
        button: u32,
    },
}

mod actions;
mod desktop;
mod dialogs;
mod editing;
mod input;
mod menu;
mod requests;
mod service;


mod bus;
mod controls;
mod paint;
mod terminal;
mod text;
mod textarea;

pub use bus::*;
use controls::*;
use paint::*;
use terminal::*;
use text::*;
use textarea::*;

#[cfg(test)]
mod tests;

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
    WINDOW_EVENT_MOUSE, WINDOW_EVENT_PRESS, WINDOW_EVENT_RESIZE, WINDOW_EVENT_SCROLL,
    WINDOW_EVENT_SELECT,
};
use sver_vm::ui::{
    APP_ENTRY_ID_MAX, APP_ENTRY_ID_OFFSET, APP_ENTRY_NAME_MAX, APP_ENTRY_NAME_OFFSET,
    APP_TABLE_MAX, CONTROL_ID_MAX, CONTROL_MAX, CONTROL_SET_ANCHORS_WORD, CONTROL_SET_PADDING_WORD,
    CONTROL_SET_PARENT_WORD, CONTROL_SET_SPACING_WORD, CONTROL_TEXT_MAX, DIALOG_MESSAGE_MAX,
    DIALOG_TITLE_MAX, EVENT_SLOTS, EVENT_WORDS, FILE_DIALOG_TITLE_MAX, FRAME_MARGIN_MS,
    LIST_ITEMS_MAX, MENUBAR_BYTES_MAX, MENUBAR_ITEM_TEXT_MAX, MENUBAR_ITEMS_MAX, MENUBAR_MENUS_MAX,
    MENUBAR_TITLE_MAX, NO_APP, REQUEST_APP_WORD, REQUEST_HEADER_WORDS, REQUEST_SLOTS,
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
const CATEGORY_COUNT: usize = 5;
const CATEGORY_OTHER: u8 = 4;
const CATEGORY_NAMES: [&[u8]; CATEGORY_COUNT] = [b"Games", b"Tools", b"System", b"Media", b"Other"];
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

impl UiService {
    /// Snapshot the open windows, their controls and their open dialogs.
    pub fn snapshot(&self) -> Vec<SnapshotWindow> {
        let (order, count) = self.ordered_windows();
        let mut windows = Vec::with_capacity(count);
        for &index in &order[..count] {
            let window = &self.windows[index];
            let handle = window.handle;
            let mut controls = Vec::new();
            for slot in 0..CONTROL_MAX {
                let control = &window.controls[slot];
                if !control.used {
                    continue;
                }
                let role = match control.kind {
                    control_kind::LABEL => "label",
                    control_kind::BUTTON => "button",
                    control_kind::TEXT_FIELD => "text_field",
                    control_kind::LIST => "list",
                    control_kind::SCROLL_AREA => "scroll_area",
                    control_kind::TEXT_AREA => "text_area",
                    control_kind::CHECKBOX => "checkbox",
                    control_kind::RADIO => "radio",
                    control_kind::SLIDER => "slider",
                    control_kind::ROW => "row",
                    control_kind::COLUMN => "column",
                    control_kind::TERMINAL => "terminal",
                    _ => "unknown",
                };
                let name = String::from_utf8_lossy(&control.text[..control.text_len]).into_owned();
                let mut value = String::new();
                let mut list = None;
                let mut scroll = None;
                let mut text_scroll = None;
                match control.kind {
                    control_kind::TEXT_FIELD => {
                        value = String::from_utf8_lossy(&control.value[..control.value_len])
                            .into_owned();
                    }
                    control_kind::TEXT_AREA => {
                        if let Some(area) = find_text_area(&self.text_areas, handle, control.id) {
                            let cols = text_area_cols(control.w);
                            let lines = text_area_line_count(&area.text, cols) as u32;
                            let rows = text_area_rows(control.h) as u32;
                            let top = (area.top_line as u32).min(lines.saturating_sub(rows));
                            value = String::from_utf8_lossy(&area.text).into_owned();
                            text_scroll = Some((lines, top));
                        } else {
                            text_scroll = Some((1, 0));
                        }
                    }
                    control_kind::TERMINAL => {
                        if let Some(terminal) = find_terminal(&self.terminals, handle, control.id) {
                            let cols = text_area_cols(control.w);
                            let combined = terminal.combined();
                            let lines = text_area_line_count(&combined, cols) as u32;
                            let rows = text_area_rows(control.h) as u32;
                            let top = (terminal.top_line as u32).min(lines.saturating_sub(rows));
                            value = String::from_utf8_lossy(&terminal.input).into_owned();
                            text_scroll = Some((lines, top));
                        } else {
                            text_scroll = Some((1, 0));
                        }
                    }
                    control_kind::LIST => {
                        let (selected, items) = match find_list(&self.lists, handle, control.id) {
                            Some(state) => (
                                state.selected,
                                state
                                    .items
                                    .iter()
                                    .map(|item| String::from_utf8_lossy(item).into_owned())
                                    .collect::<Vec<_>>(),
                            ),
                            None => (0, Vec::new()),
                        };
                        if let Some(item) = items.get(selected) {
                            value = item.clone();
                        }
                        list = Some(SnapshotList { selected, items });
                    }
                    control_kind::SCROLL_AREA => {
                        let (content_h, top) = match find_scroll(&self.scrolls, handle, control.id)
                        {
                            Some(state) => (state.content_h, state.top),
                            None => (0, 0),
                        };
                        scroll = Some((content_h, top));
                    }
                    control_kind::CHECKBOX | control_kind::RADIO => {
                        value = if control.checked {
                            "1".to_string()
                        } else {
                            "0".to_string()
                        };
                    }
                    control_kind::SLIDER => {
                        value = control.slider_value.to_string();
                    }
                    _ => {}
                }
                controls.push(SnapshotControl {
                    id: control.id,
                    role,
                    name,
                    value,
                    x: window.client_left(&self.theme) + control.x,
                    y: window.client_top(&self.theme) + control.y,
                    w: control.w,
                    h: control.h,
                    focus: window.focus_control == control.id,
                    list,
                    scroll,
                    text_scroll,
                });
            }
            let dialog = if let Some(file_index) = self.file_dialog_index_for_window(handle) {
                let file_dialog = &self.file_dialogs[file_index];
                let layout = self.file_dialog_layout(file_dialog);
                let buttons: Vec<String> = (0..2u32)
                    .map(|button| {
                        String::from_utf8_lossy(file_dialog_button_label(file_dialog, button))
                            .into_owned()
                    })
                    .collect();
                let focus_index = if file_dialog.overwrite {
                    file_dialog.confirm_focus
                } else {
                    file_dialog.focus
                };
                let focus = buttons.get(focus_index).cloned().unwrap_or_default();
                let name = String::from_utf8_lossy(&file_dialog.name).into_owned();
                let dir = if file_dialog.dir.is_empty() {
                    "/"
                } else {
                    &file_dialog.dir
                };
                let message = if file_dialog.overwrite {
                    format!("Overwrite {name}?")
                } else {
                    format!("dir={dir} name={name}")
                };
                Some(SnapshotDialog {
                    title: String::from_utf8_lossy(&file_dialog.title[..file_dialog.title_len])
                        .into_owned(),
                    message,
                    buttons,
                    focus,
                    x: layout.x,
                    y: layout.y,
                    w: layout.w,
                    h: layout.h,
                })
            } else {
                self.dialog_index_for_window(handle).map(|dialog_index| {
                    let dialog = &self.dialogs[dialog_index];
                    let (values, count) = dialog_buttons(dialog);
                    let buttons: Vec<String> = values[..count]
                        .iter()
                        .map(|&button| {
                            String::from_utf8_lossy(dialog_button_label(button)).into_owned()
                        })
                        .collect();
                    let focus = if count == 0 {
                        String::new()
                    } else {
                        buttons
                            .get(dialog.focus.min(count - 1))
                            .cloned()
                            .unwrap_or_default()
                    };
                    let layout = self.dialog_layout(dialog);
                    SnapshotDialog {
                        title: String::from_utf8_lossy(&dialog.title[..dialog.title_len])
                            .into_owned(),
                        message: String::from_utf8_lossy(&dialog.message[..dialog.message_len])
                            .into_owned(),
                        buttons,
                        focus,
                        x: layout.x,
                        y: layout.y,
                        w: layout.w,
                        h: layout.h,
                    }
                })
            };
            windows.push(SnapshotWindow {
                handle,
                title: String::from_utf8_lossy(&window.title[..window.title_len]).into_owned(),
                x: window.x,
                y: window.y,
                w: window.w,
                h: window.h,
                focus: self.focused == handle,
                controls,
                dialog,
            });
        }
        windows
    }

    /// Apply one agent action with the same state changes and app events as
    /// real input.
    pub fn action(&mut self, bus: &mut Bus, action: UiAction) -> Result<(), String> {
        let event_addr = match bus.read32(UI_EVENT_RING) {
            Ok(addr) if addr != 0 => addr,
            _ => return Err("UI channel is not ready".to_string()),
        };
        let result = match action {
            UiAction::Focus { window, control } => {
                let (index, slot) = self.find_action_control(window, control)?;
                let current = &self.windows[index].controls[slot];
                if !control_focusable(current.kind, current.flags) {
                    return Err("control cannot take focus".to_string());
                }
                self.focus_control_slot(index, slot);
                Ok(())
            }
            UiAction::Key { window, event } => {
                if event == 0 {
                    return Err("bad key".to_string());
                }
                let index = self
                    .find_window(window)
                    .ok_or_else(|| format!("no window with handle {window}"))?;
                self.focus_window(index);
                bus.push_key_event(event);
                Ok(())
            }
            UiAction::Press { window, control } => {
                let (index, slot) = self.find_action_control(window, control)?;
                let (handle, id, kind) = {
                    let window = &self.windows[index];
                    let control = &window.controls[slot];
                    (window.handle, control.id, control.kind)
                };
                match kind {
                    control_kind::BUTTON
                    | control_kind::TEXT_FIELD
                    | control_kind::LIST
                    | control_kind::TEXT_AREA => {}
                    control_kind::CHECKBOX | control_kind::RADIO => {}
                    _ => return Err("control cannot be pressed".to_string()),
                }
                self.focus_control_slot(index, slot);
                if kind == control_kind::CHECKBOX || kind == control_kind::RADIO {
                    self.press_check_control(index, slot, bus, event_addr);
                } else {
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_PRESS, id, 1, 0]);
                }
                Ok(())
            }
            UiAction::SetText {
                window,
                control,
                text,
            } => {
                let (index, slot) = self.find_action_control(window, control)?;
                let kind = self.windows[index].controls[slot].kind;
                if kind != control_kind::TEXT_FIELD && kind != control_kind::TEXT_AREA {
                    return Err("control is not a text field".to_string());
                }
                let limit = if kind == control_kind::TEXT_AREA {
                    TEXT_AREA_TEXT_MAX
                } else {
                    CONTROL_TEXT_MAX
                };
                if text.len() > limit {
                    return Err(format!("text is too long (max {limit} bytes)"));
                }
                self.focus_control_slot(index, slot);
                let window = &mut self.windows[index];
                let handle = window.handle;
                let id = window.controls[slot].id;
                if kind == control_kind::TEXT_AREA {
                    let rows = text_area_rows(window.controls[slot].h);
                    let cols = text_area_cols(window.controls[slot].w);
                    let pos = match self
                        .text_areas
                        .iter()
                        .position(|area| area.window == handle && area.control == id)
                    {
                        Some(pos) => pos,
                        None => {
                            self.text_areas.push(TextAreaState {
                                window: handle,
                                control: id,
                                text: Vec::new(),
                                caret: 0,
                                anchor: 0,
                                top_line: 0,
                            });
                            self.text_areas.len() - 1
                        }
                    };
                    let area = &mut self.text_areas[pos];
                    area.text.clear();
                    area.text.extend_from_slice(text.as_bytes());
                    area.caret = text.len();
                    area.anchor = area.caret;
                    area.top_line = 0;
                    adjust_text_area_scroll(area, rows, cols);
                } else {
                    let field = &mut window.controls[slot];
                    field.value[..text.len()].copy_from_slice(text.as_bytes());
                    field.value_len = text.len();
                    field.caret = text.len();
                    field.anchor = field.caret;
                }
                self.dirty = true;
                push_event(
                    bus,
                    event_addr,
                    handle,
                    [WINDOW_EVENT_CHANGE, id, text.len() as u32, 0],
                );
                Ok(())
            }
            UiAction::Select {
                window,
                control,
                index: item_index,
            } => {
                let (index, slot) = self.find_action_control(window, control)?;
                let kind = self.windows[index].controls[slot].kind;
                if kind != control_kind::LIST {
                    return Err("control is not a list".to_string());
                }
                let handle = self.windows[index].handle;
                let control_id = self.windows[index].controls[slot].id;
                let visible = list_visible_rows(self.windows[index].controls[slot].h);
                let list_pos = self
                    .lists
                    .iter()
                    .position(|list| list.window == handle && list.control == control_id)
                    .ok_or_else(|| "list has no items".to_string())?;
                let count = self.lists[list_pos].items.len();
                if item_index >= count {
                    return Err(format!(
                        "item index out of range (0 to {})",
                        count.saturating_sub(1)
                    ));
                }
                self.focus_control_slot(index, slot);
                let changed = self.lists[list_pos].selected != item_index;
                self.lists[list_pos].selected = item_index;
                adjust_list_scroll(&mut self.lists[list_pos], visible);
                self.dirty = true;
                if changed {
                    push_event(
                        bus,
                        event_addr,
                        handle,
                        [WINDOW_EVENT_SELECT, control_id, item_index as u32, 0],
                    );
                }
                Ok(())
            }
            UiAction::Answer { window, button } => {
                let dialog_index = self
                    .dialog_index_for_window(window)
                    .ok_or_else(|| "window has no open dialog".to_string())?;
                let (values, count) = dialog_buttons(&self.dialogs[dialog_index]);
                if !values[..count].contains(&button) {
                    return Err("dialog has no such button".to_string());
                }
                if let Some(index) = self.find_window(window) {
                    self.focus_window(index);
                }
                self.answer_dialog(bus, event_addr, dialog_index, button);
                Ok(())
            }
        };
        if result.is_ok() {
            self.present_requested = true;
        }
        result
    }

    /// Find the open window `handle` and its control slot for `control`.
    fn find_action_control(&self, handle: u32, control: u32) -> Result<(usize, usize), String> {
        let index = self
            .find_window(handle)
            .ok_or_else(|| format!("no window with handle {handle}"))?;
        let slot = find_control(&self.windows[index], control)
            .ok_or_else(|| format!("no control with id {control}"))?;
        Ok((index, slot))
    }

    /// Toggle a check box or select a radio button. Turning a radio on turns
    /// off the other radios in the same group. Sends a change event with the
    /// new state (1 on, 0 off) when the state changes. Returns true when the
    /// state changed.
    fn press_check_control(
        &mut self,
        index: usize,
        slot: usize,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        let window = &mut self.windows[index];
        let handle = window.handle;
        let id = window.controls[slot].id;
        let kind = window.controls[slot].kind;
        let group = window.controls[slot].group;
        let changed = if kind == control_kind::CHECKBOX {
            window.controls[slot].checked = !window.controls[slot].checked;
            true
        } else if kind == control_kind::RADIO {
            if window.controls[slot].checked {
                false
            } else {
                clear_radio_group(window, group, id);
                window.controls[slot].checked = true;
                true
            }
        } else {
            false
        };
        if changed {
            let state = if window.controls[slot].checked { 1 } else { 0 };
            self.dirty = true;
            push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, state, 0]);
        }
        changed
    }

    /// Remove control `id` and all its descendants. Returns true when the
    /// control existed.
    fn remove_control_tree(&mut self, handle: u32, id: u32) -> bool {
        let Some(index) = self.find_window(handle) else {
            return false;
        };
        if find_control(&self.windows[index], id).is_none() {
            return false;
        }
        let mut ids = Vec::new();
        collect_control_tree(&self.windows[index], id, &mut ids);
        let window = &mut self.windows[index];
        for &control_id in &ids {
            if let Some(slot) = find_control(window, control_id) {
                window.controls[slot].used = false;
            }
            if window.focus_control == control_id {
                window.focus_control = 0;
            }
            self.lists
                .retain(|list| !(list.window == handle && list.control == control_id));
            self.scrolls
                .retain(|state| !(state.window == handle && state.control == control_id));
            self.text_areas
                .retain(|area| !(area.window == handle && area.control == control_id));
            self.terminals
                .retain(|terminal| !(terminal.window == handle && terminal.control == control_id));
            if self.scroll_drag == handle && self.scroll_drag_control == control_id {
                self.scroll_drag = 0;
            }
            if self.text_drag == handle && self.text_drag_control == control_id {
                self.text_drag = 0;
            }
        }
        self.dirty = true;
        true
    }

    /// Move the focused control forward or back in creation order. Skips
    /// labels and containers and wraps around.
    fn focus_step(&mut self, index: usize, backward: bool) {
        let window = &self.windows[index];
        let mut controls: Vec<(u32, u32)> = (0..CONTROL_MAX)
            .filter_map(|slot| {
                let control = &window.controls[slot];
                if control.used && control_focusable(control.kind, control.flags) {
                    Some((control.order, control.id))
                } else {
                    None
                }
            })
            .collect();
        if controls.is_empty() {
            return;
        }
        controls.sort_by_key(|&(order, _)| order);
        let current = window.focus_control;
        let next_id = match controls.iter().position(|&(_, id)| id == current) {
            Some(pos) if backward => controls[(pos + controls.len() - 1) % controls.len()].1,
            Some(pos) => controls[(pos + 1) % controls.len()].1,
            None if backward => controls[controls.len() - 1].1,
            None => controls[0].1,
        };
        if let Some(slot) = find_control(&self.windows[index], next_id) {
            self.focus_control_slot(index, slot);
        }
    }

    /// Focus a window and one of its controls. A text field caret moves to the
    /// end of the value.
    fn focus_control_slot(&mut self, index: usize, slot: usize) {
        self.focus_window(index);
        let window = &mut self.windows[index];
        let id = window.controls[slot].id;
        let handle = window.handle;
        let control = &mut window.controls[slot];
        if control.kind == control_kind::TEXT_FIELD {
            control.caret = control.value_len;
            control.anchor = control.caret;
        } else if control.kind == control_kind::TEXT_AREA {
            let rows = text_area_rows(control.h);
            let cols = text_area_cols(control.w);
            if let Some(area) = self
                .text_areas
                .iter_mut()
                .find(|area| area.window == handle && area.control == id)
            {
                area.caret = area.text.len();
                area.anchor = area.caret;
                adjust_text_area_scroll(area, rows, cols);
            }
        } else if control.kind == control_kind::TERMINAL {
            let rows = text_area_rows(control.h);
            let cols = text_area_cols(control.w);
            let pos = ensure_terminal(&mut self.terminals, handle, id);
            let terminal = &mut self.terminals[pos];
            let len = terminal.input.len();
            terminal.caret = len;
            terminal.clear_selection();
            terminal.follow = true;
            adjust_terminal_scroll(terminal, rows, cols);
        }
        window.focus_control = id;
        self.dirty = true;
    }

    pub fn new() -> Self {
        Self {
            windows: vec![Window::empty(); MAX_WINDOWS],
            lists: Vec::new(),
            scrolls: Vec::new(),
            text_areas: Vec::new(),
            terminals: Vec::new(),
            dialogs: Vec::new(),
            file_dialogs: Vec::new(),
            file_dialog_paths: Vec::new(),
            scroll_drag: 0,
            scroll_drag_control: 0,
            scroll_drag_offset: 0,
            slider_drag: 0,
            slider_drag_control: 0,
            dialog_drag: 0,
            dialog_drag_channel: 0,
            settings_loaded: false,
            text_drag: 0,
            text_drag_control: 0,
            clipboard: None,
            permissions: Rc::new(RefCell::new(Permissions::new())),
            pending_perm: None,
            perm_answered: None,
            next_z: 0,
            cascade_x: CASCADE_X,
            cascade_y: CASCADE_Y,
            cascade_start_x: CASCADE_X,
            focused: 0,
            drag_handle: 0,
            drag_dx: 0,
            drag_dy: 0,
            theme: Theme::new(),
            theme_art: ThemeArt::default(),
            resize_handle: 0,
            resize_edges: 0,
            resize_start_mx: 0,
            resize_start_my: 0,
            resize_start_x: 0,
            resize_start_y: 0,
            resize_start_cw: 0,
            resize_start_ch: 0,
            prev_left: false,
            prev_x: 0,
            prev_y: 0,
            prev_buttons: 0,
            mouse_capture: 0,
            dirty: false,
            unshown: false,
            content_revision: 0,
            present_requested: false,
            frames: FramePace::new(Duration::from_nanos(1_000_000_000 / 60)),
            clock_minute: u32::MAX,
            created: 0,
            screen_width: 0,
            screen_height: 0,
            active: false,
            apps: Vec::new(),
            app_table_addr: 0,
            apps_loaded: false,
            pending_runs: Vec::new(),
            menu: None,
            recent: Vec::new(),
            launcher: None,
            notice: None,
            quit_deadline: None,
            exit_requested: false,
        }
    }

    /// Set app names or ids to start when the kernel app table becomes ready.
    pub fn set_start_apps(&mut self, apps: Vec<String>) {
        self.pending_runs = apps;
    }

    /// Set the frame interval of the display clock and restart its grid.
    pub fn set_frame_interval(&mut self, interval: Duration) {
        self.frames = FramePace::new(interval);
    }

    /// Mark that the screen changed and a frame should be shown at the next
    /// deadline.
    pub fn request_frame(&mut self) {
        self.frames.request();
    }

    /// Time until a due frame should be shown, or `None` when no frame is due.
    pub fn frame_wait(&self, now: Instant) -> Option<Duration> {
        self.frames.wait(now)
    }

    /// True once when a due frame should be shown now.
    pub fn frame_due(&mut self, now: Instant) -> bool {
        self.frames.due_now(now)
    }

    /// Composite the screen when its content changed since the last composite.
    /// Call this before a frame is shown, or before the host waits for one, so
    /// the work happens once per frame and not once per app present.
    pub fn render_if_dirty(&mut self, bus: &mut Bus, clock_minute: u32) {
        if self.dirty {
            self.composite(bus, clock_minute);
            self.dirty = false;
        }
    }

    /// Read the desktop and theme keys of the settings file from the volume,
    /// then load the active theme art.
    fn load_theme(&mut self, bus: &mut Bus) {
        let mut theme_id = Vec::new();
        if let Ok(bytes) = bus.ui_read(
            std::str::from_utf8(sver_vm::settings::SETTINGS_PATH).unwrap_or("settings"),
            sver_vm::settings::SETTINGS_MAX,
        ) {
            if let Some(settings) = sver_vm::settings::parse(&bytes) {
                self.theme.apply_abi(&settings.theme);
                theme_id = settings.theme_name().to_vec();
            }
        }
        self.load_theme_art(bus, &theme_id);
    }

    /// Read one theme image file. A missing, oversized or bad file gives
    /// `None`.
    fn read_theme_image(bus: &mut Bus, id: &str, file: &str) -> Option<SviImage> {
        let path = format!("themes/{id}/{file}");
        let bytes = bus.ui_read(&path, MAX_IMAGE_BYTES).ok()?;
        SviImage::parse(&bytes)
    }

    /// Load the art of theme `id` into host memory and update the frame
    /// geometry and close cell sizes in the theme table. An empty, missing or
    /// bad theme gives the flat fallback.
    fn load_theme_art(&mut self, bus: &mut Bus, id: &[u8]) {
        let mut art = ThemeArt {
            id: id.to_vec(),
            ..ThemeArt::default()
        };
        if !id.is_empty() && sver_vm::settings::valid_theme_name(id) {
            if let Ok(id_text) = std::str::from_utf8(id) {
                let manifest_path = format!("themes/{id_text}/manifest");
                let manifest = bus
                    .ui_read(&manifest_path, MANIFEST_MAX)
                    .ok()
                    .and_then(|bytes| parse_manifest(&bytes));
                if let Some(manifest) = manifest {
                    let focus = Self::read_theme_image(bus, id_text, &manifest.frame_focus.file);
                    let unfocused =
                        Self::read_theme_image(bus, id_text, &manifest.frame_unfocused.file);
                    if let (Some(focus), Some(unfocused)) = (focus, unfocused) {
                        art.frames = FrameArt::new(
                            focus,
                            unfocused,
                            manifest.frame_focus.inner,
                            manifest.frame_unfocused.inner,
                        );
                    }
                    art.close_focus = Self::read_theme_image(bus, id_text, &manifest.close_focus)
                        .and_then(CloseArt::new);
                    art.close_unfocused =
                        Self::read_theme_image(bus, id_text, &manifest.close_unfocused)
                            .and_then(CloseArt::new);
                }
            }
        }
        self.theme.frame = art.frames.as_ref().map(|frames| FrameGeom {
            left: frames.inner_x,
            top: frames.inner_y,
            right: frames.right(),
            bottom: frames.bottom(),
        });
        self.theme.close_focus_cell = art.close_focus.as_ref().map_or(0, |close| close.cell);
        self.theme.close_unfocused_cell =
            art.close_unfocused.as_ref().map_or(0, |close| close.cell);
        self.theme_art = art;
    }

    /// Give the UI service the host clipboard for text controls and the
    /// `CLIP_SET` and `CLIP_GET` requests.
    pub fn set_clipboard(&mut self, clipboard: Box<dyn HostClipboard>) {
        self.clipboard = Some(clipboard);
    }

    /// Permission table shared with the VM file bridge.
    pub fn permissions(&self) -> Rc<RefCell<Permissions>> {
        Rc::clone(&self.permissions)
    }

    /// True while the modal permission prompt is open.
    pub fn has_perm_prompt(&self) -> bool {
        self.pending_perm.is_some()
    }

    /// Take the answer of the last finished permission prompt, if any.
    pub fn take_perm_answer(&mut self) -> Option<bool> {
        self.perm_answered.take()
    }

    /// Open the modal Allow/Deny prompt for an app. Does nothing when another
    /// notice is open or the app asks for no capability.
    pub fn open_perm_prompt(&mut self, app_id: &[u8], requested: u32, replay_key: u32) {
        if self.notice.is_some() || self.pending_perm.is_some() || requested & perm::ALL == 0 {
            return;
        }
        let app_name = self
            .apps
            .iter()
            .find(|app| app.id == app_id)
            .map(|app| String::from_utf8_lossy(&app.name).into_owned())
            .unwrap_or_else(|| String::from_utf8_lossy(app_id).into_owned());
        self.pending_perm = Some(PendingPerm {
            app_id: app_id.to_vec(),
            app_name,
            requested: requested & perm::ALL,
            replay_key,
        });
        self.perm_answered = None;
        self.notice = Some(Notice {
            kind: NoticeKind::Permission,
            focus: 1,
        });
        self.dirty = true;
        self.request_frame();
    }

    /// True when the open notice is a permission prompt.
    fn perm_prompt_open(&self) -> bool {
        self.pending_perm.is_some()
            && matches!(
                self.notice,
                Some(Notice {
                    kind: NoticeKind::Permission,
                    ..
                })
            )
    }

    /// Open the prompt for app table index `app_index` when the app has no
    /// answer yet and its manifest asks for `needed`. Returns true when it
    /// opened.
    fn prompt_for_app(&mut self, app_index: u32, needed: u32, replay_key: u32) -> bool {
        if self.notice.is_some() || self.pending_perm.is_some() || app_index == NO_APP {
            return false;
        }
        let Some(app) = self.apps.get(app_index as usize) else {
            return false;
        };
        if app.perm & needed == 0 || !self.permissions.borrow().needs_prompt(&app.id, app.perm) {
            return false;
        }
        let id = app.id.clone();
        self.open_perm_prompt(&id, app.perm, replay_key);
        self.pending_perm.is_some()
    }

    /// True when the app that owns window `handle` holds the clipboard
    /// capability. Otherwise, when the app has no answer yet, open the prompt
    /// and replay `key_event` after Allow. Returns false when the clipboard
    /// action must not run now.
    fn clipboard_allowed_for(&mut self, handle: u32, key_event: u32) -> bool {
        if self.window_allows(handle, perm::CLIPBOARD) {
            return true;
        }
        let Some(index) = self.find_window(handle) else {
            return false;
        };
        let app_index = self.windows[index].app_index;
        self.prompt_for_app(app_index, perm::CLIPBOARD, key_event);
        false
    }

    /// Answer the open permission prompt: store the answer in memory and in
    /// the `permissions` file, replay the saved key after Allow and close the
    /// prompt.
    fn resolve_perm_prompt(&mut self, bus: &mut Bus, allow: bool) {
        if !self.perm_prompt_open() {
            return;
        }
        let Some(pending) = self.pending_perm.take() else {
            return;
        };
        let bits = if allow {
            pending.requested & perm::ALL
        } else {
            0
        };
        self.permissions
            .borrow_mut()
            .set_answer(&pending.app_id, bits);
        let text = self.permissions.borrow().file_text();
        let _ = bus.ui_write(PERMISSIONS_FILE, &text);
        if allow && pending.replay_key != 0 {
            bus.push_key_event(pending.replay_key);
        }
        self.notice = None;
        self.perm_answered = Some(allow);
        self.dirty = true;
        self.request_frame();
    }

    /// Take the current `permissions` file bytes into the shared answers.
    fn sync_permissions(&mut self, bus: &mut Bus) {
        let bytes = bus
            .ui_read(PERMISSIONS_FILE, PERMISSIONS_MAX)
            .unwrap_or_default();
        self.permissions.borrow_mut().load(&bytes);
    }

    /// True when the app at table index `app_index` holds capability `bit`.
    /// Requests without an app table entry (`NO_APP` or an unknown index)
    /// pass; the kernel and bare programs have no app identity.
    fn app_allows(&self, app_index: u32, bit: u32) -> bool {
        if app_index == NO_APP {
            return true;
        }
        match self.apps.get(app_index as usize) {
            Some(app) => self.permissions.borrow().allows(&app.id, bit),
            None => true,
        }
    }

    /// True when the app that owns window `handle` holds capability `bit`.
    fn window_allows(&self, handle: u32, bit: u32) -> bool {
        match self.find_window(handle) {
            Some(index) => self.app_allows(self.windows[index].app_index, bit),
            None => true,
        }
    }

    /// True when the app that owns window `handle` may write volume path
    /// `path`.
    fn window_allows_write(&self, handle: u32, path: &str) -> bool {
        let Some(index) = self.find_window(handle) else {
            return true;
        };
        let app_index = self.windows[index].app_index;
        if app_index == NO_APP {
            return true;
        }
        match self.apps.get(app_index as usize) {
            Some(app) => self.permissions.borrow().check_file(&app.id, true, path) == 0,
            None => true,
        }
    }

    fn clipboard_get(&mut self) -> Result<String, ()> {
        match self.clipboard.as_mut() {
            Some(clipboard) => clipboard.get_text(),
            None => Err(()),
        }
    }

    fn clipboard_set(&mut self, text: &str) -> bool {
        match self.clipboard.as_mut() {
            Some(clipboard) => clipboard.set_text(text).is_ok(),
            None => false,
        }
    }

    /// Handle guest requests, poll input when active, and mark the screen dirty
    /// if it changed. Returns true when the host should show the new frame. A
    /// true result also requests a frame at the next display deadline, so a
    /// busy guest never delays a host redraw. Guest window and control changes
    /// stay hidden until a present request or a host change. The screen is
    /// drawn later with `render_if_dirty`, so several presents in one frame
    /// share one composite.
    pub fn service(&mut self, bus: &mut Bus, clock_minute: u32) -> bool {
        let screen_width = bus.display().width() as i32;
        let screen_height = bus.display().height() as i32;
        let mut resized = false;
        if screen_width != self.screen_width || screen_height != self.screen_height {
            if self.active {
                self.clamp_windows(screen_width, screen_height);
                self.dirty = true;
                resized = true;
            }
            self.screen_width = screen_width;
            self.screen_height = screen_height;
        }
        let request_addr = match bus.read32(UI_REQUEST_RING) {
            Ok(addr) if addr != 0 => addr,
            _ => return false,
        };
        let event_addr = match bus.read32(UI_EVENT_RING) {
            Ok(addr) if addr != 0 => addr,
            _ => return false,
        };
        let mut show = false;
        if self.clock_minute != clock_minute {
            self.clock_minute = clock_minute;
            if self.active {
                self.dirty = true;
                show = true;
            }
        }
        if !self.active {
            self.active = true;
            self.dirty = true;
            show = true;
        }
        if !self.settings_loaded {
            self.settings_loaded = true;
            self.load_theme(bus);
            self.dirty = true;
            show = true;
        }
        self.sync_permissions(bus);
        self.drain_requests(bus, request_addr, event_addr);
        self.poll_quit(Instant::now());
        self.refresh_app_table(bus);
        self.launch_pending_runs(bus, event_addr);
        if self.present_requested {
            self.present_requested = false;
            if self.unshown || self.dirty {
                show = true;
            }
        }
        if self.active {
            let guest_dirty = self.dirty;
            self.dirty = false;
            self.poll_input(bus, event_addr);
            let host_dirty = self.dirty;
            self.dirty = guest_dirty || host_dirty;
            if host_dirty {
                show = true;
            }
        }
        if resized {
            show = true;
        }
        if show {
            self.unshown = false;
            self.frames.request();
        }
        show
    }

    /// Read the kernel app table when its address first appears or changes.
    /// The manifest and icon file of each app are read from the volume.
    fn refresh_app_table(&mut self, bus: &mut Bus) {
        let addr = match bus.read32(UI_APP_TABLE) {
            Ok(addr) if addr != 0 => addr,
            _ => return,
        };
        if self.apps_loaded && addr == self.app_table_addr {
            return;
        }
        self.app_table_addr = addr;
        self.apps_loaded = true;
        let count = ram_read(bus, addr).min(APP_TABLE_MAX as u32) as usize;
        let mut apps = Vec::with_capacity(count);
        for index in 0..count {
            let base = addr + app_table_entry_offset(index as u32);
            let id_len = (ram_read(bus, base) as usize).min(APP_ENTRY_ID_MAX);
            let name_len = (ram_read(bus, base + 4) as usize).min(APP_ENTRY_NAME_MAX);
            let mut id = vec![0u8; id_len];
            ram_read_bytes(bus, base + APP_ENTRY_ID_OFFSET, &mut id);
            let mut name = vec![0u8; name_len];
            ram_read_bytes(bus, base + APP_ENTRY_NAME_OFFSET, &mut name);
            let (category, icon, perm_bits) = self.read_app_meta(bus, &id);
            apps.push(AppEntry {
                id,
                name,
                category,
                icon,
                perm: perm_bits,
            });
        }
        self.apps = apps;
        self.recent
            .retain(|id| self.apps.iter().any(|app| &app.id == id));
        self.dirty = true;
        self.present_requested = true;
    }

    /// Read the `category`, `icon` and `perm` keys of an app manifest, and the
    /// icon file when it is valid. A missing or bad manifest or icon gives
    /// `other`, no icon and no requested capabilities.
    fn read_app_meta(&self, bus: &mut Bus, id: &[u8]) -> (u8, Option<Vec<u8>>, u32) {
        let Ok(id_text) = std::str::from_utf8(id) else {
            return (CATEGORY_OTHER, None, 0);
        };
        let mut category = CATEGORY_OTHER;
        let mut icon_name: Option<String> = None;
        let mut perm_bits = 0u32;
        let manifest_path = format!("apps/{id_text}/manifest");
        if let Ok(bytes) = bus.ui_read(&manifest_path, sver_vm::app::MANIFEST_MAX) {
            if let Ok(text) = std::str::from_utf8(&bytes) {
                for raw in text.split('\n') {
                    let line = raw.trim_matches(|c| c == ' ' || c == '\t' || c == '\r');
                    if line.is_empty() || line.starts_with('#') {
                        continue;
                    }
                    let Some((key, value)) = line.split_once('=') else {
                        continue;
                    };
                    let key = key.trim_matches(|c| c == ' ' || c == '\t');
                    let value = value.trim_matches(|c| c == ' ' || c == '\t');
                    if key == "category" {
                        category = category_from_name(value.as_bytes());
                    } else if key == "icon" && valid_icon_name(value) {
                        icon_name = Some(value.to_string());
                    } else if key == "perm" {
                        perm_bits = perm::parse(value.as_bytes()).unwrap_or(0);
                    }
                }
            }
        }
        let icon = icon_name.and_then(|name| {
            let path = format!("apps/{id_text}/{name}");
            bus.ui_read(&path, sver_vm::app::ICON_BYTES)
                .ok()
                .filter(|data| sver_vm::app::valid_icon(data))
                .map(|mut data| {
                    data.drain(..8);
                    data
                })
        });
        (category, icon, perm_bits)
    }

    /// Find an app by exact id, then by id or display name without case.
    fn find_app_index(&self, query: &str) -> Option<usize> {
        let bytes = query.as_bytes();
        if let Some(index) = self.apps.iter().position(|app| app.id == bytes) {
            return Some(index);
        }
        if let Some(index) = self
            .apps
            .iter()
            .position(|app| app.id.eq_ignore_ascii_case(bytes))
        {
            return Some(index);
        }
        self.apps
            .iter()
            .position(|app| app.name.eq_ignore_ascii_case(bytes))
    }

    fn launch_pending_runs(&mut self, bus: &mut Bus, event_addr: u32) {
        if self.pending_runs.is_empty() || !self.apps_loaded {
            return;
        }
        let pending = std::mem::take(&mut self.pending_runs);
        for query in pending {
            match self.find_app_index(&query) {
                Some(index) => {
                    self.launch_app(index, bus, event_addr);
                }
                None => eprintln!("sver: app not found: {query}"),
            }
        }
    }

    fn drain_requests(&mut self, bus: &mut Bus, request_addr: u32, event_addr: u32) {
        let mut read = ram_read(bus, request_addr + (RING_READ as u32) * 4);
        let write = ram_read(bus, request_addr + (RING_WRITE as u32) * 4);
        while read != write {
            if self.perm_prompt_open() {
                return;
            }
            let slot = read % REQUEST_SLOTS as u32;
            let slot_addr = request_addr + request_slot_offset(slot);
            let mut words = [0u32; REQUEST_WORDS];
            for (index, word) in words.iter_mut().enumerate() {
                *word = ram_read(bus, slot_addr + (index as u32) * 4);
            }
            // A protected clipboard call from an app with no answer asks the
            // user first. The request stays in the ring and retries after the
            // answer.
            if matches!(words[0], request::CLIP_SET | request::CLIP_GET)
                && !self.app_allows(words[REQUEST_APP_WORD], perm::CLIPBOARD)
                && self.prompt_for_app(words[REQUEST_APP_WORD], perm::CLIPBOARD, 0)
            {
                return;
            }
            let reply = self.handle_request(bus, event_addr, &words);
            let header = request_addr;
            ram_write(bus, header + (RING_REPLY_VALUE as u32) * 4, reply.value);
            if reply.token != 0 {
                ram_write(bus, header + (RING_REPLY_TOKEN as u32) * 4, reply.token);
            }
            read = read.wrapping_add(1);
            ram_write(bus, request_addr + (RING_READ as u32) * 4, read);
        }
    }

    fn handle_request(
        &mut self,
        bus: &mut Bus,
        event_addr: u32,
        words: &[u32; REQUEST_WORDS],
    ) -> Reply {
        let opcode = words[0];
        let owner = words[1];
        let handle = words[2];
        match opcode {
            request::WINDOW_CREATE => {
                let packed = words[3];
                let width = packed & 0xffff;
                let height = (packed >> 16) & 0xffff;
                let title_len = (words[4] as usize).min(TITLE_MAX).min(REQUEST_TITLE_MAX);
                let token = words[5];
                let resize = words[6];
                let app_index = words[7];
                let mut title = [0u8; TITLE_MAX];
                title[..title_len].copy_from_slice(&slot_data(words)[..title_len]);
                let created = self.create_window(
                    bus,
                    owner,
                    app_index,
                    width,
                    height,
                    resize,
                    &title[..title_len],
                );
                Reply {
                    token,
                    value: created,
                }
            }
            request::WINDOW_GET_SIZE => {
                let value = match self.find_window(handle) {
                    Some(index) => {
                        let window = &self.windows[index];
                        ((window.client_h & 0xffff) << 16) | (window.client_w & 0xffff)
                    }
                    None => ERR_BAD_WINDOW,
                };
                Reply::value(value)
            }
            request::WINDOW_SET_TITLE => {
                let title_len = (words[3] as usize).min(TITLE_MAX).min(REQUEST_TITLE_MAX);
                if let Some(index) = self.find_window(handle) {
                    self.windows[index].title = [0; TITLE_MAX];
                    self.windows[index].title[..title_len]
                        .copy_from_slice(&slot_data(words)[..title_len]);
                    self.windows[index].title_len = title_len;
                    self.dirty = true;
                }
                Reply::none()
            }
            request::WINDOW_CLOSE => {
                if let Some(index) = self.find_window(handle) {
                    self.close_window(bus, index);
                    self.present_requested = true;
                }
                let _ = event_addr;
                Reply::none()
            }
            request::WINDOW_PRESENT => {
                if self.find_window(handle).is_some() {
                    if bus.display().content_revision() != self.content_revision {
                        self.dirty = true;
                    }
                    self.present_requested = true;
                }
                Reply::none()
            }
            request::SET_THEME => {
                let base = REQUEST_HEADER_WORDS;
                let id_len = words[3] as usize;
                let mut words16 = [0u32; 16];
                words16.copy_from_slice(&words[base..base + 16]);
                let mut value = 0u32;
                if id_len <= sver_vm::settings::THEME_NAME_MAX {
                    let mut theme_id = vec![0u8; id_len];
                    for (index, byte) in theme_id.iter_mut().enumerate() {
                        let word = words[SET_THEME_ID_WORD + index / 4];
                        *byte = (word >> ((index % 4) * 8)) as u8;
                    }
                    let id_valid = id_len == 0 || sver_vm::settings::valid_theme_name(&theme_id);
                    if id_valid {
                        if let Some(theme) = AbiTheme::from_words(&words16) {
                            self.theme.apply_abi(&theme);
                            if theme_id != self.theme_art.id {
                                self.load_theme_art(bus, &theme_id);
                            }
                            let theme = self.theme;
                            for window in self.windows.iter_mut() {
                                if window.open {
                                    window.sync_outer(&theme);
                                }
                            }
                            self.clamp_windows(self.screen_width, self.screen_height);
                            self.dirty = true;
                            self.present_requested = true;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::MENUBAR_SET => {
                let len = words[3] as usize;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let mut value = 0u32;
                if len <= MENUBAR_BYTES_MAX {
                    if let Some(index) = self.find_window(handle) {
                        let mut data = vec![0u8; len];
                        if len > 0 {
                            ram_read_bytes(bus, stage_pa, &mut data);
                        }
                        if let Some(bar) = parse_menubar(&data) {
                            let theme = self.theme;
                            let usable_h =
                                bus.display().height().saturating_sub(theme.taskbar_h) as i32;
                            let bar_h = if bar.is_empty() { 0 } else { MENUBAR_H };
                            let new_h =
                                self.windows[index].client_h + theme.top() + theme.bottom() + bar_h;
                            if new_h as i32 <= usable_h {
                                let window = &mut self.windows[index];
                                window.y = window.y.min((usable_h - new_h as i32).max(0));
                                window.menubar = bar;
                                window.sync_outer(&theme);
                                if matches!(
                                    self.menu.as_ref().map(|menu| menu.source),
                                    Some(MenuSource::Window { window, .. }) if window == handle
                                ) {
                                    self.menu = None;
                                }
                                self.dirty = true;
                                value = 1;
                            }
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SET => {
                let arg0 = words[3];
                let kind = arg0 & 0xffff;
                let text_len = ((arg0 >> 16) & 0xff) as usize;
                let flags = arg0 & !0x00ff_ffff;
                let id = words[4];
                let xy = words[5];
                let wh = words[6];
                let x = (xy & 0xffff) as i32;
                let y = (xy >> 16) as i32;
                let w = wh & 0xffff;
                let h = wh >> 16;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let parent = words[CONTROL_SET_PARENT_WORD];
                let padding = words[CONTROL_SET_PADDING_WORD];
                let spacing = words[CONTROL_SET_SPACING_WORD];
                let anchors = words[CONTROL_SET_ANCHORS_WORD];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &mut self.windows[index];
                    let valid_kind = kind == control_kind::LABEL
                        || kind == control_kind::BUTTON
                        || kind == control_kind::TEXT_FIELD
                        || kind == control_kind::LIST
                        || kind == control_kind::SCROLL_AREA
                        || kind == control_kind::TEXT_AREA
                        || kind == control_kind::CHECKBOX
                        || kind == control_kind::RADIO
                        || kind == control_kind::SLIDER
                        || kind == control_kind::ROW
                        || kind == control_kind::COLUMN
                        || kind == control_kind::TERMINAL;
                    let valid_flags = flags & !control_flag::MASK == 0
                        && (flags & control_flag::READ_ONLY == 0
                            || kind == control_kind::TEXT_AREA);
                    let fits = if parent == 0 {
                        w > 0
                            && h > 0
                            && x as u32 + w <= window.client_w
                            && y as u32 + h <= window.client_h
                    } else {
                        w > 0 && h > 0
                    };
                    let layout_valid = padding <= 0xffff
                        && spacing <= 0xffff
                        && anchors & !anchor::MASK == 0
                        && parent_allowed(window, id, kind, parent);
                    if valid_kind
                        && valid_flags
                        && id != 0
                        && id <= CONTROL_ID_MAX
                        && fits
                        && layout_valid
                    {
                        let existing = find_control(window, id);
                        let order = match existing {
                            Some(existing_slot) => window.controls[existing_slot].order,
                            None => {
                                let order = window.next_control_order;
                                window.next_control_order = order.wrapping_add(1);
                                order
                            }
                        };
                        let slot = existing.or_else(|| free_control(window));
                        if let Some(slot) = slot {
                            let mut text = [0u8; CONTROL_TEXT_MAX];
                            if text_len > 0 {
                                ram_read_bytes(bus, stage_pa, &mut text[..text_len]);
                            }
                            let control = &mut window.controls[slot];
                            // Updating an existing control keeps its value. A new
                            // control, or a kind change, starts with an empty value.
                            let keep_value = existing.is_some()
                                && control.kind == kind
                                && kind == control_kind::TEXT_FIELD;
                            let keep_items = existing.is_some()
                                && control.kind == kind
                                && kind == control_kind::LIST;
                            let keep_scroll = existing.is_some()
                                && control.kind == kind
                                && kind == control_kind::SCROLL_AREA;
                            let keep_text_area = existing.is_some()
                                && control.kind == kind
                                && kind == control_kind::TEXT_AREA;
                            let keep_terminal = existing.is_some()
                                && control.kind == kind
                                && kind == control_kind::TERMINAL;
                            let keep_checked = existing.is_some()
                                && control.kind == kind
                                && (kind == control_kind::CHECKBOX || kind == control_kind::RADIO);
                            let keep_group = existing.is_some()
                                && control.kind == kind
                                && kind == control_kind::RADIO;
                            let keep_slider = existing.is_some()
                                && control.kind == kind
                                && kind == control_kind::SLIDER;
                            control.used = true;
                            control.kind = kind;
                            control.flags = flags;
                            control.id = id;
                            control.x = x;
                            control.y = y;
                            control.w = w;
                            control.h = h;
                            control.parent = parent;
                            control.padding = padding;
                            control.spacing = spacing;
                            control.anchors = anchors;
                            control.order = order;
                            control.text = text;
                            control.text_len = text_len;
                            if !keep_checked {
                                control.checked = false;
                            }
                            if !keep_group {
                                control.group = 0;
                            }
                            if !keep_slider {
                                control.slider_min = 0;
                                control.slider_max = 100;
                                control.slider_value = 0;
                            }
                            if !keep_value {
                                control.value = [0; CONTROL_TEXT_MAX];
                                control.value_len = 0;
                                control.caret = 0;
                                control.anchor = 0;
                            }
                            if !keep_items {
                                self.lists
                                    .retain(|list| !(list.window == handle && list.control == id));
                            }
                            if !keep_scroll {
                                self.scrolls.retain(|state| {
                                    !(state.window == handle && state.control == id)
                                });
                            }
                            if !keep_text_area {
                                self.text_areas
                                    .retain(|area| !(area.window == handle && area.control == id));
                            }
                            if !keep_terminal {
                                self.terminals.retain(|terminal| {
                                    !(terminal.window == handle && terminal.control == id)
                                });
                            }
                            let focusable = control_focusable(kind, flags);
                            if window.focus_control == id && !focusable {
                                window.focus_control = 0;
                            }
                            if kind == control_kind::SCROLL_AREA {
                                let view = scroll_view_h(h);
                                if let Some(state) = self
                                    .scrolls
                                    .iter_mut()
                                    .find(|state| state.window == handle && state.control == id)
                                {
                                    let max_top = state.content_h.saturating_sub(view);
                                    if state.top > max_top {
                                        state.top = max_top;
                                    }
                                }
                            }
                            relayout_window(window);
                            self.dirty = true;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_REMOVE => {
                let id = words[3];
                let value = if self.remove_control_tree(handle, id) {
                    1
                } else {
                    0
                };
                Reply { token: 0, value }
            }
            request::CONTROL_GET_TEXT => {
                let id = words[3];
                let cap = (words[4] as usize).min(TEXT_AREA_TEXT_MAX);
                let stage_pa = words[5];
                let mut value = ERR_BAD_COMMAND;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        let control = &window.controls[slot];
                        let (text, text_len): (&[u8], usize) = match control.kind {
                            control_kind::TEXT_FIELD => {
                                (&control.value[..control.value_len], control.value_len)
                            }
                            control_kind::LIST => match self
                                .lists
                                .iter()
                                .find(|list| list.window == handle && list.control == id)
                                .and_then(|list| list.items.get(list.selected))
                            {
                                Some(item) => (&item[..], item.len()),
                                None => (&[], 0),
                            },
                            control_kind::TEXT_AREA => {
                                match find_text_area(&self.text_areas, handle, id) {
                                    Some(area) => (&area.text[..], area.text.len()),
                                    None => (&[], 0),
                                }
                            }
                            control_kind::TERMINAL => {
                                match find_terminal(&self.terminals, handle, id) {
                                    Some(terminal) => (&terminal.input[..], terminal.input.len()),
                                    None => (&[], 0),
                                }
                            }
                            _ => (&control.text[..control.text_len], control.text_len),
                        };
                        let count = text_len.min(cap);
                        if count > 0 {
                            ram_write_bytes(bus, stage_pa, &text[..count]);
                        }
                        value = text_len as u32;
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SET_TEXT => {
                let id = words[3];
                let len = words[4] as usize;
                let stage_pa = words[5];
                let mode = words[6];
                let append = mode & text_mode::APPEND != 0;
                let keep_caret = mode & text_mode::KEEP_CARET != 0;
                let keep_scroll = mode & text_mode::KEEP_SCROLL != 0;
                let mut value = 0u32;
                if mode & !text_mode::MASK == 0 && len <= TEXT_AREA_TEXT_MAX {
                    if let Some(index) = self.find_window(handle) {
                        let window = &mut self.windows[index];
                        if let Some(slot) = find_control(window, id) {
                            let kind = window.controls[slot].kind;
                            let limit = if kind == control_kind::TEXT_AREA {
                                TEXT_AREA_TEXT_MAX
                            } else {
                                CONTROL_TEXT_MAX
                            };
                            let is_text_area = kind == control_kind::TEXT_AREA;
                            let is_text_field = kind == control_kind::TEXT_FIELD;
                            let old_len = if is_text_area {
                                self.text_areas
                                    .iter()
                                    .find(|area| area.window == handle && area.control == id)
                                    .map(|area| area.text.len())
                                    .unwrap_or(0)
                            } else if is_text_field {
                                window.controls[slot].value_len
                            } else {
                                window.controls[slot].text_len
                            };
                            let new_len = if append { old_len + len } else { len };
                            if len <= limit
                                && new_len <= limit
                                && kind != control_kind::LIST
                                && kind != control_kind::SCROLL_AREA
                                && kind != control_kind::TERMINAL
                            {
                                let mut text = vec![0u8; len];
                                if len > 0 {
                                    ram_read_bytes(bus, stage_pa, &mut text[..len]);
                                }
                                if is_text_area {
                                    let rows = text_area_rows(window.controls[slot].h);
                                    let cols = text_area_cols(window.controls[slot].w);
                                    let pos = match self.text_areas.iter().position(|area| {
                                        area.window == handle && area.control == id
                                    }) {
                                        Some(pos) => pos,
                                        None => {
                                            self.text_areas.push(TextAreaState {
                                                window: handle,
                                                control: id,
                                                text: Vec::new(),
                                                caret: 0,
                                                anchor: 0,
                                                top_line: 0,
                                            });
                                            self.text_areas.len() - 1
                                        }
                                    };
                                    let area = &mut self.text_areas[pos];
                                    let old_caret = area.caret.min(area.text.len());
                                    let old_top = area.top_line;
                                    if append {
                                        area.text.extend_from_slice(&text);
                                    } else {
                                        area.text = text;
                                    }
                                    area.caret = if keep_caret {
                                        old_caret.min(area.text.len())
                                    } else if append {
                                        area.text.len()
                                    } else {
                                        0
                                    };
                                    // A programmatic text change clears the selection.
                                    area.anchor = area.caret;
                                    if keep_scroll {
                                        area.top_line = old_top;
                                        let max_top = text_area_line_count(&area.text, cols)
                                            .saturating_sub(rows);
                                        if area.top_line > max_top {
                                            area.top_line = max_top;
                                        }
                                    } else {
                                        adjust_text_area_scroll(area, rows, cols);
                                    }
                                } else if is_text_field {
                                    let field = &mut window.controls[slot];
                                    let old_caret = field.caret.min(field.value_len);
                                    if append {
                                        field.value[field.value_len..field.value_len + len]
                                            .copy_from_slice(&text[..len]);
                                        field.value_len += len;
                                    } else {
                                        field.value[..len].copy_from_slice(&text[..len]);
                                        field.value_len = len;
                                    }
                                    field.caret = if keep_caret {
                                        old_caret.min(field.value_len)
                                    } else {
                                        field.value_len
                                    };
                                    field.anchor = field.caret;
                                } else {
                                    let control = &mut window.controls[slot];
                                    if append {
                                        let start = control.text_len;
                                        control.text[start..start + len]
                                            .copy_from_slice(&text[..len]);
                                        control.text_len = start + len;
                                    } else {
                                        control.text[..len].copy_from_slice(&text[..len]);
                                        control.text_len = len;
                                    }
                                }
                                self.dirty = true;
                                value = 1;
                            }
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_LIST_CLEAR => {
                let id = words[3];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        if window.controls[slot].kind == control_kind::LIST {
                            if let Some(list) = self
                                .lists
                                .iter_mut()
                                .find(|list| list.window == handle && list.control == id)
                            {
                                list.items.clear();
                                list.selected = 0;
                                list.top = 0;
                            }
                            self.dirty = true;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_LIST_ADD => {
                let id = words[3];
                let len = (words[4] as usize).min(CONTROL_TEXT_MAX);
                let stage_pa = words[5];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        if window.controls[slot].kind == control_kind::LIST {
                            let list_pos = self
                                .lists
                                .iter()
                                .position(|list| list.window == handle && list.control == id);
                            let has_room = match list_pos {
                                Some(pos) => self.lists[pos].items.len() < LIST_ITEMS_MAX,
                                None => true,
                            };
                            if !has_room {
                                value = ERR_NO_SPACE;
                            } else {
                                let mut text = vec![0u8; len];
                                if len > 0 {
                                    ram_read_bytes(bus, stage_pa, &mut text[..len]);
                                }
                                let list_pos = match list_pos {
                                    Some(pos) => pos,
                                    None => {
                                        self.lists.push(ListItems {
                                            window: handle,
                                            control: id,
                                            items: Vec::new(),
                                            selected: 0,
                                            top: 0,
                                        });
                                        self.lists.len() - 1
                                    }
                                };
                                let list = &mut self.lists[list_pos];
                                list.items.push(text);
                                if list.items.len() == 1 {
                                    list.selected = 0;
                                    list.top = 0;
                                }
                                self.dirty = true;
                                value = 1;
                            }
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SCROLL_SET => {
                let id = words[3];
                let content_h = words[4];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        if window.controls[slot].kind == control_kind::SCROLL_AREA {
                            let view = scroll_view_h(window.controls[slot].h);
                            let max_top = content_h.saturating_sub(view);
                            match self
                                .scrolls
                                .iter_mut()
                                .find(|state| state.window == handle && state.control == id)
                            {
                                Some(state) => {
                                    state.content_h = content_h;
                                    if state.top > max_top {
                                        state.top = max_top;
                                    }
                                }
                                None => self.scrolls.push(ScrollAreaState {
                                    window: handle,
                                    control: id,
                                    content_h,
                                    top: 0,
                                }),
                            }
                            self.dirty = true;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SCROLL_GET => {
                let id = words[3];
                let mut value = ERR_BAD_COMMAND;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        if window.controls[slot].kind == control_kind::SCROLL_AREA {
                            value = self
                                .scrolls
                                .iter()
                                .find(|state| state.window == handle && state.control == id)
                                .map(|state| state.top)
                                .unwrap_or(0);
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SET_CHECKED => {
                let id = words[3];
                let on = words[4];
                let mut value = 0u32;
                if on <= 1 {
                    if let Some(index) = self.find_window(handle) {
                        let window = &mut self.windows[index];
                        if let Some(slot) = find_control(window, id) {
                            let kind = window.controls[slot].kind;
                            if kind == control_kind::CHECKBOX || kind == control_kind::RADIO {
                                if on == 1 && kind == control_kind::RADIO {
                                    let group = window.controls[slot].group;
                                    clear_radio_group(window, group, id);
                                }
                                window.controls[slot].checked = on == 1;
                                self.dirty = true;
                                value = 1;
                            }
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_GET_CHECKED => {
                let id = words[3];
                let mut value = ERR_BAD_COMMAND;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        let control = &window.controls[slot];
                        if control.kind == control_kind::CHECKBOX
                            || control.kind == control_kind::RADIO
                        {
                            value = if control.checked { 1 } else { 0 };
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SET_GROUP => {
                let id = words[3];
                let group = words[4];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &mut self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        if window.controls[slot].kind == control_kind::RADIO {
                            if window.controls[slot].checked {
                                clear_radio_group(window, group, id);
                            }
                            window.controls[slot].group = group;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SET_SLIDER => {
                let id = words[3];
                let min = words[4];
                let max = words[5];
                let mut value = 0u32;
                if min < max && max <= 0xffff {
                    if let Some(index) = self.find_window(handle) {
                        let window = &mut self.windows[index];
                        if let Some(slot) = find_control(window, id) {
                            let control = &mut window.controls[slot];
                            if control.kind == control_kind::SLIDER {
                                control.slider_min = min;
                                control.slider_max = max;
                                control.slider_value = control.slider_value.clamp(min, max);
                                self.dirty = true;
                                value = 1;
                            }
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_GET_SLIDER => {
                let id = words[3];
                let mut value = ERR_BAD_COMMAND;
                if let Some(index) = self.find_window(handle) {
                    let window = &self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        let control = &window.controls[slot];
                        if control.kind == control_kind::SLIDER {
                            value = control.slider_value;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_SET_SLIDER_VALUE => {
                let id = words[3];
                let requested = words[4];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let window = &mut self.windows[index];
                    if let Some(slot) = find_control(window, id) {
                        let control = &mut window.controls[slot];
                        if control.kind == control_kind::SLIDER {
                            control.slider_value =
                                requested.clamp(control.slider_min, control.slider_max);
                            self.dirty = true;
                            value = 1;
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::CONTROL_FOCUS => {
                let id = words[3];
                let mut value = 0u32;
                if let Some(index) = self.find_window(handle) {
                    let focusable = find_control(&self.windows[index], id)
                        .map(|slot| {
                            let control = &self.windows[index].controls[slot];
                            control_focusable(control.kind, control.flags)
                        })
                        .unwrap_or(false);
                    if focusable {
                        if let Some(slot) = find_control(&self.windows[index], id) {
                            self.focus_control_slot(index, slot);
                            value = 1;
                        }
                    }
                } else {
                    value = ERR_BAD_WINDOW;
                }
                Reply { token: 0, value }
            }
            request::TERMINAL_WRITE => {
                let id = words[3];
                let len = words[4] as usize;
                let mode = words[5];
                let stage_pa = words[6];
                let mut value = 0u32;
                if len <= TERMINAL_TEXT_MAX && mode & !terminal_mode::MASK == 0 {
                    if let Some(index) = self.find_window(handle) {
                        let kind = find_control(&self.windows[index], id)
                            .map(|slot| self.windows[index].controls[slot].kind);
                        if kind == Some(control_kind::TERMINAL) {
                            let mut text = vec![0u8; len];
                            if len > 0 {
                                ram_read_bytes(bus, stage_pa, &mut text[..len]);
                            }
                            if terminal_text_valid(&text) {
                                let rows = text_area_rows(
                                    self.windows[index].controls
                                        [find_control(&self.windows[index], id).unwrap()]
                                    .h,
                                );
                                let cols = text_area_cols(
                                    self.windows[index].controls
                                        [find_control(&self.windows[index], id).unwrap()]
                                    .w,
                                );
                                let pos = ensure_terminal(&mut self.terminals, handle, id);
                                terminal_apply_write(
                                    &mut self.terminals[pos],
                                    &text,
                                    mode,
                                    rows,
                                    cols,
                                );
                                self.dirty = true;
                                value = 1;
                            }
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::TERMINAL_READ => {
                let id = words[3];
                let capacity = (words[4] as usize).min(TERMINAL_LINE_MAX);
                let stage_pa = words[5];
                let mut value = ERR_BAD_COMMAND;
                if let Some(index) = self.find_window(handle) {
                    let kind = find_control(&self.windows[index], id)
                        .map(|slot| self.windows[index].controls[slot].kind);
                    if kind == Some(control_kind::TERMINAL) {
                        let pending = find_terminal(&self.terminals, handle, id)
                            .and_then(|terminal| terminal.pending.clone());
                        match pending {
                            None => value = ERR_NOT_FOUND,
                            Some(line) if line.len() > capacity => value = ERR_TOO_SMALL,
                            Some(line) => {
                                if !line.is_empty() {
                                    ram_write_bytes(bus, stage_pa, &line);
                                }
                                if let Some(pos) = self
                                    .terminals
                                    .iter()
                                    .position(|term| term.window == handle && term.control == id)
                                {
                                    self.terminals[pos].pending = None;
                                }
                                value = line.len() as u32;
                            }
                        }
                    }
                }
                Reply { token: 0, value }
            }
            request::INFO_TEXT => {
                let name_len = words[3] as usize;
                let capacity = words[4] as usize;
                let stage_pa = words[5];
                let mut answer = [0u8; info::TEXT_MAX];
                let text: &[u8] = if name_len <= info::NAME_MAX {
                    let mut query = [0u8; info::NAME_MAX];
                    if name_len > 0 {
                        ram_read_bytes(bus, stage_pa, &mut query[..name_len]);
                    }
                    match &query[..name_len] {
                        info::name::HOST_WIDTH => {
                            let width = bus.read32(HOST_DISPLAY_WIDTH).unwrap_or(0);
                            let len = format_decimal(u64::from(width), &mut answer);
                            &answer[..len]
                        }
                        info::name::HOST_HEIGHT => {
                            let height = bus.read32(HOST_DISPLAY_HEIGHT).unwrap_or(0);
                            let len = format_decimal(u64::from(height), &mut answer);
                            &answer[..len]
                        }
                        info::name::SVER_VERSION => env!("CARGO_PKG_VERSION").as_bytes(),
                        _ => info::NO_INFO,
                    }
                } else {
                    info::NO_INFO
                };
                let value = if text.len() > capacity {
                    ERR_TOO_SMALL
                } else {
                    ram_write_bytes(bus, stage_pa, text);
                    text.len() as u32
                };
                Reply { token: 0, value }
            }
            request::CLIP_SET => {
                if !self.app_allows(words[REQUEST_APP_WORD], perm::CLIPBOARD) {
                    return Reply {
                        token: 0,
                        value: ERR_DENIED,
                    };
                }
                let len = words[3] as usize;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let value = if len <= clip::TEXT_MAX {
                    let mut bytes = vec![0u8; len];
                    if len > 0 {
                        ram_read_bytes(bus, stage_pa, &mut bytes);
                    }
                    match std::str::from_utf8(&bytes) {
                        Ok(text) if !text.contains('\0') => {
                            if self.clipboard_set(text) {
                                1
                            } else {
                                0
                            }
                        }
                        _ => 0,
                    }
                } else {
                    0
                };
                Reply { token: 0, value }
            }
            request::CLIP_GET => {
                if !self.app_allows(words[REQUEST_APP_WORD], perm::CLIPBOARD) {
                    return Reply {
                        token: 0,
                        value: ERR_DENIED,
                    };
                }
                let capacity = words[3] as usize;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let value = if capacity <= clip::TEXT_MAX {
                    match self.clipboard_get() {
                        Ok(text) => {
                            let bytes = text.as_bytes();
                            if bytes.contains(&0) {
                                ERR_IO
                            } else if bytes.len() > capacity {
                                ERR_TOO_SMALL
                            } else {
                                ram_write_bytes(bus, stage_pa, bytes);
                                bytes.len() as u32
                            }
                        }
                        Err(()) => ERR_IO,
                    }
                } else {
                    ERR_BAD_COMMAND
                };
                Reply { token: 0, value }
            }
            request::FRAME_MS => {
                let value = self.frames.ms_to_window(Instant::now());
                Reply { token: 0, value }
            }
            request::DIALOG_REQUEST => {
                let kind = words[3];
                let buttons = words[4];
                let title_len = words[5] as usize;
                let message_len = words[6] as usize;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let initial_color = words[REQUEST_HEADER_WORDS + 1];
                let picker = kind == DIALOG_GRAY_PICKER || kind == DIALOG_RGB_PICKER;
                let mut value = 0u32;
                let valid_buttons = match kind {
                    DIALOG_ALERT | DIALOG_GRAY_PICKER | DIALOG_RGB_PICKER => buttons == 0,
                    DIALOG_CONFIRM => {
                        buttons != 0
                            && buttons
                                & !(DIALOG_BUTTON_YES | DIALOG_BUTTON_NO | DIALOG_BUTTON_CANCEL)
                                == 0
                    }
                    _ => false,
                };
                if valid_buttons
                    && (!picker || sver_vm::settings::valid_color_word(initial_color))
                    && title_len <= DIALOG_TITLE_MAX
                    && message_len <= DIALOG_MESSAGE_MAX
                    && !self.has_open_dialog(handle)
                {
                    if let Some(index) = self.find_window(handle) {
                        let ramp = *bus.display().ramp();
                        let mut title = [0u8; DIALOG_TITLE_MAX];
                        let mut message = [0u8; DIALOG_MESSAGE_MAX];
                        if title_len > 0 {
                            ram_read_bytes(bus, stage_pa, &mut title[..title_len]);
                        }
                        if message_len > 0 {
                            ram_read_bytes(
                                bus,
                                stage_pa.wrapping_add(title_len as u32),
                                &mut message[..message_len],
                            );
                        }
                        let color = match kind {
                            DIALOG_GRAY_PICKER => picker_gray_level(initial_color, &ramp),
                            DIALOG_RGB_PICKER => picker_rgb(initial_color, &ramp),
                            _ => 0,
                        };
                        self.dialogs.push(Dialog {
                            window: handle,
                            kind,
                            buttons,
                            title,
                            title_len,
                            message,
                            message_len,
                            focus: 0,
                            color,
                            channel: 0,
                        });
                        self.focus_window(index);
                        self.present_requested = true;
                        value = 1;
                    }
                }
                Reply { token: 0, value }
            }
            request::FILE_DIALOG => {
                let kind = words[3];
                let title_len = words[4] as usize;
                let app_id_len = words[5] as usize;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let mut value = 0u32;
                if (kind == FILE_DIALOG_OPEN || kind == FILE_DIALOG_SAVE)
                    && title_len <= FILE_DIALOG_TITLE_MAX
                    && app_id_len <= sver_vm::ui::APP_ENTRY_ID_MAX
                    && !self.has_open_dialog(handle)
                {
                    if let Some(index) = self.find_window(handle) {
                        let mut title = [0u8; DIALOG_TITLE_MAX];
                        if title_len > 0 {
                            ram_read_bytes(bus, stage_pa, &mut title[..title_len]);
                        }
                        let mut app_id = vec![0u8; app_id_len];
                        if app_id_len > 0 {
                            ram_read_bytes(
                                bus,
                                stage_pa.wrapping_add(title_len as u32),
                                &mut app_id,
                            );
                        }
                        let app_id = String::from_utf8_lossy(&app_id).into_owned();
                        let candidate = if app_id.is_empty() {
                            String::new()
                        } else {
                            format!("apps/{app_id}")
                        };
                        let dir = if !candidate.is_empty()
                            && bus
                                .ui_stat(&candidate)
                                .map(|stat| stat.kind == FileKind::Dir)
                                .unwrap_or(false)
                        {
                            candidate
                        } else {
                            String::new()
                        };
                        self.file_dialog_paths
                            .retain(|(window, _)| *window != handle);
                        self.file_dialogs.push(FileDialog {
                            window: handle,
                            kind,
                            title,
                            title_len,
                            dir,
                            entries: Vec::new(),
                            selected: None,
                            top: 0,
                            name: Vec::new(),
                            caret: 0,
                            anchor: 0,
                            overwrite: false,
                            confirm_focus: 1,
                            focus: 0,
                        });
                        let file_index = self.file_dialogs.len() - 1;
                        self.file_dialog_load(bus, file_index);
                        self.focus_window(index);
                        self.present_requested = true;
                        value = 1;
                    }
                }
                Reply { token: 0, value }
            }
            request::FILE_DIALOG_PATH => {
                let capacity = words[3] as usize;
                let stage_pa = words[REQUEST_HEADER_WORDS];
                let value = match self
                    .file_dialog_paths
                    .iter()
                    .find(|(window, _)| *window == handle)
                {
                    None => ERR_BAD_COMMAND,
                    Some((_, path)) if path.len() > capacity => ERR_TOO_SMALL,
                    Some((_, path)) => {
                        if !path.is_empty() {
                            ram_write_bytes(bus, stage_pa, path);
                        }
                        path.len() as u32
                    }
                };
                Reply { token: 0, value }
            }
            _ => Reply::none(),
        }
    }

    /// Keep open windows inside the screen after the screen shrinks.
    /// Pick the next cascade position for a window of `window_w` by
    /// `window_h`. A window that does not fit at the next step restarts the
    /// cascade at the top left with a small horizontal shift.
    fn next_cascade_position(
        &mut self,
        window_w: i32,
        window_h: i32,
        screen_w: i32,
        usable_h: i32,
    ) -> (i32, i32) {
        let max_x = (screen_w - window_w).max(0);
        let max_y = (usable_h - window_h).max(0);
        if self.cascade_x > max_x || self.cascade_y > max_y {
            self.cascade_start_x += CASCADE_RESTART_X;
            if self.cascade_start_x > max_x {
                self.cascade_start_x = CASCADE_X.min(max_x);
            }
            self.cascade_x = self.cascade_start_x;
            self.cascade_y = CASCADE_Y.min(max_y);
        }
        let x = self.cascade_x;
        let y = self.cascade_y;
        self.cascade_x = x + CASCADE_STEP_X;
        self.cascade_y = y + CASCADE_STEP_Y;
        (x, y)
    }

    fn clamp_windows(&mut self, screen_width: i32, screen_height: i32) {
        let usable_h = (screen_height - self.theme.taskbar_h as i32).max(0);
        for window in self.windows.iter_mut() {
            if !window.open {
                continue;
            }
            let max_x = (screen_width - window.w as i32).max(0);
            let max_y = (usable_h - window.h as i32).max(0);
            window.x = window.x.clamp(0, max_x);
            window.y = window.y.clamp(0, max_y);
        }
    }

    fn create_window(
        &mut self,
        bus: &mut Bus,
        owner: u32,
        app_index: u32,
        width: u32,
        height: u32,
        resize: u32,
        title: &[u8],
    ) -> u32 {
        if width == 0 || height == 0 {
            return 0;
        }
        let resizable = window_resize::is_resizable(resize);
        let min_w = window_resize::min_w(resize);
        let min_h = window_resize::min_h(resize);
        if resizable {
            if min_w == 0 || min_h == 0 || min_w > width || min_h > height {
                return 0;
            }
        } else if resize != 0 {
            return 0;
        }
        let theme = self.theme;
        let screen_w = bus.display().width() as i32;
        let usable_h = bus.display().height().saturating_sub(theme.taskbar_h) as i32;
        let outer_w = width + theme.left() + theme.right();
        let outer_h = height + theme.top() + theme.bottom();
        if outer_w as i32 > screen_w || outer_h as i32 > usable_h {
            return 0;
        }
        let slot = match (0..MAX_WINDOWS).find(|&index| !self.windows[index].open) {
            Some(slot) => slot,
            None => return 0,
        };
        let handle = bus.ui_create_surface(width, height);
        if handle == NO_SURFACE {
            return 0;
        }
        let (x, y) = self.next_cascade_position(outer_w as i32, outer_h as i32, screen_w, usable_h);
        let z = self.next_z;
        self.next_z = z.wrapping_add(1);

        let mut window = Window::empty();
        window.open = true;
        window.owner = owner;
        window.handle = handle;
        window.x = x;
        window.y = y;
        window.w = outer_w;
        window.h = outer_h;
        window.client_w = width;
        window.client_h = height;
        window.resizable = resizable;
        window.min_w = min_w;
        window.min_h = min_h;
        window.app_index = app_index;
        window.title[..title.len()].copy_from_slice(title);
        window.title_len = title.len();
        window.z = z;
        window.order = self.created;
        self.windows[slot] = window;
        self.focused = handle;
        self.created = self.created.wrapping_add(1);
        self.dirty = true;
        self.active = true;
        handle
    }

    fn close_window(&mut self, bus: &mut Bus, index: usize) {
        let handle = self.windows[index].handle;
        let _ = bus.ui_destroy_surface(handle);
        self.windows[index] = Window::empty();
        self.lists.retain(|list| list.window != handle);
        self.scrolls.retain(|state| state.window != handle);
        self.text_areas.retain(|area| area.window != handle);
        self.terminals.retain(|terminal| terminal.window != handle);
        self.dialogs.retain(|dialog| dialog.window != handle);
        self.file_dialogs.retain(|dialog| dialog.window != handle);
        self.file_dialog_paths
            .retain(|(window, _)| *window != handle);
        if self.focused == handle {
            self.focused = 0;
        }
        if self.drag_handle == handle {
            self.drag_handle = 0;
        }
        if self.resize_handle == handle {
            self.resize_handle = 0;
        }
        if self.mouse_capture == handle {
            self.mouse_capture = 0;
        }
        if self.scroll_drag == handle {
            self.scroll_drag = 0;
        }
        if matches!(
            self.menu.as_ref().map(|menu| menu.source),
            Some(MenuSource::Window { window, .. }) if window == handle
        ) {
            self.menu = None;
        }
        self.dirty = true;
    }

    #[cfg(test)]
    fn open_count(&self) -> usize {
        self.windows.iter().filter(|window| window.open).count()
    }

    fn find_window(&self, handle: u32) -> Option<usize> {
        (0..MAX_WINDOWS).find(|&index| {
            let window = &self.windows[index];
            window.open && window.handle == handle
        })
    }

    /// Apply one keyboard event to the focused text field. Returns true when
    /// the field used the event. Sends a change event on edits and a press
    /// event on Enter. Ctrl+A, Ctrl+C, Ctrl+X and Ctrl+V use the selection
    /// and the host clipboard; other Ctrl keys go to the app.
    fn handle_text_key(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        let flags = event_flags(event);
        if flags & key_flag::ALT != 0 {
            return false;
        }
        let character = event_character(event);
        let code = event_code(event);
        if flags & key_flag::CTRL != 0 {
            if code == key_code::TAB {
                let handle = self.windows[index].handle;
                let id = self.windows[index].controls[slot].id;
                let control = &mut self.windows[index].controls[slot];
                let (sel_start, sel_end) = text_selection(
                    &control.value[..control.value_len],
                    control.anchor,
                    control.caret,
                );
                if control.value_len - (sel_end - sel_start) + 1 > CONTROL_TEXT_MAX {
                    return true;
                }
                if sel_end > sel_start {
                    control
                        .value
                        .copy_within(sel_end..control.value_len, sel_start);
                    control.value_len -= sel_end - sel_start;
                    control.caret = sel_start;
                }
                let caret = control.caret.min(control.value_len);
                control
                    .value
                    .copy_within(caret..control.value_len, caret + 1);
                control.value[caret] = b'\t';
                control.value_len += 1;
                control.caret = caret + 1;
                control.anchor = control.caret;
                let len = control.value_len as u32;
                self.dirty = true;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
                return true;
            }
            let key = if (b'A' as u32..=b'Z' as u32).contains(&character) {
                character + 32
            } else {
                character
            };
            if key == b'a' as u32 {
                let control = &mut self.windows[index].controls[slot];
                let len = control.value_len;
                control.anchor = 0;
                control.caret = len;
                self.dirty = true;
                return true;
            }
            if key == b'c' as u32 {
                self.text_field_copy(index, slot, event);
                return true;
            }
            if key == b'x' as u32 {
                self.text_field_cut(index, slot, event, bus, event_addr);
                return true;
            }
            if key == b'v' as u32 {
                self.text_field_paste(index, slot, event, bus, event_addr);
                return true;
            }
            return false;
        }
        let shift = flags & key_flag::SHIFT != 0;
        let handle = self.windows[index].handle;
        let id = self.windows[index].controls[slot].id;
        if character != 0 {
            if character < 0x20 || character == 0x7f || char::from_u32(character).is_none() {
                return false;
            }
            let mut bytes = [0u8; 4];
            let count = encode_utf8(character, &mut bytes);
            let control = &mut self.windows[index].controls[slot];
            let (sel_start, sel_end) = text_selection(
                &control.value[..control.value_len],
                control.anchor,
                control.caret,
            );
            if control.value_len - (sel_end - sel_start) + count > CONTROL_TEXT_MAX {
                return true;
            }
            if sel_end > sel_start {
                control
                    .value
                    .copy_within(sel_end..control.value_len, sel_start);
                control.value_len -= sel_end - sel_start;
                control.caret = sel_start;
            }
            let caret = control.caret.min(control.value_len);
            control
                .value
                .copy_within(caret..control.value_len, caret + count);
            control.value[caret..caret + count].copy_from_slice(&bytes[..count]);
            control.value_len += count;
            control.caret = caret + count;
            control.anchor = control.caret;
            let len = control.value_len as u32;
            self.dirty = true;
            push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
            return true;
        }
        match code {
            key_code::BACKSPACE => {
                let control = &mut self.windows[index].controls[slot];
                let (sel_start, sel_end) = text_selection(
                    &control.value[..control.value_len],
                    control.anchor,
                    control.caret,
                );
                if sel_end > sel_start {
                    control
                        .value
                        .copy_within(sel_end..control.value_len, sel_start);
                    control.value_len -= sel_end - sel_start;
                    control.caret = sel_start;
                } else {
                    let caret = control.caret.min(control.value_len);
                    if caret == 0 {
                        return true;
                    }
                    let start = prev_char_boundary(&control.value[..control.value_len], caret);
                    control.value.copy_within(caret..control.value_len, start);
                    control.value_len -= caret - start;
                    control.caret = start;
                }
                control.anchor = control.caret;
                let len = control.value_len as u32;
                self.dirty = true;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
            }
            key_code::DELETE => {
                let control = &mut self.windows[index].controls[slot];
                let (sel_start, sel_end) = text_selection(
                    &control.value[..control.value_len],
                    control.anchor,
                    control.caret,
                );
                if sel_end > sel_start {
                    control
                        .value
                        .copy_within(sel_end..control.value_len, sel_start);
                    control.value_len -= sel_end - sel_start;
                    control.caret = sel_start;
                } else {
                    let caret = control.caret.min(control.value_len);
                    if caret >= control.value_len {
                        return true;
                    }
                    let end = next_char_boundary(&control.value[..control.value_len], caret);
                    control.value.copy_within(end..control.value_len, caret);
                    control.value_len -= end - caret;
                }
                control.anchor = control.caret;
                let len = control.value_len as u32;
                self.dirty = true;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
            }
            key_code::LEFT => {
                let control = &mut self.windows[index].controls[slot];
                let (sel_start, sel_end) = text_selection(
                    &control.value[..control.value_len],
                    control.anchor,
                    control.caret,
                );
                if !shift && sel_end > sel_start {
                    control.caret = sel_start;
                    control.anchor = sel_start;
                } else {
                    if shift && control.anchor > control.value_len {
                        control.anchor = control.value_len;
                    }
                    let caret = control.caret.min(control.value_len);
                    control.caret = prev_char_boundary(&control.value[..control.value_len], caret);
                    if !shift {
                        control.anchor = control.caret;
                    }
                }
                self.dirty = true;
            }
            key_code::RIGHT => {
                let control = &mut self.windows[index].controls[slot];
                let (sel_start, sel_end) = text_selection(
                    &control.value[..control.value_len],
                    control.anchor,
                    control.caret,
                );
                if !shift && sel_end > sel_start {
                    control.caret = sel_end;
                    control.anchor = sel_end;
                } else {
                    if shift && control.anchor > control.value_len {
                        control.anchor = control.value_len;
                    }
                    let caret = control.caret.min(control.value_len);
                    control.caret = next_char_boundary(&control.value[..control.value_len], caret);
                    if !shift {
                        control.anchor = control.caret;
                    }
                }
                self.dirty = true;
            }
            key_code::HOME => {
                let control = &mut self.windows[index].controls[slot];
                if shift && control.anchor > control.value_len {
                    control.anchor = control.value_len;
                }
                control.caret = 0;
                if !shift {
                    control.anchor = 0;
                }
                self.dirty = true;
            }
            key_code::END => {
                let control = &mut self.windows[index].controls[slot];
                let len = control.value_len;
                if shift && control.anchor > len {
                    control.anchor = len;
                }
                control.caret = len;
                if !shift {
                    control.anchor = len;
                }
                self.dirty = true;
            }
            key_code::ENTER => {
                push_event(bus, event_addr, handle, [WINDOW_EVENT_PRESS, id, 1, 0]);
            }
            _ => return false,
        }
        true
    }

    fn text_field_copy(&mut self, index: usize, slot: usize, event: u32) {
        if !self.clipboard_allowed_for(self.windows[index].handle, event) {
            return;
        }
        let text = {
            let control = &self.windows[index].controls[slot];
            let value = &control.value[..control.value_len];
            let (start, end) = text_selection(value, control.anchor, control.caret);
            if end > start {
                Some(String::from_utf8_lossy(&value[start..end]).into_owned())
            } else {
                None
            }
        };
        if let Some(text) = text {
            self.clipboard_set(&text);
        }
    }

    fn text_field_cut(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) {
        let handle = self.windows[index].handle;
        if !self.clipboard_allowed_for(handle, event) {
            return;
        }
        let id = self.windows[index].controls[slot].id;
        let text = {
            let control = &self.windows[index].controls[slot];
            let value = &control.value[..control.value_len];
            let (start, end) = text_selection(value, control.anchor, control.caret);
            if end > start {
                Some(String::from_utf8_lossy(&value[start..end]).into_owned())
            } else {
                None
            }
        };
        let Some(text) = text else { return };
        if !self.clipboard_set(&text) {
            return;
        }
        let control = &mut self.windows[index].controls[slot];
        let (start, end) = text_selection(
            &control.value[..control.value_len],
            control.anchor,
            control.caret,
        );
        control.value.copy_within(end..control.value_len, start);
        control.value_len -= end - start;
        control.caret = start;
        control.anchor = start;
        let len = control.value_len as u32;
        self.dirty = true;
        push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
    }

    fn text_field_paste(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) {
        if !self.clipboard_allowed_for(self.windows[index].handle, event) {
            return;
        }
        let Some(raw) = self.clipboard_get().ok() else {
            return;
        };
        let bytes = clean_single_line_paste(&raw);
        if bytes.is_empty() {
            return;
        }
        let handle = self.windows[index].handle;
        let id = self.windows[index].controls[slot].id;
        let control = &mut self.windows[index].controls[slot];
        let (start, end) = text_selection(
            &control.value[..control.value_len],
            control.anchor,
            control.caret,
        );
        if control.value_len - (end - start) + bytes.len() > CONTROL_TEXT_MAX {
            return;
        }
        control.value.copy_within(end..control.value_len, start);
        control.value[start..start + bytes.len()].copy_from_slice(&bytes);
        control.value_len = control.value_len - (end - start) + bytes.len();
        control.caret = start + bytes.len();
        control.anchor = control.caret;
        let len = control.value_len as u32;
        self.dirty = true;
        push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
    }

    /// Apply one keyboard event to the focused text area. Returns true when
    /// the area used the event. Edits send a change event with the new text
    /// length; other Ctrl and Alt keys go to the app. Ctrl+A, Ctrl+C, Ctrl+X
    /// and Ctrl+V use the selection and the host clipboard. A read-only area
    /// ignores edits and cut or paste, with no change event.
    fn handle_text_area_key(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        let key_flags = event_flags(event);
        if key_flags & key_flag::ALT != 0 {
            return false;
        }
        let character = event_character(event);
        let code = event_code(event);
        let handle = self.windows[index].handle;
        let id = self.windows[index].controls[slot].id;
        let read_only = self.windows[index].controls[slot].flags & control_flag::READ_ONLY != 0;
        let rows = text_area_rows(self.windows[index].controls[slot].h);
        let cols = text_area_cols(self.windows[index].controls[slot].w);
        if key_flags & key_flag::CTRL != 0 {
            if code == key_code::TAB {
                if read_only {
                    return true;
                }
                let pos = self.ensure_text_area(handle, id);
                let area = &mut self.text_areas[pos];
                if text_area_replace_with(area, b"\t", rows, cols) {
                    let len = area.text.len() as u32;
                    self.dirty = true;
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
                }
                return true;
            }
            let key = if (b'A' as u32..=b'Z' as u32).contains(&character) {
                character + 32
            } else {
                character
            };
            if key == b'a' as u32 {
                let pos = self.ensure_text_area(handle, id);
                let area = &mut self.text_areas[pos];
                area.anchor = 0;
                area.caret = area.text.len();
                self.dirty = true;
                return true;
            }
            if key == b'c' as u32 {
                self.text_area_copy(index, slot, event);
                return true;
            }
            if key == b'x' as u32 {
                if !read_only {
                    self.text_area_cut(index, slot, event, bus, event_addr);
                }
                return true;
            }
            if key == b'v' as u32 {
                if !read_only {
                    self.text_area_paste(index, slot, event, bus, event_addr);
                }
                return true;
            }
            return false;
        }
        let pos = self.ensure_text_area(handle, id);
        let shift = key_flags & key_flag::SHIFT != 0;
        let area = &mut self.text_areas[pos];
        if character != 0 {
            if character < 0x20 || character == 0x7f || char::from_u32(character).is_none() {
                return false;
            }
            if read_only {
                return true;
            }
            let mut bytes = [0u8; 4];
            let count = encode_utf8(character, &mut bytes);
            if !text_area_replace_with(area, &bytes[..count], rows, cols) {
                return true;
            }
            let len = area.text.len() as u32;
            self.dirty = true;
            push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
            return true;
        }
        match code {
            key_code::ENTER => {
                if read_only {
                    return true;
                }
                if !text_area_replace_with(area, b"\n", rows, cols) {
                    return true;
                }
                let len = area.text.len() as u32;
                self.dirty = true;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
            }
            key_code::BACKSPACE => {
                if read_only {
                    return true;
                }
                if text_area_delete_selection(area, rows, cols) {
                    let len = area.text.len() as u32;
                    self.dirty = true;
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
                    return true;
                }
                let caret = area.caret.min(area.text.len());
                if caret == 0 {
                    return true;
                }
                let start = prev_char_boundary(&area.text, caret);
                area.text.drain(start..caret);
                area.caret = start;
                area.anchor = start;
                adjust_text_area_scroll(area, rows, cols);
                let len = area.text.len() as u32;
                self.dirty = true;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
            }
            key_code::DELETE => {
                if read_only {
                    return true;
                }
                if text_area_delete_selection(area, rows, cols) {
                    let len = area.text.len() as u32;
                    self.dirty = true;
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
                    return true;
                }
                let caret = area.caret.min(area.text.len());
                if caret >= area.text.len() {
                    return true;
                }
                let end = next_char_boundary(&area.text, caret);
                area.text.drain(caret..end);
                area.anchor = caret;
                adjust_text_area_scroll(area, rows, cols);
                let len = area.text.len() as u32;
                self.dirty = true;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
            }
            key_code::LEFT => {
                let (sel_start, sel_end) = text_selection(&area.text, area.anchor, area.caret);
                if !shift && sel_end > sel_start {
                    area.caret = sel_start;
                    area.anchor = sel_start;
                } else {
                    if shift && area.anchor > area.text.len() {
                        area.anchor = area.text.len();
                    }
                    let caret = area.caret.min(area.text.len());
                    area.caret = prev_char_boundary(&area.text, caret);
                    if !shift {
                        area.anchor = area.caret;
                    }
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            key_code::RIGHT => {
                let (sel_start, sel_end) = text_selection(&area.text, area.anchor, area.caret);
                if !shift && sel_end > sel_start {
                    area.caret = sel_end;
                    area.anchor = sel_end;
                } else {
                    if shift && area.anchor > area.text.len() {
                        area.anchor = area.text.len();
                    }
                    let caret = area.caret.min(area.text.len());
                    area.caret = next_char_boundary(&area.text, caret);
                    if !shift {
                        area.anchor = area.caret;
                    }
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            key_code::HOME => {
                if shift && area.anchor > area.text.len() {
                    area.anchor = area.text.len();
                }
                let caret = area.caret.min(area.text.len());
                area.caret = text_area_line_start(&area.text, caret);
                if !shift {
                    area.anchor = area.caret;
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            key_code::END => {
                if shift && area.anchor > area.text.len() {
                    area.anchor = area.text.len();
                }
                let caret = area.caret.min(area.text.len());
                area.caret = text_area_line_end(&area.text, caret);
                if !shift {
                    area.anchor = area.caret;
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            key_code::UP => {
                if shift && area.anchor > area.text.len() {
                    area.anchor = area.text.len();
                }
                text_area_move_vertical(area, false, cols);
                if !shift {
                    area.anchor = area.caret;
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            key_code::DOWN => {
                if shift && area.anchor > area.text.len() {
                    area.anchor = area.text.len();
                }
                text_area_move_vertical(area, true, cols);
                if !shift {
                    area.anchor = area.caret;
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            key_code::PAGE_UP => {
                if shift && area.anchor > area.text.len() {
                    area.anchor = area.text.len();
                }
                for _ in 0..rows {
                    text_area_move_vertical(area, false, cols);
                }
                if !shift {
                    area.anchor = area.caret;
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            key_code::PAGE_DOWN => {
                if shift && area.anchor > area.text.len() {
                    area.anchor = area.text.len();
                }
                for _ in 0..rows {
                    text_area_move_vertical(area, true, cols);
                }
                if !shift {
                    area.anchor = area.caret;
                }
                adjust_text_area_scroll(area, rows, cols);
                self.dirty = true;
            }
            _ => return false,
        }
        true
    }

    /// Apply one keyboard event to the focused terminal. Returns true when
    /// the terminal used the event. Keys edit only the input line; other
    /// keys go to the app.
    fn handle_terminal_key(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        let key_flags = event_flags(event);
        if key_flags & key_flag::ALT != 0 {
            return false;
        }
        let character = event_character(event);
        let code = event_code(event);
        let handle = self.windows[index].handle;
        let id = self.windows[index].controls[slot].id;
        let rows = text_area_rows(self.windows[index].controls[slot].h);
        let cols = text_area_cols(self.windows[index].controls[slot].w);
        let pos = ensure_terminal(&mut self.terminals, handle, id);
        if key_flags & key_flag::CTRL != 0 {
            let key = if (b'A' as u32..=b'Z' as u32).contains(&character) {
                character + 32
            } else {
                character
            };
            if code == key_code::TAB {
                let terminal = &mut self.terminals[pos];
                terminal.clear_selection();
                terminal_insert(terminal, b"\t");
                terminal.follow = true;
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
                return true;
            }
            if key == b'a' as u32 {
                let terminal = &mut self.terminals[pos];
                terminal.anchor = 0;
                terminal.sel_caret = terminal.output.len() + terminal.input.len();
                self.dirty = true;
                return true;
            }
            if key == b'c' as u32 {
                if !self.clipboard_allowed_for(handle, event) {
                    return true;
                }
                let text = {
                    let terminal = &self.terminals[pos];
                    let (start, end) = terminal.selection();
                    if end > start {
                        let combined = terminal.combined();
                        Some(String::from_utf8_lossy(&combined[start..end]).into_owned())
                    } else {
                        None
                    }
                };
                if let Some(text) = text {
                    self.clipboard_set(&text);
                }
                return true;
            }
            if key == b'x' as u32 {
                if !self.clipboard_allowed_for(handle, event) {
                    return true;
                }
                let out_len = self.terminals[pos].output.len();
                let selection = {
                    let terminal = &self.terminals[pos];
                    let (start, end) = terminal.selection();
                    if start >= out_len && end > start {
                        let combined = terminal.combined();
                        Some((
                            start,
                            end,
                            String::from_utf8_lossy(&combined[start..end]).into_owned(),
                        ))
                    } else {
                        None
                    }
                };
                if let Some((start, end, text)) = selection {
                    if self.clipboard_set(&text) {
                        let terminal = &mut self.terminals[pos];
                        terminal.input.drain(start - out_len..end - out_len);
                        terminal.caret = start - out_len;
                        terminal.clear_selection();
                        terminal.follow = true;
                        adjust_terminal_scroll(terminal, rows, cols);
                        self.dirty = true;
                    }
                }
                return true;
            }
            if key == b'v' as u32 {
                if !self.clipboard_allowed_for(handle, event) {
                    return true;
                }
                let Some(raw) = self.clipboard_get().ok() else {
                    return true;
                };
                let bytes = clean_single_line_paste(&raw);
                let terminal = &mut self.terminals[pos];
                terminal.clear_selection();
                if !bytes.is_empty() && terminal_insert(terminal, &bytes) {
                    terminal.follow = true;
                    adjust_terminal_scroll(terminal, rows, cols);
                    self.dirty = true;
                }
                return true;
            }
            return false;
        }
        let terminal = &mut self.terminals[pos];
        if character != 0 {
            if character < 0x20 || character == 0x7f || char::from_u32(character).is_none() {
                return false;
            }
            let mut bytes = [0u8; 4];
            let count = encode_utf8(character, &mut bytes);
            terminal.clear_selection();
            if terminal_insert(terminal, &bytes[..count]) {
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            return true;
        }
        match code {
            key_code::ENTER => {
                if terminal_commit(terminal, rows, cols) {
                    self.dirty = true;
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_INPUT, id, 0, 0]);
                }
            }
            key_code::BACKSPACE => {
                if !terminal_take_input_selection(terminal) {
                    let caret = terminal.caret.min(terminal.input.len());
                    if caret > 0 {
                        let start = prev_char_boundary(&terminal.input, caret);
                        terminal.input.drain(start..caret);
                        terminal.caret = start;
                        terminal.clear_selection();
                    }
                }
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::DELETE => {
                if !terminal_take_input_selection(terminal) {
                    let caret = terminal.caret.min(terminal.input.len());
                    if caret < terminal.input.len() {
                        let end = next_char_boundary(&terminal.input, caret);
                        terminal.input.drain(caret..end);
                        terminal.clear_selection();
                    }
                }
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::LEFT => {
                let caret = terminal.caret.min(terminal.input.len());
                terminal.caret = prev_char_boundary(&terminal.input, caret);
                terminal.clear_selection();
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::RIGHT => {
                let caret = terminal.caret.min(terminal.input.len());
                terminal.caret = next_char_boundary(&terminal.input, caret);
                terminal.clear_selection();
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::HOME => {
                terminal.caret = 0;
                terminal.clear_selection();
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::END => {
                terminal.caret = terminal.input.len();
                terminal.clear_selection();
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::UP => {
                terminal_history_up(terminal);
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::DOWN => {
                terminal_history_down(terminal);
                adjust_terminal_scroll(terminal, rows, cols);
                self.dirty = true;
            }
            key_code::PAGE_UP | key_code::PAGE_DOWN => {
                let combined = terminal.combined();
                let total = text_area_line_count(&combined, cols);
                let max_top = total.saturating_sub(rows);
                let page = rows.max(1);
                let top = if code == key_code::PAGE_UP {
                    terminal.top_line.saturating_sub(page)
                } else {
                    (terminal.top_line + page).min(max_top)
                };
                terminal.top_line = top;
                terminal.follow = top >= max_top;
                self.dirty = true;
            }
            _ => return false,
        }
        true
    }

    fn ensure_text_area(&mut self, handle: u32, id: u32) -> usize {
        match self
            .text_areas
            .iter()
            .position(|area| area.window == handle && area.control == id)
        {
            Some(pos) => pos,
            None => {
                self.text_areas.push(TextAreaState {
                    window: handle,
                    control: id,
                    text: Vec::new(),
                    caret: 0,
                    anchor: 0,
                    top_line: 0,
                });
                self.text_areas.len() - 1
            }
        }
    }

    /// Move the caret to the pointer while a mouse drag selects text.
    fn update_text_drag(&mut self, mx: i32, my: i32) {
        let theme = self.theme;
        let handle = self.text_drag;
        let control_id = self.text_drag_control;
        let Some(index) = self.find_window(handle) else {
            self.text_drag = 0;
            return;
        };
        let window = self.windows[index];
        let Some(slot) = find_control(&window, control_id) else {
            return;
        };
        let control = window.controls[slot];
        let client_x = mx - window.client_left(&theme);
        let client_y = my - window.client_top(&theme);
        if control.kind == control_kind::TEXT_FIELD {
            let cols = text_field_cols(control.w);
            let caret = text_field_caret_at(&control, client_x, cols);
            let field = &mut self.windows[index].controls[slot];
            if field.caret != caret {
                field.caret = caret;
                self.dirty = true;
            }
        } else if control.kind == control_kind::TEXT_AREA {
            let rows = text_area_rows(control.h);
            let cols = text_area_cols(control.w);
            let Some(pos) = self
                .text_areas
                .iter()
                .position(|area| area.window == handle && area.control == control_id)
            else {
                return;
            };
            let caret = text_area_caret_at(&self.text_areas[pos], &control, client_x, client_y);
            if self.text_areas[pos].caret != caret {
                self.text_areas[pos].caret = caret;
                adjust_text_area_scroll(&mut self.text_areas[pos], rows, cols);
                self.dirty = true;
            }
        } else if control.kind == control_kind::TERMINAL {
            let Some(pos) = self
                .terminals
                .iter()
                .position(|terminal| terminal.window == handle && terminal.control == control_id)
            else {
                return;
            };
            let index_byte = terminal_caret_at(&self.terminals[pos], &control, client_x, client_y);
            if self.terminals[pos].sel_caret != index_byte {
                self.terminals[pos].sel_caret = index_byte;
                self.dirty = true;
            }
        }
    }

    fn text_area_copy(&mut self, index: usize, slot: usize, event: u32) {
        let handle = self.windows[index].handle;
        if !self.clipboard_allowed_for(handle, event) {
            return;
        }
        let id = self.windows[index].controls[slot].id;
        let text = self
            .text_areas
            .iter()
            .find(|area| area.window == handle && area.control == id)
            .and_then(|area| {
                let (start, end) = text_selection(&area.text, area.anchor, area.caret);
                if end > start {
                    Some(String::from_utf8_lossy(&area.text[start..end]).into_owned())
                } else {
                    None
                }
            });
        if let Some(text) = text {
            self.clipboard_set(&text);
        }
    }

    fn text_area_cut(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) {
        let handle = self.windows[index].handle;
        if !self.clipboard_allowed_for(handle, event) {
            return;
        }
        let id = self.windows[index].controls[slot].id;
        let rows = text_area_rows(self.windows[index].controls[slot].h);
        let cols = text_area_cols(self.windows[index].controls[slot].w);
        let text = self
            .text_areas
            .iter()
            .find(|area| area.window == handle && area.control == id)
            .and_then(|area| {
                let (start, end) = text_selection(&area.text, area.anchor, area.caret);
                if end > start {
                    Some(String::from_utf8_lossy(&area.text[start..end]).into_owned())
                } else {
                    None
                }
            });
        let Some(text) = text else { return };
        if !self.clipboard_set(&text) {
            return;
        }
        let pos = self.ensure_text_area(handle, id);
        let area = &mut self.text_areas[pos];
        if !text_area_delete_selection(area, rows, cols) {
            return;
        }
        let len = area.text.len() as u32;
        self.dirty = true;
        push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
    }

    fn text_area_paste(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) {
        if !self.clipboard_allowed_for(self.windows[index].handle, event) {
            return;
        }
        let Some(raw) = self.clipboard_get().ok() else {
            return;
        };
        let bytes = clean_multi_line_paste(&raw);
        if bytes.is_empty() {
            return;
        }
        let handle = self.windows[index].handle;
        let id = self.windows[index].controls[slot].id;
        let rows = text_area_rows(self.windows[index].controls[slot].h);
        let cols = text_area_cols(self.windows[index].controls[slot].w);
        let pos = self.ensure_text_area(handle, id);
        let area = &mut self.text_areas[pos];
        if !text_area_replace_with(area, &bytes, rows, cols) {
            return;
        }
        let len = area.text.len() as u32;
        self.dirty = true;
        push_event(bus, event_addr, handle, [WINDOW_EVENT_CHANGE, id, len, 0]);
    }

    /// Apply one keyboard event to the focused list. Returns true when the
    /// list used the event. Selection moves send a select event; Enter sends
    /// a press event for the list.
    fn handle_list_key(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        let flags = event_flags(event);
        if flags & (key_flag::CTRL | key_flag::ALT) != 0 {
            return false;
        }
        if event_character(event) != 0 {
            return false;
        }
        let code = event_code(event);
        let handle = self.windows[index].handle;
        let control = self.windows[index].controls[slot];
        let id = control.id;
        let visible = list_visible_rows(control.h);
        let list_pos = match self
            .lists
            .iter()
            .position(|list| list.window == handle && list.control == id)
        {
            Some(pos) => pos,
            None => {
                return matches!(
                    code,
                    key_code::UP
                        | key_code::DOWN
                        | key_code::LEFT
                        | key_code::RIGHT
                        | key_code::HOME
                        | key_code::END
                        | key_code::PAGE_UP
                        | key_code::PAGE_DOWN
                        | key_code::ENTER
                );
            }
        };
        let list = &mut self.lists[list_pos];
        let count = list.items.len();
        if code == key_code::ENTER {
            push_event(bus, event_addr, handle, [WINDOW_EVENT_PRESS, id, 1, 0]);
            return true;
        }
        if count == 0 {
            return matches!(
                code,
                key_code::UP
                    | key_code::DOWN
                    | key_code::LEFT
                    | key_code::RIGHT
                    | key_code::HOME
                    | key_code::END
                    | key_code::PAGE_UP
                    | key_code::PAGE_DOWN
            );
        }
        let selected = list.selected.min(count - 1);
        let new_selected = match code {
            key_code::UP => selected.saturating_sub(1),
            key_code::DOWN => (selected + 1).min(count - 1),
            key_code::HOME => 0,
            key_code::END => count - 1,
            key_code::PAGE_UP => selected.saturating_sub(visible),
            key_code::PAGE_DOWN => (selected + visible).min(count - 1),
            _ => return false,
        };
        let changed = new_selected != selected;
        list.selected = new_selected;
        adjust_list_scroll(list, visible);
        if changed {
            self.dirty = true;
            push_event(
                bus,
                event_addr,
                handle,
                [WINDOW_EVENT_SELECT, id, new_selected as u32, 0],
            );
        }
        true
    }

    /// Apply one keyboard event to the focused scroll area. Returns true when
    /// the scroll area used the event. Scroll changes send a scroll event.
    fn handle_scroll_area_key(
        &mut self,
        index: usize,
        slot: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        let flags = event_flags(event);
        if flags & (key_flag::CTRL | key_flag::ALT) != 0 {
            return false;
        }
        if event_character(event) != 0 {
            return false;
        }
        let code = event_code(event);
        let handle = self.windows[index].handle;
        let control = self.windows[index].controls[slot];
        let id = control.id;
        let page = scroll_view_h(control.h).max(1);
        let step = match code {
            key_code::UP => Some(-(SCROLL_STEP as i32)),
            key_code::DOWN => Some(SCROLL_STEP as i32),
            key_code::PAGE_UP => Some(-(page as i32)),
            key_code::PAGE_DOWN => Some(page as i32),
            key_code::HOME => Some(i32::MIN),
            key_code::END => Some(i32::MAX),
            _ => None,
        };
        let step = match step {
            Some(step) => step,
            None => return false,
        };
        if let Some(state) = self
            .scrolls
            .iter_mut()
            .find(|state| state.window == handle && state.control == id)
        {
            let max_top = state.content_h.saturating_sub(page);
            let old = state.top;
            let new_top = if step == i32::MIN {
                0
            } else if step == i32::MAX {
                max_top
            } else if step < 0 {
                old.saturating_sub(step.unsigned_abs())
            } else {
                (old + step as u32).min(max_top)
            };
            if new_top != old {
                state.top = new_top;
                self.dirty = true;
                push_event(
                    bus,
                    event_addr,
                    handle,
                    [WINDOW_EVENT_SCROLL, id, new_top, 0],
                );
            }
        }
        true
    }

    /// Topmost control under the client point `(client_x, client_y)`.
    fn control_at(&self, index: usize, client_x: i32, client_y: i32) -> Option<usize> {
        let window = &self.windows[index];
        (0..CONTROL_MAX).rev().find(|&slot| {
            let control = &window.controls[slot];
            control.used
                && client_x >= control.x
                && client_x < control.x + control.w as i32
                && client_y >= control.y
                && client_y < control.y + control.h as i32
        })
    }

    /// Start a resize drag for window `index` with the pointer at `(mx, my)`
    /// on `edges`.
    fn begin_resize(&mut self, index: usize, edges: u32, mx: i32, my: i32) {
        self.focus_window(index);
        let window = self.windows[index];
        self.resize_handle = window.handle;
        self.resize_edges = edges;
        self.resize_start_mx = mx;
        self.resize_start_my = my;
        self.resize_start_x = window.x;
        self.resize_start_y = window.y;
        self.resize_start_cw = window.client_w;
        self.resize_start_ch = window.client_h;
        self.drag_handle = 0;
        self.mouse_capture = 0;
    }

    /// Apply the active resize drag at pointer `(mx, my)`.
    fn update_resize(&mut self, bus: &mut Bus, event_addr: u32, mx: i32, my: i32) {
        let handle = self.resize_handle;
        if handle == 0 {
            return;
        }
        let Some(index) = self.find_window(handle) else {
            self.resize_handle = 0;
            return;
        };
        let theme = self.theme;
        let screen_w = bus.display().width() as i32;
        let usable_h = bus.display().height().saturating_sub(theme.taskbar_h) as i32;
        let window = self.windows[index];
        let edges = self.resize_edges;
        let dx = mx - self.resize_start_mx;
        let dy = my - self.resize_start_my;
        let min_w = window.min_w.max(1) as i32;
        let min_h = window.min_h.max(1) as i32;
        let start_cw = self.resize_start_cw as i32;
        let start_ch = self.resize_start_ch as i32;
        let chrome_w = (theme.left() + theme.right()) as i32;
        let chrome_h = (theme.top() + theme.bottom()) as i32
            + if window.has_menubar() {
                MENUBAR_H as i32
            } else {
                0
            };
        let mut cw = start_cw;
        let mut ch = start_ch;
        let mut x = self.resize_start_x;
        let mut y = self.resize_start_y;
        if edges & anchor::RIGHT != 0 {
            let max_cw = (screen_w - self.resize_start_x - chrome_w).max(min_w);
            cw = (start_cw + dx).clamp(min_w, max_cw);
        } else if edges & anchor::LEFT != 0 {
            let max_cw = (self.resize_start_x + start_cw).max(min_w);
            cw = (start_cw - dx).clamp(min_w, max_cw);
            x = self.resize_start_x + (start_cw - cw);
        }
        if edges & anchor::BOTTOM != 0 {
            let max_ch = (usable_h - self.resize_start_y - chrome_h).max(min_h);
            ch = (start_ch + dy).clamp(min_h, max_ch);
        } else if edges & anchor::TOP != 0 {
            let max_ch = (self.resize_start_y + start_ch).max(min_h);
            ch = (start_ch - dy).clamp(min_h, max_ch);
            y = self.resize_start_y + (start_ch - ch);
        }
        let cw = cw as u32;
        let ch = ch as u32;
        if cw == window.client_w && ch == window.client_h && x == window.x && y == window.y {
            return;
        }
        self.apply_client_size(bus, event_addr, index, x, y, cw, ch);
    }

    /// Set a window position and client size, resize its surface, apply
    /// anchors and container layout, and send `WINDOW_EVENT_RESIZE`.
    fn apply_client_size(
        &mut self,
        bus: &mut Bus,
        event_addr: u32,
        index: usize,
        x: i32,
        y: i32,
        cw: u32,
        ch: u32,
    ) {
        let theme = self.theme;
        let (old_cw, old_ch, handle) = {
            let window = &mut self.windows[index];
            let old_cw = window.client_w;
            let old_ch = window.client_h;
            window.x = x;
            window.y = y;
            window.client_w = cw;
            window.client_h = ch;
            window.sync_outer(&theme);
            if old_cw != cw || old_ch != ch {
                apply_anchors(window, old_cw, old_ch, cw, ch);
                relayout_window(window);
            }
            (old_cw, old_ch, window.handle)
        };
        if old_cw != cw || old_ch != ch {
            bus.ui_resize_surface(handle, cw, ch);
            push_event(bus, event_addr, handle, [WINDOW_EVENT_RESIZE, cw, ch, 0]);
        }
        self.dirty = true;
    }

    fn focus_window(&mut self, index: usize) {
        let handle = self.windows[index].handle;
        let z = self.next_z;
        self.next_z = z.wrapping_add(1);
        self.windows[index].z = z;
        self.focused = handle;
        self.dirty = true;
    }

    fn top_window_at(&self, x: i32, y: i32) -> Option<usize> {
        let mut best: Option<usize> = None;
        for index in 0..MAX_WINDOWS {
            let window = &self.windows[index];
            if !window.open {
                continue;
            }
            let inside = x >= window.x
                && x < window.x + window.w as i32
                && y >= window.y
                && y < window.y + window.h as i32;
            if !inside {
                continue;
            }
            let replace = match best {
                None => true,
                Some(other) => window.z >= self.windows[other].z,
            };
            if replace {
                best = Some(index);
            }
        }
        best
    }

    /// True when `(mx, my)` is over the close box of the topmost window.
    fn pointer_on_close_box(&self, mx: i32, my: i32) -> bool {
        if self.notice.is_some() || self.launcher.is_some() || self.menu.is_some() {
            return false;
        }
        let Some(index) = self.top_window_at(mx, my) else {
            return false;
        };
        let window = &self.windows[index];
        if self.has_open_dialog(window.handle) {
            return false;
        }
        let focused = self.focused == window.handle;
        window.in_close_box(&self.theme, focused, mx, my)
    }

    fn mouse_target(&self, mx: i32, my: i32) -> Option<usize> {
        if self.drag_handle != 0 || self.resize_handle != 0 {
            return None;
        }
        if self.focused != 0 && self.has_open_dialog(self.focused) {
            return None;
        }
        if self.mouse_capture != 0 {
            return self.find_window(self.mouse_capture);
        }
        let index = self.top_window_at(mx, my)?;
        let window = &self.windows[index];
        if window.handle != self.focused {
            return None;
        }
        let client_x = window.client_left(&self.theme);
        let client_y = window.client_top(&self.theme);
        if mx < client_x
            || mx >= client_x + window.client_w as i32
            || my < client_y
            || my >= client_y + window.client_h as i32
        {
            return None;
        }
        Some(index)
    }

    fn poll_input(&mut self, bus: &mut Bus, event_addr: u32) {
        // Process each queued button change first, so a fast click keeps its
        // press and release even when both happened between host frames.
        while let Some((mouse_x, mouse_y, raw_buttons)) = bus.take_mouse_sample() {
            self.poll_mouse_sample(bus, event_addr, mouse_x, mouse_y, raw_buttons);
        }
        let (mouse_x, mouse_y, raw_buttons) = bus.ui_mouse();
        self.poll_mouse_sample(bus, event_addr, mouse_x, mouse_y, raw_buttons);
        self.poll_wheel(bus);

        loop {
            let event = bus.ui_take_key_event();
            if event == 0 {
                break;
            }
            if self.notice.is_some() {
                self.handle_notice_key(event, bus, event_addr);
                continue;
            }
            if self.launcher.is_some() {
                self.handle_launcher_key(event, bus, event_addr);
                continue;
            }
            if self.menu.is_some() {
                self.handle_menu_key(event, bus, event_addr);
                continue;
            }
            if let Some(index) = self.find_window(self.focused) {
                let handle = self.windows[index].handle;
                if let Some(dialog_index) = self.dialog_index_for_window(handle) {
                    self.handle_dialog_key(dialog_index, event, bus, event_addr);
                    continue;
                }
                if let Some(file_index) = self.file_dialog_index_for_window(handle) {
                    self.handle_file_dialog_key(file_index, event, bus, event_addr);
                    continue;
                }
                let tab_flags = event_flags(event);
                if tab_flags & key_flag::RELEASED == 0
                    && event_code(event) == key_code::TAB
                    && tab_flags & (key_flag::CTRL | key_flag::ALT) == 0
                {
                    self.focus_step(index, tab_flags & key_flag::SHIFT != 0);
                    continue;
                }
                let focus_id = self.windows[index].focus_control;
                let mut consumed = false;
                if focus_id != 0 && event_flags(event) & key_flag::RELEASED == 0 {
                    if let Some(slot) = find_control(&self.windows[index], focus_id) {
                        let kind = self.windows[index].controls[slot].kind;
                        if kind == control_kind::TEXT_FIELD {
                            consumed = self.handle_text_key(index, slot, event, bus, event_addr);
                        } else if kind == control_kind::TEXT_AREA {
                            consumed =
                                self.handle_text_area_key(index, slot, event, bus, event_addr);
                        } else if kind == control_kind::TERMINAL {
                            consumed =
                                self.handle_terminal_key(index, slot, event, bus, event_addr);
                        } else if kind == control_kind::LIST {
                            consumed = self.handle_list_key(index, slot, event, bus, event_addr);
                        } else if kind == control_kind::SCROLL_AREA {
                            consumed =
                                self.handle_scroll_area_key(index, slot, event, bus, event_addr);
                        } else if kind == control_kind::BUTTON {
                            let code = event_code(event);
                            let character = event_character(event);
                            if code == key_code::ENTER || character == b' ' as u32 {
                                push_event(
                                    bus,
                                    event_addr,
                                    handle,
                                    [WINDOW_EVENT_PRESS, focus_id, 1, 0],
                                );
                                consumed = true;
                            }
                        } else if kind == control_kind::CHECKBOX || kind == control_kind::RADIO {
                            let code = event_code(event);
                            let character = event_character(event);
                            if code == key_code::ENTER || character == b' ' as u32 {
                                self.press_check_control(index, slot, bus, event_addr);
                                consumed = true;
                            }
                        } else if kind == control_kind::SLIDER {
                            let code = event_code(event);
                            let flags = event_flags(event);
                            if flags & (key_flag::CTRL | key_flag::ALT) == 0 {
                                let window = &mut self.windows[index];
                                let handle = window.handle;
                                let control = &mut window.controls[slot];
                                let old = control.slider_value;
                                let value = match code {
                                    key_code::LEFT => old.saturating_sub(1).max(control.slider_min),
                                    key_code::RIGHT => (old + 1).min(control.slider_max),
                                    key_code::HOME => control.slider_min,
                                    key_code::END => control.slider_max,
                                    _ => old,
                                };
                                if value != old {
                                    control.slider_value = value;
                                    self.dirty = true;
                                    push_event(
                                        bus,
                                        event_addr,
                                        handle,
                                        [WINDOW_EVENT_CHANGE, focus_id, value, 0],
                                    );
                                    consumed = true;
                                }
                            }
                        }
                    }
                }
                if !consumed {
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_KEY, event, 0, 0]);
                }
            }
        }
    }

    /// Scroll the terminal under the pointer by the queued mouse wheel steps.
    fn poll_wheel(&mut self, bus: &mut Bus) {
        let delta = bus.take_wheel_delta();
        if delta == 0 {
            return;
        }
        if self.notice.is_some() || self.launcher.is_some() || self.menu.is_some() {
            return;
        }
        let (mouse_x, mouse_y, _) = bus.ui_mouse();
        let (mx, my) = (mouse_x as i32, mouse_y as i32);
        let Some(index) = self.top_window_at(mx, my) else {
            return;
        };
        let theme = self.theme;
        let window = self.windows[index];
        if self.has_open_dialog(window.handle) {
            return;
        }
        let client_x = mx - window.client_left(&theme);
        let client_y = my - window.client_top(&theme);
        let Some(slot) = self.control_at(index, client_x, client_y) else {
            return;
        };
        let control = window.controls[slot];
        if control.kind != control_kind::TERMINAL {
            return;
        }
        let pos = ensure_terminal(&mut self.terminals, window.handle, control.id);
        let rows = text_area_rows(control.h);
        let cols = text_area_cols(control.w);
        let terminal = &mut self.terminals[pos];
        let combined = terminal.combined();
        let total = text_area_line_count(&combined, cols);
        let max_top = total.saturating_sub(rows);
        let step = (delta.unsigned_abs() as usize * 3).max(1);
        let top = if delta > 0 {
            terminal.top_line.saturating_sub(step)
        } else {
            (terminal.top_line + step).min(max_top)
        };
        if top != terminal.top_line {
            terminal.top_line = top;
            terminal.follow = top >= max_top;
            self.dirty = true;
        }
    }

    /// Apply one mouse sample (position and button bits) to the windows,
    /// controls and input events.
    fn poll_mouse_sample(
        &mut self,
        bus: &mut Bus,
        event_addr: u32,
        mouse_x: u32,
        mouse_y: u32,
        raw_buttons: u32,
    ) {
        let mx = mouse_x as i32;
        let my = mouse_y as i32;
        let buttons = raw_buttons & 0x7;
        let left = buttons & mouse_button::LEFT != 0;
        let changed = mx != self.prev_x || my != self.prev_y || buttons != self.prev_buttons;
        if changed
            && (self.pointer_on_close_box(self.prev_x, self.prev_y)
                || self.pointer_on_close_box(mx, my))
        {
            self.dirty = true;
        }
        let screen_h = bus.display().height() as i32;
        if self.notice.is_some() {
            if left && !self.prev_left {
                self.handle_notice_click(mx, my, bus, event_addr);
            }
            self.prev_left = left;
            self.prev_x = mx;
            self.prev_y = my;
            self.prev_buttons = buttons;
            return;
        }
        if self.launcher.is_some() {
            if left && !self.prev_left {
                self.handle_launcher_click(mx, my, bus, event_addr);
            }
            self.prev_left = left;
            self.prev_x = mx;
            self.prev_y = my;
            self.prev_buttons = buttons;
            return;
        }
        // Keyboard selection stays when the mouse does not move.
        if self.menu.is_some() && changed {
            self.update_menu_hover(mx, my);
        }
        // Moving onto another title of the open window menu bar switches the
        // open menu, as on common desktops.
        if let Some(MenuSource::Window {
            window: open_window,
            menu: open_menu,
        }) = self.menu.as_ref().map(|menu| menu.source)
        {
            if let Some((index, menu_index)) = self.menubar_hit(mx, my) {
                if self.windows[index].handle == open_window && menu_index != open_menu {
                    self.open_window_menu(index, menu_index);
                }
            }
        }
        let title_click = if left && !self.prev_left {
            self.menubar_hit(mx, my)
        } else {
            None
        };

        let dialog_click = if left && !self.prev_left {
            self.dialog_hit(mx, my)
        } else {
            None
        };
        let file_dialog_click = if left && !self.prev_left && dialog_click.is_none() {
            self.file_dialog_hit(mx, my)
        } else {
            None
        };
        let mut menu_click_handled = false;
        if self.menu.is_some() && left && !self.prev_left {
            menu_click_handled = true;
            if let Some((window_index, menu_index)) = title_click {
                let same = matches!(
                    self.menu.as_ref().map(|menu| menu.source),
                    Some(MenuSource::Window { window, menu })
                        if window == self.windows[window_index].handle && menu == menu_index
                );
                if same {
                    self.menu = None;
                    self.dirty = true;
                } else {
                    self.open_window_menu(window_index, menu_index);
                }
            } else if let Some(sub_row) = self.submenu_item_at(mx, my) {
                let action = self
                    .menu
                    .as_ref()
                    .and_then(|menu| menu.submenu.as_ref())
                    .and_then(|sub| sub.items.get(sub_row))
                    .and_then(|item| item.action);
                if let Some(action) = action {
                    self.menu = None;
                    self.dirty = true;
                    self.invoke_menu_action(action, bus, event_addr);
                }
            } else {
                let row = self.menu_item_at(mx, my);
                let has_submenu = row
                    .map(|index| {
                        self.menu
                            .as_ref()
                            .map(|menu| !menu.items[index].submenu.is_empty())
                            .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if has_submenu {
                    let index = row.unwrap_or(0);
                    self.open_submenu(index);
                } else {
                    let action = row.and_then(|index| {
                        self.menu
                            .as_ref()
                            .and_then(|menu| menu.items.get(index))
                            .and_then(|item| item.action)
                    });
                    self.menu = None;
                    self.dirty = true;
                    if let Some(action) = action {
                        self.invoke_menu_action(action, bus, event_addr);
                    }
                }
            }
        } else if let Some((dialog_index, hit)) = dialog_click {
            let owner = self.dialogs[dialog_index].window;
            if let Some(index) = self.find_window(owner) {
                self.focus_window(index);
            }
            if let Some(hit) = hit {
                self.handle_dialog_click(bus, event_addr, dialog_index, hit, mx);
            }
        } else if let Some((file_index, hit)) = file_dialog_click {
            let owner = self.file_dialogs[file_index].window;
            if let Some(index) = self.find_window(owner) {
                self.focus_window(index);
            }
            self.handle_file_dialog_click(bus, event_addr, file_index, hit);
        } else if left && !self.prev_left {
            self.mouse_capture = 0;
            let theme = self.theme;
            let bar_y = screen_h - theme.taskbar_h as i32;
            if my >= bar_y {
                if self.taskbar_apps_at(mx, my) {
                    self.open_sever_menu();
                } else if let Some(index) = self.taskbar_button_at(mx, my) {
                    self.focus_window(index);
                }
            } else if let Some(index) = self.top_window_at(mx, my) {
                let window = self.windows[index];
                let edges = if self.has_open_dialog(window.handle) {
                    0
                } else {
                    window.resize_edges_at(&theme, mx, my)
                };
                let focused = self.focused == window.handle;
                let in_close = window.in_close_box(&theme, focused, mx, my);
                if edges != 0 {
                    self.begin_resize(index, edges, mx, my);
                } else if let Some((window_index, menu_index)) = title_click {
                    self.open_window_menu(window_index, menu_index);
                } else if in_close {
                    self.focus_window(index);
                    let handle = self.windows[index].handle;
                    push_event(bus, event_addr, handle, [WINDOW_EVENT_CLOSE, 0, 0, 0]);
                } else if self.has_open_dialog(window.handle) {
                    self.focus_window(index);
                } else if my < window.menubar_top(&theme) {
                    self.focus_window(index);
                    self.drag_handle = window.handle;
                    self.drag_dx = mx - window.x;
                    self.drag_dy = my - window.y;
                } else {
                    self.focus_window(index);
                    self.mouse_capture = window.handle;
                    let client_x = mx - window.client_left(&theme);
                    let client_y = my - window.client_top(&theme);
                    if let Some(slot) = self.control_at(index, client_x, client_y) {
                        let control = self.windows[index].controls[slot];
                        let no_focus = control.flags & control_flag::NO_FOCUS != 0;
                        match control.kind {
                            control_kind::BUTTON | control_kind::TEXT_FIELD => {
                                let window = &mut self.windows[index];
                                let handle = window.handle;
                                if !no_focus {
                                    window.focus_control = control.id;
                                }
                                if control.kind == control_kind::TEXT_FIELD && !no_focus {
                                    let cols = text_field_cols(control.w);
                                    let caret = text_field_caret_at(&control, client_x, cols);
                                    let field = &mut window.controls[slot];
                                    field.caret = caret;
                                    field.anchor = caret;
                                    self.text_drag = handle;
                                    self.text_drag_control = control.id;
                                }
                                self.dirty = true;
                                // A click on a text field only focuses it. Enter
                                // in the field sends the press event.
                                if control.kind == control_kind::BUTTON {
                                    push_event(
                                        bus,
                                        event_addr,
                                        handle,
                                        [WINDOW_EVENT_PRESS, control.id, 1, 0],
                                    );
                                }
                            }
                            control_kind::CHECKBOX | control_kind::RADIO => {
                                if !no_focus {
                                    self.focus_control_slot(index, slot);
                                }
                                self.press_check_control(index, slot, bus, event_addr);
                            }
                            control_kind::SLIDER => {
                                let window = &mut self.windows[index];
                                let handle = window.handle;
                                if !no_focus {
                                    window.focus_control = control.id;
                                }
                                self.mouse_capture = handle;
                                self.slider_drag = handle;
                                self.slider_drag_control = control.id;
                                let value = slider_value_at(
                                    control.x,
                                    control.w,
                                    client_x,
                                    control.slider_min,
                                    control.slider_max,
                                );
                                let slot_value = &mut window.controls[slot];
                                if slot_value.slider_value != value {
                                    slot_value.slider_value = value;
                                    self.dirty = true;
                                    push_event(
                                        bus,
                                        event_addr,
                                        handle,
                                        [WINDOW_EVENT_CHANGE, control.id, value, 0],
                                    );
                                }
                            }
                            control_kind::TEXT_AREA => {
                                let window = &mut self.windows[index];
                                let handle = window.handle;
                                if !no_focus {
                                    window.focus_control = control.id;
                                }
                                let mut on_scrollbar = false;
                                if let Some(area_pos) = self.text_areas.iter().position(|area| {
                                    area.window == handle && area.control == control.id
                                }) {
                                    if let Some(sb) =
                                        text_area_scrollbar(&control, &self.text_areas[area_pos])
                                    {
                                        let sb_x =
                                            control.x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                                        let sb_right = control.x + control.w as i32 - 1;
                                        if client_x >= sb_x && client_x < sb_right {
                                            on_scrollbar = true;
                                            let rel_y = client_y - control.y;
                                            let max_top = sb.max_top as usize;
                                            let area = &mut self.text_areas[area_pos];
                                            if rel_y >= sb.up_y
                                                && rel_y < sb.up_y + SCROLLBAR_BTN_H as i32
                                            {
                                                area.top_line = area.top_line.saturating_sub(1);
                                            } else if rel_y >= sb.down_y
                                                && rel_y < sb.down_y + SCROLLBAR_BTN_H as i32
                                            {
                                                area.top_line = (area.top_line + 1).min(max_top);
                                            } else if rel_y >= sb.thumb_y
                                                && rel_y < sb.thumb_y + sb.thumb_h as i32
                                            {
                                                self.scroll_drag = handle;
                                                self.scroll_drag_control = control.id;
                                                self.scroll_drag_offset = rel_y - sb.thumb_y;
                                            } else {
                                                let visible = sb.visible as usize;
                                                let top = area.top_line.min(max_top);
                                                area.top_line = if rel_y < sb.thumb_y {
                                                    top.saturating_sub(visible)
                                                } else {
                                                    (top + visible).min(max_top)
                                                };
                                            }
                                            self.dirty = true;
                                        }
                                    }
                                }
                                if !on_scrollbar && !no_focus {
                                    let rows = text_area_rows(self.windows[index].controls[slot].h);
                                    let cols = text_area_cols(self.windows[index].controls[slot].w);
                                    let pos = self.ensure_text_area(handle, control.id);
                                    let caret = text_area_caret_at(
                                        &self.text_areas[pos],
                                        &control,
                                        client_x,
                                        client_y,
                                    );
                                    let area = &mut self.text_areas[pos];
                                    area.caret = caret;
                                    area.anchor = caret;
                                    adjust_text_area_scroll(area, rows, cols);
                                    self.text_drag = handle;
                                    self.text_drag_control = control.id;
                                    self.dirty = true;
                                    push_event(
                                        bus,
                                        event_addr,
                                        handle,
                                        [WINDOW_EVENT_PRESS, control.id, 1, 0],
                                    );
                                }
                            }
                            control_kind::LIST => {
                                let window = &mut self.windows[index];
                                let handle = window.handle;
                                if !no_focus {
                                    window.focus_control = control.id;
                                }
                                if let Some(list_pos) = self.lists.iter().position(|list| {
                                    list.window == handle && list.control == control.id
                                }) {
                                    let mut on_scrollbar = false;
                                    if let Some(sb) =
                                        list_scrollbar(&control, &self.lists[list_pos])
                                    {
                                        let sb_x =
                                            control.x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                                        let sb_right = control.x + control.w as i32 - 1;
                                        if client_x >= sb_x && client_x < sb_right {
                                            on_scrollbar = true;
                                            let rel_y = client_y - control.y;
                                            let max_top = sb.max_top as usize;
                                            if rel_y >= sb.up_y
                                                && rel_y < sb.up_y + SCROLLBAR_BTN_H as i32
                                            {
                                                let list = &mut self.lists[list_pos];
                                                let old = list.top;
                                                list.top = old.saturating_sub(1);
                                                if list.top != old {
                                                    self.dirty = true;
                                                }
                                            } else if rel_y >= sb.down_y
                                                && rel_y < sb.down_y + SCROLLBAR_BTN_H as i32
                                            {
                                                let list = &mut self.lists[list_pos];
                                                let old = list.top;
                                                list.top = (old + 1).min(max_top);
                                                if list.top != old {
                                                    self.dirty = true;
                                                }
                                            } else if rel_y >= sb.thumb_y
                                                && rel_y < sb.thumb_y + sb.thumb_h as i32
                                            {
                                                self.scroll_drag = handle;
                                                self.scroll_drag_control = control.id;
                                                self.scroll_drag_offset = rel_y - sb.thumb_y;
                                            } else {
                                                let list = &mut self.lists[list_pos];
                                                let old = list.top;
                                                let top = old.min(max_top);
                                                let visible = sb.visible as usize;
                                                list.top = if rel_y < sb.thumb_y {
                                                    top.saturating_sub(visible)
                                                } else {
                                                    (top + visible).min(max_top)
                                                };
                                                if list.top != old {
                                                    self.dirty = true;
                                                }
                                            }
                                        }
                                    }
                                    if !on_scrollbar {
                                        let list = &mut self.lists[list_pos];
                                        let rel = client_y - control.y - 1;
                                        if rel >= 0 && !list.items.is_empty() {
                                            let row = (rel as u32 / LIST_ROW_H) as usize;
                                            let item = list.top + row;
                                            if item < list.items.len() {
                                                let changed = item != list.selected;
                                                list.selected = item;
                                                adjust_list_scroll(
                                                    list,
                                                    list_visible_rows(control.h),
                                                );
                                                self.dirty = true;
                                                if changed {
                                                    push_event(
                                                        bus,
                                                        event_addr,
                                                        handle,
                                                        [
                                                            WINDOW_EVENT_SELECT,
                                                            control.id,
                                                            item as u32,
                                                            0,
                                                        ],
                                                    );
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            control_kind::SCROLL_AREA => {
                                let window = &mut self.windows[index];
                                let handle = window.handle;
                                if !no_focus {
                                    window.focus_control = control.id;
                                }
                                if let Some(state_pos) = self.scrolls.iter().position(|state| {
                                    state.window == handle && state.control == control.id
                                }) {
                                    let sb =
                                        scroll_area_scrollbar(&control, &self.scrolls[state_pos]);
                                    if let Some(sb) = sb {
                                        let sb_x =
                                            control.x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                                        let sb_right = control.x + control.w as i32 - 1;
                                        if client_x >= sb_x && client_x < sb_right {
                                            let rel_y = client_y - control.y;
                                            let max_top = sb.max_top;
                                            let mut new_top: Option<u32> = None;
                                            if rel_y >= sb.up_y
                                                && rel_y < sb.up_y + SCROLLBAR_BTN_H as i32
                                            {
                                                let state = &self.scrolls[state_pos];
                                                let top = state.top.saturating_sub(SCROLL_STEP);
                                                if top != state.top {
                                                    new_top = Some(top);
                                                }
                                            } else if rel_y >= sb.down_y
                                                && rel_y < sb.down_y + SCROLLBAR_BTN_H as i32
                                            {
                                                let state = &self.scrolls[state_pos];
                                                let top = (state.top + SCROLL_STEP).min(max_top);
                                                if top != state.top {
                                                    new_top = Some(top);
                                                }
                                            } else if rel_y >= sb.thumb_y
                                                && rel_y < sb.thumb_y + sb.thumb_h as i32
                                            {
                                                self.scroll_drag = handle;
                                                self.scroll_drag_control = control.id;
                                                self.scroll_drag_offset = rel_y - sb.thumb_y;
                                            } else {
                                                let state = &self.scrolls[state_pos];
                                                let top = state.top.min(max_top);
                                                let top = if rel_y < sb.thumb_y {
                                                    top.saturating_sub(sb.visible)
                                                } else {
                                                    (top + sb.visible).min(max_top)
                                                };
                                                if top != state.top {
                                                    new_top = Some(top);
                                                }
                                            }
                                            if let Some(top) = new_top {
                                                self.scrolls[state_pos].top = top;
                                                self.dirty = true;
                                                push_event(
                                                    bus,
                                                    event_addr,
                                                    handle,
                                                    [WINDOW_EVENT_SCROLL, control.id, top, 0],
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                            control_kind::TERMINAL => {
                                let handle = self.windows[index].handle;
                                if !no_focus {
                                    self.windows[index].focus_control = control.id;
                                }
                                let mut on_scrollbar = false;
                                let pos = ensure_terminal(&mut self.terminals, handle, control.id);
                                if let Some(sb) = terminal_scrollbar(&control, &self.terminals[pos])
                                {
                                    let sb_x =
                                        control.x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                                    let sb_right = control.x + control.w as i32 - 1;
                                    if client_x >= sb_x && client_x < sb_right {
                                        on_scrollbar = true;
                                        let rel_y = client_y - control.y;
                                        let max_top = sb.max_top as usize;
                                        let terminal = &mut self.terminals[pos];
                                        if rel_y >= sb.up_y
                                            && rel_y < sb.up_y + SCROLLBAR_BTN_H as i32
                                        {
                                            terminal.top_line = terminal.top_line.saturating_sub(1);
                                        } else if rel_y >= sb.down_y
                                            && rel_y < sb.down_y + SCROLLBAR_BTN_H as i32
                                        {
                                            terminal.top_line =
                                                (terminal.top_line + 1).min(max_top);
                                        } else if rel_y >= sb.thumb_y
                                            && rel_y < sb.thumb_y + sb.thumb_h as i32
                                        {
                                            self.scroll_drag = handle;
                                            self.scroll_drag_control = control.id;
                                            self.scroll_drag_offset = rel_y - sb.thumb_y;
                                        } else {
                                            let visible = sb.visible as usize;
                                            let top = terminal.top_line.min(max_top);
                                            terminal.top_line = if rel_y < sb.thumb_y {
                                                top.saturating_sub(visible)
                                            } else {
                                                (top + visible).min(max_top)
                                            };
                                        }
                                        let combined = terminal.combined();
                                        let cols = text_area_cols(control.w);
                                        let rows = text_area_rows(control.h);
                                        let max_top = text_area_line_count(&combined, cols)
                                            .saturating_sub(rows);
                                        let terminal = &mut self.terminals[pos];
                                        terminal.follow = terminal.top_line >= max_top;
                                        self.dirty = true;
                                    }
                                }
                                if !on_scrollbar && !no_focus {
                                    let index_byte = terminal_caret_at(
                                        &self.terminals[pos],
                                        &control,
                                        client_x,
                                        client_y,
                                    );
                                    let terminal = &mut self.terminals[pos];
                                    let out_len = terminal.output.len();
                                    if index_byte >= out_len {
                                        terminal.caret =
                                            (index_byte - out_len).min(terminal.input.len());
                                    }
                                    terminal.anchor = index_byte;
                                    terminal.sel_caret = index_byte;
                                    self.text_drag = handle;
                                    self.text_drag_control = control.id;
                                    self.dirty = true;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            } else if self.focused != 0 {
                self.focused = 0;
                self.dirty = true;
            }
        }

        if left {
            let handle = self.drag_handle;
            if handle != 0 {
                if let Some(index) = self.find_window(handle) {
                    let dx = self.drag_dx;
                    let dy = self.drag_dy;
                    let screen_w = bus.display().width() as i32;
                    let taskbar_h = self.theme.taskbar_h as i32;
                    let window = &mut self.windows[index];
                    let max_x = (screen_w - window.w as i32).max(0);
                    let max_y = (screen_h - taskbar_h - window.h as i32).max(0);
                    let old_x = window.x;
                    let old_y = window.y;
                    window.x = (mx - dx).clamp(0, max_x);
                    window.y = (my - dy).clamp(0, max_y);
                    if window.x != old_x || window.y != old_y {
                        self.dirty = true;
                    }
                } else {
                    self.drag_handle = 0;
                }
            }
        } else {
            self.drag_handle = 0;
        }

        if left && self.resize_handle != 0 {
            self.update_resize(bus, event_addr, mx, my);
        } else if !left {
            self.resize_handle = 0;
        }

        if left && self.scroll_drag != 0 {
            let handle = self.scroll_drag;
            let control_id = self.scroll_drag_control;
            let offset = self.scroll_drag_offset;
            if let Some(index) = self.find_window(handle) {
                let theme = self.theme;
                let window = self.windows[index];
                let client_y = my - window.client_top(&theme);
                if let Some(slot) = find_control(&window, control_id) {
                    let control = window.controls[slot];
                    if control.kind == control_kind::LIST {
                        let list_pos = self
                            .lists
                            .iter()
                            .position(|list| list.window == handle && list.control == control_id);
                        if let Some(list_pos) = list_pos {
                            let sb = list_scrollbar(&control, &self.lists[list_pos]);
                            if let Some(sb) = sb {
                                let track_range = sb.track_h.saturating_sub(sb.thumb_h);
                                if track_range > 0 {
                                    let rel_y = client_y - (control.y + sb.track_y) - offset;
                                    let clamped = rel_y.clamp(0, track_range as i32) as u64;
                                    let top = ((clamped * sb.max_top as u64
                                        + track_range as u64 / 2)
                                        / track_range as u64)
                                        .min(sb.max_top as u64)
                                        as usize;
                                    let list = &mut self.lists[list_pos];
                                    if list.top != top {
                                        list.top = top;
                                        self.dirty = true;
                                    }
                                }
                            }
                        }
                    } else if control.kind == control_kind::SCROLL_AREA {
                        let state_pos = self.scrolls.iter().position(|state| {
                            state.window == handle && state.control == control_id
                        });
                        if let Some(state_pos) = state_pos {
                            let sb = scroll_area_scrollbar(&control, &self.scrolls[state_pos]);
                            if let Some(sb) = sb {
                                let track_range = sb.track_h.saturating_sub(sb.thumb_h);
                                if track_range > 0 {
                                    let rel_y = client_y - (control.y + sb.track_y) - offset;
                                    let clamped = rel_y.clamp(0, track_range as i32) as u64;
                                    let new_top = ((clamped * sb.max_top as u64
                                        + track_range as u64 / 2)
                                        / track_range as u64)
                                        .min(sb.max_top as u64)
                                        as u32;
                                    let changed = self.scrolls[state_pos].top != new_top;
                                    if changed {
                                        self.scrolls[state_pos].top = new_top;
                                        self.dirty = true;
                                    }
                                    if changed {
                                        push_event(
                                            bus,
                                            event_addr,
                                            handle,
                                            [WINDOW_EVENT_SCROLL, control_id, new_top, 0],
                                        );
                                    }
                                }
                            }
                        }
                    } else if control.kind == control_kind::TEXT_AREA {
                        let area_pos = self
                            .text_areas
                            .iter()
                            .position(|area| area.window == handle && area.control == control_id);
                        if let Some(area_pos) = area_pos {
                            let sb = text_area_scrollbar(&control, &self.text_areas[area_pos]);
                            if let Some(sb) = sb {
                                let track_range = sb.track_h.saturating_sub(sb.thumb_h);
                                if track_range > 0 {
                                    let rel_y = client_y - (control.y + sb.track_y) - offset;
                                    let clamped = rel_y.clamp(0, track_range as i32) as u64;
                                    let top = ((clamped * sb.max_top as u64
                                        + track_range as u64 / 2)
                                        / track_range as u64)
                                        .min(sb.max_top as u64)
                                        as usize;
                                    if self.text_areas[area_pos].top_line != top {
                                        self.text_areas[area_pos].top_line = top;
                                        self.dirty = true;
                                    }
                                }
                            }
                        }
                    } else if control.kind == control_kind::TERMINAL {
                        let pos = self.terminals.iter().position(|terminal| {
                            terminal.window == handle && terminal.control == control_id
                        });
                        if let Some(pos) = pos {
                            if let Some(sb) = terminal_scrollbar(&control, &self.terminals[pos]) {
                                let track_range = sb.track_h.saturating_sub(sb.thumb_h);
                                if track_range > 0 {
                                    let rel_y = client_y - (control.y + sb.track_y) - offset;
                                    let clamped = rel_y.clamp(0, track_range as i32) as u64;
                                    let top = ((clamped * sb.max_top as u64
                                        + track_range as u64 / 2)
                                        / track_range as u64)
                                        .min(sb.max_top as u64)
                                        as usize;
                                    let terminal = &mut self.terminals[pos];
                                    if terminal.top_line != top {
                                        terminal.top_line = top;
                                        terminal.follow = top >= sb.max_top as usize;
                                        self.dirty = true;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else if !left && self.scroll_drag != 0 {
            self.scroll_drag = 0;
        }

        if left && self.slider_drag != 0 {
            let handle = self.slider_drag;
            let control_id = self.slider_drag_control;
            if let Some(index) = self.find_window(handle) {
                let theme = self.theme;
                let window = &mut self.windows[index];
                let client_x = mx - window.client_left(&theme);
                if let Some(slot) = find_control(window, control_id) {
                    let control = &mut window.controls[slot];
                    if control.kind == control_kind::SLIDER {
                        let value = slider_value_at(
                            control.x,
                            control.w,
                            client_x,
                            control.slider_min,
                            control.slider_max,
                        );
                        if control.slider_value != value {
                            control.slider_value = value;
                            self.dirty = true;
                            push_event(
                                bus,
                                event_addr,
                                handle,
                                [WINDOW_EVENT_CHANGE, control_id, value, 0],
                            );
                        }
                    }
                }
            }
        } else if !left && self.slider_drag != 0 {
            self.slider_drag = 0;
        }

        if left && self.dialog_drag != 0 {
            let handle = self.dialog_drag;
            let channel = self.dialog_drag_channel;
            if let Some(dialog_index) = self.dialog_index_for_window(handle) {
                if self.dialogs[dialog_index].kind == DIALOG_RGB_PICKER {
                    let layout = self.dialog_layout(&self.dialogs[dialog_index]);
                    let (sx, _sy, sw, _sh) = layout.sliders[channel.min(2)];
                    let value = slider_value_at(sx, sw, mx, 0, 255);
                    let dialog = &mut self.dialogs[dialog_index];
                    let color = set_rgb_channel(dialog.color, channel.min(2), value);
                    if dialog.color != color {
                        dialog.color = color;
                        self.dirty = true;
                    }
                }
            }
        } else if !left && self.dialog_drag != 0 {
            self.dialog_drag = 0;
        }

        if left && self.text_drag != 0 {
            self.update_text_drag(mx, my);
        } else if !left {
            self.text_drag = 0;
        }

        let new_press = buttons & !self.prev_buttons != 0;
        let stray_release = self.mouse_capture == 0 && buttons != self.prev_buttons && !new_press;
        if changed && !stray_release && !menu_click_handled {
            if let Some(index) = self.mouse_target(mx, my) {
                let theme = self.theme;
                let window = &mut self.windows[index];
                let handle = window.handle;
                let client_x = mx - window.client_left(&theme);
                let client_y = my - window.client_top(&theme);
                push_event(
                    bus,
                    event_addr,
                    handle,
                    [
                        WINDOW_EVENT_MOUSE,
                        client_x as u32,
                        client_y as u32,
                        buttons,
                    ],
                );
            }
        }
        if self.mouse_capture != 0 && buttons == 0 {
            self.mouse_capture = 0;
        }
        self.prev_x = mx;
        self.prev_y = my;
        self.prev_buttons = buttons;
        self.prev_left = left;
    }

    fn dialog_index_for_window(&self, handle: u32) -> Option<usize> {
        self.dialogs
            .iter()
            .position(|dialog| dialog.window == handle)
    }

    fn file_dialog_index_for_window(&self, handle: u32) -> Option<usize> {
        self.file_dialogs
            .iter()
            .position(|dialog| dialog.window == handle)
    }

    /// True when the window has an open message dialog or file dialog.
    fn has_open_dialog(&self, handle: u32) -> bool {
        self.dialog_index_for_window(handle).is_some()
            || self.file_dialog_index_for_window(handle).is_some()
    }

    fn file_dialog_layout(&self, dialog: &FileDialog) -> FileDialogLayout {
        let theme = self.theme;
        let left = theme.left();
        let right = theme.right();
        let top = theme.top();
        let bottom = theme.bottom();
        let width = FILE_DIALOG_W
            .min((self.screen_width - 8).max(64) as u32)
            .max(left + right + 1);
        let inner_w = width.saturating_sub(left + right).max(1);
        let list_w = inner_w.saturating_sub(2 * FILE_DIALOG_PAD);
        let list_h = FILE_DIALOG_ROWS as u32 * FILE_DIALOG_ROW_H + 2;
        let body_h = FILE_DIALOG_PAD
            + LIST_ROW_H
            + 4
            + list_h
            + 8
            + FILE_DIALOG_FIELD_H
            + 8
            + DIALOG_BUTTON_H
            + FILE_DIALOG_PAD;
        let height = top + body_h + bottom;
        let usable_h = (self.screen_height - theme.taskbar_h as i32).max(0);
        let x = (self.screen_width - width as i32) / 2;
        let y = ((usable_h - height as i32) / 2).max(0);
        let content_x = x + left as i32;
        let content_y = y + top as i32;
        let dir_y = content_y + FILE_DIALOG_PAD as i32;
        let list_x = content_x + FILE_DIALOG_PAD as i32;
        let list_y = dir_y + LIST_ROW_H as i32 + 4;
        let field_x = list_x;
        let field_y = list_y + list_h as i32 + 8;
        let button_y = field_y + FILE_DIALOG_FIELD_H as i32 + 8;
        let first_w =
            text_cells(file_dialog_button_label(dialog, 0)) as u32 * 8 + 2 * DIALOG_BUTTON_PAD;
        let second_w =
            text_cells(file_dialog_button_label(dialog, 1)) as u32 * 8 + 2 * DIALOG_BUTTON_PAD;
        let total = first_w + second_w + DIALOG_BUTTON_GAP as u32;
        let first_x = content_x + inner_w as i32 - FILE_DIALOG_PAD as i32 - total as i32;
        let second_x = first_x + first_w as i32 + DIALOG_BUTTON_GAP;
        let (buttons, button_count) = if dialog.overwrite {
            (
                [(0, first_x, first_w), (1, second_x, second_w), (0, 0, 0)],
                2,
            )
        } else {
            let new_w = text_cells(b"New folder") as u32 * 8 + 2 * DIALOG_BUTTON_PAD;
            let new_x = content_x + FILE_DIALOG_PAD as i32;
            (
                [
                    (0, first_x, first_w),
                    (1, second_x, second_w),
                    (2, new_x, new_w),
                ],
                3,
            )
        };
        FileDialogLayout {
            x,
            y,
            w: width,
            h: height,
            content_x,
            content_y,
            content_w: inner_w,
            content_h: body_h,
            dir_y,
            list_x,
            list_y,
            list_w,
            list_h,
            field_x,
            field_y,
            field_w: list_w,
            field_h: FILE_DIALOG_FIELD_H,
            button_y,
            buttons,
            button_count,
        }
    }

    /// Fill the entry list of file dialog `index` from its current folder.
    fn file_dialog_load(&mut self, bus: &mut Bus, index: usize) {
        if index >= self.file_dialogs.len() {
            return;
        }
        let dir = self.file_dialogs[index].dir.clone();
        let window = self.file_dialogs[index].window;
        let app_index = match self.find_window(window) {
            Some(pos) => self.windows[pos].app_index,
            None => NO_APP,
        };
        let show_host = self.app_allows(app_index, perm::SHARE);
        let show_host_apps = self.app_allows(app_index, perm::INSTALL);
        let mut entries = Vec::new();
        if !dir.is_empty() {
            entries.push(FileDialogEntry {
                name: "..".to_string(),
                kind: FileKind::Dir,
            });
        }
        let start = entries.len();
        if let Ok(list) = bus.ui_list(&dir) {
            for entry in list {
                if dir.is_empty() && entry.name == "host" && !show_host {
                    continue;
                }
                if dir == "host" && entry.name == "apps" && !show_host_apps {
                    continue;
                }
                entries.push(FileDialogEntry {
                    name: entry.name,
                    kind: entry.kind,
                });
            }
        }
        entries[start..].sort_by(|a, b| {
            let a_dir = a.kind == FileKind::Dir;
            let b_dir = b.kind == FileKind::Dir;
            b_dir
                .cmp(&a_dir)
                .then_with(|| a.name.as_bytes().cmp(b.name.as_bytes()))
        });
        let dialog = &mut self.file_dialogs[index];
        dialog.entries = entries;
        dialog.selected = None;
        dialog.top = 0;
        dialog.name.clear();
        dialog.caret = 0;
        dialog.anchor = 0;
    }

    /// The current folder and name field joined into a volume path, or `None`
    /// when the name is not a valid file name.
    fn file_dialog_target(&self, index: usize) -> Option<String> {
        let dialog = self.file_dialogs.get(index)?;
        let name = String::from_utf8(dialog.name.clone()).ok()?;
        if name.is_empty()
            || name == "."
            || name == ".."
            || name.contains('/')
            || name.contains('\0')
        {
            return None;
        }
        let target = if dialog.dir.is_empty() {
            name
        } else {
            format!("{}/{name}", dialog.dir)
        };
        if target.len() > FILE_PATH_MAX {
            return None;
        }
        Some(target)
    }

    /// Apply the Enter/Open/Save action of file dialog `index`.
    fn submit_file_dialog(&mut self, bus: &mut Bus, event_addr: u32, index: usize) {
        if index >= self.file_dialogs.len() || self.file_dialogs[index].overwrite {
            return;
        }
        let name = match String::from_utf8(self.file_dialogs[index].name.clone()) {
            Ok(name) => name,
            Err(_) => return,
        };
        if name.is_empty() {
            return;
        }
        let dir = self.file_dialogs[index].dir.clone();
        if name == ".." {
            if dir.is_empty() {
                return;
            }
            let parent = match dir.rfind('/') {
                Some(position) => dir[..position].to_string(),
                None => String::new(),
            };
            self.file_dialogs[index].dir = parent;
            self.file_dialog_load(bus, index);
            self.dirty = true;
            return;
        }
        let target = match self.file_dialog_target(index) {
            Some(target) => target,
            None => return,
        };
        let kind = self.file_dialogs[index].kind;
        match bus.ui_stat(&target) {
            Ok(stat) if stat.kind == FileKind::Dir => {
                self.file_dialogs[index].dir = target;
                self.file_dialog_load(bus, index);
                self.dirty = true;
            }
            Ok(_) => {
                if kind == FILE_DIALOG_OPEN {
                    self.answer_file_dialog(bus, event_addr, index, Some(target.into_bytes()));
                } else {
                    self.file_dialogs[index].overwrite = true;
                    self.file_dialogs[index].confirm_focus = 1;
                    self.dirty = true;
                }
            }
            Err(_) => {
                if kind == FILE_DIALOG_SAVE {
                    self.answer_file_dialog(bus, event_addr, index, Some(target.into_bytes()));
                }
            }
        }
    }

    /// Create a folder in the current folder of file dialog `index`. The folder
    /// name comes from the name field, or is `new folder` when it is empty.
    fn create_folder_in_dialog(&mut self, bus: &mut Bus, index: usize) {
        if index >= self.file_dialogs.len() || self.file_dialogs[index].overwrite {
            return;
        }
        let dialog = &self.file_dialogs[index];
        let mut name = match String::from_utf8(dialog.name.clone()) {
            Ok(name) => name,
            Err(_) => return,
        };
        if name.is_empty() {
            name = "new folder".to_string();
        }
        if name == "." || name == ".." || name.contains('/') || name.contains('\0') {
            return;
        }
        let dir = dialog.dir.clone();
        let target = if dir.is_empty() {
            name.clone()
        } else {
            format!("{dir}/{name}")
        };
        if target.len() > FILE_PATH_MAX || bus.ui_stat(&target).is_ok() {
            return;
        }
        if !self.window_allows_write(dialog.window, &target) {
            return;
        }
        if bus.ui_mkdir(&target).is_err() {
            return;
        }
        self.file_dialog_load(bus, index);
        let dialog = &mut self.file_dialogs[index];
        if let Some(position) = dialog.entries.iter().position(|entry| entry.name == name) {
            dialog.selected = Some(position);
            if position >= FILE_DIALOG_ROWS {
                dialog.top = position + 1 - FILE_DIALOG_ROWS;
            }
        }
        dialog.name = name.into_bytes();
        dialog.caret = dialog.name.len();
        dialog.anchor = dialog.caret;
        self.dirty = true;
    }

    /// Choose the current target path for overwrite after the Yes answer.
    fn confirm_file_overwrite(&mut self, bus: &mut Bus, event_addr: u32, index: usize) {
        if let Some(target) = self.file_dialog_target(index) {
            self.answer_file_dialog(bus, event_addr, index, Some(target.into_bytes()));
        }
    }

    /// Close file dialog `index`. A path sends the chosen event and is kept for
    /// `file_dialog_path`; `None` sends the cancel event.
    fn answer_file_dialog(
        &mut self,
        bus: &mut Bus,
        event_addr: u32,
        index: usize,
        path: Option<Vec<u8>>,
    ) {
        if index >= self.file_dialogs.len() {
            return;
        }
        let dialog = self.file_dialogs.remove(index);
        let handle = dialog.window;
        self.file_dialog_paths
            .retain(|(window, _)| *window != handle);
        if let Some(path) = path {
            self.file_dialog_paths.push((handle, path));
            push_event(bus, event_addr, handle, [WINDOW_EVENT_FILE_DIALOG, 1, 0, 0]);
        } else {
            push_event(bus, event_addr, handle, [WINDOW_EVENT_FILE_DIALOG, 0, 0, 0]);
        }
        self.dirty = true;
    }

    /// Handle one key event for file dialog `index`. Every key is consumed
    /// while the dialog is open.
    fn handle_file_dialog_key(
        &mut self,
        index: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        if event_flags(event) & key_flag::RELEASED != 0 || index >= self.file_dialogs.len() {
            return true;
        }
        let flags = event_flags(event);
        let code = event_code(event);
        let character = event_character(event);
        if self.file_dialogs[index].overwrite {
            if flags & (key_flag::CTRL | key_flag::ALT) != 0 {
                return true;
            }
            if code == key_code::ESCAPE {
                self.file_dialogs[index].overwrite = false;
                self.dirty = true;
            } else if code == key_code::ENTER || character == b' ' as u32 {
                if self.file_dialogs[index].confirm_focus == 0 {
                    self.confirm_file_overwrite(bus, event_addr, index);
                } else {
                    self.file_dialogs[index].overwrite = false;
                    self.dirty = true;
                }
            } else if code == key_code::LEFT
                || code == key_code::RIGHT
                || code == key_code::UP
                || code == key_code::DOWN
                || code == key_code::TAB
            {
                self.file_dialogs[index].confirm_focus =
                    1 - self.file_dialogs[index].confirm_focus.min(1);
                self.dirty = true;
            }
            return true;
        }
        if flags & key_flag::ALT != 0 {
            return true;
        }
        if flags & key_flag::CTRL != 0 {
            let key = if (b'A' as u32..=b'Z' as u32).contains(&character) {
                character + 32
            } else {
                character
            };
            if key == b'a' as u32 {
                let dialog = &mut self.file_dialogs[index];
                dialog.anchor = 0;
                dialog.caret = dialog.name.len();
                self.dirty = true;
            } else if key == b'c' as u32 {
                if !self.clipboard_allowed_for(self.file_dialogs[index].window, event) {
                    return true;
                }
                let text = {
                    let dialog = &self.file_dialogs[index];
                    let (start, end) = text_selection(&dialog.name, dialog.anchor, dialog.caret);
                    if end > start {
                        Some(String::from_utf8_lossy(&dialog.name[start..end]).into_owned())
                    } else {
                        None
                    }
                };
                if let Some(text) = text {
                    self.clipboard_set(&text);
                }
            } else if key == b'x' as u32 {
                if !self.clipboard_allowed_for(self.file_dialogs[index].window, event) {
                    return true;
                }
                let text = {
                    let dialog = &self.file_dialogs[index];
                    let (start, end) = text_selection(&dialog.name, dialog.anchor, dialog.caret);
                    if end > start {
                        Some(String::from_utf8_lossy(&dialog.name[start..end]).into_owned())
                    } else {
                        None
                    }
                };
                if let Some(text) = text {
                    if self.clipboard_set(&text) {
                        let dialog = &mut self.file_dialogs[index];
                        let (start, end) =
                            text_selection(&dialog.name, dialog.anchor, dialog.caret);
                        dialog.name.drain(start..end);
                        dialog.caret = start;
                        dialog.anchor = start;
                        self.dirty = true;
                    }
                }
            } else if key == b'v' as u32 {
                if !self.clipboard_allowed_for(self.file_dialogs[index].window, event) {
                    return true;
                }
                if let Some(raw) = self.clipboard_get().ok() {
                    let bytes = clean_single_line_paste(&raw);
                    if !bytes.is_empty() {
                        let dialog = &mut self.file_dialogs[index];
                        let (start, end) =
                            text_selection(&dialog.name, dialog.anchor, dialog.caret);
                        if dialog.name.len() - (end - start) + bytes.len() <= FILE_PATH_MAX {
                            dialog.name.drain(start..end);
                            dialog.name.splice(start..start, bytes.iter().copied());
                            dialog.caret = start + bytes.len();
                            dialog.anchor = dialog.caret;
                            self.dirty = true;
                        }
                    }
                }
            }
            return true;
        }
        let shift = flags & key_flag::SHIFT != 0;
        if code == key_code::ESCAPE {
            self.answer_file_dialog(bus, event_addr, index, None);
            return true;
        }
        if code == key_code::ENTER {
            self.submit_file_dialog(bus, event_addr, index);
            return true;
        }
        if code == key_code::UP || code == key_code::DOWN {
            let count = self.file_dialogs[index].entries.len();
            if count == 0 {
                return true;
            }
            let current = self.file_dialogs[index].selected;
            let next = if code == key_code::UP {
                match current {
                    Some(value) => value.saturating_sub(1),
                    None => 0,
                }
            } else {
                match current {
                    Some(value) => (value + 1).min(count - 1),
                    None => 0,
                }
            };
            let name = self.file_dialogs[index].entries[next]
                .name
                .as_bytes()
                .to_vec();
            let dialog = &mut self.file_dialogs[index];
            dialog.selected = Some(next);
            dialog.name = name;
            dialog.caret = dialog.name.len();
            dialog.anchor = dialog.caret;
            if next < dialog.top {
                dialog.top = next;
            } else if next >= dialog.top + FILE_DIALOG_ROWS {
                dialog.top = next + 1 - FILE_DIALOG_ROWS;
            }
            self.dirty = true;
            return true;
        }
        if code == key_code::BACKSPACE || code == key_code::DELETE {
            let dialog = &mut self.file_dialogs[index];
            let (start, end) = text_selection(&dialog.name, dialog.anchor, dialog.caret);
            if end > start {
                dialog.name.drain(start..end);
                dialog.caret = start;
                dialog.anchor = start;
                self.dirty = true;
            } else if code == key_code::BACKSPACE {
                let caret = dialog.caret.min(dialog.name.len());
                if caret > 0 {
                    let start = prev_char_boundary(&dialog.name, caret);
                    dialog.name.drain(start..caret);
                    dialog.caret = start;
                    dialog.anchor = start;
                    self.dirty = true;
                }
            } else {
                let caret = dialog.caret.min(dialog.name.len());
                if caret < dialog.name.len() {
                    let end = next_char_boundary(&dialog.name, caret);
                    dialog.name.drain(caret..end);
                    dialog.anchor = caret;
                    self.dirty = true;
                }
            }
            return true;
        }
        if code == key_code::LEFT {
            let dialog = &mut self.file_dialogs[index];
            let (start, end) = text_selection(&dialog.name, dialog.anchor, dialog.caret);
            if !shift && end > start {
                dialog.caret = start;
                dialog.anchor = start;
            } else {
                if shift && dialog.anchor > dialog.name.len() {
                    dialog.anchor = dialog.name.len();
                }
                let caret = dialog.caret.min(dialog.name.len());
                dialog.caret = prev_char_boundary(&dialog.name, caret);
                if !shift {
                    dialog.anchor = dialog.caret;
                }
            }
            self.dirty = true;
            return true;
        }
        if code == key_code::RIGHT {
            let dialog = &mut self.file_dialogs[index];
            let (start, end) = text_selection(&dialog.name, dialog.anchor, dialog.caret);
            if !shift && end > start {
                dialog.caret = end;
                dialog.anchor = end;
            } else {
                if shift && dialog.anchor > dialog.name.len() {
                    dialog.anchor = dialog.name.len();
                }
                let caret = dialog.caret.min(dialog.name.len());
                dialog.caret = next_char_boundary(&dialog.name, caret);
                if !shift {
                    dialog.anchor = dialog.caret;
                }
            }
            self.dirty = true;
            return true;
        }
        if code == key_code::HOME {
            let dialog = &mut self.file_dialogs[index];
            if shift && dialog.anchor > dialog.name.len() {
                dialog.anchor = dialog.name.len();
            }
            dialog.caret = 0;
            if !shift {
                dialog.anchor = 0;
            }
            self.dirty = true;
            return true;
        }
        if code == key_code::END {
            let dialog = &mut self.file_dialogs[index];
            let len = dialog.name.len();
            if shift && dialog.anchor > len {
                dialog.anchor = len;
            }
            dialog.caret = len;
            if !shift {
                dialog.anchor = len;
            }
            self.dirty = true;
            return true;
        }
        if code == 0 {
            if let Some(character) = char::from_u32(character) {
                if !character.is_control() {
                    let mut buffer = [0u8; 4];
                    let bytes = character.encode_utf8(&mut buffer).as_bytes();
                    let dialog = &mut self.file_dialogs[index];
                    let (start, end) = text_selection(&dialog.name, dialog.anchor, dialog.caret);
                    if dialog.name.len() - (end - start) + bytes.len() <= FILE_PATH_MAX {
                        dialog.name.drain(start..end);
                        dialog.name.splice(start..start, bytes.iter().copied());
                        dialog.caret = start + bytes.len();
                        dialog.anchor = dialog.caret;
                        self.dirty = true;
                    }
                }
            }
        }
        true
    }

    /// Find the topmost file dialog under a screen point. Returns its index
    /// and the entry or button under the point, if any.
    fn file_dialog_hit(&self, mx: i32, my: i32) -> Option<(usize, Option<FileDialogClick>)> {
        for index in (0..self.file_dialogs.len()).rev() {
            let dialog = &self.file_dialogs[index];
            let layout = self.file_dialog_layout(dialog);
            if mx < layout.x
                || mx >= layout.x + layout.w as i32
                || my < layout.y
                || my >= layout.y + layout.h as i32
            {
                continue;
            }
            let mut hit = None;
            for &(button, button_x, button_w) in &layout.buttons[..layout.button_count] {
                if mx >= button_x
                    && mx < button_x + button_w as i32
                    && my >= layout.button_y
                    && my < layout.button_y + DIALOG_BUTTON_H as i32
                {
                    hit = Some(FileDialogClick::Button(button));
                    break;
                }
            }
            if hit.is_none()
                && !dialog.overwrite
                && mx >= layout.field_x
                && mx < layout.field_x + layout.field_w as i32
                && my >= layout.field_y
                && my < layout.field_y + layout.field_h as i32
            {
                hit = Some(FileDialogClick::Field(mx));
            }
            if hit.is_none()
                && !dialog.overwrite
                && mx >= layout.list_x
                && mx < layout.list_x + layout.list_w as i32
                && my >= layout.list_y
                && my < layout.list_y + layout.list_h as i32
            {
                let rel = my - layout.list_y - 1;
                if rel >= 0 {
                    let row = (rel as u32 / FILE_DIALOG_ROW_H) as usize;
                    if row < FILE_DIALOG_ROWS {
                        let entry = dialog.top + row;
                        if entry < dialog.entries.len() {
                            hit = Some(FileDialogClick::Row(entry));
                        }
                    }
                }
            }
            return Some((index, hit));
        }
        None
    }

    fn handle_file_dialog_click(
        &mut self,
        bus: &mut Bus,
        event_addr: u32,
        index: usize,
        hit: Option<FileDialogClick>,
    ) {
        if index >= self.file_dialogs.len() {
            return;
        }
        let overwrite = self.file_dialogs[index].overwrite;
        match hit {
            Some(FileDialogClick::Row(row)) => {
                if overwrite || row >= self.file_dialogs[index].entries.len() {
                    return;
                }
                let name = self.file_dialogs[index].entries[row]
                    .name
                    .as_bytes()
                    .to_vec();
                let dialog = &mut self.file_dialogs[index];
                dialog.selected = Some(row);
                dialog.name = name;
                if row < dialog.top {
                    dialog.top = row;
                } else if row >= dialog.top + FILE_DIALOG_ROWS {
                    dialog.top = row + 1 - FILE_DIALOG_ROWS;
                }
                self.dirty = true;
            }
            Some(FileDialogClick::Button(button)) => {
                if overwrite {
                    match button {
                        0 => self.confirm_file_overwrite(bus, event_addr, index),
                        1 => {
                            self.file_dialogs[index].overwrite = false;
                            self.dirty = true;
                        }
                        _ => {}
                    }
                } else {
                    match button {
                        0 => self.submit_file_dialog(bus, event_addr, index),
                        1 => self.answer_file_dialog(bus, event_addr, index, None),
                        2 => self.create_folder_in_dialog(bus, index),
                        _ => {}
                    }
                }
            }
            Some(FileDialogClick::Field(mx)) => {
                if overwrite {
                    return;
                }
                let layout = self.file_dialog_layout(&self.file_dialogs[index]);
                let cols = text_field_cols(layout.field_w);
                let dialog = &mut self.file_dialogs[index];
                let (_, start_cell) = field_view(&dialog.name, dialog.caret, cols);
                let clicked = ((mx - (layout.field_x + 4)) / 8).max(0) as usize;
                dialog.caret = caret_at_cells_tab(&dialog.name, start_cell.saturating_add(clicked));
                dialog.anchor = dialog.caret;
                self.dirty = true;
            }
            None => {}
        }
    }

    fn dialog_layout(&self, dialog: &Dialog) -> DialogLayout {
        let theme = self.theme;
        let left = theme.left();
        let right = theme.right();
        let top = theme.top();
        let bottom = theme.bottom();
        let width = DIALOG_W
            .min((self.screen_width - 8).max(64) as u32)
            .max(left + right + 1);
        let inner_w = width.saturating_sub(left + right).max(1);
        let text_cols = ((inner_w.saturating_sub(2 * DIALOG_PAD)) / 8).max(1) as usize;
        let lines = wrap_dialog_message(&dialog.message[..dialog.message_len], text_cols);
        let line_count = lines.len().max(1) as u32;
        let gray = dialog.kind == DIALOG_GRAY_PICKER;
        let rgb = dialog.kind == DIALOG_RGB_PICKER;
        let picker_h: u32 = if gray {
            20
        } else if rgb {
            56
        } else {
            0
        };
        let extra_gap = if picker_h > 0 { DIALOG_PAD } else { 0 };
        let body_h = DIALOG_PAD
            + line_count * LIST_ROW_H
            + DIALOG_PAD
            + picker_h
            + extra_gap
            + DIALOG_BUTTON_H
            + DIALOG_PAD;
        let height = top + body_h + bottom;
        let usable_h = (self.screen_height - theme.taskbar_h as i32).max(0);
        let x = (self.screen_width - width as i32) / 2;
        let y = ((usable_h - height as i32) / 2).max(0);
        let content_x = x + left as i32;
        let content_y = y + top as i32;
        let text_x = content_x + DIALOG_PAD as i32;
        let text_y = content_y + DIALOG_PAD as i32;
        let picker_y = text_y + line_count as i32 * LIST_ROW_H as i32 + DIALOG_PAD as i32;
        let button_y = picker_y + picker_h as i32 + extra_gap as i32;
        let (values, count) = dialog_buttons(dialog);
        let mut widths = [0u32; 3];
        let mut total = 0u32;
        for index in 0..count {
            let label = dialog_button_label(values[index]);
            widths[index] = text_cells(label) as u32 * 8 + 2 * DIALOG_BUTTON_PAD;
            total += widths[index];
        }
        if count > 1 {
            total += DIALOG_BUTTON_GAP as u32 * (count as u32 - 1);
        }
        let mut button_x = content_x + inner_w as i32 - DIALOG_PAD as i32 - total as i32;
        let mut buttons = [(0u32, 0i32, 0u32); 3];
        for index in 0..count {
            buttons[index] = (values[index], button_x, widths[index]);
            button_x += widths[index] as i32 + DIALOG_BUTTON_GAP;
        }
        let mut swatches = [(0i32, 0i32, 0u32, 0u32); 16];
        if gray {
            let swatch_w = 12u32;
            let gap = 2u32;
            let total = 16 * swatch_w + 15 * gap;
            let start_x = content_x + ((inner_w.saturating_sub(total)) / 2) as i32;
            for (index, slot) in swatches.iter_mut().enumerate() {
                *slot = (
                    start_x + index as i32 * (swatch_w as i32 + gap as i32),
                    picker_y,
                    swatch_w,
                    20,
                );
            }
        }
        let mut sliders = [(0i32, 0i32, 0u32, 0u32); 3];
        let mut preview = None;
        if rgb {
            let slider_x = content_x + 20;
            let slider_w = inner_w.saturating_sub(20 + 12 + 8 + 40);
            for (index, slot) in sliders.iter_mut().enumerate() {
                *slot = (slider_x, picker_y + index as i32 * 20, slider_w, 16);
            }
            let px = content_x + inner_w as i32 - 40;
            preview = Some((px, picker_y + 12, 32, 32));
        }
        DialogLayout {
            x,
            y,
            w: width,
            h: height,
            content_x,
            content_y,
            content_w: inner_w,
            content_h: body_h,
            text_x,
            text_y,
            lines,
            button_y,
            buttons,
            button_count: count,
            swatches,
            sliders,
            preview,
        }
    }

    /// Find the topmost dialog under a screen point. Returns its index and the
    /// control under the point, if any.
    fn dialog_hit(&self, mx: i32, my: i32) -> Option<(usize, Option<DialogClick>)> {
        for index in (0..self.dialogs.len()).rev() {
            let dialog = &self.dialogs[index];
            let layout = self.dialog_layout(dialog);
            if mx >= layout.x
                && mx < layout.x + layout.w as i32
                && my >= layout.y
                && my < layout.y + layout.h as i32
            {
                let mut hit = None;
                for button_index in 0..layout.button_count {
                    let (value, button_x, button_w) = layout.buttons[button_index];
                    if mx >= button_x
                        && mx < button_x + button_w as i32
                        && my >= layout.button_y
                        && my < layout.button_y + DIALOG_BUTTON_H as i32
                    {
                        hit = Some(DialogClick::Button(value));
                        break;
                    }
                }
                if hit.is_none() && dialog.kind == DIALOG_GRAY_PICKER {
                    for (swatch_index, &(sx, sy, sw, sh)) in layout.swatches.iter().enumerate() {
                        if mx >= sx && mx < sx + sw as i32 && my >= sy && my < sy + sh as i32 {
                            hit = Some(DialogClick::Swatch(swatch_index));
                            break;
                        }
                    }
                }
                if hit.is_none() && dialog.kind == DIALOG_RGB_PICKER {
                    for (channel, &(sx, sy, sw, sh)) in layout.sliders.iter().enumerate() {
                        if mx >= sx && mx < sx + sw as i32 && my >= sy && my < sy + sh as i32 {
                            hit = Some(DialogClick::Slider(channel));
                            break;
                        }
                    }
                }
                return Some((index, hit));
            }
        }
        None
    }

    fn handle_dialog_click(
        &mut self,
        bus: &mut Bus,
        event_addr: u32,
        index: usize,
        hit: DialogClick,
        mx: i32,
    ) {
        if index >= self.dialogs.len() {
            return;
        }
        match hit {
            DialogClick::Button(button) => {
                self.answer_dialog(bus, event_addr, index, button);
            }
            DialogClick::Swatch(swatch) => {
                if self.dialogs[index].kind == DIALOG_GRAY_PICKER {
                    self.dialogs[index].color = swatch as u32;
                    self.dirty = true;
                }
            }
            DialogClick::Slider(channel) => {
                if self.dialogs[index].kind != DIALOG_RGB_PICKER || channel > 2 {
                    return;
                }
                let layout = self.dialog_layout(&self.dialogs[index]);
                let (sx, _sy, sw, _sh) = layout.sliders[channel];
                let value = slider_value_at(sx, sw, mx, 0, 255);
                let dialog = &mut self.dialogs[index];
                dialog.channel = channel;
                dialog.color = set_rgb_channel(dialog.color, channel, value);
                self.dialog_drag = dialog.window;
                self.dialog_drag_channel = channel;
                self.dirty = true;
            }
        }
    }

    fn answer_dialog(&mut self, bus: &mut Bus, event_addr: u32, index: usize, button: u32) {
        if index >= self.dialogs.len() {
            return;
        }
        let dialog = self.dialogs.remove(index);
        if self.dialog_drag == dialog.window {
            self.dialog_drag = 0;
        }
        let color = match dialog.kind {
            DIALOG_GRAY_PICKER | DIALOG_RGB_PICKER => {
                if button == DIALOG_BUTTON_OK {
                    dialog.color
                } else {
                    0
                }
            }
            _ => 0,
        };
        push_event(
            bus,
            event_addr,
            dialog.window,
            [WINDOW_EVENT_DIALOG, button, color, 0],
        );
        self.dirty = true;
    }

    /// Handle one key event for an open dialog. Every key is consumed while a
    /// dialog is open. For pickers, Left/Right change the selected level or
    /// active RGB channel, Up/Down change the RGB channel and Home/End go to
    /// the ends. Left, right, up, down, Tab and Shift+Tab move the button
    /// focus for other dialogs; Tab moves it for pickers. Enter and Space press
    /// the focused button; Escape chooses Cancel when present, or OK for an
    /// alert.
    fn handle_dialog_key(
        &mut self,
        index: usize,
        event: u32,
        bus: &mut Bus,
        event_addr: u32,
    ) -> bool {
        if event_flags(event) & key_flag::RELEASED != 0 || index >= self.dialogs.len() {
            return true;
        }
        let (values, count) = dialog_buttons(&self.dialogs[index]);
        if count == 0 {
            return true;
        }
        let focus = self.dialogs[index].focus.min(count - 1);
        let flags = event_flags(event);
        let code = event_code(event);
        let character = event_character(event);
        let kind = self.dialogs[index].kind;
        let gray = kind == DIALOG_GRAY_PICKER;
        let rgb = kind == DIALOG_RGB_PICKER;
        let picker = gray || rgb;
        if picker && flags & (key_flag::CTRL | key_flag::ALT) == 0 {
            let dialog = &mut self.dialogs[index];
            let mut changed = true;
            if gray {
                dialog.color = match code {
                    key_code::LEFT => dialog.color.saturating_sub(1),
                    key_code::RIGHT => (dialog.color + 1).min(15),
                    key_code::HOME => 0,
                    key_code::END => 15,
                    _ => {
                        changed = false;
                        dialog.color
                    }
                };
            } else {
                let channel = dialog.channel.min(2);
                let value = rgb_channel(dialog.color, channel);
                match code {
                    key_code::LEFT => {
                        dialog.color =
                            set_rgb_channel(dialog.color, channel, value.saturating_sub(1));
                    }
                    key_code::RIGHT => {
                        dialog.color = set_rgb_channel(dialog.color, channel, (value + 1).min(255));
                    }
                    key_code::HOME => {
                        dialog.color = set_rgb_channel(dialog.color, channel, 0);
                    }
                    key_code::END => {
                        dialog.color = set_rgb_channel(dialog.color, channel, 255);
                    }
                    key_code::UP => dialog.channel = (channel + 2) % 3,
                    key_code::DOWN => dialog.channel = (channel + 1) % 3,
                    _ => changed = false,
                }
            }
            if changed {
                self.dirty = true;
                return true;
            }
        }
        let activate = if flags & (key_flag::CTRL | key_flag::ALT) != 0 {
            None
        } else if character == b' ' as u32 || code == key_code::ENTER {
            Some(values[focus])
        } else if code == key_code::ESCAPE {
            let dialog = &self.dialogs[index];
            if dialog.kind == DIALOG_ALERT {
                Some(DIALOG_BUTTON_OK)
            } else if picker || dialog.buttons & DIALOG_BUTTON_CANCEL != 0 {
                Some(DIALOG_BUTTON_CANCEL)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(button) = activate {
            self.answer_dialog(bus, event_addr, index, button);
            return true;
        }
        if flags & (key_flag::CTRL | key_flag::ALT) == 0 {
            let next = if picker {
                if code == key_code::TAB {
                    if flags & key_flag::SHIFT != 0 {
                        Some((focus + count - 1) % count)
                    } else {
                        Some((focus + 1) % count)
                    }
                } else {
                    None
                }
            } else if code == key_code::LEFT
                || code == key_code::UP
                || (code == key_code::TAB && flags & key_flag::SHIFT != 0)
            {
                Some((focus + count - 1) % count)
            } else if code == key_code::RIGHT || code == key_code::DOWN || code == key_code::TAB {
                Some((focus + 1) % count)
            } else {
                None
            };
            if let Some(next) = next {
                self.dialogs[index].focus = next;
                self.dirty = true;
            }
        }
        true
    }

    /// Title under a screen point in a window menu bar. Dialogs block it.
    fn menubar_hit(&self, mx: i32, my: i32) -> Option<(usize, usize)> {
        let index = self.top_window_at(mx, my)?;
        let window = &self.windows[index];
        if self.has_open_dialog(window.handle) {
            return None;
        }
        let menu = window.menubar_title_at(&self.theme, mx, my)?;
        Some((index, menu))
    }

    /// Open the popup for window menu bar title `menu_index`.
    fn open_window_menu(&mut self, index: usize, menu_index: usize) {
        let theme = self.theme;
        let window = &self.windows[index];
        let Some(menu) = window.menubar.menus.get(menu_index) else {
            return;
        };
        if menu_index >= window.menubar.count as usize {
            return;
        }
        let Some((title_x, _, _)) = window.menubar_title_rect(&theme, menu_index) else {
            return;
        };
        let handle = window.handle;
        let window_top = window.y;
        let menu_y = window.client_top(&theme);
        let item_count = menu.item_count as usize;
        let mut items = Vec::with_capacity(item_count);
        let mut max_label = 0usize;
        for item_index in 0..item_count {
            let item = menu.items[item_index];
            let label = item.label[..item.label_len as usize].to_vec();
            max_label = max_label.max(text_cells(&label));
            items.push(MenuItem {
                label,
                action: Some(MenuAction::WindowItem {
                    window: handle,
                    id: item.id,
                }),
                submenu: Vec::new(),
            });
        }
        if items.is_empty() {
            return;
        }
        let w = (max_label as u32 * 8 + 2 * MENU_PAD_X + 2).max(MENU_MIN_W);
        let x = title_x.min((self.screen_width - w as i32).max(0)).max(0);
        let taskbar_y = self.screen_height - theme.taskbar_h as i32;
        let max_rows = ((taskbar_y - menu_y).max(0) as u32 / MENU_ROW_H).max(1) as usize;
        if items.len() > max_rows {
            items.truncate(max_rows);
        }
        let h = items.len() as u32 * MENU_ROW_H + 2;
        let y = if menu_y + h as i32 <= taskbar_y {
            menu_y
        } else {
            (window_top - h as i32).max(0)
        };
        self.focus_window(index);
        self.menu = Some(Menu {
            x,
            y,
            w,
            h,
            items,
            hover: None,
            source: MenuSource::Window {
                window: handle,
                menu: menu_index,
            },
            submenu: None,
            submenu_parent: None,
        });
        self.dirty = true;
    }

    /// App entry display name, or its id when the name is empty.
    fn app_label(&self, index: usize) -> Vec<u8> {
        let app = &self.apps[index];
        if app.name.is_empty() {
            app.id.clone()
        } else {
            app.name.clone()
        }
    }

    /// Icon pixel bytes of a menu item that launches an app.
    fn menu_item_icon(&self, action: Option<MenuAction>) -> Option<&[u8]> {
        match action {
            Some(MenuAction::LaunchApp(index)) => {
                self.apps.get(index).and_then(|app| app.icon.as_deref())
            }
            _ => None,
        }
    }

    /// Width of one menu item box, including an icon and a submenu arrow.
    fn menu_item_width(&self, item: &MenuItem) -> u32 {
        let mut w = text_cells(&item.label) as u32 * 8 + 2 * MENU_PAD_X + 2;
        if self.menu_item_icon(item.action).is_some() {
            w += MENU_ICON_W;
        }
        if !item.submenu.is_empty() {
            w += MENU_ARROW_W;
        }
        w
    }

    fn menu_width(&self, items: &[MenuItem]) -> u32 {
        items
            .iter()
            .map(|item| self.menu_item_width(item))
            .max()
            .unwrap_or(0)
            .max(MENU_MIN_W)
    }

    /// Top items of the `seVer` menu: one submenu per category that has apps,
    /// then Settings, About and Quit.
    fn sever_menu_items(&self) -> Vec<MenuItem> {
        let mut items = Vec::new();
        for category in 0..CATEGORY_COUNT as u8 {
            let submenu: Vec<MenuItem> = self
                .apps
                .iter()
                .enumerate()
                .filter(|(_, app)| app.category == category)
                .map(|(index, _)| MenuItem {
                    label: self.app_label(index),
                    action: Some(MenuAction::LaunchApp(index)),
                    submenu: Vec::new(),
                })
                .collect();
            if !submenu.is_empty() {
                items.push(MenuItem {
                    label: CATEGORY_NAMES[category as usize].to_vec(),
                    action: None,
                    submenu,
                });
            }
        }
        if self.apps.is_empty() {
            items.push(MenuItem {
                label: b"(no apps)".to_vec(),
                action: None,
                submenu: Vec::new(),
            });
        }
        let settings_index = self.apps.iter().position(|app| app.id == b"settings");
        items.push(MenuItem {
            label: b"Settings".to_vec(),
            action: settings_index.map(MenuAction::LaunchApp),
            submenu: Vec::new(),
        });
        items.push(MenuItem {
            label: b"About".to_vec(),
            action: Some(MenuAction::About),
            submenu: Vec::new(),
        });
        items.push(MenuItem {
            label: b"Quit".to_vec(),
            action: Some(MenuAction::Quit),
            submenu: Vec::new(),
        });
        items
    }

    /// Open the `seVer` menu above the `seVer` task bar button.
    fn open_sever_menu(&mut self) {
        let items = self.sever_menu_items();
        let w = self.menu_width(&items);
        let bar_y = self.screen_height - self.theme.taskbar_h as i32;
        let max_rows = ((bar_y.max(0) as u32) / MENU_ROW_H).max(1) as usize;
        let items = if items.len() > max_rows {
            items.into_iter().take(max_rows).collect()
        } else {
            items
        };
        let h = items.len() as u32 * MENU_ROW_H + 2;
        let x = TASKBAR_PAD;
        let y = (bar_y - h as i32).max(0);
        self.menu = Some(Menu {
            x,
            y,
            w,
            h,
            items,
            hover: None,
            source: MenuSource::Apps,
            submenu: None,
            submenu_parent: None,
        });
        self.dirty = true;
    }

    /// Open the submenu of main item `parent_index`, or keep the open one.
    fn open_submenu(&mut self, parent_index: usize) {
        let Some(menu) = &self.menu else {
            return;
        };
        let Some(item) = menu.items.get(parent_index) else {
            return;
        };
        if item.submenu.is_empty() {
            return;
        }
        if menu.submenu_parent == Some(parent_index) && menu.submenu.is_some() {
            return;
        }
        let items = item.submenu.clone();
        let w = self.menu_width(&items);
        let h = items.len() as u32 * MENU_ROW_H + 2;
        let bar_y = self.screen_height - self.theme.taskbar_h as i32;
        let mut x = menu.x + menu.w as i32;
        if x + w as i32 > self.screen_width {
            x = (menu.x - w as i32).max(0);
        }
        let mut y = menu.y + 1 + parent_index as i32 * MENU_ROW_H as i32;
        if y + h as i32 > bar_y {
            y = (bar_y - h as i32).max(menu.y);
        }
        let source = menu.source;
        let mut submenu = Menu {
            x,
            y,
            w,
            h,
            items,
            hover: None,
            source,
            submenu: None,
            submenu_parent: None,
        };
        submenu.hover = submenu.items.iter().position(|item| item.action.is_some());
        if let Some(menu) = self.menu.as_mut() {
            menu.hover = Some(parent_index);
            menu.submenu_parent = Some(parent_index);
            menu.submenu = Some(Box::new(submenu));
        }
        self.dirty = true;
    }

    fn close_submenu(&mut self) {
        if let Some(menu) = self.menu.as_mut() {
            if menu.submenu.take().is_some() {
                self.dirty = true;
            }
            menu.submenu_parent = None;
        }
    }

    /// Row under a screen point in menu `menu`, or `None`.
    fn menu_rect_item_at(menu: &Menu, mx: i32, my: i32) -> Option<usize> {
        if mx < menu.x
            || mx >= menu.x + menu.w as i32
            || my < menu.y
            || my >= menu.y + menu.h as i32
        {
            return None;
        }
        if my < menu.y + 1 || my >= menu.y + menu.h as i32 - 1 {
            return None;
        }
        let row = ((my - (menu.y + 1)) as u32 / MENU_ROW_H) as usize;
        if row < menu.items.len() {
            Some(row)
        } else {
            None
        }
    }

    fn submenu_item_at(&self, mx: i32, my: i32) -> Option<usize> {
        let menu = self.menu.as_ref()?;
        let submenu = menu.submenu.as_ref()?;
        Self::menu_rect_item_at(submenu, mx, my)
    }

    fn menu_item_at(&self, mx: i32, my: i32) -> Option<usize> {
        let menu = self.menu.as_ref()?;
        Self::menu_rect_item_at(menu, mx, my)
    }

    fn update_menu_hover(&mut self, mx: i32, my: i32) {
        let Some(menu) = &self.menu else {
            return;
        };
        if let Some(sub) = &menu.submenu {
            if let Some(row) = Self::menu_rect_item_at(sub, mx, my) {
                let changed = sub.hover != Some(row);
                if let Some(sub) = self.menu.as_mut().and_then(|menu| menu.submenu.as_mut()) {
                    sub.hover = Some(row);
                }
                if changed {
                    self.dirty = true;
                }
                return;
            }
        }
        let hover = self.menu_item_at(mx, my);
        let current_parent = self.menu.as_ref().and_then(|menu| menu.submenu_parent);
        let wants_submenu = hover
            .map(|index| {
                self.menu
                    .as_ref()
                    .map(|menu| !menu.items[index].submenu.is_empty())
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        if let Some(menu) = self.menu.as_mut() {
            if menu.hover != hover {
                menu.hover = hover;
                self.dirty = true;
            }
        }
        if wants_submenu {
            if current_parent != hover {
                if let Some(index) = hover {
                    self.open_submenu(index);
                }
            }
        } else if current_parent.is_some() {
            self.close_submenu();
        }
    }

    fn invoke_menu_action(&mut self, action: MenuAction, bus: &mut Bus, event_addr: u32) {
        match action {
            MenuAction::LaunchApp(index) => self.launch_app(index, bus, event_addr),
            MenuAction::WindowItem { window, id } => {
                push_event(bus, event_addr, window, [WINDOW_EVENT_MENU, id, 0, 0]);
            }
            MenuAction::About => {
                self.notice = Some(Notice {
                    kind: NoticeKind::About,
                    focus: 0,
                });
                self.dirty = true;
            }
            MenuAction::Quit => {
                self.notice = Some(Notice {
                    kind: NoticeKind::QuitConfirm,
                    focus: 1,
                });
                self.dirty = true;
            }
        }
    }

    /// Send an app launch to the kernel and remember it as recent.
    fn launch_app(&mut self, index: usize, bus: &mut Bus, event_addr: u32) {
        let Some(app) = self.apps.get(index) else {
            return;
        };
        let id = app.id.clone();
        self.recent.retain(|recent| recent != &id);
        self.recent.insert(0, id);
        self.recent.truncate(RECENT_MAX);
        push_event(
            bus,
            event_addr,
            0,
            [system_event::APP_LAUNCH, index as u32, 0, 0],
        );
        self.dirty = true;
    }

    /// Apply one key to the open menu. Returns true (all keys are consumed
    /// while a menu is open).
    fn handle_menu_key(&mut self, event: u32, bus: &mut Bus, event_addr: u32) -> bool {
        if self.menu.is_none() {
            return false;
        }
        if event_flags(event) & key_flag::RELEASED != 0 {
            return true;
        }
        let code = event_code(event);
        let character = event_character(event);
        if code == key_code::ESCAPE {
            if self
                .menu
                .as_ref()
                .is_some_and(|menu| menu.submenu.is_some())
            {
                self.close_submenu();
            } else {
                self.menu = None;
                self.dirty = true;
            }
            return true;
        }
        if code == key_code::RIGHT {
            if self
                .menu
                .as_ref()
                .is_some_and(|menu| menu.submenu.is_none())
            {
                if let Some(index) = self.menu.as_ref().and_then(|menu| menu.hover) {
                    self.open_submenu(index);
                }
            }
            return true;
        }
        if code == key_code::LEFT {
            if self
                .menu
                .as_ref()
                .is_some_and(|menu| menu.submenu.is_some())
            {
                self.close_submenu();
            }
            return true;
        }
        if code == key_code::DOWN || code == key_code::UP {
            let submenu_open = self
                .menu
                .as_ref()
                .is_some_and(|menu| menu.submenu.is_some());
            let items: &[MenuItem] = if submenu_open {
                self.menu
                    .as_ref()
                    .and_then(|menu| menu.submenu.as_ref())
                    .map(|sub| sub.items.as_slice())
                    .unwrap_or(&[])
            } else {
                self.menu
                    .as_ref()
                    .map(|menu| menu.items.as_slice())
                    .unwrap_or(&[])
            };
            let actionable: Vec<usize> = items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.action.is_some() || !item.submenu.is_empty())
                .map(|(index, _)| index)
                .collect();
            if !actionable.is_empty() {
                if submenu_open {
                    if let Some(sub) = self.menu.as_mut().and_then(|menu| menu.submenu.as_mut()) {
                        let current = sub
                            .hover
                            .and_then(|hover| actionable.iter().position(|&index| index == hover));
                        let next = match (current, code) {
                            (Some(pos), key_code::DOWN) => (pos + 1) % actionable.len(),
                            (Some(pos), _) => (pos + actionable.len() - 1) % actionable.len(),
                            (None, key_code::DOWN) => 0,
                            (None, _) => actionable.len() - 1,
                        };
                        sub.hover = Some(actionable[next]);
                        self.dirty = true;
                    }
                } else if let Some(menu) = self.menu.as_mut() {
                    let current = menu
                        .hover
                        .and_then(|hover| actionable.iter().position(|&index| index == hover));
                    let next = match (current, code) {
                        (Some(pos), key_code::DOWN) => (pos + 1) % actionable.len(),
                        (Some(pos), _) => (pos + actionable.len() - 1) % actionable.len(),
                        (None, key_code::DOWN) => 0,
                        (None, _) => actionable.len() - 1,
                    };
                    menu.hover = Some(actionable[next]);
                    if menu.items[actionable[next]].submenu.is_empty() {
                        menu.submenu = None;
                        menu.submenu_parent = None;
                    }
                    self.dirty = true;
                }
            }
            return true;
        }
        if code == key_code::ENTER || character == b' ' as u32 {
            let action = match self.menu.as_ref() {
                Some(menu) => {
                    if let Some(sub) = menu.submenu.as_ref() {
                        sub.hover
                            .and_then(|hover| sub.items.get(hover))
                            .and_then(|item| item.action)
                    } else {
                        menu.hover
                            .and_then(|hover| menu.items.get(hover))
                            .and_then(|item| item.action)
                    }
                }
                None => None,
            };
            if let Some(action) = action {
                self.menu = None;
                self.dirty = true;
                self.invoke_menu_action(action, bus, event_addr);
            }
        }
        true
    }

    /// Toggle the launcher overlay. It starts with an empty filter.
    pub fn toggle_launcher(&mut self) {
        if self.pending_perm.is_some() {
            return;
        }
        if self.launcher.is_some() {
            self.launcher = None;
        } else {
            self.menu = None;
            self.notice = None;
            self.launcher = Some(Launcher {
                query: Vec::new(),
                selected: 0,
                scroll: 0,
            });
        }
        self.dirty = true;
    }

    /// True once after the host UI asked the runner to exit.
    pub fn take_exit_request(&mut self) -> bool {
        std::mem::take(&mut self.exit_requested)
    }

    /// Time left until the Quit grace period ends, or `None`.
    pub fn quit_wait(&self, now: Instant) -> Option<Duration> {
        self.quit_deadline
            .map(|deadline| deadline.saturating_duration_since(now))
    }

    /// Start graceful Quit: ask every open window to close, then exit at once
    /// when no window is open or after the grace period.
    fn start_quit(&mut self, bus: &mut Bus, event_addr: u32) {
        self.menu = None;
        self.launcher = None;
        if self.quit_deadline.is_some() {
            return;
        }
        let mut any = false;
        for index in 0..MAX_WINDOWS {
            if self.windows[index].open {
                any = true;
                let handle = self.windows[index].handle;
                push_event(bus, event_addr, handle, [WINDOW_EVENT_CLOSE, 0, 0, 0]);
            }
        }
        if !any {
            self.exit_requested = true;
        }
        self.quit_deadline = Some(Instant::now() + Duration::from_millis(QUIT_GRACE_MS));
        self.dirty = true;
    }

    /// Exit when all windows closed after Quit, or force-close them at the
    /// deadline.
    fn poll_quit(&mut self, now: Instant) {
        let Some(deadline) = self.quit_deadline else {
            return;
        };
        if self.exit_requested {
            self.quit_deadline = None;
            return;
        }
        let any_open = self.windows.iter().any(|window| window.open);
        if !any_open {
            self.exit_requested = true;
            self.quit_deadline = None;
            return;
        }
        if now < deadline {
            return;
        }
        for window in self.windows.iter_mut() {
            window.open = false;
        }
        self.dialogs.clear();
        self.file_dialogs.clear();
        self.file_dialog_paths.clear();
        self.lists.clear();
        self.scrolls.clear();
        self.text_areas.clear();
        self.focused = 0;
        self.menu = None;
        self.launcher = None;
        self.notice = None;
        self.pending_perm = None;
        self.perm_answered = None;
        self.exit_requested = true;
        self.quit_deadline = None;
        self.dirty = true;
    }

    /// Notice dialog box position and size.
    fn notice_rect(&self) -> (i32, i32, u32, u32) {
        let w = NOTICE_W.min(self.screen_width.max(0) as u32);
        let h = NOTICE_H;
        let x = ((self.screen_width - w as i32) / 2).max(0);
        let usable_h = self.screen_height - self.theme.taskbar_h as i32;
        let y = ((usable_h - h as i32) / 2).max(0);
        (x, y, w, h)
    }

    /// Button rectangles of the open notice, in button order.
    fn notice_button_rects(&self) -> Vec<(i32, i32, u32, u32)> {
        let Some(notice) = &self.notice else {
            return Vec::new();
        };
        let (x, y, w, h) = self.notice_rect();
        let labels: &[&[u8]] = match notice.kind {
            NoticeKind::About => &[b"OK"],
            NoticeKind::QuitConfirm | NoticeKind::Permission => &[b"Allow", b"Deny"],
        };
        let count = labels.len() as u32;
        let gap = 8u32;
        let total = count * NOTICE_BUTTON_W + (count - 1) * gap;
        let start_x = x + w as i32 - NOTICE_PAD as i32 - total as i32;
        let button_y = y + h as i32 - NOTICE_PAD as i32 - NOTICE_BUTTON_H as i32;
        (0..count)
            .map(|index| {
                (
                    start_x + (index * (NOTICE_BUTTON_W + gap)) as i32,
                    button_y,
                    NOTICE_BUTTON_W,
                    NOTICE_BUTTON_H,
                )
            })
            .collect()
    }

    fn notice_button_at(&self, mx: i32, my: i32) -> Option<usize> {
        self.notice_button_rects()
            .iter()
            .position(|&(x, y, w, h)| mx >= x && mx < x + w as i32 && my >= y && my < y + h as i32)
    }

    fn handle_notice_click(&mut self, mx: i32, my: i32, bus: &mut Bus, event_addr: u32) {
        let Some(notice) = self.notice else {
            return;
        };
        match notice.kind {
            NoticeKind::About => {
                self.notice = None;
                self.dirty = true;
            }
            NoticeKind::QuitConfirm => {
                let hit = self.notice_button_at(mx, my);
                match hit {
                    Some(0) => {
                        self.notice = None;
                        self.dirty = true;
                        self.start_quit(bus, event_addr);
                    }
                    Some(1) => {
                        self.notice = None;
                        self.dirty = true;
                    }
                    _ => {}
                }
            }
            NoticeKind::Permission => match self.notice_button_at(mx, my) {
                Some(0) => self.resolve_perm_prompt(bus, true),
                Some(1) => self.resolve_perm_prompt(bus, false),
                _ => {}
            },
        }
    }

    fn notice_activate_focus(&mut self, bus: &mut Bus, event_addr: u32) {
        let Some(notice) = self.notice else {
            return;
        };
        match notice.kind {
            NoticeKind::About => {
                self.notice = None;
                self.dirty = true;
            }
            NoticeKind::QuitConfirm => {
                if notice.focus == 0 {
                    self.notice = None;
                    self.dirty = true;
                    self.start_quit(bus, event_addr);
                } else {
                    self.notice = None;
                    self.dirty = true;
                }
            }
            NoticeKind::Permission => self.resolve_perm_prompt(bus, notice.focus == 0),
        }
    }

    /// Apply one key to the open About or Quit dialog. Returns true (modal).
    fn handle_notice_key(&mut self, event: u32, bus: &mut Bus, event_addr: u32) -> bool {
        let Some(notice) = self.notice else {
            return false;
        };
        if event_flags(event) & key_flag::RELEASED != 0 {
            return true;
        }
        let code = event_code(event);
        let character = event_character(event);
        if code == key_code::ESCAPE {
            if notice.kind == NoticeKind::Permission {
                self.resolve_perm_prompt(bus, false);
            } else {
                self.notice = None;
                self.dirty = true;
            }
            return true;
        }
        if matches!(
            notice.kind,
            NoticeKind::QuitConfirm | NoticeKind::Permission
        ) && (code == key_code::LEFT || code == key_code::RIGHT || code == key_code::TAB)
        {
            if let Some(notice) = self.notice.as_mut() {
                notice.focus = 1 - notice.focus.min(1);
            }
            self.dirty = true;
            return true;
        }
        if code == key_code::ENTER || character == b' ' as u32 {
            self.notice_activate_focus(bus, event_addr);
        }
        true
    }

    /// Rows of the open launcher: recent apps first, then one section per
    /// category. A filter shows matching apps only, without section headers.
    fn launcher_rows(&self) -> Vec<LauncherRow> {
        let Some(launcher) = &self.launcher else {
            return Vec::new();
        };
        let query = launcher.query.as_slice();
        let recent_indices: Vec<usize> = self
            .recent
            .iter()
            .filter_map(|id| self.apps.iter().position(|app| &app.id == id))
            .collect();
        let matches = |app: &AppEntry| -> bool {
            contains_ignore_ascii_case(&app.name, query)
                || contains_ignore_ascii_case(&app.id, query)
        };
        if !query.is_empty() {
            let mut rows = Vec::new();
            for &index in &recent_indices {
                if matches(&self.apps[index]) {
                    rows.push(LauncherRow::App(index));
                }
            }
            for (index, app) in self.apps.iter().enumerate() {
                if matches(app) && !recent_indices.contains(&index) {
                    rows.push(LauncherRow::App(index));
                }
            }
            if rows.is_empty() {
                rows.push(LauncherRow::Empty);
            }
            return rows;
        }
        let mut rows = Vec::new();
        if !recent_indices.is_empty() {
            rows.push(LauncherRow::Header(b"Recent"));
            for index in recent_indices {
                rows.push(LauncherRow::App(index));
            }
        }
        for category in 0..CATEGORY_COUNT as u8 {
            let mut header = false;
            for (index, app) in self.apps.iter().enumerate() {
                if app.category == category {
                    if !header {
                        rows.push(LauncherRow::Header(CATEGORY_NAMES[category as usize]));
                        header = true;
                    }
                    rows.push(LauncherRow::App(index));
                }
            }
        }
        if rows.is_empty() {
            rows.push(LauncherRow::Empty);
        }
        rows
    }

    fn launcher_row_height(row: &LauncherRow) -> u32 {
        match row {
            LauncherRow::Header(_) => LAUNCHER_HEADER_H,
            _ => LAUNCHER_APP_ROW_H,
        }
    }

    /// Launcher box geometry: `(x, y, w, h, field_x, field_y, field_w, row_y, row_w, list_h)`.
    fn launcher_geom(
        &self,
        rows: &[LauncherRow],
    ) -> (i32, i32, u32, u32, i32, i32, u32, i32, u32, u32) {
        let w = LAUNCHER_W.min(self.screen_width.max(0));
        let x = ((self.screen_width - w) / 2).max(0);
        let total_h: u32 = rows.iter().map(Self::launcher_row_height).sum();
        let list_h = total_h.min(LAUNCHER_VISIBLE_H);
        let h = LAUNCHER_PAD + LAUNCHER_FIELD_H + LAUNCHER_PAD + list_h + LAUNCHER_PAD;
        let bar_y = self.screen_height - self.theme.taskbar_h as i32;
        let mut y = LAUNCHER_TOP;
        if y + h as i32 > bar_y {
            y = (bar_y - h as i32).max(0);
        }
        let inner_w = (w as u32).saturating_sub(2 * LAUNCHER_PAD);
        let field_x = x + LAUNCHER_PAD as i32;
        let field_y = y + LAUNCHER_PAD as i32;
        let row_y = field_y + LAUNCHER_FIELD_H as i32 + LAUNCHER_PAD as i32;
        (
            x, y, w as u32, h, field_x, field_y, inner_w, row_y, inner_w, list_h,
        )
    }

    /// Keep the selected app row inside the visible launcher list.
    fn ensure_launcher_visible(&mut self) {
        let rows = self.launcher_rows();
        let Some(launcher) = self.launcher.as_mut() else {
            return;
        };
        let app_rows: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| matches!(row, LauncherRow::App(_)))
            .map(|(index, _)| index)
            .collect();
        if app_rows.is_empty() {
            launcher.selected = 0;
            launcher.scroll = 0;
            return;
        }
        launcher.selected = launcher.selected.min(app_rows.len() - 1);
        let target = app_rows[launcher.selected];
        let row_h = |row: &LauncherRow| Self::launcher_row_height(row);
        let list_h = rows.iter().map(row_h).sum::<u32>().min(LAUNCHER_VISIBLE_H);
        if target < launcher.scroll {
            launcher.scroll = target;
        }
        while launcher.scroll < target {
            let used: u32 = rows[launcher.scroll..=target].iter().map(row_h).sum();
            if used <= list_h {
                break;
            }
            launcher.scroll += 1;
        }
    }

    /// Apply one key to the open launcher. Returns true (modal).
    fn handle_launcher_key(&mut self, event: u32, bus: &mut Bus, event_addr: u32) {
        if self.launcher.is_none() {
            return;
        }
        if event_flags(event) & key_flag::RELEASED != 0 {
            return;
        }
        let code = event_code(event);
        let character = event_character(event);
        let flags = event_flags(event);
        if code == key_code::ESCAPE {
            self.launcher = None;
            self.dirty = true;
            return;
        }
        if flags & (key_flag::CTRL | key_flag::ALT) != 0 {
            return;
        }
        if code == key_code::BACKSPACE {
            if let Some(launcher) = self.launcher.as_mut() {
                let end = launcher.query.len();
                let index = prev_char_boundary(&launcher.query, end);
                launcher.query.truncate(index);
                launcher.selected = 0;
                launcher.scroll = 0;
            }
            self.ensure_launcher_visible();
            self.dirty = true;
            return;
        }
        if code == key_code::UP || code == key_code::DOWN {
            let count = self
                .launcher_rows()
                .iter()
                .filter(|row| matches!(row, LauncherRow::App(_)))
                .count();
            if count > 0 {
                if let Some(launcher) = self.launcher.as_mut() {
                    if code == key_code::UP {
                        launcher.selected = launcher.selected.saturating_sub(1);
                    } else {
                        launcher.selected = (launcher.selected + 1).min(count - 1);
                    }
                }
                self.ensure_launcher_visible();
                self.dirty = true;
            }
            return;
        }
        if code == key_code::ENTER {
            let rows = self.launcher_rows();
            let app_rows: Vec<usize> = rows
                .iter()
                .filter_map(|row| match row {
                    LauncherRow::App(index) => Some(*index),
                    _ => None,
                })
                .collect();
            let selected = self
                .launcher
                .as_ref()
                .map(|launcher| launcher.selected)
                .unwrap_or(0);
            if let Some(&index) = app_rows.get(selected) {
                self.launcher = None;
                self.dirty = true;
                self.launch_app(index, bus, event_addr);
            }
            return;
        }
        if character != 0 && character != b' ' as u32 {
            let mut encoded = [0u8; 4];
            let len = encode_utf8(character, &mut encoded);
            if let Some(launcher) = self.launcher.as_mut() {
                if launcher.query.len() + len <= LAUNCHER_QUERY_MAX {
                    launcher.query.extend_from_slice(&encoded[..len]);
                    launcher.selected = 0;
                    launcher.scroll = 0;
                }
            }
            self.ensure_launcher_visible();
            self.dirty = true;
        } else if character == b' ' as u32 {
            if let Some(launcher) = self.launcher.as_mut() {
                if launcher.query.len() < LAUNCHER_QUERY_MAX {
                    launcher.query.push(b' ');
                    launcher.selected = 0;
                    launcher.scroll = 0;
                }
            }
            self.ensure_launcher_visible();
            self.dirty = true;
        }
    }

    /// Apply one left click while the launcher is open.
    fn handle_launcher_click(&mut self, mx: i32, my: i32, bus: &mut Bus, event_addr: u32) {
        let rows = self.launcher_rows();
        let (x, y, w, h, _field_x, _field_y, _field_w, row_y, row_w, list_h) =
            self.launcher_geom(&rows);
        if mx < x || mx >= x + w as i32 || my < y || my >= y + h as i32 {
            self.launcher = None;
            self.dirty = true;
            return;
        }
        let Some(launcher) = self.launcher.as_ref() else {
            return;
        };
        let mut cursor_y = row_y;
        let mut row_index = launcher.scroll;
        while row_index < rows.len() {
            let rh = Self::launcher_row_height(&rows[row_index]) as i32;
            if cursor_y + rh > row_y + list_h as i32 {
                break;
            }
            if my >= cursor_y
                && my < cursor_y + rh
                && mx >= x + LAUNCHER_PAD as i32
                && mx < x + LAUNCHER_PAD as i32 + row_w as i32
            {
                if let LauncherRow::App(index) = rows[row_index] {
                    self.launcher = None;
                    self.dirty = true;
                    self.launch_app(index, bus, event_addr);
                }
                return;
            }
            cursor_y += rh;
            row_index += 1;
        }
    }

    fn taskbar_apps_at(&self, mx: i32, my: i32) -> bool {
        let bar_y = self.screen_height - self.theme.taskbar_h as i32;
        my >= bar_y
            && my < bar_y + self.theme.taskbar_h as i32
            && mx >= TASKBAR_PAD
            && mx < TASKBAR_PAD + TASKBAR_APPS_W
    }

    fn taskbar_button_at(&self, mx: i32, my: i32) -> Option<usize> {
        let bar_y = self.screen_height - self.theme.taskbar_h as i32;
        if my < bar_y || my >= bar_y + self.theme.taskbar_h as i32 {
            return None;
        }
        let (windows, count) = self.ordered_windows();
        if count == 0 {
            return None;
        }
        let (start, width) = self.taskbar_start_and_width(count);
        for index in 0..count {
            let x = start + index as i32 * (width + TASKBAR_GAP);
            if mx >= x && mx < x + width {
                return Some(windows[index]);
            }
        }
        None
    }

    fn ordered_windows(&self) -> ([usize; MAX_WINDOWS], usize) {
        let mut list = [0usize; MAX_WINDOWS];
        let mut count = 0;
        for index in 0..MAX_WINDOWS {
            if self.windows[index].open {
                list[count] = index;
                count += 1;
            }
        }
        for index in 1..count {
            let mut cursor = index;
            while cursor > 0
                && self.windows[list[cursor - 1]].order > self.windows[list[cursor]].order
            {
                list.swap(cursor - 1, cursor);
                cursor -= 1;
            }
        }
        (list, count)
    }

    fn taskbar_start_and_width(&self, count: usize) -> (i32, i32) {
        let start = TASKBAR_PAD + TASKBAR_APPS_W + TASKBAR_GAP;
        let clock_x = self.screen_width - TASKBAR_PAD - CLOCK_WIDTH;
        let available = (clock_x - start - TASKBAR_PAD).max(0);
        let gaps = TASKBAR_GAP * count.saturating_sub(1) as i32;
        let width = if count == 0 {
            0
        } else {
            ((available - gaps).max(0) / count as i32).clamp(1, TASKBAR_BUTTON_MAX)
        };
        (start, width)
    }

    fn composite(&mut self, bus: &mut Bus, clock_minute: u32) {
        let mut list = List::new();
        list.begin(SCREEN_SURFACE);
        list.fill(
            0,
            0,
            self.screen_width as u32,
            self.screen_height as u32,
            self.theme.desktop,
        );

        let mut order = [0usize; MAX_WINDOWS];
        let mut count = 0;
        for index in 0..MAX_WINDOWS {
            if self.windows[index].open {
                order[count] = index;
                count += 1;
            }
        }
        for index in 1..count {
            let mut cursor = index;
            while cursor > 0 && self.windows[order[cursor - 1]].z > self.windows[order[cursor]].z {
                order.swap(cursor - 1, cursor);
                cursor -= 1;
            }
        }
        let open_menubar = self.menu.as_ref().and_then(|menu| match menu.source {
            MenuSource::Window { window, menu } => Some((window, menu)),
            MenuSource::Apps => None,
        });
        let pointer_top = self.top_window_at(self.prev_x, self.prev_y);
        let pointer_overlay =
            self.notice.is_some() || self.launcher.is_some() || self.menu.is_some();
        for &index in &order[..count] {
            let window = &self.windows[index];
            let focused = self.focused == window.handle;
            let close_state = if !pointer_overlay
                && pointer_top == Some(index)
                && !self.has_open_dialog(window.handle)
                && window.in_close_box(&self.theme, focused, self.prev_x, self.prev_y)
            {
                if self.prev_left {
                    CloseState::Press
                } else {
                    CloseState::Hover
                }
            } else {
                CloseState::Normal
            };
            draw_window(
                &mut list,
                window,
                focused,
                open_menubar,
                &self.lists,
                &self.scrolls,
                &self.text_areas,
                &self.terminals,
                &self.theme,
                &self.theme_art,
                close_state,
            );
        }
        for dialog in &self.dialogs {
            let layout = self.dialog_layout(dialog);
            draw_dialog(&mut list, dialog, &layout, &self.theme, &self.theme_art);
        }
        for dialog in &self.file_dialogs {
            let layout = self.file_dialog_layout(dialog);
            draw_file_dialog(&mut list, dialog, &layout, &self.theme, &self.theme_art);
        }
        self.draw_taskbar(&mut list, clock_minute);
        self.draw_menu(&mut list);
        self.draw_launcher(&mut list);
        self.draw_notice(&mut list);

        let words = list.finish();
        let status = bus.ui_submit_draw_list(&words);
        if status != draw::status::OK {
            eprintln!("ui: composite failed ({status})");
        } else {
            self.content_revision = bus.display().content_revision();
            self.unshown = true;
        }
    }

    fn draw_taskbar(&self, list: &mut List, clock_minute: u32) {
        let theme = self.theme;
        let bar_h = theme.taskbar_h;
        let width = self.screen_width;
        let bar_y = self.screen_height - bar_h as i32;
        list.fill(0, bar_y, width as u32, bar_h, theme.taskbar_bg);
        let apps_open = matches!(
            self.menu.as_ref().map(|menu| menu.source),
            Some(MenuSource::Apps)
        );
        let apps_background = if apps_open {
            theme.control_bg
        } else {
            theme.taskbar_button_bg
        };
        let apps_foreground = if apps_open {
            theme.control_fg
        } else {
            theme.taskbar_button_fg
        };
        list.fill(
            TASKBAR_PAD,
            bar_y,
            TASKBAR_APPS_W as u32,
            bar_h,
            apps_background,
        );
        list.text(TASKBAR_PAD + 4, bar_y, apps_foreground, b"seVer");

        let (windows, count) = self.ordered_windows();
        let (start, button_w) = self.taskbar_start_and_width(count);
        for index in 0..count {
            let window = &self.windows[windows[index]];
            let x = start + index as i32 * (button_w + TASKBAR_GAP);
            let focused = window.handle == self.focused;
            let background = if focused {
                theme.control_bg
            } else {
                theme.taskbar_button_bg
            };
            let foreground = if focused {
                theme.control_fg
            } else {
                theme.taskbar_button_fg
            };
            list.fill(x, bar_y, button_w as u32, bar_h, background);
            let text_x = if let Some(pixels) = self.window_app_icon(window) {
                if button_w >= 20 {
                    draw_icon(list, x + 2, bar_y, pixels);
                    x + 20
                } else {
                    x + 4
                }
            } else {
                x + 4
            };
            let max_cells = if x + button_w > text_x {
                ((x + button_w - text_x - 4) / 8) as usize
            } else {
                0
            };
            let title = truncate_utf8_cells(&window.title[..window.title_len], max_cells);
            if !title.is_empty() {
                list.text(text_x, bar_y, foreground, title);
            }
        }

        let clock = format_clock(clock_minute);
        list.text(
            width - TASKBAR_PAD - CLOCK_WIDTH,
            bar_y,
            theme.taskbar_fg,
            &clock,
        );
    }

    /// Icon pixels for a window task bar button, from its app index.
    fn window_app_icon(&self, window: &Window) -> Option<&[u8]> {
        let index = usize::try_from(window.app_index).ok()?;
        self.apps.get(index).and_then(|app| app.icon.as_deref())
    }

    fn draw_menu(&self, list: &mut List) {
        let Some(menu) = &self.menu else {
            return;
        };
        self.draw_menu_box(list, menu);
    }

    fn draw_menu_box(&self, list: &mut List, menu: &Menu) {
        if menu.w < 2 || menu.h < 2 {
            return;
        }
        list.fill(menu.x, menu.y, menu.w, menu.h, draw::gray(0));
        list.fill(
            menu.x + 1,
            menu.y + 1,
            menu.w - 2,
            menu.h - 2,
            draw::gray(15),
        );
        for (index, item) in menu.items.iter().enumerate() {
            let y = menu.y + 1 + index as i32 * MENU_ROW_H as i32;
            let hovered = menu.hover == Some(index);
            if hovered {
                list.fill(menu.x + 1, y, menu.w - 2, MENU_ROW_H, draw::gray(7));
            }
            let disabled = item.action.is_none() && item.submenu.is_empty();
            let foreground = if disabled {
                draw::gray(8)
            } else if hovered {
                draw::gray(14)
            } else {
                draw::gray(0)
            };
            let icon = self.menu_item_icon(item.action);
            let mut text_x = menu.x + 1 + MENU_PAD_X as i32;
            let mut reserved = 0u32;
            if let Some(pixels) = icon {
                draw_icon(list, text_x, y, pixels);
                text_x += MENU_ICON_W as i32;
                reserved += MENU_ICON_W;
            }
            let arrow = !item.submenu.is_empty();
            if arrow {
                reserved += MENU_ARROW_W;
            }
            let inner = menu.w.saturating_sub(2 + 2 * MENU_PAD_X + reserved);
            let max_cells = (inner / 8) as usize;
            let label = truncate_utf8_cells(&item.label, max_cells);
            if !label.is_empty() {
                list.text(text_x, y, foreground, label);
            }
            if arrow {
                let arrow_x = menu.x + menu.w as i32 - 1 - MENU_PAD_X as i32 - 8;
                list.text(arrow_x, y, foreground, b">");
            }
        }
        if let Some(submenu) = &menu.submenu {
            self.draw_menu_box(list, submenu);
        }
    }

    fn draw_launcher(&self, list: &mut List) {
        let Some(launcher) = &self.launcher else {
            return;
        };
        let rows = self.launcher_rows();
        let (x, y, w, h, field_x, field_y, field_w, row_y, row_w, list_h) =
            self.launcher_geom(&rows);
        list.fill(x, y, w, h, draw::gray(0));
        list.fill(x + 1, y + 1, w - 2, h - 2, draw::gray(15));
        list.fill(field_x, field_y, field_w, LAUNCHER_FIELD_H, draw::gray(15));
        list.fill(field_x, field_y, field_w, 1, draw::gray(8));
        list.fill(
            field_x,
            field_y + LAUNCHER_FIELD_H as i32 - 1,
            field_w,
            1,
            draw::gray(8),
        );
        list.fill(field_x, field_y, 1, LAUNCHER_FIELD_H, draw::gray(8));
        list.fill(
            field_x + field_w as i32 - 1,
            field_y,
            1,
            LAUNCHER_FIELD_H,
            draw::gray(8),
        );
        let field_cells = (field_w.saturating_sub(8) / 8) as usize;
        if launcher.query.is_empty() {
            list.text(field_x + 4, field_y + 2, draw::gray(8), b"Type to filter");
        } else {
            let shown = truncate_utf8_cells(&launcher.query, field_cells);
            list.text(field_x + 4, field_y + 2, draw::gray(0), shown);
        }
        let app_rows: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| matches!(row, LauncherRow::App(_)))
            .map(|(index, _)| index)
            .collect();
        let selected_row = if app_rows.is_empty() {
            None
        } else {
            app_rows
                .get(launcher.selected.min(app_rows.len() - 1))
                .copied()
        };
        let mut cursor_y = row_y;
        for (index, row) in rows.iter().enumerate().skip(launcher.scroll) {
            let rh = Self::launcher_row_height(row) as i32;
            if cursor_y + rh > row_y + list_h as i32 {
                break;
            }
            match row {
                LauncherRow::Header(label) => {
                    let cells = (row_w.saturating_sub(8) / 8) as usize;
                    let shown = truncate_utf8_cells(label, cells);
                    list.text(x + LAUNCHER_PAD as i32 + 4, cursor_y, draw::gray(8), shown);
                }
                LauncherRow::App(app_index) => {
                    let selected = selected_row == Some(index);
                    if selected {
                        list.fill(
                            x + LAUNCHER_PAD as i32,
                            cursor_y,
                            row_w,
                            rh as u32,
                            draw::gray(7),
                        );
                    }
                    let foreground = if selected {
                        draw::gray(14)
                    } else {
                        draw::gray(0)
                    };
                    let mut text_x = x + LAUNCHER_PAD as i32 + 4;
                    let mut reserved = 0u32;
                    if let Some(pixels) = self.apps[*app_index].icon.as_deref() {
                        draw_icon(list, text_x, cursor_y + 2, pixels);
                        text_x += 16;
                        reserved += 16;
                    }
                    let label = self.app_label(*app_index);
                    let cells = (row_w.saturating_sub(8 + reserved) / 8) as usize;
                    let shown = truncate_utf8_cells(&label, cells);
                    list.text(text_x, cursor_y + 2, foreground, shown);
                }
                LauncherRow::Empty => {
                    let shown: &[u8] = if launcher.query.is_empty() {
                        b"No apps"
                    } else {
                        b"No matches"
                    };
                    list.text(
                        x + LAUNCHER_PAD as i32 + 4,
                        cursor_y + 2,
                        draw::gray(8),
                        shown,
                    );
                }
            }
            cursor_y += rh;
        }
    }

    /// Message text of the open permission prompt.
    fn perm_prompt_message(&self) -> Vec<u8> {
        let Some(pending) = &self.pending_perm else {
            return Vec::new();
        };
        format!(
            "{}
{} asks for:\n{}\nAllow or deny?",
            pending.app_name,
            String::from_utf8_lossy(&pending.app_id),
            crate::perm::names(pending.requested)
        )
        .into_bytes()
    }

    fn draw_notice(&self, list: &mut List) {
        let Some(notice) = &self.notice else {
            return;
        };
        let (x, y, w, h) = self.notice_rect();
        list.fill(x, y, w, h, draw::gray(0));
        list.fill(x + 1, y + 1, w - 2, h - 2, draw::gray(15));
        let (title, message): (&[u8], Vec<u8>) = match notice.kind {
            NoticeKind::About => (
                b"About seVer",
                concat!(
                    "seVer ",
                    env!("CARGO_PKG_VERSION"),
                    "\nA small RISC-V desktop."
                )
                .as_bytes()
                .to_vec(),
            ),
            NoticeKind::QuitConfirm => (
                b"Quit seVer",
                b"Quit seVer? Apps with unsaved work may ask to save.".to_vec(),
            ),
            NoticeKind::Permission => (b"Permission request", self.perm_prompt_message()),
        };
        list.text(x + NOTICE_PAD as i32, y + 8, draw::gray(0), title);
        let max_cells = (w.saturating_sub(2 * NOTICE_PAD) / 8) as usize;
        let mut line_y = y + 8 + 16;
        for paragraph in message.split(|&byte| byte == b'\n') {
            let lines = wrap_text(paragraph, max_cells);
            for line in lines {
                list.text(x + NOTICE_PAD as i32, line_y, draw::gray(0), &line);
                line_y += 16;
            }
        }
        let labels: &[&[u8]] = match notice.kind {
            NoticeKind::About => &[b"OK"],
            NoticeKind::QuitConfirm => &[b"Yes", b"No"],
            NoticeKind::Permission => &[b"Allow", b"Deny"],
        };
        for (index, (bx, by, bw, bh)) in self.notice_button_rects().into_iter().enumerate() {
            let focused = notice.focus == index;
            let background = if focused {
                draw::gray(0)
            } else {
                draw::gray(15)
            };
            let foreground = if focused {
                draw::gray(15)
            } else {
                draw::gray(0)
            };
            list.fill(bx, by, bw, bh, draw::gray(0));
            list.fill(bx + 1, by + 1, bw - 2, bh - 2, background);
            let label = labels.get(index).copied().unwrap_or(b"");
            let cells = text_cells(label);
            let text_x = bx + ((bw as usize).saturating_sub(cells * 8) / 2) as i32;
            list.text(text_x, by + 2, foreground, label);
        }
    }
}

/// Draw one 16x16 app icon with its 128 pixel bytes (two 4-bit levels per
/// byte, high nibble first). Same-level pixels in a row become one fill.
fn draw_icon(list: &mut List, x: i32, y: i32, pixels: &[u8]) {
    if pixels.len() < 128 {
        return;
    }
    for row in 0..16i32 {
        let mut col = 0usize;
        while col < 16 {
            let mut run = 0usize;
            let mut level = 0u8;
            while col + run < 16 {
                let current = col + run;
                let byte = pixels[row as usize * 8 + current / 2];
                let value = if current % 2 == 0 {
                    byte >> 4
                } else {
                    byte & 0x0f
                };
                if run == 0 {
                    level = value;
                } else if value != level {
                    break;
                }
                run += 1;
            }
            list.fill(x + col as i32, y + row, run as u32, 1, draw::gray(level));
            col += run.max(1);
        }
    }
}

/// Split text into lines of at most `max_cells` cells at space boundaries.
fn wrap_text(text: &[u8], max_cells: usize) -> Vec<Vec<u8>> {
    let max_cells = max_cells.max(1);
    let mut lines = Vec::new();
    let mut line: Vec<u8> = Vec::new();
    for word in text.split(|&byte| byte == b' ') {
        if word.is_empty() {
            continue;
        }
        let extra = if line.is_empty() { 0 } else { 1 };
        if !line.is_empty() && text_cells(&line) + extra + text_cells(word) > max_cells {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(b' ');
        }
        line.extend_from_slice(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// Encode one Unicode code point as UTF-8. Returns the byte count.
fn encode_utf8(code: u32, out: &mut [u8; 4]) -> usize {
    if code < 0x80 {
        out[0] = code as u8;
        1
    } else if code < 0x800 {
        out[0] = (0xc0 | (code >> 6)) as u8;
        out[1] = (0x80 | (code & 0x3f)) as u8;
        2
    } else if code < 0x10000 {
        out[0] = (0xe0 | (code >> 12)) as u8;
        out[1] = (0x80 | ((code >> 6) & 0x3f)) as u8;
        out[2] = (0x80 | (code & 0x3f)) as u8;
        3
    } else {
        out[0] = (0xf0 | (code >> 18)) as u8;
        out[1] = (0x80 | ((code >> 12) & 0x3f)) as u8;
        out[2] = (0x80 | ((code >> 6) & 0x3f)) as u8;
        out[3] = (0x80 | (code & 0x3f)) as u8;
        4
    }
}

fn prev_char_boundary(text: &[u8], mut index: usize) -> usize {
    if index == 0 {
        return 0;
    }
    index -= 1;
    while index > 0 && (text[index] & 0xc0) == 0x80 {
        index -= 1;
    }
    index
}

fn next_char_boundary(text: &[u8], mut index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    index += 1;
    while index < text.len() && (text[index] & 0xc0) == 0x80 {
        index += 1;
    }
    index
}

/// Width of UTF-8 text in 8-pixel cells, using the Unifont glyph widths.
fn text_cells(bytes: &[u8]) -> usize {
    sver_vm::text_cells(bytes)
}

/// Next 8-column tab stop after `col`.
fn tab_stop(col: usize) -> usize {
    (col / 8 + 1) * 8
}

/// Width in cells of text with tabs expanded to the next 8-column stop.
fn text_cells_tab(bytes: &[u8]) -> usize {
    text_cells_tab_from(bytes, 0)
}

/// End column of text starting at `start_col`, with tabs expanded.
fn text_cells_tab_from(bytes: &[u8], start_col: usize) -> usize {
    let mut col = start_col;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\t' {
            col = tab_stop(col);
            index += 1;
        } else {
            let next = next_char_boundary(bytes, index);
            col += text_cells(&bytes[index..next]);
            index = next;
        }
    }
    col
}

/// Expand tabs to spaces for drawing. `start_col` is the column of the first
/// byte and `max_cells` the number of cells to fill.
fn expand_tabs(bytes: &[u8], start_col: usize, max_cells: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut col = start_col;
    let mut produced = 0usize;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\t' {
            let width = tab_stop(col) - col;
            let take = width.min(max_cells.saturating_sub(produced));
            out.extend(std::iter::repeat_n(b' ', take));
            col += width;
            produced += width;
            index += 1;
            if produced >= max_cells {
                break;
            }
            continue;
        }
        let next = next_char_boundary(bytes, index);
        let width = text_cells(&bytes[index..next]);
        if produced + width > max_cells {
            break;
        }
        out.extend_from_slice(&bytes[index..next]);
        col += width;
        produced += width;
        index = next;
    }
    out
}

/// Byte index for a click at `target_cells` in text with tabs, from column 0.
fn caret_at_cells_tab(bytes: &[u8], target_cells: usize) -> usize {
    let mut index = 0;
    let mut cells = 0;
    while index < bytes.len() {
        if bytes[index] == b'\t' {
            if target_cells <= cells {
                return index;
            }
            let next = tab_stop(cells);
            if target_cells < next {
                return index + 1;
            }
            cells = next;
            index += 1;
            continue;
        }
        let next = next_char_boundary(bytes, index);
        let width = text_cells(&bytes[index..next]);
        if target_cells <= cells {
            return index;
        }
        if target_cells < cells + width {
            return next;
        }
        cells += width;
        index = next;
    }
    bytes.len()
}

/// The longest prefix of `bytes` that fits in `max_cells` cells.
fn truncate_utf8_cells(bytes: &[u8], max_cells: usize) -> &[u8] {
    let mut index = 0;
    let mut cells = 0;
    while index < bytes.len() {
        let next = next_char_boundary(bytes, index);
        let width = text_cells(&bytes[index..next]);
        if cells + width > max_cells {
            break;
        }
        cells += width;
        index = next;
    }
    &bytes[..index]
}

/// Byte index for a click at `target_cells` in `bytes`.
fn caret_at_cells(bytes: &[u8], target_cells: usize) -> usize {
    let mut index = 0;
    let mut cells = 0;
    while index < bytes.len() {
        let next = next_char_boundary(bytes, index);
        let width = text_cells(&bytes[index..next]);
        if target_cells <= cells {
            return index;
        }
        if target_cells < cells + width {
            return next;
        }
        cells += width;
        index = next;
    }
    bytes.len()
}

/// First visible byte index and its cell offset for a text field scrolled to
/// keep `caret` inside `cols` cells. The caret stays at most at cell `cols-1`.
fn field_view(value: &[u8], caret: usize, cols: usize) -> (usize, usize) {
    let caret = caret.min(value.len());
    let caret_cell = text_cells_tab(&value[..caret]);
    let target = if cols == 0 || caret_cell < cols {
        0
    } else {
        caret_cell + 1 - cols
    };
    let mut index = 0;
    let mut cells = 0;
    while index < value.len() && cells < target {
        if value[index] == b'\t' {
            cells = tab_stop(cells);
            index += 1;
            continue;
        }
        let next = next_char_boundary(value, index);
        cells += text_cells(&value[index..next]);
        index = next;
    }
    (index, cells)
}

/// Visible cell columns of a single-line text field.
fn text_field_cols(w: u32) -> usize {
    (w.saturating_sub(8) / 8) as usize
}

fn find_list(lists: &[ListItems], window: u32, control: u32) -> Option<&ListItems> {
    lists
        .iter()
        .find(|list| list.window == window && list.control == control)
}

/// Number of list rows that fit in a control of height `h`.
fn list_visible_rows(h: u32) -> usize {
    (h.saturating_sub(2) / LIST_ROW_H).max(1) as usize
}

/// Height in pixels of the inside of a scroll area control.
fn scroll_view_h(h: u32) -> u32 {
    h.saturating_sub(2)
}

/// Scrollbar geometry inside a control, relative to the control's top-left
/// corner. Has an up button, a track with a thumb and a down button.
struct ScrollGeom {
    up_y: i32,
    track_y: i32,
    track_h: u32,
    thumb_y: i32,
    thumb_h: u32,
    down_y: i32,
    /// Rows for a list, or pixels for a scroll area, that fit in the view.
    visible: u32,
    /// Largest valid scroll position.
    max_top: u32,
}

fn scroll_geom(h: u32, total: u32, visible: u32, top: u32) -> Option<ScrollGeom> {
    if h <= 2 || visible == 0 || total <= visible {
        return None;
    }
    let inner_h = h - 2;
    if inner_h < 2 * SCROLLBAR_BTN_H + 4 {
        return None;
    }
    let up_y = 1;
    let track_y = 1 + SCROLLBAR_BTN_H as i32;
    let track_h = inner_h - 2 * SCROLLBAR_BTN_H;
    let down_y = 1 + inner_h as i32 - SCROLLBAR_BTN_H as i32;
    let max_top = total - visible;
    let min_thumb = SCROLLBAR_MIN_THUMB.min(track_h) as u64;
    let thumb_h = ((track_h as u64 * visible as u64) / total as u64)
        .max(min_thumb)
        .min(track_h as u64) as u32;
    let track_range = track_h - thumb_h;
    let top = top.min(max_top);
    let thumb_y = if max_top > 0 {
        track_y + ((track_range as u64 * top as u64) / max_top as u64) as i32
    } else {
        track_y
    };
    Some(ScrollGeom {
        up_y,
        track_y,
        track_h,
        thumb_y,
        thumb_h,
        down_y,
        visible,
        max_top,
    })
}

fn list_scrollbar(control: &Control, list: &ListItems) -> Option<ScrollGeom> {
    let visible = list_visible_rows(control.h) as u32;
    let total = list.items.len() as u32;
    scroll_geom(control.h, total, visible, list.top as u32)
}

fn scroll_area_scrollbar(control: &Control, state: &ScrollAreaState) -> Option<ScrollGeom> {
    scroll_geom(
        control.h,
        state.content_h,
        scroll_view_h(control.h),
        state.top,
    )
}

fn find_scroll(scrolls: &[ScrollAreaState], window: u32, control: u32) -> Option<&ScrollAreaState> {
    scrolls
        .iter()
        .find(|state| state.window == window && state.control == control)
}

fn find_text_area(
    text_areas: &[TextAreaState],
    window: u32,
    control: u32,
) -> Option<&TextAreaState> {
    text_areas
        .iter()
        .find(|area| area.window == window && area.control == control)
}

fn find_terminal(terminals: &[TerminalState], window: u32, control: u32) -> Option<&TerminalState> {
    terminals
        .iter()
        .find(|terminal| terminal.window == window && terminal.control == control)
}

fn ensure_terminal(terminals: &mut Vec<TerminalState>, window: u32, control: u32) -> usize {
    match terminals
        .iter()
        .position(|terminal| terminal.window == window && terminal.control == control)
    {
        Some(pos) => pos,
        None => {
            terminals.push(TerminalState::new(window, control));
            terminals.len() - 1
        }
    }
}

/// True when terminal output text is valid UTF-8 with no NUL and no control
/// characters other than newline and tab.
fn terminal_text_valid(text: &[u8]) -> bool {
    match std::str::from_utf8(text) {
        Ok(value) => value
            .chars()
            .all(|c| !c.is_control() || c == '\n' || c == '\t'),
        Err(_) => false,
    }
}

/// Drop the oldest whole lines of terminal output until it fits
/// `TERMINAL_TEXT_MAX`. A single longer line keeps its newest bytes at a
/// UTF-8 boundary. A selection that reaches dropped text is cleared.
fn terminal_trim_output(terminal: &mut TerminalState) {
    if terminal.output.len() <= TERMINAL_TEXT_MAX {
        return;
    }
    let mut drop = 0usize;
    while terminal.output.len() - drop > TERMINAL_TEXT_MAX {
        match terminal.output[drop..]
            .iter()
            .position(|&byte| byte == b'\n')
        {
            Some(pos) => drop += pos + 1,
            None => {
                let excess = terminal.output.len() - drop - TERMINAL_TEXT_MAX;
                let mut cut = drop + excess;
                while cut < terminal.output.len() && (terminal.output[cut] & 0xc0) == 0x80 {
                    cut += 1;
                }
                drop = cut;
                break;
            }
        }
    }
    if drop == 0 {
        return;
    }
    let selection = if terminal.has_selection() {
        Some(terminal.selection())
    } else {
        None
    };
    terminal.output.drain(..drop);
    match selection {
        Some((start, _)) if start < drop => terminal.clear_selection(),
        Some(_) => {
            terminal.anchor -= drop;
            terminal.sel_caret -= drop;
        }
        None => terminal.clear_selection(),
    }
}

/// Keep the terminal scroll position valid. The view follows the bottom when
/// `follow` is set.
fn adjust_terminal_scroll(terminal: &mut TerminalState, rows: usize, cols: usize) {
    let combined = terminal.combined();
    let lines = text_area_line_count(&combined, cols);
    let max_top = lines.saturating_sub(rows);
    if terminal.follow {
        terminal.top_line = max_top;
    } else if terminal.top_line > max_top {
        terminal.top_line = max_top;
    }
}

fn terminal_scrollbar(control: &Control, terminal: &TerminalState) -> Option<ScrollGeom> {
    let cols = text_area_cols(control.w);
    let combined = terminal.combined();
    scroll_geom(
        control.h,
        text_area_line_count(&combined, cols) as u32,
        text_area_rows(control.h) as u32,
        terminal.top_line as u32,
    )
}

/// Apply one `TERMINAL_WRITE` request to a terminal.
fn terminal_apply_write(
    terminal: &mut TerminalState,
    text: &[u8],
    mode: u32,
    rows: usize,
    cols: usize,
) {
    let clear = mode & terminal_mode::CLEAR != 0;
    if clear {
        terminal.output.clear();
        terminal.input.clear();
        terminal.caret = 0;
        terminal.pending = None;
        terminal.history_pos = None;
        terminal.draft.clear();
        terminal.anchor = 0;
        terminal.sel_caret = 0;
        terminal.top_line = 0;
        terminal.follow = true;
    }
    if text.is_empty() {
        if clear {
            adjust_terminal_scroll(terminal, rows, cols);
        }
        return;
    }
    let selection = if terminal.has_selection() {
        Some(terminal.selection())
    } else {
        None
    };
    let old_output_len = terminal.output.len();
    terminal.output.extend_from_slice(text);
    if let Some((start, _)) = selection {
        if start >= old_output_len {
            terminal.anchor += text.len();
            terminal.sel_caret += text.len();
        }
    }
    terminal_trim_output(terminal);
    adjust_terminal_scroll(terminal, rows, cols);
}

/// Combined byte index for a click at `client_x`, `client_y` in a terminal.
fn terminal_caret_at(
    terminal: &TerminalState,
    control: &Control,
    client_x: i32,
    client_y: i32,
) -> usize {
    let cols = text_area_cols(control.w);
    let combined = terminal.combined();
    let rows = text_area_display_rows(&combined, cols);
    let rel_y = client_y - (control.y + 1);
    let row = if rel_y < 0 {
        0
    } else {
        (rel_y / TEXT_AREA_ROW_H as i32) as usize
    };
    let target = terminal.top_line + row;
    let (start, end) = rows
        .get(target)
        .copied()
        .unwrap_or((combined.len(), combined.len()));
    let clicked = ((client_x - (control.x + 1 + TEXT_AREA_PAD as i32)) / 8).max(0) as usize;
    start + caret_at_cells_tab(&combined[start..end], clicked)
}

/// Insert bytes at the terminal input caret. Returns false when the line has
/// no room.
fn terminal_insert(terminal: &mut TerminalState, bytes: &[u8]) -> bool {
    if terminal.input.len() + bytes.len() > TERMINAL_LINE_MAX {
        return false;
    }
    let caret = terminal.caret.min(terminal.input.len());
    terminal.input.splice(caret..caret, bytes.iter().copied());
    terminal.caret = caret + bytes.len();
    true
}

/// Delete a selection that is entirely inside the input line. Clears any
/// other selection. Returns true when input bytes were deleted.
fn terminal_take_input_selection(terminal: &mut TerminalState) -> bool {
    if !terminal.has_selection() {
        return false;
    }
    let out_len = terminal.output.len();
    let (start, end) = terminal.selection();
    if start >= out_len && end > start {
        terminal.input.drain(start - out_len..end - out_len);
        terminal.caret = start - out_len;
        terminal.clear_selection();
        true
    } else {
        terminal.clear_selection();
        false
    }
}

fn terminal_history_up(terminal: &mut TerminalState) {
    if terminal.history.is_empty() {
        return;
    }
    let pos = match terminal.history_pos {
        None => {
            terminal.draft = terminal.input.clone();
            terminal.history.len() - 1
        }
        Some(pos) => pos.saturating_sub(1),
    };
    terminal.history_pos = Some(pos);
    terminal.input = terminal.history[pos].clone();
    terminal.caret = terminal.input.len();
    terminal.clear_selection();
}

fn terminal_history_down(terminal: &mut TerminalState) {
    let Some(pos) = terminal.history_pos else {
        return;
    };
    if pos + 1 < terminal.history.len() {
        terminal.history_pos = Some(pos + 1);
        terminal.input = terminal.history[pos + 1].clone();
    } else {
        terminal.history_pos = None;
        terminal.input = terminal.draft.clone();
    }
    terminal.caret = terminal.input.len();
    terminal.clear_selection();
}

/// Commit the input line to the output and history. Returns false while a
/// pending line waits for the app.
fn terminal_commit(terminal: &mut TerminalState, rows: usize, cols: usize) -> bool {
    if terminal.pending.is_some() {
        return false;
    }
    let line = terminal.input.clone();
    terminal.output.extend_from_slice(&terminal.input);
    terminal.output.push(b'\n');
    if !line.is_empty() {
        terminal.history.push(line.clone());
        if terminal.history.len() > TERMINAL_HISTORY_MAX {
            let extra = terminal.history.len() - TERMINAL_HISTORY_MAX;
            terminal.history.drain(..extra);
        }
    }
    terminal.pending = Some(line);
    terminal.input.clear();
    terminal.caret = 0;
    terminal.anchor = terminal.output.len();
    terminal.sel_caret = terminal.anchor;
    terminal.history_pos = None;
    terminal.draft.clear();
    terminal.follow = true;
    terminal_trim_output(terminal);
    adjust_terminal_scroll(terminal, rows, cols);
    true
}

/// Visible text columns of a text area control. The right edge always
/// reserves room for the scrollbar so text does not reflow.
fn text_area_cols(w: u32) -> usize {
    (w.saturating_sub(2 + 2 * TEXT_AREA_PAD + SCROLLBAR_W) / 8).max(1) as usize
}

/// Display rows of text area text after soft wrap at `cols` cells. Each row is
/// a byte range without the line break. Empty text has one empty row.
fn text_area_display_rows(text: &[u8], cols: usize) -> Vec<(usize, usize)> {
    let cols = cols.max(1);
    let mut rows = Vec::new();
    let mut line_start = 0usize;
    loop {
        let line_end = match text[line_start..].iter().position(|&byte| byte == b'\n') {
            Some(offset) => line_start + offset,
            None => text.len(),
        };
        let mut row_start = line_start;
        let mut cells = 0usize;
        let mut index = line_start;
        while index < line_end {
            let next = next_char_boundary(&text[..line_end], index);
            let width = if text[index] == b'\t' {
                tab_stop(cells) - cells
            } else {
                text_cells(&text[index..next])
            };
            if index > row_start && cells + width > cols {
                rows.push((row_start, index));
                row_start = index;
                cells = 0;
                continue;
            }
            cells += width;
            index = next;
        }
        rows.push((row_start, line_end));
        if line_end >= text.len() {
            break;
        }
        line_start = line_end + 1;
    }
    rows
}

/// Number of display rows in text area text after soft wrap.
fn text_area_line_count(text: &[u8], cols: usize) -> usize {
    text_area_display_rows(text, cols).len()
}

fn text_area_scrollbar(control: &Control, area: &TextAreaState) -> Option<ScrollGeom> {
    let cols = text_area_cols(control.w);
    scroll_geom(
        control.h,
        text_area_line_count(&area.text, cols) as u32,
        text_area_rows(control.h) as u32,
        area.top_line as u32,
    )
}

/// Visible text rows of a text area control.
fn text_area_rows(h: u32) -> usize {
    (h.saturating_sub(2) / TEXT_AREA_ROW_H).max(1) as usize
}

fn text_area_line_start(text: &[u8], pos: usize) -> usize {
    let mut start = pos.min(text.len());
    while start > 0 && text[start - 1] != b'\n' {
        start -= 1;
    }
    start
}

fn text_area_line_end(text: &[u8], pos: usize) -> usize {
    let mut end = pos.min(text.len());
    while end < text.len() && text[end] != b'\n' {
        end += 1;
    }
    end
}

/// Display row and column of a caret after soft wrap at `cols` cells.
fn text_area_caret_row_col(text: &[u8], caret: usize, cols: usize) -> (usize, usize) {
    let caret = caret.min(text.len());
    let rows = text_area_display_rows(text, cols);
    for (index, &(start, end)) in rows.iter().enumerate() {
        if caret < start {
            return (index, 0);
        }
        let continues = rows.get(index + 1).is_some_and(|&(next_start, _)| {
            next_start == end && end < text.len() && text[end] != b'\n'
        });
        if caret < end || (caret == end && !continues) {
            return (index, text_cells_tab(&text[start..caret]));
        }
    }
    let last = rows.len().saturating_sub(1);
    let start = rows.get(last).map(|row| row.0).unwrap_or(0);
    (last, text_cells_tab(&text[start..caret]))
}

/// Keep the caret row inside the visible rows of the text area and keep
/// the top row inside the text.
fn adjust_text_area_scroll(area: &mut TextAreaState, rows: usize, cols: usize) {
    let (row, _) = text_area_caret_row_col(&area.text, area.caret, cols);
    if row < area.top_line {
        area.top_line = row;
    }
    if rows > 0 && row >= area.top_line + rows {
        area.top_line = row + 1 - rows;
    }
    let max_top = text_area_line_count(&area.text, cols).saturating_sub(rows);
    if area.top_line > max_top {
        area.top_line = max_top;
    }
}

/// Insert bytes at the caret and move the caret after them. Returns false
/// when the text area has no room.
fn text_area_insert(area: &mut TextAreaState, bytes: &[u8], rows: usize, cols: usize) -> bool {
    if area.text.len() + bytes.len() > TEXT_AREA_TEXT_MAX {
        return false;
    }
    let caret = area.caret.min(area.text.len());
    area.text.splice(caret..caret, bytes.iter().copied());
    area.caret = caret + bytes.len();
    adjust_text_area_scroll(area, rows, cols);
    true
}

/// Start and end byte index of the selection in `text`. Both ends are
/// clamped to the text length. An empty range means there is no selection.
fn text_selection(text: &[u8], anchor: usize, caret: usize) -> (usize, usize) {
    let a = anchor.min(text.len());
    let b = caret.min(text.len());
    (a.min(b), a.max(b))
}

/// Replace the selected text area text with `bytes` and move the caret after
/// them. Returns false when the text area has no room.
fn text_area_replace_with(
    area: &mut TextAreaState,
    bytes: &[u8],
    rows: usize,
    cols: usize,
) -> bool {
    let (start, end) = text_selection(&area.text, area.anchor, area.caret);
    if area.text.len() - (end - start) + bytes.len() > TEXT_AREA_TEXT_MAX {
        return false;
    }
    if end > start {
        area.text.drain(start..end);
        area.caret = start;
    }
    area.anchor = area.caret;
    let inserted = text_area_insert(area, bytes, rows, cols);
    if inserted {
        area.anchor = area.caret;
    }
    inserted
}

/// Delete the selected text area text. Returns false when nothing is selected.
fn text_area_delete_selection(area: &mut TextAreaState, rows: usize, cols: usize) -> bool {
    let (start, end) = text_selection(&area.text, area.anchor, area.caret);
    if end <= start {
        return false;
    }
    area.text.drain(start..end);
    area.caret = start;
    area.anchor = start;
    adjust_text_area_scroll(area, rows, cols);
    true
}

/// Clipboard text for a single-line text field: line breaks become spaces,
/// tabs stay tabs, and other control characters are dropped.
fn clean_single_line_paste(text: &str) -> Vec<u8> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Vec::new();
    for ch in normalized.chars() {
        match ch {
            '\n' => out.push(b' '),
            '\t' => out.push(b'\t'),
            c if c.is_control() => {}
            c => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    out
}

/// Clipboard text for a multi-line text area: line breaks become `\n`, tabs
/// stay tabs, and other control characters are dropped.
fn clean_multi_line_paste(text: &str) -> Vec<u8> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Vec::new();
    for ch in normalized.chars() {
        match ch {
            '\n' => out.push(b'\n'),
            '\t' => out.push(b'\t'),
            c if c.is_control() => {}
            c => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    out
}

/// Caret byte index for a click at `client_x` in a text field.
fn text_field_caret_at(control: &Control, client_x: i32, cols: usize) -> usize {
    let padding = 4i32;
    let value = &control.value[..control.value_len];
    let caret = control.caret.min(value.len());
    let (_, start_cell) = field_view(value, caret, cols);
    let clicked = ((client_x - (control.x + padding)) / 8).max(0) as usize;
    caret_at_cells_tab(value, start_cell.saturating_add(clicked))
}

/// Caret byte index for a click at `client_x`, `client_y` in a text area.
fn text_area_caret_at(
    area: &TextAreaState,
    control: &Control,
    client_x: i32,
    client_y: i32,
) -> usize {
    let cols = text_area_cols(control.w);
    let rel_y = client_y - (control.y + 1);
    let row = if rel_y < 0 {
        0
    } else {
        (rel_y / TEXT_AREA_ROW_H as i32) as usize
    };
    let text = &area.text;
    let rows = text_area_display_rows(text, cols);
    let target = area.top_line + row;
    let (start, end) = rows
        .get(target)
        .copied()
        .unwrap_or((text.len(), text.len()));
    let clicked = ((client_x - (control.x + 1 + TEXT_AREA_PAD as i32)) / 8).max(0) as usize;
    start + caret_at_cells_tab(&text[start..end], clicked)
}

/// Move the caret one display row up or down and keep its column if the
/// target row is long enough.
fn text_area_move_vertical(area: &mut TextAreaState, down: bool, cols: usize) {
    let rows = text_area_display_rows(&area.text, cols);
    let (current, column) = text_area_caret_row_col(&area.text, area.caret, cols);
    let target = if down {
        current + 1
    } else {
        if current == 0 {
            return;
        }
        current - 1
    };
    let Some(&(start, end)) = rows.get(target) else {
        return;
    };
    let offset = caret_at_cells_tab(&area.text[start..end], column);
    area.caret = start + offset;
}

/// Move a list's scroll position so the selected item stays visible.
fn adjust_list_scroll(list: &mut ListItems, visible: usize) {
    if list.selected < list.top {
        list.top = list.selected;
    }
    if visible > 0 && list.selected >= list.top + visible {
        list.top = list.selected + 1 - visible;
    }
    let max_top = list.items.len().saturating_sub(visible);
    if list.top > max_top {
        list.top = max_top;
    }
}

fn find_control(window: &Window, id: u32) -> Option<usize> {
    (0..CONTROL_MAX).find(|&slot| {
        let control = &window.controls[slot];
        control.used && control.id == id
    })
}

fn free_control(window: &Window) -> Option<usize> {
    (0..CONTROL_MAX).find(|&slot| !window.controls[slot].used)
}

fn is_container(kind: u32) -> bool {
    kind == control_kind::ROW || kind == control_kind::COLUMN
}

/// True when a control of `kind` with `flags` can take keyboard focus.
fn control_focusable(kind: u32, flags: u32) -> bool {
    if flags & control_flag::NO_FOCUS != 0 {
        return false;
    }
    kind == control_kind::BUTTON
        || kind == control_kind::TEXT_FIELD
        || kind == control_kind::LIST
        || kind == control_kind::SCROLL_AREA
        || kind == control_kind::TEXT_AREA
        || kind == control_kind::CHECKBOX
        || kind == control_kind::RADIO
        || kind == control_kind::SLIDER
        || kind == control_kind::TERMINAL
}

/// Check the parent rules for control `id`. The parent must be an existing
/// row or column in the same window, cannot be `id`, and must not form a
/// cycle. A control with children cannot change to a non-container kind.
fn parent_allowed(window: &Window, id: u32, kind: u32, parent: u32) -> bool {
    if parent > CONTROL_ID_MAX {
        return false;
    }
    if !is_container(kind)
        && (0..CONTROL_MAX).any(|slot| {
            let control = &window.controls[slot];
            control.used && control.parent == id && control.id != id
        })
    {
        return false;
    }
    if parent == 0 {
        return true;
    }
    if parent == id {
        return false;
    }
    let mut current = parent;
    for _ in 0..=CONTROL_MAX {
        if current == id {
            return false;
        }
        if current == 0 {
            return true;
        }
        let Some(slot) = find_control(window, current) else {
            return false;
        };
        let control = &window.controls[slot];
        if current == parent && !is_container(control.kind) {
            return false;
        }
        current = control.parent;
    }
    false
}

/// Apply anchor bits to free controls after a client size change from
/// `old_cw` x `old_ch` to `new_cw` x `new_ch`. Children of containers and
/// controls with anchors 0 keep their rectangles. Stretched widths and heights
/// stay at least 1; moved controls do not cross the top or left edge.
fn apply_anchors(window: &mut Window, old_cw: u32, old_ch: u32, new_cw: u32, new_ch: u32) {
    let dx = new_cw as i32 - old_cw as i32;
    let dy = new_ch as i32 - old_ch as i32;
    for control in window.controls.iter_mut() {
        if !control.used || control.parent != 0 || control.anchors == 0 {
            continue;
        }
        let a = control.anchors;
        let left = a & anchor::LEFT != 0;
        let right = a & anchor::RIGHT != 0;
        let top = a & anchor::TOP != 0;
        let bottom = a & anchor::BOTTOM != 0;
        if left && right {
            control.w = (control.w as i32 + dx).max(1) as u32;
        } else if right {
            control.x = (control.x + dx).max(0);
        }
        if top && bottom {
            control.h = (control.h as i32 + dy).max(1) as u32;
        } else if bottom {
            control.y = (control.y + dy).max(0);
        }
    }
}

/// Recompute child rectangles for every row and column in `window`. Children
/// stack in creation order; overflow is allowed.
fn relayout_window(window: &mut Window) {
    let mut roots: Vec<(u32, usize)> = (0..CONTROL_MAX)
        .filter(|&slot| {
            let control = &window.controls[slot];
            control.used && control.parent == 0 && is_container(control.kind)
        })
        .map(|slot| (window.controls[slot].order, slot))
        .collect();
    roots.sort_by_key(|&(order, _)| order);
    for (_, slot) in roots {
        layout_container_children(window, slot, 0);
    }
}

fn layout_container_children(window: &mut Window, slot: usize, depth: u32) {
    if depth as usize >= CONTROL_MAX {
        return;
    }
    let control = window.controls[slot];
    if !control.used || !is_container(control.kind) {
        return;
    }
    let id = control.id;
    let is_row = control.kind == control_kind::ROW;
    let (container_x, container_y) = (control.x, control.y);
    let padding = control.padding as i32;
    let spacing = control.spacing as i32;
    let mut children: Vec<(u32, usize)> = (0..CONTROL_MAX)
        .filter(|&child| {
            let child_control = &window.controls[child];
            child_control.used && child_control.parent == id && child_control.id != id
        })
        .map(|child| (window.controls[child].order, child))
        .collect();
    children.sort_by_key(|&(order, _)| order);
    let mut cursor = if is_row {
        container_x + padding
    } else {
        container_y + padding
    };
    for (_, child) in children {
        let w = window.controls[child].w as i32;
        let h = window.controls[child].h as i32;
        if is_row {
            window.controls[child].x = cursor;
            window.controls[child].y = container_y + padding;
            cursor += w + spacing;
        } else {
            window.controls[child].x = container_x + padding;
            window.controls[child].y = cursor;
            cursor += h + spacing;
        }
        layout_container_children(window, child, depth + 1);
    }
}

/// Collect control `id` and all its descendants into `out`.
fn collect_control_tree(window: &Window, id: u32, out: &mut Vec<u32>) {
    if out.len() >= CONTROL_MAX || out.contains(&id) {
        return;
    }
    out.push(id);
    for slot in 0..CONTROL_MAX {
        let control = &window.controls[slot];
        if control.used && control.parent == id && control.id != id {
            collect_control_tree(window, control.id, out);
        }
    }
}

/// Turn off the radios in `group`, except radio `except`.
fn clear_radio_group(window: &mut Window, group: u32, except: u32) {
    for control in window.controls.iter_mut() {
        if control.used
            && control.kind == control_kind::RADIO
            && control.group == group
            && control.id != except
        {
            control.checked = false;
        }
    }
}

/// Bytes found in the request slot data area.
fn slot_data(words: &[u32; REQUEST_WORDS]) -> Vec<u8> {
    let count = (REQUEST_WORDS - REQUEST_HEADER_WORDS) * 4;
    let mut bytes = Vec::with_capacity(count);
    for word in &words[REQUEST_HEADER_WORDS..] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes
}

fn ram_read(bus: &Bus, addr: u32) -> u32 {
    bus.read_ram32(addr).unwrap_or(0)
}

fn ram_write(bus: &mut Bus, addr: u32, value: u32) {
    let _ = bus.write_ram32(addr, value);
}

/// Copy bytes out of guest RAM starting at the word-aligned address `addr`.
fn ram_read_bytes(bus: &Bus, addr: u32, out: &mut [u8]) {
    for (index, slot) in out.iter_mut().enumerate() {
        let word_addr = addr + ((index as u32) & !3);
        let shift = ((index % 4) * 8) as u32;
        *slot = ((ram_read(bus, word_addr) >> shift) & 0xff) as u8;
    }
}

/// Copy bytes into guest RAM starting at the word-aligned address `addr`.
fn ram_write_bytes(bus: &mut Bus, addr: u32, bytes: &[u8]) {
    for (index, &byte) in bytes.iter().enumerate() {
        let word_addr = addr + ((index as u32) & !3);
        let shift = ((index % 4) * 8) as u32;
        let word = ram_read(bus, word_addr);
        let updated = (word & !(0xff << shift)) | ((byte as u32) << shift);
        ram_write(bus, word_addr, updated);
    }
}

/// Push one window event into the guest event ring. Drops the event when the
/// ring is full.
fn push_event(bus: &mut Bus, event_addr: u32, handle: u32, event: [u32; 4]) {
    let write = ram_read(bus, event_addr + (RING_WRITE as u32) * 4);
    let read = ram_read(bus, event_addr + (RING_READ as u32) * 4);
    if write.wrapping_sub(read) >= EVENT_SLOTS as u32 {
        return;
    }
    let slot = write % EVENT_SLOTS as u32;
    let slot_addr = event_addr + event_slot_offset(slot);
    let words = [handle, event[0], event[1], event[2], event[3], 0, 0, 0];
    for (index, &word) in words.iter().enumerate().take(EVENT_WORDS) {
        ram_write(bus, slot_addr + (index as u32) * 4, word);
    }
    ram_write(
        bus,
        event_addr + (RING_WRITE as u32) * 4,
        write.wrapping_add(1),
    );
}

/// True when the host UI service has written guest events that the kernel
/// has not read yet.
pub fn guest_events_pending(bus: &Bus) -> bool {
    let addr = match bus.read32(UI_EVENT_RING) {
        Ok(addr) if addr != 0 => addr,
        _ => return false,
    };
    let read = ram_read(bus, addr + (RING_READ as u32) * 4);
    let write = ram_read(bus, addr + (RING_WRITE as u32) * 4);
    read != write
}

/// Minute of the local day (0 to 1439) from Unix seconds and a local offset.
pub fn local_minute(seconds: u64, offset_minutes: i32) -> u32 {
    let day_minutes = (seconds / 60) % 1440;
    (day_minutes as i64 + offset_minutes as i64).rem_euclid(1440) as u32
}

/// Write a decimal number to `out` and return the byte count.
fn format_decimal(mut value: u64, out: &mut [u8]) -> usize {
    let mut digits = [0u8; 20];
    let mut count = 0usize;
    loop {
        digits[count] = b'0' + (value % 10) as u8;
        count += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    for (index, byte) in out.iter_mut().take(count).enumerate() {
        *byte = digits[count - 1 - index];
    }
    count
}

pub fn format_clock(minute_of_day: u32) -> [u8; 5] {
    let hour = (minute_of_day / 60) % 24;
    let minute = minute_of_day % 60;
    [
        b'0' + (hour / 10) as u8,
        b'0' + (hour % 10) as u8,
        b':',
        b'0' + (minute / 10) as u8,
        b'0' + (minute % 10) as u8,
    ]
}

struct List {
    ops: Vec<u32>,
    data: Vec<u8>,
    /// Word index of each TEXT op offset field and its data-relative offset.
    fixups: Vec<(usize, u32)>,
}

impl List {
    fn new() -> Self {
        Self {
            ops: Vec::new(),
            data: Vec::new(),
            fixups: Vec::new(),
        }
    }

    fn push_word(&mut self, word: u32) {
        self.ops.push(word);
    }

    fn begin(&mut self, target: u32) {
        self.ops.clear();
        self.data.clear();
        self.fixups.clear();
        self.push_word(LIST_MAGIC);
        self.push_word(LIST_VERSION);
        self.push_word(target);
        self.push_word(0);
    }

    fn push_op(&mut self, opcode: u32, fields: &[u32]) {
        self.push_word(opcode);
        self.push_word(fields.len() as u32 + 2);
        for &field in fields {
            self.push_word(field);
        }
    }

    fn push_data(&mut self, bytes: &[u8]) -> u32 {
        while self.data.len() % 4 != 0 {
            self.data.push(0);
        }
        let offset = self.data.len() as u32;
        self.data.extend_from_slice(bytes);
        offset
    }

    fn fill(&mut self, x: i32, y: i32, w: u32, h: u32, color: u32) {
        self.push_op(op::FILL, &[x as u32, y as u32, w, h, color]);
    }

    fn copy(&mut self, x: i32, y: i32, w: u32, h: u32, source: u32, source_x: i32, source_y: i32) {
        self.push_op(
            op::COPY,
            &[
                x as u32,
                y as u32,
                w,
                h,
                source,
                source_x as u32,
                source_y as u32,
            ],
        );
    }

    fn text(&mut self, x: i32, y: i32, color: u32, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let offset = self.push_data(bytes);
        // Fields are x, y, color, data offset, byte length, scale.
        let offset_word = self.ops.len() + 5;
        self.push_op(
            op::TEXT,
            &[x as u32, y as u32, color, offset, bytes.len() as u32, 1],
        );
        self.fixups.push((offset_word, offset));
    }

    fn image(&mut self, x: i32, y: i32, w: u32, h: u32, format: u32, data: &[u8]) {
        let offset = self.push_data(data);
        // Fields are x, y, w, h, data offset, source format, scale.
        let offset_word = self.ops.len() + 6;
        self.push_op(
            op::IMAGE_BLIT,
            &[x as u32, y as u32, w, h, offset, format, 1],
        );
        self.fixups.push((offset_word, offset));
    }

    /// Place the text data right after the ops and patch the data offsets.
    fn finish(mut self) -> Vec<u32> {
        self.push_op(op::END, &[]);
        let data_base_words = (self.ops.len() + 3) & !3;
        let data_base_bytes = (data_base_words * 4) as u32;
        for &(word, offset) in &self.fixups {
            self.ops[word] = data_base_bytes + offset;
        }
        while self.ops.len() < data_base_words {
            self.ops.push(0);
        }
        while self.data.len() % 4 != 0 {
            self.data.push(0);
        }
        for chunk in self.data.chunks_exact(4) {
            self.ops
                .push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        self.ops
    }
}

/// Pointer state of a close box drawn with art.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CloseState {
    Normal,
    Hover,
    Press,
}

/// Draw one cropped tile of an art image.
fn draw_image_crop(
    list: &mut List,
    image: &SviImage,
    src_x: u32,
    src_y: u32,
    w: u32,
    h: u32,
    dst_x: i32,
    dst_y: i32,
) {
    if let Some((data, format)) = image.crop(src_x, src_y, w, h) {
        list.image(dst_x, dst_y, w, h, format, &data);
    }
}

/// Tile one horizontal edge strip from `dx` to `dx + area_w`.
#[allow(clippy::too_many_arguments)]
fn draw_tiled_horizontal(
    list: &mut List,
    image: &SviImage,
    src_x: u32,
    src_y: u32,
    tile_w: u32,
    tile_h: u32,
    dst_x: i32,
    dst_y: i32,
    area_w: u32,
) {
    if tile_w == 0 || tile_h == 0 {
        return;
    }
    let mut done = 0u32;
    while done < area_w {
        let take = (area_w - done).min(tile_w);
        draw_image_crop(
            list,
            image,
            src_x,
            src_y,
            take,
            tile_h,
            dst_x + done as i32,
            dst_y,
        );
        done += take;
    }
}

/// Tile one vertical edge strip from `dy` to `dy + area_h`.
#[allow(clippy::too_many_arguments)]
fn draw_tiled_vertical(
    list: &mut List,
    image: &SviImage,
    src_x: u32,
    src_y: u32,
    tile_w: u32,
    tile_h: u32,
    dst_x: i32,
    dst_y: i32,
    area_h: u32,
) {
    if tile_w == 0 || tile_h == 0 {
        return;
    }
    let mut done = 0u32;
    while done < area_h {
        let take = (area_h - done).min(tile_h);
        draw_image_crop(
            list,
            image,
            src_x,
            src_y,
            tile_w,
            take,
            dst_x,
            dst_y + done as i32,
        );
        done += take;
    }
}

/// Draw the 9-cell frame from one frame image. Corners stay fixed, edge strips
/// tile and clip at the far corner, and the center stays open for the body.
fn draw_frame_art(
    list: &mut List,
    art: &FrameArt,
    image: &SviImage,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) {
    let left = art.inner_x;
    let top = art.inner_y;
    let inner_w = art.inner_w;
    let inner_h = art.inner_h;
    let right = art.right();
    let bottom = art.bottom();
    let fw = image.width;
    let fh = image.height;
    let right_x = x + w.saturating_sub(right) as i32;
    let bottom_y = y + h.saturating_sub(bottom) as i32;
    let inner_dest_w = w.saturating_sub(left + right);
    let inner_dest_h = h.saturating_sub(top + bottom);
    if left > 0 && top > 0 {
        draw_image_crop(list, image, 0, 0, left, top, x, y);
    }
    if right > 0 && top > 0 {
        draw_image_crop(list, image, fw - right, 0, right, top, right_x, y);
    }
    if left > 0 && bottom > 0 {
        draw_image_crop(list, image, 0, fh - bottom, left, bottom, x, bottom_y);
    }
    if right > 0 && bottom > 0 {
        draw_image_crop(
            list,
            image,
            fw - right,
            fh - bottom,
            right,
            bottom,
            right_x,
            bottom_y,
        );
    }
    draw_tiled_horizontal(
        list,
        image,
        left,
        0,
        inner_w,
        top,
        x + left as i32,
        y,
        inner_dest_w,
    );
    draw_tiled_horizontal(
        list,
        image,
        left,
        fh - bottom,
        inner_w,
        bottom,
        x + left as i32,
        bottom_y,
        inner_dest_w,
    );
    draw_tiled_vertical(
        list,
        image,
        0,
        top,
        left,
        inner_h,
        x,
        y + top as i32,
        inner_dest_h,
    );
    draw_tiled_vertical(
        list,
        image,
        fw - right,
        top,
        right,
        inner_h,
        right_x,
        y + top as i32,
        inner_dest_h,
    );
}

/// Draw the outer frame and title bar of a window or dialog: bitmap frame art
/// when loaded, else the flat border and title fills.
fn draw_chrome_frame(
    list: &mut List,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    theme: &Theme,
    art: &ThemeArt,
    focused: bool,
) {
    if let Some(frames) = art.frames.as_ref() {
        let image = if focused {
            &frames.focus
        } else {
            &frames.unfocused
        };
        draw_frame_art(list, frames, image, x, y, w, h);
    } else {
        let border = if focused {
            theme.border_on
        } else {
            theme.border_off
        };
        let title_bg = if focused {
            theme.title_on
        } else {
            theme.title_off
        };
        list.fill(x, y, w, h, border);
        list.fill(x, y, w, theme.top(), title_bg);
    }
}

/// Draw the close box: the close art cell for its state, or the flat box.
fn draw_close_box(
    list: &mut List,
    window: &Window,
    theme: &Theme,
    art: &ThemeArt,
    focused: bool,
    state: CloseState,
) {
    let (x, y, size) = window.close_rect(theme, focused);
    let cell = theme.close_cell(focused);
    let close_art = if focused {
        art.close_focus.as_ref()
    } else {
        art.close_unfocused.as_ref()
    };
    if cell > 0 {
        if let Some(close) = close_art {
            let index = match state {
                CloseState::Normal => 0,
                CloseState::Hover => 1,
                CloseState::Press => 2,
            };
            draw_image_crop(list, &close.image, index * cell, 0, cell, cell, x, y);
            return;
        }
    }
    list.fill(x, y, size, theme.top(), draw::gray(12));
    let close_text_x = x + ((size as i32 - 8) / 2).max(0);
    let title_y = window.y + ((theme.top() as i32 - 16).max(0) / 2);
    list.text(close_text_x, title_y, theme.title_fg, b"x");
}

fn draw_window(
    list: &mut List,
    window: &Window,
    focused: bool,
    open_menubar: Option<(u32, usize)>,
    lists: &[ListItems],
    scrolls: &[ScrollAreaState],
    text_areas: &[TextAreaState],
    terminals: &[TerminalState],
    theme: &Theme,
    art: &ThemeArt,
    close_state: CloseState,
) {
    if !window.open {
        return;
    }
    let title_bg = if focused {
        theme.title_on
    } else {
        theme.title_off
    };
    draw_chrome_frame(
        list, window.x, window.y, window.w, window.h, theme, art, focused,
    );

    let title_h = theme.top() as i32;
    let title_y = window.y + ((title_h - 16).max(0) / 2);
    let (close_x, _close_y, _close_size) = window.close_rect(theme, focused);
    let title_x = window.x
        + if theme.frame.is_some() {
            theme.left() as i32
        } else {
            0
        }
        + 4;
    let max_cells = if close_x > title_x + 4 {
        ((close_x - title_x - 4) / 8) as usize
    } else {
        0
    };
    let title = truncate_utf8_cells(&window.title[..window.title_len], max_cells);
    list.text(title_x, title_y, theme.title_fg, title);

    draw_close_box(list, window, theme, art, focused, close_state);

    if window.has_menubar() {
        let bar_y = window.menubar_top(theme);
        list.fill(
            window.client_left(theme),
            bar_y,
            window.client_w,
            MENUBAR_H,
            title_bg,
        );
        for index in 0..window.menubar.count as usize {
            if let Some((x, w, len)) = window.menubar_title_rect(theme, index) {
                let open = open_menubar == Some((window.handle, index));
                if open {
                    list.fill(x, bar_y, w, MENUBAR_H, theme.control_bg);
                }
                let title = &window.menubar.menus[index].title[..len];
                let color = if open {
                    theme.control_fg
                } else {
                    theme.title_fg
                };
                list.text(x + MENUBAR_TITLE_PAD as i32, bar_y, color, title);
            }
        }
    }

    let client_x = window.client_left(theme);
    let client_y = window.client_top(theme);
    list.copy(
        client_x,
        client_y,
        window.client_w,
        window.client_h,
        window.handle,
        0,
        0,
    );
    for control in &window.controls {
        if control.used {
            draw_control(
                list, window, control, focused, lists, scrolls, text_areas, terminals, theme,
            );
        }
    }
}

fn draw_control(
    list: &mut List,
    window: &Window,
    control: &Control,
    window_focused: bool,
    lists: &[ListItems],
    scrolls: &[ScrollAreaState],
    text_areas: &[TextAreaState],
    terminals: &[TerminalState],
    theme: &Theme,
) {
    let x = window.client_left(theme) + control.x;
    let y = window.client_top(theme) + control.y;
    let text_y = y + (control.h.saturating_sub(16) / 2) as i32;
    match control.kind {
        control_kind::LABEL => {
            let max_cells = (control.w / 8) as usize;
            let visible = truncate_utf8_cells(&control.text[..control.text_len], max_cells);
            if !visible.is_empty() {
                list.text(x, text_y, theme.control_fg, visible);
            }
        }
        control_kind::BUTTON => {
            let focused = window_focused && window.focus_control == control.id;
            let border = if focused {
                theme.control_fg
            } else {
                theme.border_off
            };
            let fill = draw::gray(if focused { 14 } else { 12 });
            list.fill(x, y, control.w, control.h, border);
            if control.w > 2 && control.h > 2 {
                list.fill(x + 1, y + 1, control.w - 2, control.h - 2, fill);
            }
            let padding = 4u32;
            let max_cells = (control.w.saturating_sub(padding + 4) / 8) as usize;
            let visible = truncate_utf8_cells(&control.text[..control.text_len], max_cells);
            if !visible.is_empty() {
                list.text(x + padding as i32, text_y, theme.control_fg, visible);
            }
        }
        control_kind::SLIDER => {
            let focused = window_focused && window.focus_control == control.id;
            if focused && control.w > 2 && control.h > 2 {
                let c = theme.control_fg;
                list.fill(x, y, control.w, 1, c);
                list.fill(x, y + control.h as i32 - 1, control.w, 1, c);
                list.fill(x, y, 1, control.h, c);
                list.fill(x + control.w as i32 - 1, y, 1, control.h, c);
            }
            let track_y = y + (control.h / 2) as i32 - 1;
            if control.w > 8 {
                list.fill(x + 4, track_y, control.w - 8, 2, draw::gray(8));
            }
            let tx = slider_thumb_x(
                x,
                control.w,
                control.slider_min,
                control.slider_max,
                control.slider_value,
            );
            let thumb_w = 8u32.min(control.w);
            if control.h > 2 {
                list.fill(tx, y + 1, thumb_w, control.h - 2, theme.control_fg);
            }
        }
        control_kind::TEXT_FIELD => {
            let focused = window_focused && window.focus_control == control.id;
            let border = if focused {
                theme.control_fg
            } else {
                theme.border_off
            };
            list.fill(x, y, control.w, control.h, border);
            if control.w > 2 && control.h > 2 {
                list.fill(x + 1, y + 1, control.w - 2, control.h - 2, theme.control_bg);
            }
            let padding = 4u32;
            let cols = text_field_cols(control.w);
            let value = &control.value[..control.value_len];
            let (display, color) = if control.value_len > 0 {
                (value, theme.control_fg)
            } else {
                (&control.text[..control.text_len], draw::gray(9))
            };
            let caret = control.caret.min(control.value_len);
            let (start, start_cell) = field_view(value, caret, cols);
            let visible = expand_tabs(&display[start..], start_cell, cols);
            if focused {
                let anchor = control.anchor.min(control.value_len);
                let (sel_start, sel_end) = text_selection(value, anchor, caret);
                if sel_end > sel_start {
                    let start_col = text_cells_tab(&value[..sel_start])
                        .saturating_sub(start_cell)
                        .min(cols);
                    let end_col = text_cells_tab(&value[..sel_end])
                        .saturating_sub(start_cell)
                        .min(cols);
                    if end_col > start_col {
                        list.fill(
                            x + padding as i32 + (start_col as i32) * 8,
                            text_y,
                            ((end_col - start_col) as u32) * 8,
                            16,
                            draw::gray(11),
                        );
                    }
                }
            }
            if !visible.is_empty() {
                list.text(x + padding as i32, text_y, color, &visible);
            }
            if focused {
                let caret_cell = text_cells_tab(&value[..caret]);
                let col = caret_cell.saturating_sub(start_cell).min(cols);
                let caret_x = x + padding as i32 + (col as i32) * 8;
                list.fill(caret_x, text_y, 2, 16, theme.control_fg);
            }
        }
        control_kind::TEXT_AREA => {
            let focused = window_focused && window.focus_control == control.id;
            let border = if focused {
                theme.control_fg
            } else {
                theme.border_off
            };
            list.fill(x, y, control.w, control.h, border);
            if control.w > 2 && control.h > 2 {
                list.fill(x + 1, y + 1, control.w - 2, control.h - 2, theme.control_bg);
            }
            let cols = text_area_cols(control.w);
            let rows = text_area_rows(control.h);
            let inner_x = x + 1 + TEXT_AREA_PAD as i32;
            let inner_y = y + 1;
            let area = find_text_area(text_areas, window.handle, control.id);
            let text: &[u8] = area.map(|area| &area.text[..]).unwrap_or(&[]);
            if text.is_empty() {
                let placeholder = &control.text[..control.text_len];
                let visible = truncate_utf8_cells(placeholder, cols);
                if !visible.is_empty() {
                    list.text(inner_x, inner_y, draw::gray(9), visible);
                }
            } else {
                let display_rows = text_area_display_rows(text, cols);
                let top_row = area
                    .map(|area| area.top_line)
                    .unwrap_or(0)
                    .min(display_rows.len().saturating_sub(1));
                for (row, &(line_start, line_end)) in
                    display_rows.iter().enumerate().skip(top_row).take(rows)
                {
                    let line = &text[line_start..line_end];
                    let visible = expand_tabs(line, 0, cols);
                    let line_y = inner_y + ((row - top_row) as i32) * TEXT_AREA_ROW_H as i32;
                    if focused {
                        if let Some(area) = area {
                            let (sel_start, sel_end) =
                                text_selection(&area.text, area.anchor, area.caret);
                            let seg_start = sel_start.max(line_start);
                            let seg_end = sel_end.min(line_end);
                            if seg_end > seg_start {
                                let start_col =
                                    text_cells_tab(&text[line_start..seg_start]).min(cols);
                                let end_col = text_cells_tab(&text[line_start..seg_end]).min(cols);
                                if end_col > start_col {
                                    list.fill(
                                        inner_x + (start_col as i32) * 8,
                                        line_y,
                                        ((end_col - start_col) as u32) * 8,
                                        16,
                                        draw::gray(11),
                                    );
                                }
                            }
                        }
                    }
                    if !visible.is_empty() {
                        list.text(inner_x, line_y, theme.control_fg, &visible);
                    }
                }
                if focused {
                    if let Some(area) = area {
                        let caret = area.caret.min(area.text.len());
                        let (caret_row, caret_col) =
                            text_area_caret_row_col(&area.text, caret, cols);
                        if caret_row >= top_row && caret_row - top_row < rows {
                            let col = caret_col.min(cols);
                            let caret_x = inner_x + (col as i32) * 8;
                            let caret_y =
                                inner_y + ((caret_row - top_row) as i32) * TEXT_AREA_ROW_H as i32;
                            list.fill(caret_x, caret_y, 2, 16, theme.control_fg);
                        }
                    }
                }
            }
            if let Some(area) = area {
                if let Some(sb) = text_area_scrollbar(control, area) {
                    let sb_x = x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                    draw_scrollbar(list, sb_x, y, &sb, focused);
                }
            }
        }
        control_kind::TERMINAL => {
            let focused = window_focused && window.focus_control == control.id;
            let border = if focused {
                theme.control_fg
            } else {
                theme.border_off
            };
            list.fill(x, y, control.w, control.h, border);
            if control.w > 2 && control.h > 2 {
                list.fill(x + 1, y + 1, control.w - 2, control.h - 2, theme.control_bg);
            }
            let cols = text_area_cols(control.w);
            let rows = text_area_rows(control.h);
            let inner_x = x + 1 + TEXT_AREA_PAD as i32;
            let inner_y = y + 1;
            let terminal = find_terminal(terminals, window.handle, control.id);
            let combined = terminal.map(|t| t.combined()).unwrap_or_default();
            if combined.is_empty() {
                let placeholder = &control.text[..control.text_len];
                let visible = truncate_utf8_cells(placeholder, cols);
                if !visible.is_empty() {
                    list.text(inner_x, inner_y, draw::gray(9), visible);
                }
            } else {
                let display_rows = text_area_display_rows(&combined, cols);
                let top_row = terminal
                    .map(|t| t.top_line)
                    .unwrap_or(0)
                    .min(display_rows.len().saturating_sub(1));
                let (sel_start, sel_end) = terminal.map(|t| t.selection()).unwrap_or((0, 0));
                for (row, &(line_start, line_end)) in
                    display_rows.iter().enumerate().skip(top_row).take(rows)
                {
                    let line = &combined[line_start..line_end];
                    let visible = expand_tabs(line, 0, cols);
                    let line_y = inner_y + ((row - top_row) as i32) * TEXT_AREA_ROW_H as i32;
                    if sel_end > sel_start {
                        let seg_start = sel_start.max(line_start);
                        let seg_end = sel_end.min(line_end);
                        if seg_end > seg_start {
                            let start_col =
                                text_cells_tab(&combined[line_start..seg_start]).min(cols);
                            let end_col = text_cells_tab(&combined[line_start..seg_end]).min(cols);
                            if end_col > start_col {
                                list.fill(
                                    inner_x + (start_col as i32) * 8,
                                    line_y,
                                    ((end_col - start_col) as u32) * 8,
                                    16,
                                    draw::gray(11),
                                );
                            }
                        }
                    }
                    if !visible.is_empty() {
                        list.text(inner_x, line_y, theme.control_fg, &visible);
                    }
                }
                if focused {
                    if let Some(terminal) = terminal {
                        let caret =
                            terminal.output.len() + terminal.caret.min(terminal.input.len());
                        let (caret_row, caret_col) =
                            text_area_caret_row_col(&combined, caret, cols);
                        if caret_row >= top_row && caret_row - top_row < rows {
                            let col = caret_col.min(cols);
                            let caret_x = inner_x + (col as i32) * 8;
                            let caret_y =
                                inner_y + ((caret_row - top_row) as i32) * TEXT_AREA_ROW_H as i32;
                            list.fill(caret_x, caret_y, 2, 16, theme.control_fg);
                        }
                    }
                }
            }
            if let Some(terminal) = terminal {
                if let Some(sb) = terminal_scrollbar(control, terminal) {
                    let sb_x = x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                    draw_scrollbar(list, sb_x, y, &sb, focused);
                }
            }
        }
        control_kind::LIST => {
            let focused = window_focused && window.focus_control == control.id;
            let border = if focused {
                theme.control_fg
            } else {
                theme.border_off
            };
            list.fill(x, y, control.w, control.h, border);
            if control.w > 2 && control.h > 2 {
                list.fill(x + 1, y + 1, control.w - 2, control.h - 2, theme.control_bg);
            }
            let padding = 4u32;
            let visible = list_visible_rows(control.h);
            let inner_w = control.w.saturating_sub(2);
            let entry = find_list(lists, window.handle, control.id);
            let has_scrollbar = entry
                .map(|entry| entry.items.len() > visible && control.h > 2)
                .unwrap_or(false);
            let row_w = inner_w.saturating_sub(if has_scrollbar { SCROLLBAR_W + 2 } else { 0 });
            let max_cells = (row_w.saturating_sub(padding + 4) / 8) as usize;
            match entry {
                Some(entry) if !entry.items.is_empty() => {
                    let top = entry.top.min(entry.items.len().saturating_sub(visible));
                    for row in 0..visible {
                        let item_index = top + row;
                        if item_index >= entry.items.len() {
                            break;
                        }
                        let row_y = y + 1 + (row as i32) * LIST_ROW_H as i32;
                        let selected = item_index == entry.selected;
                        if selected {
                            list.fill(
                                x + 1,
                                row_y,
                                row_w,
                                LIST_ROW_H,
                                draw::gray(if focused { 5 } else { 11 }),
                            );
                        }
                        let item = &entry.items[item_index];
                        let visible = truncate_utf8_cells(item, max_cells);
                        if !visible.is_empty() {
                            list.text(
                                x + padding as i32,
                                row_y,
                                if selected && focused {
                                    theme.control_bg
                                } else {
                                    theme.control_fg
                                },
                                visible,
                            );
                        }
                    }
                    if let Some(sb) = list_scrollbar(control, entry) {
                        let sb_x = x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                        draw_scrollbar(list, sb_x, y, &sb, focused);
                    }
                }
                _ => {
                    let placeholder =
                        truncate_utf8_cells(&control.text[..control.text_len], max_cells);
                    if !placeholder.is_empty() {
                        list.text(x + padding as i32, y + 1, draw::gray(9), placeholder);
                    }
                }
            }
            if focused && control.w > 2 && control.h > 2 {
                let frame_w = control.w - 2;
                let frame_h = control.h - 2;
                let c = theme.control_fg;
                list.fill(x + 1, y + 1, frame_w, 1, c);
                list.fill(x + 1, y + control.h as i32 - 2, frame_w, 1, c);
                list.fill(x + 1, y + 1, 1, frame_h, c);
                list.fill(x + control.w as i32 - 2, y + 1, 1, frame_h, c);
            }
        }
        control_kind::SCROLL_AREA => {
            let focused = window_focused && window.focus_control == control.id;
            let border = if focused {
                theme.control_fg
            } else {
                theme.border_off
            };
            list.fill(x, y, control.w, control.h, border);
            if control.w > 2 && control.h > 2 {
                list.fill(x + 1, y + 1, control.w - 2, control.h - 2, theme.control_bg);
            }
            let state = find_scroll(scrolls, window.handle, control.id);
            let sb = state.and_then(|state| scroll_area_scrollbar(control, state));
            let inner_w = control.w.saturating_sub(2);
            let view_w = inner_w.saturating_sub(if sb.is_some() { SCROLLBAR_W + 2 } else { 0 });
            let content_h = state.map(|state| state.content_h).unwrap_or(0);
            if content_h == 0 {
                let max_cells = (view_w.saturating_sub(4) / 8) as usize;
                let placeholder = truncate_utf8_cells(&control.text[..control.text_len], max_cells);
                if !placeholder.is_empty() {
                    list.text(x + 2, y + 1, draw::gray(9), placeholder);
                }
            } else if view_w > 0 && control.h > 2 {
                let visible = scroll_view_h(control.h);
                let view_h = visible.min(content_h);
                if view_h > 0 {
                    // The app draws the visible part of its content on its own
                    // surface inside the control rectangle. The host copies
                    // only the viewport, so content outside it is clipped.
                    list.copy(
                        x + 1,
                        y + 1,
                        view_w,
                        view_h,
                        window.handle,
                        control.x + 1,
                        control.y + 1,
                    );
                }
            }
            if let Some(sb) = sb {
                let sb_x = x + control.w as i32 - 1 - SCROLLBAR_W as i32;
                draw_scrollbar(list, sb_x, y, &sb, focused);
            }
            if focused && control.w > 2 && control.h > 2 {
                let frame_w = control.w - 2;
                let frame_h = control.h - 2;
                let c = theme.control_fg;
                list.fill(x + 1, y + 1, frame_w, 1, c);
                list.fill(x + 1, y + control.h as i32 - 2, frame_w, 1, c);
                list.fill(x + 1, y + 1, 1, frame_h, c);
                list.fill(x + control.w as i32 - 2, y + 1, 1, frame_h, c);
            }
        }
        control_kind::CHECKBOX | control_kind::RADIO => {
            let focused = window_focused && window.focus_control == control.id;
            if focused && control.w > 2 && control.h > 2 {
                let c = theme.control_fg;
                list.fill(x, y, control.w, 1, c);
                list.fill(x, y + control.h as i32 - 1, control.w, 1, c);
                list.fill(x, y, 1, control.h, c);
                list.fill(x + control.w as i32 - 1, y, 1, control.h, c);
            }
            if control.w >= 12 && control.h >= 12 {
                let box_x = x + 1;
                let box_y = y + (control.h - 12) as i32 / 2;
                if control.kind == control_kind::RADIO {
                    draw_radio_box(list, box_x, box_y, control.checked);
                } else {
                    draw_check_box(list, box_x, box_y, control.checked);
                }
            }
            let max_cells = (control.w.saturating_sub(18) / 8) as usize;
            let visible = truncate_utf8_cells(&control.text[..control.text_len], max_cells);
            if !visible.is_empty() {
                list.text(x + 18, text_y, theme.control_fg, visible);
            }
        }
        _ => {}
    }
}

/// Draw a 12x12 check box with a dark border, a white fill and an optional
/// check mark, from fixed pixel rows.
fn draw_check_box(list: &mut List, x: i32, y: i32, checked: bool) {
    list.fill(x, y, 12, 12, draw::gray(0));
    list.fill(x + 1, y + 1, 10, 10, draw::gray(15));
    if checked {
        for (dx, dy) in [(2, 5), (3, 6), (4, 7), (5, 6), (6, 5), (7, 4), (8, 3)] {
            list.fill(x + dx, y + dy, 2, 2, draw::gray(0));
        }
    }
}

/// Draw a 12x12 round radio box with a dark border, a white fill and an
/// optional dark dot, from fixed pixel rows.
fn draw_radio_box(list: &mut List, x: i32, y: i32, checked: bool) {
    // Left inset and width of each of the 12 rows of the round box.
    const ROWS: [(i32, u32); 12] = [
        (4, 4),
        (2, 8),
        (1, 10),
        (1, 10),
        (0, 12),
        (0, 12),
        (0, 12),
        (0, 12),
        (1, 10),
        (1, 10),
        (2, 8),
        (4, 4),
    ];
    for (row, &(inset, width)) in ROWS.iter().enumerate() {
        let row_y = y + row as i32;
        list.fill(x + inset, row_y, width, 1, draw::gray(0));
        if width > 2 {
            list.fill(x + inset + 1, row_y, width - 2, 1, draw::gray(15));
        }
    }
    if checked {
        list.fill(x + 5, y + 4, 2, 1, draw::gray(0));
        list.fill(x + 4, y + 5, 4, 2, draw::gray(0));
        list.fill(x + 5, y + 7, 2, 1, draw::gray(0));
    }
}

/// Draw one scrollbar with an up button, a track with a thumb and a down
/// button. `x` is the left edge of the bar and `y` the top of the control.
fn draw_scrollbar(list: &mut List, x: i32, y: i32, sb: &ScrollGeom, focused: bool) {
    list.fill(x, y + sb.up_y, SCROLLBAR_W, SCROLLBAR_BTN_H, draw::gray(12));
    list.fill(x, y + sb.track_y, SCROLLBAR_W, sb.track_h, draw::gray(13));
    list.fill(
        x,
        y + sb.down_y,
        SCROLLBAR_W,
        SCROLLBAR_BTN_H,
        draw::gray(12),
    );
    list.fill(x, y + sb.track_y - 1, SCROLLBAR_W, 1, draw::gray(8));
    list.fill(x, y + sb.down_y, SCROLLBAR_W, 1, draw::gray(8));
    draw_arrow(list, x, y + sb.up_y, true);
    draw_arrow(list, x, y + sb.down_y, false);
    list.fill(
        x + 1,
        y + sb.thumb_y,
        SCROLLBAR_W - 2,
        sb.thumb_h,
        draw::gray(if focused { 4 } else { 8 }),
    );
}

/// Draw a small triangle arrow centered in one scrollbar button.
fn draw_arrow(list: &mut List, x: i32, y: i32, up: bool) {
    for row in 0..4u32 {
        let width = if up { 1 + 2 * row } else { 7 - 2 * row };
        let left = x + (SCROLLBAR_W as i32 - width as i32) / 2;
        list.fill(left, y + 4 + row as i32, width, 1, draw::gray(0));
    }
}

struct DialogLayout {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    content_x: i32,
    content_y: i32,
    content_w: u32,
    content_h: u32,
    text_x: i32,
    text_y: i32,
    lines: Vec<(usize, usize)>,
    button_y: i32,
    buttons: [(u32, i32, u32); 3],
    button_count: usize,
    /// Gray picker swatch rectangles.
    swatches: [(i32, i32, u32, u32); 16],
    /// RGB picker slider rectangles.
    sliders: [(i32, i32, u32, u32); 3],
    /// RGB picker preview swatch rectangle.
    preview: Option<(i32, i32, u32, u32)>,
}

#[derive(Clone, Copy)]
enum DialogClick {
    Button(u32),
    Swatch(usize),
    Slider(usize),
}

fn picker_gray_level(color: u32, _ramp: &[u32; 16]) -> u32 {
    if color <= 15 {
        color
    } else {
        let rgb = color & 0x00ff_ffff;
        let r = (rgb >> 16) & 0xff;
        let g = (rgb >> 8) & 0xff;
        let b = rgb & 0xff;
        let lum = (r * 299 + g * 587 + b * 114) / 1000;
        ((lum * 15 + 127) / 255).min(15)
    }
}

fn picker_rgb(color: u32, ramp: &[u32; 16]) -> u32 {
    if color <= 15 {
        ramp[(color & 15) as usize] & 0x00ff_ffff
    } else {
        color & 0x00ff_ffff
    }
}

fn rgb_channel(color: u32, channel: usize) -> u32 {
    ((color >> (16 - channel.min(2) * 8)) & 0xff) as u32
}

fn set_rgb_channel(color: u32, channel: usize, value: u32) -> u32 {
    let shift = 16 - channel.min(2) * 8;
    (color & !(0xff << shift)) | ((value & 0xff) << shift)
}

/// Value of a horizontal slider from a pointer x position.
fn slider_value_at(x: i32, w: u32, mx: i32, min: u32, max: u32) -> u32 {
    if max <= min {
        return min;
    }
    let thumb = 8u32.min(w);
    let usable = w.saturating_sub(thumb);
    if usable == 0 {
        return min;
    }
    let offset = (mx - (x + thumb as i32 / 2)).clamp(0, usable as i32) as u64;
    min + ((offset * u64::from(max - min) + u64::from(usable) / 2) / u64::from(usable)) as u32
}

/// Thumb left edge of a horizontal slider for `value`.
fn slider_thumb_x(x: i32, w: u32, min: u32, max: u32, value: u32) -> i32 {
    if max <= min {
        return x;
    }
    let thumb = 8u32.min(w);
    let usable = w.saturating_sub(thumb);
    let clamped = value.clamp(min, max) - min;
    x + ((u64::from(clamped) * u64::from(usable)) / u64::from(max - min)) as i32
}

enum FileDialogClick {
    Row(usize),
    Button(u32),
    Field(i32),
}

struct FileDialogLayout {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    content_x: i32,
    content_y: i32,
    content_w: u32,
    content_h: u32,
    dir_y: i32,
    list_x: i32,
    list_y: i32,
    list_w: u32,
    list_h: u32,
    field_x: i32,
    field_y: i32,
    field_w: u32,
    field_h: u32,
    button_y: i32,
    buttons: [(u32, i32, u32); 3],
    button_count: usize,
}

fn file_dialog_button_label(dialog: &FileDialog, button: u32) -> &'static [u8] {
    if dialog.overwrite {
        if button == 0 { b"Yes" } else { b"No" }
    } else if button == 2 {
        b"New folder"
    } else if dialog.kind == FILE_DIALOG_OPEN {
        if button == 0 { b"Open" } else { b"Cancel" }
    } else {
        if button == 0 { b"Save" } else { b"Cancel" }
    }
}

fn dialog_buttons(dialog: &Dialog) -> ([u32; 3], usize) {
    if dialog.kind == DIALOG_ALERT {
        return ([DIALOG_BUTTON_OK, 0, 0], 1);
    }
    if dialog.kind == DIALOG_GRAY_PICKER || dialog.kind == DIALOG_RGB_PICKER {
        return ([DIALOG_BUTTON_OK, DIALOG_BUTTON_CANCEL, 0], 2);
    }
    let mut values = [0u32; 3];
    let mut count = 0;
    for button in [DIALOG_BUTTON_YES, DIALOG_BUTTON_NO, DIALOG_BUTTON_CANCEL] {
        if dialog.buttons & button != 0 {
            values[count] = button;
            count += 1;
        }
    }
    (values, count)
}

fn dialog_button_label(button: u32) -> &'static [u8] {
    match button {
        DIALOG_BUTTON_OK => b"OK",
        DIALOG_BUTTON_YES => b"Yes",
        DIALOG_BUTTON_NO => b"No",
        DIALOG_BUTTON_CANCEL => b"Cancel",
        _ => b"",
    }
}

/// Split a dialog message into byte ranges that fit in `cols` characters.
fn wrap_dialog_message(text: &[u8], cols: usize) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    if cols == 0 || text.is_empty() {
        return lines;
    }
    let mut line_start = 0usize;
    let mut line_cols = 0usize;
    let mut index = 0usize;
    while index < text.len() {
        if text[index] == b'\n' {
            lines.push((line_start, index - line_start));
            index += 1;
            line_start = index;
            line_cols = 0;
            continue;
        }
        let next = next_char_boundary(text, index);
        let cells = text_cells(&text[index..next]);
        if line_cols + cells > cols && index > line_start {
            lines.push((line_start, index - line_start));
            line_start = index;
            line_cols = 0;
        }
        line_cols += cells;
        index = next;
    }
    if line_start < text.len() {
        lines.push((line_start, text.len() - line_start));
    }
    lines
}

fn draw_file_dialog(
    list: &mut List,
    dialog: &FileDialog,
    layout: &FileDialogLayout,
    theme: &Theme,
    art: &ThemeArt,
) {
    let x = layout.x;
    let y = layout.y;
    let title_y = y + ((theme.top() as i32 - 16).max(0) / 2);
    draw_chrome_frame(list, x, y, layout.w, layout.h, theme, art, true);
    list.fill(
        layout.content_x,
        layout.content_y,
        layout.content_w,
        layout.content_h,
        theme.control_bg,
    );
    let title_x =
        x + if theme.frame.is_some() {
            theme.left() as i32
        } else {
            0
        } + 4;
    let max_cells = ((layout.content_w.saturating_sub(8)) / 8) as usize;
    let title = truncate_utf8_cells(&dialog.title[..dialog.title_len], max_cells);
    if !title.is_empty() {
        list.text(title_x, title_y, theme.title_fg, title);
    }
    let dir_x = x + FILE_DIALOG_PAD as i32;
    let focus = if dialog.overwrite {
        dialog.confirm_focus
    } else {
        dialog.focus
    };
    if dialog.overwrite {
        let name = String::from_utf8_lossy(&dialog.name);
        let message = format!("Overwrite {name}?");
        let visible = truncate_utf8_cells(message.as_bytes(), max_cells);
        list.text(dir_x, layout.dir_y, theme.control_fg, visible);
    } else {
        let dir_text = if dialog.dir.is_empty() {
            "/".to_string()
        } else {
            format!("{}/", dialog.dir)
        };
        let visible = truncate_utf8_cells(dir_text.as_bytes(), max_cells);
        list.text(dir_x, layout.dir_y, theme.control_fg, visible);
        list.fill(
            layout.list_x,
            layout.list_y,
            layout.list_w,
            layout.list_h,
            theme.border_off,
        );
        if layout.list_w > 2 && layout.list_h > 2 {
            list.fill(
                layout.list_x + 1,
                layout.list_y + 1,
                layout.list_w - 2,
                layout.list_h - 2,
                theme.control_bg,
            );
        }
        let cols = ((layout.list_w.saturating_sub(10)) / 8) as usize;
        for row in 0..FILE_DIALOG_ROWS {
            let entry_index = dialog.top + row;
            let Some(entry) = dialog.entries.get(entry_index) else {
                break;
            };
            let row_y = layout.list_y + 1 + row as i32 * FILE_DIALOG_ROW_H as i32;
            let selected = dialog.selected == Some(entry_index);
            if selected {
                list.fill(
                    layout.list_x + 1,
                    row_y,
                    layout.list_w.saturating_sub(2),
                    FILE_DIALOG_ROW_H,
                    theme.control_fg,
                );
            }
            let label = if entry.name == ".." {
                b"..".to_vec()
            } else if entry.kind == FileKind::Dir {
                format!("{}/", entry.name).into_bytes()
            } else {
                entry.name.as_bytes().to_vec()
            };
            let visible = truncate_utf8_cells(&label, cols);
            if !visible.is_empty() {
                list.text(
                    layout.list_x + 5,
                    row_y,
                    if selected {
                        theme.control_bg
                    } else {
                        theme.control_fg
                    },
                    visible,
                );
            }
        }
        if dialog.entries.len() > FILE_DIALOG_ROWS {
            let track_h = layout.list_h.saturating_sub(2);
            let thumb_h = ((FILE_DIALOG_ROWS as u32 * track_h) / dialog.entries.len() as u32)
                .max(4)
                .min(track_h);
            let scroll_max = dialog.entries.len() - FILE_DIALOG_ROWS;
            let thumb_y = layout.list_y
                + 1
                + if scroll_max > 0 {
                    ((dialog.top as u32) * (track_h - thumb_h)) / scroll_max as u32
                } else {
                    0
                } as i32;
            list.fill(
                layout.list_x + layout.list_w as i32 - 7,
                thumb_y,
                4,
                thumb_h,
                draw::gray(9),
            );
        }
        list.fill(
            layout.field_x,
            layout.field_y,
            layout.field_w,
            layout.field_h,
            theme.control_fg,
        );
        if layout.field_w > 2 && layout.field_h > 2 {
            list.fill(
                layout.field_x + 1,
                layout.field_y + 1,
                layout.field_w - 2,
                layout.field_h - 2,
                theme.control_bg,
            );
        }
        let padding = 4u32;
        let cols = text_field_cols(layout.field_w);
        let text_y = layout.field_y + (layout.field_h.saturating_sub(16) / 2) as i32;
        let field = &dialog.name[..];
        let (display, color) = if field.is_empty() {
            (&b"Name"[..], draw::gray(9))
        } else {
            (field, theme.control_fg)
        };
        let caret = dialog.caret.min(field.len());
        let (start, start_cell) = field_view(field, caret, cols);
        if !field.is_empty() {
            let anchor = dialog.anchor.min(field.len());
            let (sel_start, sel_end) = text_selection(field, anchor, caret);
            if sel_end > sel_start {
                let start_col = text_cells_tab(&field[..sel_start])
                    .saturating_sub(start_cell)
                    .min(cols);
                let end_col = text_cells_tab(&field[..sel_end])
                    .saturating_sub(start_cell)
                    .min(cols);
                if end_col > start_col {
                    list.fill(
                        layout.field_x + padding as i32 + (start_col as i32) * 8,
                        text_y,
                        ((end_col - start_col) as u32) * 8,
                        16,
                        draw::gray(11),
                    );
                }
            }
        }
        let visible = expand_tabs(&display[start..], start_cell, cols);
        if !visible.is_empty() {
            list.text(layout.field_x + padding as i32, text_y, color, &visible);
        }
        let col = text_cells_tab(&field[..caret])
            .saturating_sub(start_cell)
            .min(cols);
        list.fill(
            layout.field_x + padding as i32 + col as i32 * 8,
            text_y,
            2,
            16,
            theme.control_fg,
        );
    }
    for &(button, button_x, button_w) in &layout.buttons[..layout.button_count] {
        let focused = button as usize == focus;
        let border = if focused {
            theme.control_fg
        } else {
            theme.border_off
        };
        let fill = draw::gray(if focused { 14 } else { 12 });
        list.fill(button_x, layout.button_y, button_w, DIALOG_BUTTON_H, border);
        if button_w > 2 && DIALOG_BUTTON_H > 2 {
            list.fill(
                button_x + 1,
                layout.button_y + 1,
                button_w - 2,
                DIALOG_BUTTON_H - 2,
                fill,
            );
        }
        let label = file_dialog_button_label(dialog, button);
        if !label.is_empty() {
            list.text(
                button_x + DIALOG_BUTTON_PAD as i32,
                layout.button_y + 2,
                theme.control_fg,
                label,
            );
        }
    }
}

fn draw_dialog(
    list: &mut List,
    dialog: &Dialog,
    layout: &DialogLayout,
    theme: &Theme,
    art: &ThemeArt,
) {
    let x = layout.x;
    let y = layout.y;
    let title_y = y + ((theme.top() as i32 - 16).max(0) / 2);
    draw_chrome_frame(list, x, y, layout.w, layout.h, theme, art, true);
    list.fill(
        layout.content_x,
        layout.content_y,
        layout.content_w,
        layout.content_h,
        theme.control_bg,
    );
    let title_x =
        x + if theme.frame.is_some() {
            theme.left() as i32
        } else {
            0
        } + 4;
    let max_cells = ((layout.content_w.saturating_sub(8)) / 8) as usize;
    let title = truncate_utf8_cells(&dialog.title[..dialog.title_len], max_cells);
    if !title.is_empty() {
        list.text(title_x, title_y, theme.title_fg, title);
    }
    for (line_index, &(start, len)) in layout.lines.iter().enumerate() {
        if len > 0 {
            list.text(
                layout.text_x,
                layout.text_y + line_index as i32 * LIST_ROW_H as i32,
                theme.control_fg,
                &dialog.message[start..start + len],
            );
        }
    }
    if dialog.kind == DIALOG_GRAY_PICKER {
        for (level, &(sx, sy, sw, sh)) in layout.swatches.iter().enumerate() {
            list.fill(sx, sy, sw, sh, level as u32);
            if dialog.color as usize == level {
                let c = theme.control_fg;
                list.fill(sx - 1, sy - 1, sw + 2, 1, c);
                list.fill(sx - 1, sy + sh as i32, sw + 2, 1, c);
                list.fill(sx - 1, sy - 1, 1, sh + 2, c);
                list.fill(sx + sw as i32, sy - 1, 1, sh + 2, c);
            }
        }
    } else if dialog.kind == DIALOG_RGB_PICKER {
        let labels = [b"R", b"G", b"B"];
        for (channel, &(sx, sy, sw, sh)) in layout.sliders.iter().enumerate() {
            list.text(layout.content_x + 8, sy, theme.control_fg, labels[channel]);
            if sw > 8 {
                list.fill(sx + 4, sy + (sh / 2) as i32 - 1, sw - 8, 2, draw::gray(8));
            }
            let value = rgb_channel(dialog.color, channel);
            let tx = slider_thumb_x(sx, sw, 0, 255, value);
            list.fill(
                tx,
                sy + 1,
                8u32.min(sw),
                sh.saturating_sub(2),
                theme.control_fg,
            );
        }
        if let Some((px, py, pw, ph)) = layout.preview {
            list.fill(px, py, pw, ph, draw::gray(8));
            if pw > 4 && ph > 4 {
                list.fill(
                    px + 2,
                    py + 2,
                    pw - 4,
                    ph - 4,
                    sver_vm::settings::RGB_FLAG | (dialog.color & 0x00ff_ffff),
                );
            }
        }
    }
    for button_index in 0..layout.button_count {
        let (value, button_x, button_w) = layout.buttons[button_index];
        let focused = button_index == dialog.focus;
        let border = if focused {
            theme.control_fg
        } else {
            theme.border_off
        };
        let fill = draw::gray(if focused { 14 } else { 12 });
        list.fill(button_x, layout.button_y, button_w, DIALOG_BUTTON_H, border);
        if button_w > 2 && DIALOG_BUTTON_H > 2 {
            list.fill(
                button_x + 1,
                layout.button_y + 1,
                button_w - 2,
                DIALOG_BUTTON_H - 2,
                fill,
            );
        }
        let label = dialog_button_label(value);
        if !label.is_empty() {
            list.text(
                button_x + DIALOG_BUTTON_PAD as i32,
                layout.button_y + 2,
                theme.control_fg,
                label,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_text_uses_cells_for_positions() {
        let text = "はじめてのアルバイト".as_bytes();
        assert_eq!(text.len(), 30);
        assert_eq!(text_cells(text), 20);
        assert_eq!(truncate_utf8_cells(text, 4), "はじ".as_bytes());
        assert_eq!(truncate_utf8_cells(text, 5), "はじ".as_bytes());
        assert_eq!(truncate_utf8_cells(text, 6), "はじめ".as_bytes());
        assert_eq!(caret_at_cells(text, 0), 0);
        assert_eq!(caret_at_cells(text, 1), 3);
        assert_eq!(caret_at_cells(text, 2), 3);
        assert_eq!(caret_at_cells(text, 3), 6);
        assert_eq!(caret_at_cells(text, 20), text.len());
        // With 8 visible cells and the caret at the end (cell 20), the view
        // starts at cell 14 (after 7 wide characters).
        assert_eq!(field_view(text, text.len(), 8), (21, 14));
        let mut control = Control::empty();
        control.value[..text.len()].copy_from_slice(text);
        control.value_len = text.len();
        control.x = 8;
        let cols = text_field_cols(120);
        let text_x = control.x + 4;
        assert_eq!(text_field_caret_at(&control, text_x, cols), 0);
        assert_eq!(text_field_caret_at(&control, text_x + 2 * 8, cols), 3);
        assert_eq!(text_field_caret_at(&control, text_x + 3 * 8, cols), 6);
        assert_eq!(
            text_field_caret_at(&control, text_x + 20 * 8, cols),
            text.len()
        );
        assert_eq!(text_area_caret_row_col("A\nはじ".as_bytes(), 5, 12), (1, 2));
        assert_eq!(text_area_caret_row_col("A\nはじ".as_bytes(), 8, 12), (1, 4));
        let wrap = b"abcdefghijklmnopqrstuvwxyz";
        assert_eq!(
            text_area_display_rows(wrap, 10),
            vec![(0, 10), (10, 20), (20, 26)]
        );
        assert_eq!(text_area_caret_row_col(wrap, 10, 10), (1, 0));
        assert_eq!(text_area_caret_row_col(wrap, 20, 10), (2, 0));
        assert_eq!(text_area_caret_row_col(wrap, 26, 10), (2, 6));
        assert_eq!(text_area_display_rows(b"ab\n", 10), vec![(0, 2), (3, 3)]);
    }

    #[test]
    fn clock_uses_local_minute_of_day() {
        assert_eq!(local_minute(0, 0), 0);
        // 1970-01-01 00:00 UTC at UTC-5 is 19:00 on the previous day.
        assert_eq!(local_minute(0, -300), 19 * 60);
        assert_eq!(format_clock(9 * 60 + 5), *b"09:05");
        assert_eq!(format_clock(23 * 60 + 59), *b"23:59");
    }

    #[test]
    fn menubar_parse_accepts_valid_blocks_and_rejects_bad_ones() {
        let mut def = Vec::new();
        def.extend_from_slice(&1u32.to_le_bytes());
        def.extend_from_slice(&4u32.to_le_bytes());
        def.extend_from_slice(b"File");
        def.extend_from_slice(&1u32.to_le_bytes());
        def.extend_from_slice(&7u32.to_le_bytes());
        def.extend_from_slice(&4u32.to_le_bytes());
        def.extend_from_slice(b"Open");
        let bar = parse_menubar(&def).unwrap();
        assert_eq!(bar.count, 1);
        assert_eq!(&bar.menus[0].title[..4], b"File");
        assert_eq!(bar.menus[0].items[0].id, 7);
        assert_eq!(&bar.menus[0].items[0].label[..4], b"Open");
        assert!(parse_menubar(&[]).unwrap().is_empty());
        // Zero menus, truncated data and trailing bytes are rejected.
        assert!(parse_menubar(&0u32.to_le_bytes()).is_none());
        assert!(parse_menubar(&def[..def.len() - 1]).is_none());
        def.push(0);
        assert!(parse_menubar(&def).is_none());
    }

    #[test]
    fn service_creates_window_and_routes_key_event() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::WINDOW_CREATE;
        words[1] = 1;
        words[3] = (100u32 << 16) | 200;
        words[4] = 4;
        words[5] = 42;
        words[REQUEST_HEADER_WORDS] = u32::from_le_bytes(*b"Test");
        for (index, &word) in words.iter().enumerate() {
            machine
                .bus
                .write_ram32(
                    request_addr + request_slot_offset(0) + index as u32 * 4,
                    word,
                )
                .unwrap();
        }
        machine
            .bus
            .write_ram32(request_addr + (RING_WRITE as u32) * 4, 1)
            .unwrap();

        assert!(ui.service(&mut machine.bus, 0));
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();
        assert_ne!(handle, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_TOKEN as u32) * 4)
                .unwrap(),
            42
        );
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_READ as u32) * 4)
                .unwrap(),
            1
        );
        // The desktop is drawn and the window is composited on the screen.
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(machine.bus.display().gray_pixel(1, 1), Some(2));
        assert_eq!(machine.bus.display().gray_pixel(45, 45), Some(13));

        let key = sver_vm::input::key_event('a' as u32, 0, 0);
        machine.bus.push_key_event(key);
        let _ = ui.service(&mut machine.bus, 0);
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), handle);
        assert_eq!(machine.bus.read_ram32(slot + 4).unwrap(), WINDOW_EVENT_KEY);
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), key);

        let mut close = [0u32; REQUEST_WORDS];
        close[0] = request::WINDOW_CLOSE;
        close[2] = handle;
        for (index, &word) in close.iter().enumerate() {
            machine
                .bus
                .write_ram32(
                    request_addr + request_slot_offset(1) + index as u32 * 4,
                    word,
                )
                .unwrap();
        }
        machine
            .bus
            .write_ram32(request_addr + (RING_WRITE as u32) * 4, 2)
            .unwrap();
        assert!(ui.service(&mut machine.bus, 0));
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(machine.bus.display().gray_pixel(45, 45), Some(2));
    }

    #[test]
    fn draw_list_places_text_data_after_the_ops() {
        let mut list = List::new();
        list.begin(SCREEN_SURFACE);
        list.text(0, 0, draw::gray(15), b"hi");
        let words = list.finish();
        assert_eq!(words[0], LIST_MAGIC);
        assert_eq!(words[1], LIST_VERSION);
        assert_eq!(words[2], SCREEN_SURFACE);
        // Header (4 words) + TEXT op (8 words) + END op (2 words) = 14 words,
        // padded to 16 words (64 bytes) before the text data.
        assert_eq!(words[4 + 5] as usize, 64);
        assert_eq!(words[16], u32::from_le_bytes(*b"hi\0\0"));
    }

    #[test]
    fn service_clamps_windows_when_the_screen_shrinks() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        // Create a 200x100 window. The host places the first window at (40, 40).
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::WINDOW_CREATE;
        words[1] = 1;
        words[3] = (100u32 << 16) | 200;
        words[5] = 1;
        words[REQUEST_HEADER_WORDS] = u32::from_le_bytes(*b"Test");
        write_request(&mut machine, request_addr, 0, &words);
        assert!(ui.service(&mut machine.bus, 0));
        let before = ui.snapshot();
        assert_eq!((before[0].x, before[0].y), (40, 40));

        // Shrink the screen to 200x150. The window is 202x117, so it clamps
        // to the top-left corner below the title bar limit: x = 0 and
        // y = (150 - 16) - 117 = 17.
        machine
            .bus
            .write32(sver_vm::DISPLAY_SIZE_SET, (150 << 16) | 200)
            .unwrap();
        assert!(ui.service(&mut machine.bus, 0));
        let after = ui.snapshot();
        assert_eq!((after[0].x, after[0].y), (0, 17));
        assert_eq!(machine.bus.display().width(), 200);
        assert_eq!(machine.bus.display().height(), 150);
        // The desktop is redrawn at the new size: the task bar spans 200 px.
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(machine.bus.display().gray_pixel(199, 149), Some(11));
    }

    fn write_request(
        machine: &mut sver_vm::Machine,
        request_addr: u32,
        index: u32,
        words: &[u32; REQUEST_WORDS],
    ) {
        let slot = index % REQUEST_SLOTS as u32;
        for (word_index, &word) in words.iter().enumerate() {
            machine
                .bus
                .write_ram32(
                    request_addr + request_slot_offset(slot) + word_index as u32 * 4,
                    word,
                )
                .unwrap();
        }
        machine
            .bus
            .write_ram32(request_addr + (RING_WRITE as u32) * 4, index + 1)
            .unwrap();
    }

    fn write_stage_text(machine: &mut sver_vm::Machine, stage_addr: u32, text: &[u8]) {
        let word_count = text.len().div_ceil(4).max(1);
        let mut words = vec![0u32; word_count];
        for (index, &byte) in text.iter().enumerate() {
            words[index / 4] |= (byte as u32) << ((index % 4) * 8);
        }
        for (index, &word) in words.iter().enumerate() {
            machine
                .bus
                .write_ram32(stage_addr + index as u32 * 4, word)
                .unwrap();
        }
    }

    fn push_key(machine: &mut sver_vm::Machine, ui: &mut UiService, event: u32) {
        machine.bus.push_key_event(event);
        let _ = ui.service(&mut machine.bus, 0);
    }

    fn stage_bytes(machine: &sver_vm::Machine, stage_addr: u32, len: usize) -> Vec<u8> {
        (0..len)
            .map(|index| {
                let word = machine
                    .bus
                    .read_ram32(stage_addr + ((index as u32) & !3))
                    .unwrap();
                ((word >> ((index % 4) * 8)) & 0xff) as u8
            })
            .collect()
    }

    /// Return the newest event slot of `kind`: handle, type, word 1, word 2,
    /// word 3, or zeros when none is queued.
    fn last_event_of(machine: &sver_vm::Machine, event_addr: u32, kind: u32) -> [u32; 5] {
        let write = machine
            .bus
            .read_ram32(event_addr + (RING_WRITE as u32) * 4)
            .unwrap();
        let read = machine
            .bus
            .read_ram32(event_addr + (RING_READ as u32) * 4)
            .unwrap();
        let count = write.wrapping_sub(read).min(EVENT_SLOTS as u32);
        for step in 0..count {
            let slot = (write - 1 - step) % EVENT_SLOTS as u32;
            let addr = event_addr + event_slot_offset(slot);
            if machine.bus.read_ram32(addr + 4).unwrap() == kind {
                let mut words = [0u32; 5];
                for (index, word) in words.iter_mut().enumerate() {
                    *word = machine.bus.read_ram32(addr + index as u32 * 4).unwrap();
                }
                return words;
            }
        }
        [0; 5]
    }

    /// Return the newest event slot: handle, type, word 1, word 2, word 3.
    fn last_event(machine: &sver_vm::Machine, event_addr: u32) -> [u32; 5] {
        let write = machine
            .bus
            .read_ram32(event_addr + (RING_WRITE as u32) * 4)
            .unwrap();
        let slot = (write - 1) % EVENT_SLOTS as u32;
        let addr = event_addr + event_slot_offset(slot);
        let mut words = [0u32; 5];
        for (index, word) in words.iter_mut().enumerate() {
            *word = machine.bus.read_ram32(addr + index as u32 * 4).unwrap();
        }
        words
    }

    /// Count queued events of `kind` in the event ring.
    fn event_count(machine: &sver_vm::Machine, event_addr: u32, kind: u32) -> u32 {
        let write = machine.bus.read_ram32(event_addr).unwrap();
        let read = machine.bus.read_ram32(event_addr + 4).unwrap();
        let count = write.wrapping_sub(read).min(EVENT_SLOTS as u32);
        let mut total = 0;
        for step in 0..count {
            let slot = (write - 1 - step) % EVENT_SLOTS as u32;
            let addr = event_addr + event_slot_offset(slot);
            if machine.bus.read_ram32(addr + 4).unwrap() == kind {
                total += 1;
            }
        }
        total
    }

    #[test]
    fn checkbox_and_radio_controls_toggle_and_group() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event, mouse_button};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let event_write = |machine: &sver_vm::Machine| machine.bus.read_ram32(event_addr).unwrap();

        let mut req_index = 0u32;
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::WINDOW_CREATE;
        words[1] = 1;
        words[3] = (160u32 << 16) | 200;
        words[4] = 1;
        words[5] = 42;
        words[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, req_index, &words);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();
        assert_ne!(handle, 0);

        let set_control = |machine: &mut Machine,
                           ui: &mut UiService,
                           req_index: &mut u32,
                           kind: u32,
                           id: u32,
                           x: u16,
                           y: u16,
                           w: u16,
                           h: u16,
                           label: &[u8]|
         -> u32 {
            write_stage_text(machine, stage_addr, label);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_SET;
            words[1] = 1;
            words[2] = handle;
            words[3] = ((label.len() as u32) << 16) | kind;
            words[4] = id;
            words[5] = ((y as u32) << 16) | x as u32;
            words[6] = ((h as u32) << 16) | w as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };
        let send = |machine: &mut Machine,
                    ui: &mut UiService,
                    req_index: &mut u32,
                    opcode: u32,
                    arg0: u32,
                    arg1: u32|
         -> u32 {
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = opcode;
            words[1] = 1;
            words[2] = handle;
            words[3] = arg0;
            words[4] = arg1;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };

        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::LABEL,
                1,
                8,
                8,
                80,
                16,
                b"Label"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::CHECKBOX,
                2,
                8,
                28,
                80,
                16,
                b"Check"
            ),
            1
        );
        for (id, y, label) in [
            (3u32, 48u16, b"One".as_slice()),
            (4, 68, b"Two".as_slice()),
            (5, 88, b"Alpha".as_slice()),
            (6, 108, b"Beta".as_slice()),
        ] {
            assert_eq!(
                set_control(
                    &mut machine,
                    &mut ui,
                    &mut req_index,
                    control_kind::RADIO,
                    id,
                    8,
                    y,
                    80,
                    16,
                    label
                ),
                1
            );
        }
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_GROUP,
                3,
                1
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_GROUP,
                4,
                1
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_GROUP,
                5,
                2
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_GROUP,
                6,
                2
            ),
            1
        );
        // A label has no radio group.
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_GROUP,
                1,
                1
            ),
            0
        );

        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                2,
                0
            ),
            0
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                1,
                0
            ),
            ERR_BAD_COMMAND
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_CHECKED,
                1,
                1
            ),
            0
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_CHECKED,
                2,
                2
            ),
            0
        );
        // An app set changes the state and sends no event.
        let before = event_write(&machine);
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_CHECKED,
                2,
                1
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                2,
                0
            ),
            1
        );
        assert_eq!(event_write(&machine), before);
        let windows = ui.snapshot();
        let controls = &windows[0].controls;
        assert_eq!(controls[1].role, "checkbox");
        assert_eq!(controls[1].value, "1");
        assert_eq!(controls[2].role, "radio");
        assert_eq!(controls[2].value, "0");

        // Click in the check box: screen rect (49, 84, 80, 16).
        let click = |machine: &mut Machine, ui: &mut UiService, x: u32, y: u32| {
            machine.bus.push_mouse_sample(x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(x, y, 0);
            machine.bus.set_mouse(x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        click(&mut machine, &mut ui, 60, 90);
        assert_eq!(ui.snapshot()[0].controls[1].value, "0");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 2, 0, 0]
        );
        click(&mut machine, &mut ui, 60, 90);
        assert_eq!(ui.snapshot()[0].controls[1].value, "1");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 2, 1, 0]
        );

        // Space and Enter toggle the focused check box.
        push_key(&mut machine, &mut ui, key_event(b' ' as u32, 0, 0));
        assert_eq!(ui.snapshot()[0].controls[1].value, "0");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 2, 0, 0]
        );
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(ui.snapshot()[0].controls[1].value, "1");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 2, 1, 0]
        );

        // Click radio 3, then radio 4: radio 4 turns on and radio 3 turns off.
        click(&mut machine, &mut ui, 60, 110);
        assert_eq!(ui.snapshot()[0].controls[2].value, "1");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 3, 1, 0]
        );
        click(&mut machine, &mut ui, 60, 130);
        let windows = ui.snapshot();
        assert_eq!(windows[0].controls[2].value, "0");
        assert_eq!(windows[0].controls[3].value, "1");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 4, 1, 0]
        );
        // Clicking an already-on radio does nothing and sends no change.
        let changes = event_count(&machine, event_addr, WINDOW_EVENT_CHANGE);
        click(&mut machine, &mut ui, 60, 130);
        assert_eq!(
            event_count(&machine, event_addr, WINDOW_EVENT_CHANGE),
            changes
        );
        assert_eq!(ui.snapshot()[0].controls[3].value, "1");

        // Group 2 is separate from group 1.
        click(&mut machine, &mut ui, 60, 150);
        let windows = ui.snapshot();
        assert_eq!(windows[0].controls[3].value, "1");
        assert_eq!(windows[0].controls[4].value, "1");
        click(&mut machine, &mut ui, 60, 170);
        let windows = ui.snapshot();
        assert_eq!(windows[0].controls[4].value, "0");
        assert_eq!(windows[0].controls[5].value, "1");
        assert_eq!(windows[0].controls[3].value, "1");

        // Agent press toggles a check box and selects a radio.
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Press {
                    window: handle,
                    control: 2
                }
            ),
            Ok(())
        );
        assert_eq!(ui.snapshot()[0].controls[1].value, "0");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 2, 0, 0]
        );
        assert!(ui.snapshot()[0].controls[1].focus);
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Press {
                    window: handle,
                    control: 5
                }
            ),
            Ok(())
        );
        assert_eq!(ui.snapshot()[0].controls[4].value, "1");
        assert_eq!(ui.snapshot()[0].controls[5].value, "0");
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE),
            [handle, WINDOW_EVENT_CHANGE, 5, 1, 0]
        );
        let changes = event_count(&machine, event_addr, WINDOW_EVENT_CHANGE);
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Press {
                    window: handle,
                    control: 5
                }
            ),
            Ok(())
        );
        assert_eq!(
            event_count(&machine, event_addr, WINDOW_EVENT_CHANGE),
            changes
        );

        // App set turns on radio 3 and clears radio 4 in group 1.
        let before = event_write(&machine);
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_CHECKED,
                3,
                1
            ),
            1
        );
        assert_eq!(event_write(&machine), before);
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                3,
                0
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                4,
                0
            ),
            0
        );

        // An update keeps the checked state and the group of a radio.
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::RADIO,
                3,
                8,
                48,
                80,
                16,
                b"One!"
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                3,
                0
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_CHECKED,
                4,
                1
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                3,
                0
            ),
            0
        );

        // A kind change resets the checked state and the group.
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::LABEL,
                3,
                8,
                48,
                80,
                16,
                b"Text"
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                3,
                0
            ),
            ERR_BAD_COMMAND
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::RADIO,
                3,
                8,
                48,
                80,
                16,
                b"One"
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                3,
                0
            ),
            0
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_CHECKED,
                3,
                1
            ),
            1
        );
        // Radio 3 is in group 0 again, so radio 4 in group 1 stays on.
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                3,
                0
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                4,
                0
            ),
            1
        );

        // Moving a checked radio into a group clears the checked radio there.
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_SET_GROUP,
                3,
                1
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                3,
                0
            ),
            1
        );
        assert_eq!(
            send(
                &mut machine,
                &mut ui,
                &mut req_index,
                request::CONTROL_GET_CHECKED,
                4,
                0
            ),
            0
        );
    }

    #[test]
    fn service_text_field_edits_and_keeps_value_on_update() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event};
        use sver_vm::syscall::WINDOW_EVENT_CHANGE;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        write_stage_text(&mut machine, stage_addr, b"Name");
        let mut set_field = [0u32; REQUEST_WORDS];
        set_field[0] = request::CONTROL_SET;
        set_field[1] = 1;
        set_field[2] = handle;
        set_field[3] = (4 << 16) | control_kind::TEXT_FIELD;
        set_field[4] = 3;
        set_field[5] = (8 << 16) | 8;
        set_field[6] = (18 << 16) | 120;
        set_field[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_field);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );

        // Click in the field: window at (40, 40), client (20, 10) is (61, 66).
        // The click focuses the field and sends only the mouse event; Enter
        // sends the press event.
        machine.bus.set_mouse(61, 66, mouse_button::LEFT);
        assert!(ui.service(&mut machine.bus, 0));
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), handle);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            WINDOW_EVENT_MOUSE
        );
        assert_eq!(ui.windows[0].focus_control, 3);
        machine.bus.set_mouse(61, 66, 0);
        let _ = ui.service(&mut machine.bus, 0);

        push_key(&mut machine, &mut ui, key_event(b'h' as u32, 0, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event[1], WINDOW_EVENT_CHANGE);
        assert_eq!(event[2], 3);
        assert_eq!(event[3], 1);
        push_key(&mut machine, &mut ui, key_event(b'i' as u32, 0, 0));
        push_key(&mut machine, &mut ui, key_event(b'!' as u32, 0, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event[1], WINDOW_EVENT_PRESS);
        assert_eq!(event[2], 3);

        let mut get_text = [0u32; REQUEST_WORDS];
        get_text[0] = request::CONTROL_GET_TEXT;
        get_text[1] = 1;
        get_text[2] = handle;
        get_text[3] = 3;
        get_text[4] = 16;
        get_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 2, &get_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            3
        );
        assert_eq!(
            machine.bus.read_ram32(stage_addr).unwrap() & 0x00ff_ffff,
            u32::from_le_bytes(*b"hi!\0") & 0x00ff_ffff
        );

        // Move the caret left and backspace: "hi!" becomes "h!".
        push_key(&mut machine, &mut ui, key_event(0, key_code::LEFT, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::BACKSPACE, 0));
        write_request(&mut machine, request_addr, 3, &get_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            2
        );
        assert_eq!(
            machine.bus.read_ram32(stage_addr).unwrap() & 0xffff,
            u32::from_le_bytes(*b"h!\0\0")
        );

        // Updating the same control keeps its value; only the label changes.
        write_stage_text(&mut machine, stage_addr, b"Other");
        set_field[5] = (32 << 16) | 8;
        write_request(&mut machine, request_addr, 4, &set_field);
        let _ = ui.service(&mut machine.bus, 0);
        write_request(&mut machine, request_addr, 5, &get_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            2
        );
        assert_eq!(
            machine.bus.read_ram32(stage_addr).unwrap() & 0xffff,
            u32::from_le_bytes(*b"h!\0\0")
        );

        // control_set_text replaces the value.
        write_stage_text(&mut machine, stage_addr, b"abc");
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 3;
        set_text[4] = 3;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 6, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        write_request(&mut machine, request_addr, 7, &get_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            3
        );
        assert_eq!(
            machine.bus.read_ram32(stage_addr).unwrap() & 0x00ff_ffff,
            u32::from_le_bytes(*b"abc\0") & 0x00ff_ffff
        );
    }

    #[test]
    fn list_scrollbar_pages_and_drags() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (120u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        write_stage_text(&mut machine, stage_addr, b"Pick");
        let mut set_list = [0u32; REQUEST_WORDS];
        set_list[0] = request::CONTROL_SET;
        set_list[1] = 1;
        set_list[2] = handle;
        set_list[3] = (4 << 16) | control_kind::LIST;
        set_list[4] = 4;
        set_list[5] = (8 << 16) | 8;
        set_list[6] = (72 << 16) | 120;
        set_list[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_list);
        let _ = ui.service(&mut machine.bus, 0);

        for (index, text) in [
            (2u32, "One"),
            (3, "Two"),
            (4, "Three"),
            (5, "Four"),
            (6, "Five"),
            (7, "Six"),
        ] {
            write_stage_text(&mut machine, stage_addr, text.as_bytes());
            let mut add = [0u32; REQUEST_WORDS];
            add[0] = request::CONTROL_LIST_ADD;
            add[1] = 1;
            add[2] = handle;
            add[3] = 4;
            add[4] = text.len() as u32;
            add[5] = stage_addr;
            write_request(&mut machine, request_addr, index, &add);
            let _ = ui.service(&mut machine.bus, 0);
        }
        assert_eq!(ui.lists.len(), 1);
        assert_eq!(ui.lists[0].items.len(), 6);
        assert!(list_scrollbar(&ui.windows[0].controls[0], &ui.lists[0]).is_some());

        // List at frame (49, 64), 120 x 72. The 12px scrollbar has an up
        // button at control rows 1..12, a track at 13..58 and a down button at
        // 59..70. The thumb at top 0 covers track rows 13..42.
        let list_y = 64;
        let sb_x = 49 + 120 - 1 - 12 + 6;
        let click = |machine: &mut Machine, ui: &mut UiService, y: u32| {
            machine.bus.push_mouse_sample(sb_x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(sb_x, y, 0);
            machine.bus.set_mouse(sb_x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        // Down button moves one item, up button moves back.
        click(&mut machine, &mut ui, list_y + 65);
        assert_eq!(ui.lists[0].top, 1);
        click(&mut machine, &mut ui, list_y + 65);
        assert_eq!(ui.lists[0].top, 2);
        click(&mut machine, &mut ui, list_y + 65);
        assert_eq!(ui.lists[0].top, 2);
        click(&mut machine, &mut ui, list_y + 6);
        assert_eq!(ui.lists[0].top, 1);
        click(&mut machine, &mut ui, list_y + 6);
        assert_eq!(ui.lists[0].top, 0);
        // Click the track below the thumb: page down to the last page.
        click(&mut machine, &mut ui, list_y + 55);
        assert_eq!(ui.lists[0].top, 2);
        assert_eq!(ui.lists[0].selected, 0);
        // Click the track above the thumb: page back to the top.
        click(&mut machine, &mut ui, list_y + 20);
        assert_eq!(ui.lists[0].top, 0);
        // Drag the thumb to the bottom of the track.
        machine
            .bus
            .push_mouse_sample(sb_x, list_y + 20, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(sb_x, list_y + 55, mouse_button::LEFT);
        machine.bus.push_mouse_sample(sb_x, list_y + 55, 0);
        machine.bus.set_mouse(sb_x, list_y + 55, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.lists[0].top, 2);
        assert_eq!(ui.scroll_drag, 0);
    }

    #[test]
    fn service_scroll_area_syscalls_input_and_events() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (120u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        // Scroll area 5 at client (8, 8), 120 x 72, placeholder "Area".
        write_stage_text(&mut machine, stage_addr, b"Area");
        let mut set_area = [0u32; REQUEST_WORDS];
        set_area[0] = request::CONTROL_SET;
        set_area[1] = 1;
        set_area[2] = handle;
        set_area[3] = (4 << 16) | control_kind::SCROLL_AREA;
        set_area[4] = 5;
        set_area[5] = (8 << 16) | 8;
        set_area[6] = (72 << 16) | 120;
        set_area[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_area);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );

        let mut set_scroll = [0u32; REQUEST_WORDS];
        set_scroll[0] = request::CONTROL_SCROLL_SET;
        set_scroll[1] = 1;
        set_scroll[2] = handle;
        set_scroll[3] = 5;
        set_scroll[4] = 100;
        let mut get_scroll = [0u32; REQUEST_WORDS];
        get_scroll[0] = request::CONTROL_SCROLL_GET;
        get_scroll[1] = 1;
        get_scroll[2] = handle;
        get_scroll[3] = 5;
        let mut req = 2u32;
        write_request(&mut machine, request_addr, req, &set_scroll);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        let read_top = |machine: &mut Machine, ui: &mut UiService, req: u32| -> u32 {
            write_request(machine, request_addr, req, &get_scroll);
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };
        assert_eq!(read_top(&mut machine, &mut ui, req), 0);
        req += 1;
        assert!(scroll_area_scrollbar(&ui.windows[0].controls[0], &ui.scrolls[0]).is_some());

        // Control at frame (49, 64), 120 x 72. The scrollbar center is at
        // x 162; the down button is at y 123..134 and the up button at 65..76.
        let sb_x = 162;
        let top_y = 64;
        let click = |machine: &mut Machine, ui: &mut UiService, y: u32| {
            machine.bus.push_mouse_sample(sb_x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(sb_x, y, 0);
            machine.bus.set_mouse(sb_x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        click(&mut machine, &mut ui, top_y + 65);
        assert_eq!(read_top(&mut machine, &mut ui, req), 16);
        req += 1;
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_SCROLL);
        assert_eq!(event[1], WINDOW_EVENT_SCROLL);
        assert_eq!(event[2], 5);
        assert_eq!(event[3], 16);
        click(&mut machine, &mut ui, top_y + 6);
        assert_eq!(read_top(&mut machine, &mut ui, req), 0);
        req += 1;
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_SCROLL)[3],
            0
        );

        // Keys scroll the focused area: Down 16, PageDown clamps to 30, Home
        // returns to 0.
        push_key(&mut machine, &mut ui, key_event(0, key_code::DOWN, 0));
        assert_eq!(ui.scrolls[0].top, 16);
        assert_eq!(last_event(&machine, event_addr)[1], WINDOW_EVENT_SCROLL);
        push_key(&mut machine, &mut ui, key_event(0, key_code::PAGE_DOWN, 0));
        assert_eq!(ui.scrolls[0].top, 30);
        push_key(&mut machine, &mut ui, key_event(0, key_code::HOME, 0));
        assert_eq!(ui.scrolls[0].top, 0);
        push_key(&mut machine, &mut ui, key_event(0, key_code::UP, 0));
        assert_eq!(ui.scrolls[0].top, 0);

        // Track click below the thumb pages down to the end; drag back to 0.
        click(&mut machine, &mut ui, top_y + 55);
        assert_eq!(ui.scrolls[0].top, 30);
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_SCROLL)[3],
            30
        );
        machine
            .bus
            .push_mouse_sample(sb_x, top_y + 40, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(sb_x, top_y + 15, mouse_button::LEFT);
        machine.bus.push_mouse_sample(sb_x, top_y + 15, 0);
        machine.bus.set_mouse(sb_x, top_y + 15, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.scrolls[0].top, 0);
        assert_eq!(ui.scroll_drag, 0);

        // Down button, then update the same control: scroll state is kept.
        click(&mut machine, &mut ui, top_y + 65);
        assert_eq!(ui.scrolls[0].top, 16);
        set_area[5] = (16 << 16) | 8;
        write_request(&mut machine, request_addr, req, &set_area);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(read_top(&mut machine, &mut ui, req), 16);
        req += 1;
        assert_eq!(ui.scrolls.len(), 1);
        assert_eq!(ui.scrolls[0].content_h, 100);

        // control_set_text is not valid for a scroll area.
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 5;
        set_text[4] = 2;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, req, &set_text);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            0
        );

        // A smaller content height clamps the scroll position to 0.
        set_scroll[4] = 50;
        write_request(&mut machine, request_addr, req, &set_scroll);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(read_top(&mut machine, &mut ui, req), 0);
        req += 1;

        // Removing the control clears its scroll state; a read then fails.
        let mut remove = [0u32; REQUEST_WORDS];
        remove[0] = request::CONTROL_REMOVE;
        remove[1] = 1;
        remove[2] = handle;
        remove[3] = 5;
        write_request(&mut machine, request_addr, req, &remove);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(read_top(&mut machine, &mut ui, req), ERR_BAD_COMMAND);
        req += 1;
        assert!(ui.scrolls.is_empty());

        // Closing the window clears scroll state too.
        write_request(&mut machine, request_addr, req, &set_area);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        write_request(&mut machine, request_addr, req, &set_scroll);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.scrolls.len(), 1);
        let mut close = [0u32; REQUEST_WORDS];
        close[0] = request::WINDOW_CLOSE;
        close[2] = handle;
        write_request(&mut machine, request_addr, req, &close);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.scrolls.is_empty());
    }

    #[test]
    fn service_dialog_alert_confirm_and_cancel() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        let mut req_index = 1u32;
        let dialog_request = |machine: &mut Machine,
                              ui: &mut UiService,
                              index: &mut u32,
                              kind: u32,
                              buttons: u32,
                              title: &[u8],
                              message: &[u8]|
         -> u32 {
            let mut text = Vec::new();
            text.extend_from_slice(title);
            text.extend_from_slice(message);
            write_stage_text(machine, stage_addr, &text);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::DIALOG_REQUEST;
            words[1] = 1;
            words[2] = handle;
            words[3] = kind;
            words[4] = buttons;
            words[5] = title.len() as u32;
            words[6] = message.len() as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *index, &words);
            *index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };

        // Alert: one OK button. A second dialog for the same window is
        // rejected while the first is open.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_ALERT,
                0,
                b"Alert",
                b"Hello"
            ),
            1
        );
        assert_eq!(ui.dialogs.len(), 1);
        assert_eq!(ui.dialogs[0].title_len, 5);
        assert_eq!(&ui.dialogs[0].title[..5], b"Alert");
        assert_eq!(&ui.dialogs[0].message[..5], b"Hello");
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                DIALOG_BUTTON_YES,
                b"No",
                b""
            ),
            0
        );
        let layout = ui.dialog_layout(&ui.dialogs[0]);
        assert_eq!(layout.button_count, 1);
        assert_eq!(layout.buttons[0].0, DIALOG_BUTTON_OK);
        let (dialog_x, dialog_y) = (layout.x, layout.y);
        assert!(dialog_x >= 0 && dialog_y >= 0);
        assert!(layout.x + layout.w as i32 <= 640);
        // Clicking the owner window away from the dialog does not reach the
        // app while the dialog is open.
        machine.bus.set_mouse(61, 66, mouse_button::LEFT);
        let _ = ui.service(&mut machine.bus, 0);
        machine.bus.set_mouse(61, 66, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.dialogs.len(), 1);
        // Enter presses the focused OK button and answers the alert.
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert!(ui.dialogs.is_empty());
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_DIALOG);
        assert_eq!(event[0], handle);
        assert_eq!(event[1], WINDOW_EVENT_DIALOG);
        assert_eq!(event[2], DIALOG_BUTTON_OK);
        assert_eq!(event[3], 0);

        // Escape answers an alert with OK too.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_ALERT,
                0,
                b"Alert",
                b"Again"
            ),
            1
        );
        push_key(&mut machine, &mut ui, key_event(0, key_code::ESCAPE, 0));
        assert!(ui.dialogs.is_empty());
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_DIALOG)[2],
            DIALOG_BUTTON_OK
        );

        // Confirm with all three buttons: click No.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                DIALOG_BUTTON_YES | DIALOG_BUTTON_NO | DIALOG_BUTTON_CANCEL,
                b"Confirm",
                b"Pick one"
            ),
            1
        );
        let layout = ui.dialog_layout(&ui.dialogs[0]);
        assert_eq!(layout.button_count, 3);
        assert_eq!(layout.buttons[0].0, DIALOG_BUTTON_YES);
        assert_eq!(layout.buttons[1].0, DIALOG_BUTTON_NO);
        assert_eq!(layout.buttons[2].0, DIALOG_BUTTON_CANCEL);
        let (button_x, button_w) = (layout.buttons[1].1, layout.buttons[1].2);
        let click_x = button_x + button_w as i32 / 2;
        let click_y = layout.button_y + 10;
        machine
            .bus
            .push_mouse_sample(click_x as u32, click_y as u32, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(click_x as u32, click_y as u32, 0);
        machine.bus.set_mouse(click_x as u32, click_y as u32, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.dialogs.is_empty());
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_DIALOG)[2],
            DIALOG_BUTTON_NO
        );

        // Escape chooses Cancel when the dialog has a Cancel button.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                DIALOG_BUTTON_YES | DIALOG_BUTTON_NO | DIALOG_BUTTON_CANCEL,
                b"Confirm",
                b"Escape"
            ),
            1
        );
        push_key(&mut machine, &mut ui, key_event(0, key_code::ESCAPE, 0));
        assert!(ui.dialogs.is_empty());
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_DIALOG)[2],
            DIALOG_BUTTON_CANCEL
        );

        // Confirm with Yes and No: Escape does nothing; Tab moves focus from
        // Yes to No and Enter chooses No.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                DIALOG_BUTTON_YES | DIALOG_BUTTON_NO,
                b"Confirm",
                b"Tab"
            ),
            1
        );
        let events_before = machine
            .bus
            .read_ram32(event_addr + (RING_WRITE as u32) * 4)
            .unwrap();
        push_key(&mut machine, &mut ui, key_event(0, key_code::ESCAPE, 0));
        assert_eq!(ui.dialogs.len(), 1);
        assert_eq!(
            machine
                .bus
                .read_ram32(event_addr + (RING_WRITE as u32) * 4)
                .unwrap(),
            events_before
        );
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(ui.dialogs[0].focus, 1);
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::TAB, key_flag::SHIFT),
        );
        assert_eq!(ui.dialogs[0].focus, 0);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert!(ui.dialogs.is_empty());
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_DIALOG)[2],
            DIALOG_BUTTON_NO
        );

        // Invalid requests are rejected.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                0,
                b"Bad",
                b""
            ),
            0
        );
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                DIALOG_BUTTON_OK,
                b"Bad",
                b""
            ),
            0
        );
        assert_eq!(
            dialog_request(&mut machine, &mut ui, &mut req_index, 9, 0, b"Bad", b""),
            0
        );
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_ALERT,
                0,
                &[b'x'; 32],
                b""
            ),
            0
        );

        // Closing the window cancels its dialog.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                DIALOG_BUTTON_YES | DIALOG_BUTTON_NO,
                b"Confirm",
                b"Close"
            ),
            1
        );
        assert_eq!(ui.dialogs.len(), 1);
        let mut close = [0u32; REQUEST_WORDS];
        close[0] = request::WINDOW_CLOSE;
        close[2] = handle;
        write_request(&mut machine, request_addr, req_index, &close);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.dialogs.is_empty());
    }

    struct MockFiles {
        dirs: Vec<String>,
        files: Vec<(String, Vec<u8>)>,
        /// Open read handles: file index and byte offset.
        handles: Vec<(usize, usize)>,
    }

    impl sver_vm::HostFiles for MockFiles {
        fn open(&mut self, path: &str, write: bool) -> Result<u32, sver_vm::FileError> {
            if write {
                return Err(sver_vm::FileError::Io);
            }
            match self.files.iter().position(|(name, _)| name == path) {
                Some(index) => {
                    self.handles.push((index, 0));
                    Ok(self.handles.len() as u32)
                }
                None => Err(sver_vm::FileError::NotFound),
            }
        }

        fn read(&mut self, handle: u32, buf: &mut [u8]) -> Result<usize, sver_vm::FileError> {
            let slot = (handle as usize)
                .checked_sub(1)
                .and_then(|index| self.handles.get_mut(index))
                .ok_or(sver_vm::FileError::Io)?;
            let data = &self.files[slot.0].1;
            let remaining = &data[slot.1.min(data.len())..];
            let count = remaining.len().min(buf.len());
            buf[..count].copy_from_slice(&remaining[..count]);
            slot.1 += count;
            Ok(count)
        }

        fn write(&mut self, _handle: u32, _data: &[u8]) -> Result<usize, sver_vm::FileError> {
            Err(sver_vm::FileError::Io)
        }

        fn close(&mut self, handle: u32) -> Result<(), sver_vm::FileError> {
            let Some(slot) = (handle as usize)
                .checked_sub(1)
                .and_then(|index| self.handles.get_mut(index))
            else {
                return Err(sver_vm::FileError::Io);
            };
            slot.0 = usize::MAX;
            Ok(())
        }

        fn create(&mut self, _path: &str) -> Result<(), sver_vm::FileError> {
            Err(sver_vm::FileError::Io)
        }

        fn delete(&mut self, _path: &str) -> Result<(), sver_vm::FileError> {
            Err(sver_vm::FileError::Io)
        }

        fn stat(&mut self, path: &str) -> Result<sver_vm::FileStat, sver_vm::FileError> {
            if self.dirs.iter().any(|dir| dir == path) {
                return Ok(sver_vm::FileStat {
                    kind: FileKind::Dir,
                    size: 0,
                });
            }
            if let Some((_, data)) = self.files.iter().find(|(name, _)| name == path) {
                return Ok(sver_vm::FileStat {
                    kind: FileKind::File,
                    size: data.len() as u32,
                });
            }
            Err(sver_vm::FileError::NotFound)
        }

        fn mkdir(&mut self, path: &str) -> Result<(), sver_vm::FileError> {
            if path.is_empty()
                || self.dirs.iter().any(|dir| dir == path)
                || self.files.iter().any(|(name, _)| name == path)
            {
                return Err(sver_vm::FileError::Io);
            }
            let parent = match path.rfind('/') {
                Some(position) => &path[..position],
                None => "",
            };
            if !parent.is_empty() && !self.dirs.iter().any(|dir| dir == parent) {
                return Err(sver_vm::FileError::NotFound);
            }
            self.dirs.push(path.to_string());
            Ok(())
        }

        fn list(&mut self, path: &str) -> Result<Vec<sver_vm::DirEntry>, sver_vm::FileError> {
            let prefix = if path.is_empty() {
                String::new()
            } else {
                format!("{path}/")
            };
            let mut entries = Vec::new();
            for dir in &self.dirs {
                if let Some(rest) = dir.strip_prefix(&prefix) {
                    if !rest.is_empty() && !rest.contains('/') {
                        entries.push(sver_vm::DirEntry {
                            name: rest.to_string(),
                            kind: FileKind::Dir,
                            size: 0,
                        });
                    }
                }
            }
            for (name, data) in &self.files {
                if let Some(rest) = name.strip_prefix(&prefix) {
                    if !rest.is_empty() && !rest.contains('/') {
                        entries.push(sver_vm::DirEntry {
                            name: rest.to_string(),
                            kind: FileKind::File,
                            size: data.len() as u32,
                        });
                    }
                }
            }
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(entries)
        }
    }

    #[test]
    fn service_file_dialog_open_save_click_and_path() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        machine.bus.set_host_files(Box::new(MockFiles {
            dirs: vec![
                "apps".to_string(),
                "apps/editor".to_string(),
                "apps/editor/sub".to_string(),
            ],
            files: vec![
                ("apps/editor/main.rs".to_string(), b"fn main() {}".to_vec()),
                ("apps/editor/notes.txt".to_string(), b"notes".to_vec()),
                ("apps/editor/sub/inner.txt".to_string(), b"inner".to_vec()),
            ],
            handles: Vec::new(),
        }));
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);

        let mut req_index = 1u32;
        let dialog_request = |machine: &mut Machine,
                              ui: &mut UiService,
                              index: &mut u32,
                              kind: u32,
                              title: &[u8],
                              app_id: &[u8]|
         -> u32 {
            let mut data = Vec::new();
            data.extend_from_slice(title);
            data.extend_from_slice(app_id);
            write_stage_text(machine, stage_addr, &data);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::FILE_DIALOG;
            words[1] = 1;
            words[2] = handle;
            words[3] = kind;
            words[4] = title.len() as u32;
            words[5] = app_id.len() as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *index, &words);
            *index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            reply_value(machine, request_addr)
        };
        let path_request =
            |machine: &mut Machine, ui: &mut UiService, index: &mut u32, capacity: u32| -> u32 {
                let mut words = [0u32; REQUEST_WORDS];
                words[0] = request::FILE_DIALOG_PATH;
                words[1] = 1;
                words[2] = handle;
                words[3] = capacity;
                words[REQUEST_HEADER_WORDS] = stage_addr;
                write_request(machine, request_addr, *index, &words);
                *index += 1;
                let _ = ui.service(&mut machine.bus, 0);
                reply_value(machine, request_addr)
            };

        // Open starts in apps/<id> and lists folders first, with ".." on top.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                FILE_DIALOG_OPEN,
                b"Open",
                b"editor"
            ),
            1
        );
        assert_eq!(ui.file_dialogs.len(), 1);
        assert_eq!(ui.file_dialogs[0].dir, "apps/editor");
        let names: Vec<&str> = ui.file_dialogs[0]
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, vec!["..", "sub", "main.rs", "notes.txt"]);
        assert!(ui.snapshot()[0].dialog.is_some());
        // A second dialog for the same window is rejected.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                FILE_DIALOG_OPEN,
                b"Again",
                b"editor"
            ),
            0
        );

        // Arrow keys select a row and fill the name field. Submitting a folder
        // opens it instead of choosing a path.
        push_key(&mut machine, &mut ui, key_event(0, key_code::DOWN, 0));
        assert_eq!(ui.file_dialogs[0].selected, Some(0));
        assert_eq!(ui.file_dialogs[0].name, b"..");
        push_key(&mut machine, &mut ui, key_event(0, key_code::DOWN, 0));
        assert_eq!(ui.file_dialogs[0].name, b"sub");
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(ui.file_dialogs.len(), 1);
        assert_eq!(ui.file_dialogs[0].dir, "apps/editor/sub");
        assert!(ui.file_dialogs[0].name.is_empty());
        // ".." goes back to the parent folder.
        push_key(&mut machine, &mut ui, key_event(0, key_code::DOWN, 0));
        assert_eq!(ui.file_dialogs[0].name, b"..");
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(ui.file_dialogs[0].dir, "apps/editor");

        // Typing a file name and pressing Enter chooses the path.
        for byte in b"main.rs" {
            push_key(&mut machine, &mut ui, key_event(*byte as u32, 0, 0));
        }
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert!(ui.file_dialogs.is_empty());
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_FILE_DIALOG);
        assert_eq!(event[0], handle);
        assert_eq!(event[1], WINDOW_EVENT_FILE_DIALOG);
        assert_eq!(event[2], 1);
        assert_eq!(event[3], 0);
        let length = path_request(&mut machine, &mut ui, &mut req_index, 64);
        assert_eq!(length, "apps/editor/main.rs".len() as u32);
        assert_eq!(
            stage_bytes(&machine, stage_addr, length as usize),
            b"apps/editor/main.rs"
        );
        assert_eq!(
            path_request(&mut machine, &mut ui, &mut req_index, 4),
            ERR_TOO_SMALL
        );

        // A click on a folder fills the name field. A click on a file fills it
        // too, and Enter chooses it.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                FILE_DIALOG_OPEN,
                b"Open",
                b"editor"
            ),
            1
        );
        let layout = ui.file_dialog_layout(&ui.file_dialogs[0]);
        let folder_x = layout.list_x + 20;
        let folder_y = layout.list_y + 1 + FILE_DIALOG_ROW_H as i32 + 8;
        machine
            .bus
            .push_mouse_sample(folder_x as u32, folder_y as u32, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(folder_x as u32, folder_y as u32, 0);
        machine.bus.set_mouse(folder_x as u32, folder_y as u32, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.file_dialogs.len(), 1);
        assert_eq!(ui.file_dialogs[0].name, b"sub");
        assert_eq!(ui.file_dialogs[0].selected, Some(1));
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(ui.file_dialogs[0].dir, "apps/editor/sub");

        // Escape cancels and clears the chosen path.
        push_key(&mut machine, &mut ui, key_event(0, key_code::ESCAPE, 0));
        assert!(ui.file_dialogs.is_empty());
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_FILE_DIALOG);
        assert_eq!(event[2], 0);
        assert_eq!(
            path_request(&mut machine, &mut ui, &mut req_index, 64),
            ERR_BAD_COMMAND
        );

        // Save of an existing file asks Yes/No. No returns to the dialog;
        // Yes chooses the path.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                FILE_DIALOG_SAVE,
                b"Save",
                b"editor"
            ),
            1
        );
        for byte in b"main.rs" {
            push_key(&mut machine, &mut ui, key_event(*byte as u32, 0, 0));
        }
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert!(ui.file_dialogs[0].overwrite);
        assert_eq!(ui.file_dialogs[0].confirm_focus, 1);
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert!(!ui.file_dialogs[0].overwrite);
        assert_eq!(ui.file_dialogs.len(), 1);
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::RIGHT, 0));
        assert_eq!(ui.file_dialogs[0].confirm_focus, 0);
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert!(ui.file_dialogs.is_empty());
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_FILE_DIALOG);
        assert_eq!(event[2], 1);
        let length = path_request(&mut machine, &mut ui, &mut req_index, 64);
        assert_eq!(
            stage_bytes(&machine, stage_addr, length as usize),
            b"apps/editor/main.rs"
        );

        // Save of a new file chooses the path without a question.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                FILE_DIALOG_SAVE,
                b"Save",
                b"editor"
            ),
            1
        );
        for byte in b"new.txt" {
            push_key(&mut machine, &mut ui, key_event(*byte as u32, 0, 0));
        }
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert!(ui.file_dialogs.is_empty());
        let length = path_request(&mut machine, &mut ui, &mut req_index, 64);
        assert_eq!(
            stage_bytes(&machine, stage_addr, length as usize),
            b"apps/editor/new.txt"
        );

        // Closing the window cancels its file dialog and clears the path.
        assert_eq!(
            dialog_request(
                &mut machine,
                &mut ui,
                &mut req_index,
                FILE_DIALOG_OPEN,
                b"Open",
                b"editor"
            ),
            1
        );
        let mut close = [0u32; REQUEST_WORDS];
        close[0] = request::WINDOW_CLOSE;
        close[2] = handle;
        write_request(&mut machine, request_addr, req_index, &close);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.file_dialogs.is_empty());
        assert_eq!(
            path_request(&mut machine, &mut ui, &mut req_index, 64),
            ERR_BAD_COMMAND
        );
    }

    #[test]
    fn service_file_dialog_name_edit_and_new_folder() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        machine.bus.set_host_files(Box::new(MockFiles {
            dirs: vec!["apps".to_string(), "apps/editor".to_string()],
            files: vec![("apps/editor/main.rs".to_string(), b"fn main() {}".to_vec())],
            handles: Vec::new(),
        }));
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);

        let mut data = Vec::new();
        data.extend_from_slice(b"Open");
        data.extend_from_slice(b"editor");
        write_stage_text(&mut machine, stage_addr, &data);
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::FILE_DIALOG;
        words[1] = 1;
        words[2] = handle;
        words[3] = FILE_DIALOG_OPEN;
        words[4] = 4;
        words[5] = 6;
        words[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);

        // Typing, arrows, Backspace and Shift+Right selection in the name field.
        for byte in b"abcd" {
            push_key(&mut machine, &mut ui, key_event(*byte as u32, 0, 0));
        }
        assert_eq!(ui.file_dialogs[0].name, b"abcd");
        assert_eq!(ui.file_dialogs[0].caret, 4);
        push_key(&mut machine, &mut ui, key_event(0, key_code::LEFT, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::LEFT, 0));
        assert_eq!(ui.file_dialogs[0].caret, 2);
        push_key(&mut machine, &mut ui, key_event(0, key_code::BACKSPACE, 0));
        assert_eq!(ui.file_dialogs[0].name, b"acd");
        assert_eq!(ui.file_dialogs[0].caret, 1);
        push_key(&mut machine, &mut ui, key_event(b'X' as u32, 0, 0));
        assert_eq!(ui.file_dialogs[0].name, b"aXcd");
        assert_eq!(ui.file_dialogs[0].caret, 2);
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::RIGHT, key_flag::SHIFT),
        );
        assert_eq!(ui.file_dialogs[0].anchor, 2);
        assert_eq!(ui.file_dialogs[0].caret, 3);
        // Ctrl+A selects all; typing replaces the selection.
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'a' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(ui.file_dialogs[0].anchor, 0);
        assert_eq!(ui.file_dialogs[0].caret, 4);
        push_key(&mut machine, &mut ui, key_event(b'z' as u32, 0, 0));
        assert_eq!(ui.file_dialogs[0].name, b"z");
        assert_eq!(ui.file_dialogs[0].caret, 1);

        // A click in the name field moves the caret.
        let layout = ui.file_dialog_layout(&ui.file_dialogs[0]);
        let field_x = (layout.field_x + 4) as u32;
        let field_y = (layout.field_y + 6) as u32;
        machine
            .bus
            .push_mouse_sample(field_x, field_y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(field_x, field_y, 0);
        machine.bus.set_mouse(field_x, field_y, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.file_dialogs[0].caret, 0);
        push_key(&mut machine, &mut ui, key_event(b'a' as u32, 0, 0));
        assert_eq!(ui.file_dialogs[0].name, b"az");
        assert_eq!(ui.file_dialogs[0].caret, 1);

        // New folder uses the name field, adds the folder and selects it.
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'a' as u32, 0, key_flag::CTRL),
        );
        for byte in b"made" {
            push_key(&mut machine, &mut ui, key_event(*byte as u32, 0, 0));
        }
        let layout = ui.file_dialog_layout(&ui.file_dialogs[0]);
        let (_, button_x, button_w) = layout.buttons[..layout.button_count]
            .iter()
            .find(|&&(button, _, _)| button == 2)
            .copied()
            .unwrap();
        let click_x = (button_x + button_w as i32 / 2) as u32;
        let click_y = (layout.button_y + DIALOG_BUTTON_H as i32 / 2) as u32;
        machine
            .bus
            .push_mouse_sample(click_x, click_y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(click_x, click_y, 0);
        machine.bus.set_mouse(click_x, click_y, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.file_dialogs[0].dir, "apps/editor");
        let names: Vec<&str> = ui.file_dialogs[0]
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, vec!["..", "made", "main.rs"]);
        assert_eq!(ui.file_dialogs[0].name, b"made");
        assert_eq!(ui.file_dialogs[0].selected, Some(1));
        assert_eq!(ui.file_dialogs[0].caret, 4);
        // Enter opens the new folder.
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(ui.file_dialogs[0].dir, "apps/editor/made");
        assert!(ui.file_dialogs[0].name.is_empty());
        // An empty name makes a folder called `new folder`.
        machine
            .bus
            .push_mouse_sample(click_x, click_y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(click_x, click_y, 0);
        machine.bus.set_mouse(click_x, click_y, 0);
        let _ = ui.service(&mut machine.bus, 0);
        let names: Vec<&str> = ui.file_dialogs[0]
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, vec!["..", "new folder"]);
        assert_eq!(ui.file_dialogs[0].name, b"new folder");
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(ui.file_dialogs[0].dir, "apps/editor/made/new folder");
        push_key(&mut machine, &mut ui, key_event(0, key_code::ESCAPE, 0));
        assert!(ui.file_dialogs.is_empty());
    }

    #[test]
    fn list_scroll_keeps_selection_visible() {
        let mut list = ListItems {
            window: 1,
            control: 1,
            items: vec![Vec::new(); 6],
            selected: 0,
            top: 0,
        };
        adjust_list_scroll(&mut list, 4);
        assert_eq!(list.top, 0);
        list.selected = 5;
        adjust_list_scroll(&mut list, 4);
        assert_eq!(list.top, 2);
        list.selected = 1;
        adjust_list_scroll(&mut list, 4);
        assert_eq!(list.top, 1);
        list.items.truncate(2);
        list.top = 5;
        adjust_list_scroll(&mut list, 4);
        assert_eq!(list.top, 0);
    }

    #[test]
    fn service_list_items_selection_scroll_and_keys() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (120u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        // List control 4 at client (8, 8), 120 x 72, placeholder "Pick".
        write_stage_text(&mut machine, stage_addr, b"Pick");
        let mut set_list = [0u32; REQUEST_WORDS];
        set_list[0] = request::CONTROL_SET;
        set_list[1] = 1;
        set_list[2] = handle;
        set_list[3] = (4 << 16) | control_kind::LIST;
        set_list[4] = 4;
        set_list[5] = (8 << 16) | 8;
        set_list[6] = (72 << 16) | 120;
        set_list[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_list);
        let _ = ui.service(&mut machine.bus, 0);

        for (index, text) in [(2u32, "Alpha"), (3, "Beta"), (4, "Gamma")] {
            write_stage_text(&mut machine, stage_addr, text.as_bytes());
            let mut add = [0u32; REQUEST_WORDS];
            add[0] = request::CONTROL_LIST_ADD;
            add[1] = 1;
            add[2] = handle;
            add[3] = 4;
            add[4] = text.len() as u32;
            add[5] = stage_addr;
            write_request(&mut machine, request_addr, index, &add);
            let _ = ui.service(&mut machine.bus, 0);
            assert_eq!(
                machine
                    .bus
                    .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                    .unwrap(),
                1
            );
        }

        // Click row 1 ("Beta"): list top-left is at (49, 64), row 1 at y 81..97.
        machine.bus.push_mouse_sample(61, 89, mouse_button::LEFT);
        machine.bus.push_mouse_sample(61, 89, 0);
        machine.bus.set_mouse(61, 89, 0);
        let _ = ui.service(&mut machine.bus, 0);
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), handle);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            WINDOW_EVENT_SELECT
        );
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 4);
        assert_eq!(machine.bus.read_ram32(slot + 12).unwrap(), 1);

        let mut get_text = [0u32; REQUEST_WORDS];
        get_text[0] = request::CONTROL_GET_TEXT;
        get_text[1] = 1;
        get_text[2] = handle;
        get_text[3] = 4;
        get_text[4] = 16;
        get_text[5] = stage_addr;
        let mut req = 5u32;
        let read_selected = |machine: &mut Machine, ui: &mut UiService, req: u32| -> Vec<u8> {
            write_request(machine, request_addr, req, &get_text);
            let _ = ui.service(&mut machine.bus, 0);
            let len = machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap();
            stage_bytes(machine, stage_addr, len as usize)
        };
        assert_eq!(read_selected(&mut machine, &mut ui, req), b"Beta");
        req += 1;

        // Down selects Gamma, Up twice selects Alpha.
        push_key(&mut machine, &mut ui, key_event(0, key_code::DOWN, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event[1], WINDOW_EVENT_SELECT);
        assert_eq!(event[3], 2);
        assert_eq!(read_selected(&mut machine, &mut ui, req), b"Gamma");
        req += 1;
        push_key(&mut machine, &mut ui, key_event(0, key_code::UP, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::UP, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event[3], 0);
        assert_eq!(read_selected(&mut machine, &mut ui, req), b"Alpha");
        req += 1;

        // Enter sends a press event for the list.
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event[1], WINDOW_EVENT_PRESS);
        assert_eq!(event[2], 4);

        // Clear, add one item, update the same control: items are kept.
        let mut clear = [0u32; REQUEST_WORDS];
        clear[0] = request::CONTROL_LIST_CLEAR;
        clear[1] = 1;
        clear[2] = handle;
        clear[3] = 4;
        write_request(&mut machine, request_addr, req, &clear);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(read_selected(&mut machine, &mut ui, req), b"");
        req += 1;

        write_stage_text(&mut machine, stage_addr, b"One");
        let mut add = [0u32; REQUEST_WORDS];
        add[0] = request::CONTROL_LIST_ADD;
        add[1] = 1;
        add[2] = handle;
        add[3] = 4;
        add[4] = 3;
        add[5] = stage_addr;
        write_request(&mut machine, request_addr, req, &add);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(read_selected(&mut machine, &mut ui, req), b"One");
        req += 1;

        write_stage_text(&mut machine, stage_addr, b"Other");
        set_list[5] = (32 << 16) | 8;
        write_request(&mut machine, request_addr, req, &set_list);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(read_selected(&mut machine, &mut ui, req), b"One");
        req += 1;

        // control_set_text is not valid for a list.
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 4;
        set_text[4] = 2;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, req, &set_text);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            0
        );

        // Removing the control clears its items.
        let mut remove = [0u32; REQUEST_WORDS];
        remove[0] = request::CONTROL_REMOVE;
        remove[1] = 1;
        remove[2] = handle;
        remove[3] = 4;
        write_request(&mut machine, request_addr, req, &remove);
        req += 1;
        let _ = ui.service(&mut machine.bus, 0);
        write_request(&mut machine, request_addr, req, &add);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            0
        );
        assert!(ui.lists.is_empty());
    }

    #[test]
    fn service_keeps_fast_clicks_from_the_sample_queue() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        write_stage_text(&mut machine, stage_addr, b"Go");
        let mut set_button = [0u32; REQUEST_WORDS];
        set_button[0] = request::CONTROL_SET;
        set_button[1] = 1;
        set_button[2] = handle;
        set_button[3] = (2 << 16) | control_kind::BUTTON;
        set_button[4] = 2;
        set_button[5] = (32 << 16) | 8;
        set_button[6] = (20 << 16) | 80;
        set_button[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_button);
        let _ = ui.service(&mut machine.bus, 0);

        // Two full clicks happen between host frames: only samples are queued
        // and the current button state is already released.
        for _ in 0..2 {
            machine.bus.push_mouse_sample(54, 93, mouse_button::LEFT);
            machine.bus.push_mouse_sample(54, 93, 0);
        }
        machine.bus.set_mouse(54, 93, 0);
        assert!(ui.service(&mut machine.bus, 0));
        assert_eq!(machine.bus.take_mouse_sample(), None);
        let press_slot = |index: usize| {
            let addr = event_addr + event_slot_offset(index as u32);
            [
                machine.bus.read_ram32(addr).unwrap(),
                machine.bus.read_ram32(addr + 4).unwrap(),
                machine.bus.read_ram32(addr + 8).unwrap(),
            ]
        };
        // Each click queues press, mouse down and mouse up events.
        assert_eq!(press_slot(0), [handle, WINDOW_EVENT_PRESS, 2]);
        assert_eq!(press_slot(3), [handle, WINDOW_EVENT_PRESS, 2]);
    }

    #[test]
    fn service_controls_text_and_button_press() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        assert!(ui.service(&mut machine.bus, 0));
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();
        assert_ne!(handle, 0);

        // Add a label and a button. Both requests use the stage buffer.
        write_stage_text(&mut machine, stage_addr, b"Hi");
        let mut set_label = [0u32; REQUEST_WORDS];
        set_label[0] = request::CONTROL_SET;
        set_label[1] = 1;
        set_label[2] = handle;
        set_label[3] = (2 << 16) | control_kind::LABEL;
        set_label[4] = 1;
        set_label[5] = (8 << 16) | 8;
        set_label[6] = (16 << 16) | 80;
        set_label[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_label);
        assert!(!ui.service(&mut machine.bus, 0));
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );

        write_stage_text(&mut machine, stage_addr, b"Go");
        let mut set_button = [0u32; REQUEST_WORDS];
        set_button[0] = request::CONTROL_SET;
        set_button[1] = 1;
        set_button[2] = handle;
        set_button[3] = (2 << 16) | control_kind::BUTTON;
        set_button[4] = 2;
        set_button[5] = (32 << 16) | 8;
        set_button[6] = (20 << 16) | 80;
        set_button[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 2, &set_button);
        assert!(!ui.service(&mut machine.bus, 0));
        ui.render_if_dirty(&mut machine.bus, 0);
        // Window is at (40, 40); the button starts at client (8, 32).
        assert_eq!(machine.bus.display().gray_pixel(49, 88), Some(8));
        assert_eq!(machine.bus.display().gray_pixel(50, 89), Some(12));

        // A left click on the button sends a press event for control 2.
        machine.bus.set_mouse(54, 93, mouse_button::LEFT);
        assert!(ui.service(&mut machine.bus, 0));
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), handle);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            WINDOW_EVENT_PRESS
        );
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 2);
        assert_eq!(machine.bus.read_ram32(slot + 12).unwrap(), 1);
        machine.bus.set_mouse(54, 93, 0);
        let _ = ui.service(&mut machine.bus, 0);

        // Read the label text back through the stage buffer.
        let mut get_text = [0u32; REQUEST_WORDS];
        get_text[0] = request::CONTROL_GET_TEXT;
        get_text[1] = 1;
        get_text[2] = handle;
        get_text[3] = 1;
        get_text[4] = 16;
        get_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 3, &get_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            2
        );
        assert_eq!(
            machine.bus.read_ram32(stage_addr).unwrap(),
            u32::from_le_bytes(*b"Hi\0\0")
        );

        // Change the label text and read it back.
        write_stage_text(&mut machine, stage_addr, b"Hello");
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 1;
        set_text[4] = 5;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 4, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        write_request(&mut machine, request_addr, 5, &get_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            5
        );
        assert_eq!(
            machine.bus.read_ram32(stage_addr).unwrap(),
            u32::from_le_bytes(*b"Hell")
        );
        assert_eq!(
            machine.bus.read_ram32(stage_addr + 4).unwrap() & 0xff,
            b'o' as u32
        );

        // Remove the label; a read now reports a bad command.
        let mut remove = [0u32; REQUEST_WORDS];
        remove[0] = request::CONTROL_REMOVE;
        remove[1] = 1;
        remove[2] = handle;
        remove[3] = 1;
        write_request(&mut machine, request_addr, 6, &remove);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        write_request(&mut machine, request_addr, 7, &get_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            ERR_BAD_COMMAND
        );

        // A present request shows the current screen at once.
        let mut present = [0u32; REQUEST_WORDS];
        present[0] = request::WINDOW_PRESENT;
        present[1] = 1;
        present[2] = handle;
        write_request(&mut machine, request_addr, 8, &present);
        assert!(ui.service(&mut machine.bus, 0));
    }

    #[test]
    fn service_agent_snapshot_and_actions() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let event_write = |machine: &sver_vm::Machine| machine.bus.read_ram32(event_addr).unwrap();

        let mut req_index = 0u32;
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::WINDOW_CREATE;
        words[1] = 1;
        words[3] = (160u32 << 16) | 200;
        words[4] = 4;
        words[5] = 42;
        words[REQUEST_HEADER_WORDS] = u32::from_le_bytes(*b"Test");
        write_request(&mut machine, request_addr, req_index, &words);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();
        assert_ne!(handle, 0);

        let set_control = |machine: &mut Machine,
                           ui: &mut UiService,
                           req_index: &mut u32,
                           kind: u32,
                           id: u32,
                           x: u16,
                           y: u16,
                           w: u16,
                           h: u16,
                           label: &[u8]|
         -> u32 {
            write_stage_text(machine, stage_addr, label);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_SET;
            words[1] = 1;
            words[2] = handle;
            words[3] = ((label.len() as u32) << 16) | kind;
            words[4] = id;
            words[5] = ((y as u32) << 16) | x as u32;
            words[6] = ((h as u32) << 16) | w as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::LABEL,
                1,
                8,
                8,
                80,
                16,
                b"Count"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                2,
                8,
                28,
                80,
                20,
                b"Add"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_FIELD,
                3,
                8,
                52,
                120,
                20,
                b"Name"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::LIST,
                4,
                8,
                76,
                120,
                48,
                b"Pick"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::SCROLL_AREA,
                5,
                140,
                8,
                40,
                60,
                b"Items"
            ),
            1
        );

        let add_item = |machine: &mut Machine,
                        ui: &mut UiService,
                        req_index: &mut u32,
                        id: u32,
                        text: &[u8]|
         -> u32 {
            write_stage_text(machine, stage_addr, text);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_LIST_ADD;
            words[1] = 1;
            words[2] = handle;
            words[3] = id;
            words[4] = text.len() as u32;
            words[5] = stage_addr;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };
        for item in [b"Apple".as_slice(), b"Pear".as_slice(), b"Fig".as_slice()] {
            assert_eq!(add_item(&mut machine, &mut ui, &mut req_index, 4, item), 1);
        }

        let mut scroll = [0u32; REQUEST_WORDS];
        scroll[0] = request::CONTROL_SCROLL_SET;
        scroll[1] = 1;
        scroll[2] = handle;
        scroll[3] = 5;
        scroll[4] = 200;
        write_request(&mut machine, request_addr, req_index, &scroll);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);

        let open_dialog = |machine: &mut Machine,
                           ui: &mut UiService,
                           req_index: &mut u32,
                           kind: u32,
                           buttons: u32,
                           title: &[u8],
                           message: &[u8]|
         -> u32 {
            let mut text = Vec::new();
            text.extend_from_slice(title);
            text.extend_from_slice(message);
            write_stage_text(machine, stage_addr, &text);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::DIALOG_REQUEST;
            words[1] = 1;
            words[2] = handle;
            words[3] = kind;
            words[4] = buttons;
            words[5] = title.len() as u32;
            words[6] = message.len() as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };
        assert_eq!(
            open_dialog(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_CONFIRM,
                DIALOG_BUTTON_YES | DIALOG_BUTTON_NO,
                b"Confirm",
                b"Clear?"
            ),
            1
        );

        // Snapshot: one focused window with five controls and a dialog.
        let windows = ui.snapshot();
        assert_eq!(windows.len(), 1);
        let window = &windows[0];
        assert_eq!(window.handle, handle);
        assert_eq!(window.title, "Test");
        assert_eq!((window.x, window.y, window.w, window.h), (40, 40, 202, 177));
        assert!(window.focus);
        assert_eq!(window.controls.len(), 5);
        // Window at (40, 40); the button starts at client (8, 28).
        let button = &window.controls[1];
        assert_eq!(button.id, 2);
        assert_eq!(button.role, "button");
        assert_eq!(button.name, "Add");
        assert_eq!((button.x, button.y, button.w, button.h), (49, 84, 80, 20));
        assert!(!button.focus);
        assert!(button.list.is_none());
        let field = &window.controls[2];
        assert_eq!(field.role, "text_field");
        assert_eq!(field.name, "Name");
        assert_eq!(field.value, "");
        let list = window.controls[3].list.as_ref().unwrap();
        assert_eq!(list.selected, 0);
        assert_eq!(list.items, ["Apple", "Pear", "Fig"]);
        assert_eq!(window.controls[3].value, "Apple");
        assert_eq!(window.controls[4].scroll, Some((200, 0)));
        let dialog = window.dialog.as_ref().unwrap();
        assert_eq!(dialog.title, "Confirm");
        assert_eq!(dialog.message, "Clear?");
        assert_eq!(dialog.buttons, ["Yes", "No"]);
        assert_eq!(dialog.focus, "Yes");

        // Focus a control; no app event is sent.
        let before = event_write(&machine);
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Focus {
                    window: handle,
                    control: 3
                }
            ),
            Ok(())
        );
        assert_eq!(event_write(&machine), before);
        let windows = ui.snapshot();
        assert!(windows[0].controls[2].focus);
        assert!(!windows[0].controls[1].focus);

        // Set text replaces the value and sends a change event.
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::SetText {
                    window: handle,
                    control: 3,
                    text: "Bob Smith"
                }
            ),
            Ok(())
        );
        assert_eq!(ui.snapshot()[0].controls[2].value, "Bob Smith");
        let event = last_event(&machine, event_addr);
        assert_eq!(event, [handle, WINDOW_EVENT_CHANGE, 3, 9, 0]);

        // Press a button and a list; both send press events.
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Press {
                    window: handle,
                    control: 2
                }
            ),
            Ok(())
        );
        assert_eq!(ui.snapshot()[0].controls[1].focus, true);
        assert_eq!(
            last_event(&machine, event_addr),
            [handle, WINDOW_EVENT_PRESS, 2, 1, 0]
        );

        // Select a list item; the same index again sends no event.
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Select {
                    window: handle,
                    control: 4,
                    index: 2
                }
            ),
            Ok(())
        );
        assert_eq!(
            last_event(&machine, event_addr),
            [handle, WINDOW_EVENT_SELECT, 4, 2, 0]
        );
        let windows = ui.snapshot();
        assert_eq!(windows[0].controls[3].value, "Fig");
        assert_eq!(windows[0].controls[3].list.as_ref().unwrap().selected, 2);
        let before = event_write(&machine);
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Select {
                    window: handle,
                    control: 4,
                    index: 2
                }
            ),
            Ok(())
        );
        assert_eq!(event_write(&machine), before);

        // Answer the dialog with No.
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Answer {
                    window: handle,
                    button: DIALOG_BUTTON_NO
                }
            ),
            Ok(())
        );
        assert_eq!(
            last_event(&machine, event_addr),
            [handle, WINDOW_EVENT_DIALOG, DIALOG_BUTTON_NO, 0, 0]
        );
        assert!(ui.snapshot()[0].dialog.is_none());

        // Errors: bad targets, wrong roles, bad values and buttons.
        let err = |ui: &mut UiService, machine: &mut Machine, action: UiAction| {
            ui.action(&mut machine.bus, action).unwrap_err()
        };
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::Focus {
                    window: 99,
                    control: 1
                }
            )
            .contains("no window")
        );
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::Focus {
                    window: handle,
                    control: 99
                }
            )
            .contains("no control")
        );
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::Press {
                    window: handle,
                    control: 1
                }
            )
            .contains("cannot be pressed")
        );
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::SetText {
                    window: handle,
                    control: 2,
                    text: "x"
                }
            )
            .contains("not a text field")
        );
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::Select {
                    window: handle,
                    control: 4,
                    index: 3
                }
            )
            .contains("out of range")
        );
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::Select {
                    window: handle,
                    control: 2,
                    index: 0
                }
            )
            .contains("not a list")
        );
        let long = "x".repeat(CONTROL_TEXT_MAX + 1);
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::SetText {
                    window: handle,
                    control: 3,
                    text: &long
                }
            )
            .contains("too long")
        );
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::Answer {
                    window: handle,
                    button: DIALOG_BUTTON_YES
                }
            )
            .contains("no open dialog")
        );

        // An alert shows only OK; the snapshot names its focused button.
        assert_eq!(
            open_dialog(
                &mut machine,
                &mut ui,
                &mut req_index,
                DIALOG_ALERT,
                0,
                b"Alert",
                b"Hello"
            ),
            1
        );
        let windows = ui.snapshot();
        let dialog = windows[0].dialog.as_ref().unwrap();
        assert_eq!(dialog.buttons, ["OK"]);
        assert_eq!(dialog.focus, "OK");
        assert!(
            err(
                &mut ui,
                &mut machine,
                UiAction::Answer {
                    window: handle,
                    button: DIALOG_BUTTON_YES
                }
            )
            .contains("no such button")
        );
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Answer {
                    window: handle,
                    button: DIALOG_BUTTON_OK
                }
            ),
            Ok(())
        );
        assert_eq!(
            last_event(&machine, event_addr),
            [handle, WINDOW_EVENT_DIALOG, DIALOG_BUTTON_OK, 0, 0]
        );
    }

    #[test]
    fn service_text_area_edits_scroll_actions_and_long_text() {
        use sver_vm::Machine;
        use sver_vm::input::key_event;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let write_stage = |machine: &mut Machine, bytes: &[u8]| {
            for (index, chunk) in bytes.chunks(4).enumerate() {
                let mut word = [0u8; 4];
                word[..chunk.len()].copy_from_slice(chunk);
                machine
                    .bus
                    .write_ram32(stage_addr + index as u32 * 4, u32::from_le_bytes(word))
                    .unwrap();
            }
        };
        let reply = |machine: &Machine| {
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };

        let mut req_index = 0u32;
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::WINDOW_CREATE;
        words[1] = 1;
        words[3] = (160u32 << 16) | 200;
        words[4] = 4;
        words[5] = 42;
        words[REQUEST_HEADER_WORDS] = u32::from_le_bytes(*b"Test");
        write_request(&mut machine, request_addr, req_index, &words);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply(&machine);
        assert_ne!(handle, 0);

        let set_control = |machine: &mut Machine,
                           ui: &mut UiService,
                           req_index: &mut u32,
                           kind: u32,
                           id: u32,
                           x: u16,
                           y: u16,
                           w: u16,
                           h: u16,
                           label: &[u8]|
         -> u32 {
            write_stage_text(machine, stage_addr, label);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_SET;
            words[1] = 1;
            words[2] = handle;
            words[3] = ((label.len() as u32) << 16) | kind;
            words[4] = id;
            words[5] = ((y as u32) << 16) | x as u32;
            words[6] = ((h as u32) << 16) | w as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap()
        };
        // 120x50 text area: 12 columns, 3 rows.
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_AREA,
                6,
                8,
                8,
                120,
                50,
                b"Write"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_FIELD,
                7,
                8,
                70,
                120,
                18,
                b"Name"
            ),
            1
        );

        // Set text longer than a text field limit: 6 lines, 305 bytes.
        let mut big = Vec::new();
        for line in 0..6u8 {
            big.extend(std::iter::repeat(b'a' + line).take(50));
            if line < 5 {
                big.push(b'\n');
            }
        }
        assert_eq!(big.len(), 305);
        write_stage(&mut machine, &big);
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 6;
        set_text[4] = big.len() as u32;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, req_index, &set_text);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply(&machine), 1);

        let mut get_text = [0u32; REQUEST_WORDS];
        get_text[0] = request::CONTROL_GET_TEXT;
        get_text[1] = 1;
        get_text[2] = handle;
        get_text[3] = 6;
        get_text[4] = TEXT_AREA_TEXT_MAX as u32;
        get_text[5] = stage_addr;
        write_request(&mut machine, request_addr, req_index, &get_text);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply(&machine), 305);
        assert_eq!(stage_bytes(&machine, stage_addr, 305), big);

        // The field kind still rejects text longer than 255 bytes.
        write_stage(&mut machine, &vec![b'x'; 256]);
        let mut set_field = [0u32; REQUEST_WORDS];
        set_field[0] = request::CONTROL_SET_TEXT;
        set_field[1] = 1;
        set_field[2] = handle;
        set_field[3] = 7;
        set_field[4] = 256;
        set_field[5] = stage_addr;
        write_request(&mut machine, request_addr, req_index, &set_field);
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply(&machine), 0);

        // Updating the control keeps its text and caret.
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_AREA,
                6,
                8,
                8,
                120,
                50,
                b"Write"
            ),
            1
        );
        let windows = ui.snapshot();
        let area = &windows[0].controls[0];
        assert_eq!(area.id, 6);
        assert_eq!(area.role, "text_area");
        assert_eq!(area.name, "Write");
        assert_eq!(area.value, String::from_utf8(big.clone()).unwrap());
        assert_eq!((area.x, area.y, area.w, area.h), (49, 64, 120, 50));
        // Six lines of 50 characters wrap at 12 columns into 30 rows.
        assert_eq!(area.text_scroll, Some((30, 0)));
        assert!(!area.focus);

        // Focus moves the caret to the end (last line, column 50).
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Focus {
                    window: handle,
                    control: 6
                }
            ),
            Ok(())
        );
        let windows = ui.snapshot();
        assert!(windows[0].controls[0].focus);
        push_key(&mut machine, &mut ui, key_event(0, key_code::HOME, 0));
        push_key(&mut machine, &mut ui, key_event(b'Z' as u32, 0, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event, [handle, WINDOW_EVENT_CHANGE, 6, 306, 0]);
        let mut expected = big.clone();
        expected.insert(255, b'Z');
        assert_eq!(
            ui.snapshot()[0].controls[0].value,
            String::from_utf8(expected.clone()).unwrap()
        );

        // End of line, Enter and a character make a new line below the visible rows.
        push_key(&mut machine, &mut ui, key_event(0, key_code::END, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event, [handle, WINDOW_EVENT_CHANGE, 6, 307, 0]);
        push_key(&mut machine, &mut ui, key_event(b'a' as u32, 0, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event, [handle, WINDOW_EVENT_CHANGE, 6, 308, 0]);
        expected.extend_from_slice(b"\na");
        assert_eq!(
            ui.snapshot()[0].controls[0].value,
            String::from_utf8(expected.clone()).unwrap()
        );
        // Caret row 30 with 3 rows visible scrolls the view to row 28.
        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!((area.caret, area.top_line), (308, 28));
        assert_eq!(ui.snapshot()[0].controls[0].text_scroll, Some((31, 28)));
        // Backspace deletes the new character.
        push_key(&mut machine, &mut ui, key_event(0, key_code::BACKSPACE, 0));
        let event = last_event(&machine, event_addr);
        assert_eq!(event, [handle, WINDOW_EVENT_CHANGE, 6, 307, 0]);
        // Up moves to the same column on the previous wrapped row.
        push_key(&mut machine, &mut ui, key_event(0, key_code::UP, 0));
        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!(area.caret, 303);
        // Ctrl+S is not used by the area and goes to the app as a key event.
        let ctrl_s = key_event(b's' as u32, 0, key_flag::CTRL);
        push_key(&mut machine, &mut ui, ctrl_s);
        assert_eq!(
            last_event(&machine, event_addr),
            [handle, WINDOW_EVENT_KEY, ctrl_s, 0, 0]
        );
        // Text over the limit is ignored, with no event.
        let before = machine
            .bus
            .read_ram32(event_addr + (RING_WRITE as u32) * 4)
            .unwrap();
        let mut overflow = [0u32; REQUEST_WORDS];
        overflow[0] = request::CONTROL_SET_TEXT;
        overflow[1] = 1;
        overflow[2] = handle;
        overflow[3] = 6;
        overflow[4] = (TEXT_AREA_TEXT_MAX + 1) as u32;
        overflow[5] = stage_addr;
        write_request(&mut machine, request_addr, req_index, &overflow);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply(&machine), 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(event_addr + (RING_WRITE as u32) * 4)
                .unwrap(),
            before
        );

        // Agent set text accepts over 255 bytes and sends a change event.
        let agent_text = "ab\n".repeat(100);
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::SetText {
                    window: handle,
                    control: 6,
                    text: &agent_text
                }
            ),
            Ok(())
        );
        assert_eq!(ui.snapshot()[0].controls[0].value, agent_text);
        let event = last_event(&machine, event_addr);
        assert_eq!(event, [handle, WINDOW_EVENT_CHANGE, 6, 300, 0]);
        let too_long = "x".repeat(TEXT_AREA_TEXT_MAX + 1);
        assert!(
            ui.action(
                &mut machine.bus,
                UiAction::SetText {
                    window: handle,
                    control: 6,
                    text: &too_long
                }
            )
            .unwrap_err()
            .contains("too long")
        );
        // Press focuses the area and sends a press event like a click.
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Press {
                    window: handle,
                    control: 6
                }
            ),
            Ok(())
        );
        assert_eq!(
            last_event(&machine, event_addr),
            [handle, WINDOW_EVENT_PRESS, 6, 1, 0]
        );
    }

    #[test]
    fn text_area_scrollbar_pages_and_drags() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (120u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        // Text area 6 at client (8, 8), 120 x 50: 12 columns, 3 rows.
        write_stage_text(&mut machine, stage_addr, b"Write");
        let mut set_area = [0u32; REQUEST_WORDS];
        set_area[0] = request::CONTROL_SET;
        set_area[1] = 1;
        set_area[2] = handle;
        set_area[3] = (5 << 16) | control_kind::TEXT_AREA;
        set_area[4] = 6;
        set_area[5] = (8 << 16) | 8;
        set_area[6] = (50 << 16) | 120;
        set_area[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_area);
        let _ = ui.service(&mut machine.bus, 0);

        // Eight lines, set from the guest: caret and top line start at 0.
        let text = b"L0\nL1\nL2\nL3\nL4\nL5\nL6\nL7";
        write_stage_text(&mut machine, stage_addr, text);
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 6;
        set_text[4] = text.len() as u32;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 2, &set_text);
        let _ = ui.service(&mut machine.bus, 0);

        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!((area.caret, area.top_line), (0, 0));
        let control = &ui.windows[0].controls[0];
        let sb = text_area_scrollbar(control, area).unwrap();
        assert_eq!((sb.visible, sb.max_top), (3, 5));
        assert_eq!(ui.snapshot()[0].controls[0].text_scroll, Some((8, 0)));

        // Frame at (49, 64), 120 x 50. The 12px scrollbar has an up button
        // at rows 1..12, a track at 13..36 and a down button at 37..48.
        let area_y = 64;
        let sb_x = 49 + 120 - 1 - 12 + 6;
        let click = |machine: &mut Machine, ui: &mut UiService, y: u32| {
            machine.bus.push_mouse_sample(sb_x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(sb_x, y, 0);
            machine.bus.set_mouse(sb_x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        // Down button moves one line, up button moves back.
        click(&mut machine, &mut ui, area_y + 42);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6).unwrap().top_line,
            1
        );
        click(&mut machine, &mut ui, area_y + 42);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6).unwrap().top_line,
            2
        );
        click(&mut machine, &mut ui, area_y + 6);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6).unwrap().top_line,
            1
        );
        click(&mut machine, &mut ui, area_y + 6);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6).unwrap().top_line,
            0
        );
        // Track below the thumb pages down; track above pages back up.
        click(&mut machine, &mut ui, area_y + 32);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6).unwrap().top_line,
            3
        );
        assert_eq!(ui.snapshot()[0].controls[0].text_scroll, Some((8, 3)));
        click(&mut machine, &mut ui, area_y + 14);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6).unwrap().top_line,
            0
        );
        // Drag the thumb to the bottom of the track.
        machine
            .bus
            .push_mouse_sample(sb_x, area_y + 15, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(sb_x, area_y + 40, mouse_button::LEFT);
        machine.bus.push_mouse_sample(sb_x, area_y + 40, 0);
        machine.bus.set_mouse(sb_x, area_y + 40, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6).unwrap().top_line,
            5
        );
        assert_eq!(ui.scroll_drag, 0);
        // A click on the text (not the bar) focuses the area and presses it;
        // the caret moves to the clicked column and the view follows it.
        machine
            .bus
            .push_mouse_sample(70, area_y + 20, mouse_button::LEFT);
        machine.bus.push_mouse_sample(70, area_y + 20, 0);
        machine.bus.set_mouse(70, area_y + 20, 0);
        let _ = ui.service(&mut machine.bus, 0);
        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!((area.caret, area.top_line), (20, 5));
        assert_eq!(
            last_event_of(&machine, event_addr, WINDOW_EVENT_PRESS),
            [handle, WINDOW_EVENT_PRESS, 6, 1, 0]
        );
        // The agent key action uses the same input path as real keys.
        assert_eq!(
            ui.action(
                &mut machine.bus,
                UiAction::Key {
                    window: handle,
                    event: key_event(0, key_code::UP, 0)
                }
            ),
            Ok(())
        );
        let _ = ui.service(&mut machine.bus, 0);
        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!((area.caret, area.top_line), (17, 5));
    }

    fn write_app_table(bus: &mut sver_vm::Bus, table_addr: u32, apps: &[(&[u8], &[u8])]) {
        ram_write(bus, table_addr, apps.len() as u32);
        for (index, (id, name)) in apps.iter().enumerate() {
            let base = table_addr + app_table_entry_offset(index as u32);
            ram_write(bus, base, id.len() as u32);
            ram_write(bus, base + 4, name.len() as u32);
            ram_write_bytes(bus, base + APP_ENTRY_ID_OFFSET, id);
            ram_write_bytes(bus, base + APP_ENTRY_NAME_OFFSET, name);
        }
    }

    fn sample_icon() -> Vec<u8> {
        let mut icon = vec![0u8; sver_vm::app::ICON_BYTES];
        icon[..8].copy_from_slice(&sver_vm::app::ICON_HEADER);
        icon[8] = 0x21;
        icon
    }

    #[test]
    fn service_apps_menu_launch_and_start_apps() {
        use sver_vm::Machine;
        use sver_vm::input::key_event;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let table_addr = 0x8001_6000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        machine.bus.write32(UI_APP_TABLE, table_addr).unwrap();
        let apps: [(&[u8], &[u8]); 2] = [(b"editor", b"Editor"), (b"files", b"File Manager")];
        write_app_table(&mut machine.bus, table_addr, &apps);
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        assert!(ui.service(&mut machine.bus, 0));
        assert_eq!(ui.apps.len(), 2);
        assert_eq!(ui.apps[1].name, b"File Manager");

        let click = |machine: &mut Machine, ui: &mut UiService, x: u32, y: u32| {
            machine.bus.push_mouse_sample(x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(x, y, 0);
            machine.bus.set_mouse(x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        // The seVer button is at the left of the task bar (y 344..360).
        click(&mut machine, &mut ui, 10, 350);
        let menu = ui.menu.as_ref().unwrap();
        let labels: Vec<&[u8]> = menu
            .items
            .iter()
            .map(|item| item.label.as_slice())
            .collect();
        assert_eq!(labels, vec![&b"Other"[..], b"Settings", b"About", b"Quit"]);
        assert_eq!(menu.items[0].submenu.len(), 2);
        assert_eq!(menu.items[0].submenu[0].label, b"Editor");
        assert_eq!(menu.items[0].submenu[1].label, b"File Manager");
        // Settings is disabled when the volume has no settings app.
        assert!(menu.items[1].action.is_none());
        // Click Other to open its submenu, then click the second app.
        let (other_x, other_y) = (menu.x as u32 + 10, menu.y as u32 + 8);
        click(&mut machine, &mut ui, other_x, other_y);
        let sub = ui
            .menu
            .as_ref()
            .and_then(|menu| menu.submenu.as_ref())
            .expect("Other submenu");
        let item_x = sub.x as u32 + 10;
        let item_y = sub.y as u32 + 1 + MENU_ROW_H + 8;
        click(&mut machine, &mut ui, item_x, item_y);
        assert!(ui.menu.is_none());
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), 0);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            system_event::APP_LAUNCH
        );
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 1);

        // Escape closes an open menu.
        click(&mut machine, &mut ui, 10, 350);
        assert!(ui.menu.is_some());
        machine
            .bus
            .push_key_event(key_event(0, key_code::ESCAPE, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.menu.is_none());

        // Start apps match ids and display names without case.
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        ui.set_start_apps(vec!["editor".to_string(), "file manager".to_string()]);
        let _ = ui.service(&mut machine.bus, 0);
        let slot = event_addr + event_slot_offset(1);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), 0);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            system_event::APP_LAUNCH
        );
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 0);
        let slot = event_addr + event_slot_offset(2);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), 0);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            system_event::APP_LAUNCH
        );
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 1);
    }

    fn app_test_machine() -> (sver_vm::Machine, u32, u32, u32) {
        let mut machine =
            sver_vm::Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let table_addr = 0x8001_6000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        machine.bus.write32(UI_APP_TABLE, table_addr).unwrap();
        (machine, request_addr, event_addr, table_addr)
    }

    fn app_test_files() -> MockFiles {
        MockFiles {
            dirs: vec!["apps".to_string()],
            files: vec![
                (
                    "apps/editor/manifest".to_string(),
                    b"name=Editor\nentry=editor.elf\ncategory=tool\nicon=icon.svi\n".to_vec(),
                ),
                ("apps/editor/icon.svi".to_string(), sample_icon()),
                (
                    "apps/balls/manifest".to_string(),
                    b"name=Balls\nentry=balls.elf\ncategory=game\n".to_vec(),
                ),
                (
                    "apps/settings/manifest".to_string(),
                    b"name=Settings\nentry=settings.elf\ncategory=system\n".to_vec(),
                ),
                (
                    "apps/weird/manifest".to_string(),
                    b"name=Weird\nentry=weird.elf\ncategory=bogus\nicon=missing.svi\n".to_vec(),
                ),
            ],
            handles: Vec::new(),
        }
    }

    #[test]
    fn service_sever_menu_categories_icons_about_and_quit() {
        use sver_vm::input::key_event;
        let (mut machine, _request_addr, event_addr, table_addr) = app_test_machine();
        machine.bus.set_host_files(Box::new(app_test_files()));
        let apps: [(&[u8], &[u8]); 4] = [
            (b"editor", b"Editor"),
            (b"balls", b"Balls"),
            (b"settings", b"Settings"),
            (b"weird", b"Weird"),
        ];
        write_app_table(&mut machine.bus, table_addr, &apps);
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        assert!(ui.service(&mut machine.bus, 0));
        assert_eq!(ui.apps.len(), 4);
        assert_eq!(ui.apps[0].category, 1);
        assert_eq!(ui.apps[1].category, 0);
        assert_eq!(ui.apps[2].category, 2);
        assert_eq!(ui.apps[3].category, 4);
        assert_eq!(ui.apps[0].icon.as_deref().map(|icon| icon.len()), Some(128));
        assert_eq!(ui.apps[0].icon.as_deref().map(|icon| icon[0]), Some(0x21));
        assert!(ui.apps[1].icon.is_none());
        assert!(ui.apps[3].icon.is_none());

        let click = |machine: &mut sver_vm::Machine, ui: &mut UiService, x: u32, y: u32| {
            machine.bus.push_mouse_sample(x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(x, y, 0);
            machine.bus.set_mouse(x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };

        click(&mut machine, &mut ui, 10, 350);
        let menu = ui.menu.as_ref().unwrap();
        let labels: Vec<&[u8]> = menu
            .items
            .iter()
            .map(|item| item.label.as_slice())
            .collect();
        assert_eq!(
            labels,
            vec![
                &b"Games"[..],
                b"Tools",
                b"System",
                b"Other",
                b"Settings",
                b"About",
                b"Quit"
            ]
        );
        assert_eq!(menu.items[0].submenu[0].label, b"Balls");
        assert_eq!(menu.items[1].submenu[0].label, b"Editor");
        assert_eq!(menu.items[2].submenu[0].label, b"Settings");
        assert_eq!(menu.items[3].submenu[0].label, b"Weird");

        // Keyboard: Down selects Games, Right opens its submenu, Enter launches Balls.
        machine.bus.push_key_event(key_event(0, key_code::DOWN, 0));
        let _ = ui.service(&mut machine.bus, 0);
        machine.bus.push_key_event(key_event(0, key_code::RIGHT, 0));
        let _ = ui.service(&mut machine.bus, 0);
        let sub = ui
            .menu
            .as_ref()
            .and_then(|menu| menu.submenu.as_ref())
            .unwrap();
        assert_eq!(sub.hover, Some(0));
        machine.bus.push_key_event(key_event(0, key_code::ENTER, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.menu.is_none());
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            system_event::APP_LAUNCH
        );
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 1);
        assert_eq!(ui.recent, vec![b"balls".to_vec()]);

        // Mouse: click Tools to open the submenu, then click Editor.
        click(&mut machine, &mut ui, 10, 350);
        let menu = ui.menu.as_ref().unwrap();
        let tools_x = menu.x as u32 + 10;
        let tools_y = menu.y as u32 + 1 + MENU_ROW_H + 8;
        click(&mut machine, &mut ui, tools_x, tools_y);
        let sub = ui
            .menu
            .as_ref()
            .and_then(|menu| menu.submenu.as_ref())
            .expect("Tools submenu");
        let sub_x = sub.x as u32 + 10;
        let sub_y = sub.y as u32 + 8;
        click(&mut machine, &mut ui, sub_x, sub_y);
        assert!(ui.menu.is_none());
        let slot = event_addr + event_slot_offset(1);
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 0);
        assert_eq!(ui.recent, vec![b"editor".to_vec(), b"balls".to_vec()]);

        // Settings launches the settings app (index 2).
        click(&mut machine, &mut ui, 10, 350);
        let menu = ui.menu.as_ref().unwrap();
        let settings_x = menu.x as u32 + 10;
        let settings_y = menu.y as u32 + 1 + 4 * MENU_ROW_H + 8;
        click(&mut machine, &mut ui, settings_x, settings_y);
        assert!(ui.menu.is_none());
        let slot = event_addr + event_slot_offset(2);
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 2);

        // About opens a notice; a click closes it.
        click(&mut machine, &mut ui, 10, 350);
        let menu = ui.menu.as_ref().unwrap();
        let about_x = menu.x as u32 + 10;
        let about_y = menu.y as u32 + 1 + 5 * MENU_ROW_H + 8;
        click(&mut machine, &mut ui, about_x, about_y);
        assert!(ui.menu.is_none());
        assert!(matches!(
            ui.notice,
            Some(Notice {
                kind: NoticeKind::About,
                ..
            })
        ));
        click(&mut machine, &mut ui, 320, 180);
        assert!(ui.notice.is_none());

        // Quit: No starts focused; Left moves to Yes; with no windows exit is at once.
        click(&mut machine, &mut ui, 10, 350);
        let menu = ui.menu.as_ref().unwrap();
        let quit_x = menu.x as u32 + 10;
        let quit_y = menu.y as u32 + 1 + 6 * MENU_ROW_H + 8;
        click(&mut machine, &mut ui, quit_x, quit_y);
        assert!(matches!(
            ui.notice,
            Some(Notice {
                kind: NoticeKind::QuitConfirm,
                focus: 1
            })
        ));
        machine.bus.push_key_event(key_event(0, key_code::LEFT, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(matches!(
            ui.notice,
            Some(Notice {
                kind: NoticeKind::QuitConfirm,
                focus: 0
            })
        ));
        machine.bus.push_key_event(key_event(0, key_code::ENTER, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.notice.is_none());
        assert!(ui.take_exit_request());
    }

    #[test]
    fn service_launcher_filters_groups_recent_and_launches() {
        use sver_vm::input::key_event;
        let (mut machine, _request_addr, event_addr, table_addr) = app_test_machine();
        machine.bus.set_host_files(Box::new(app_test_files()));
        let apps: [(&[u8], &[u8]); 4] = [
            (b"editor", b"Editor"),
            (b"balls", b"Balls"),
            (b"settings", b"Settings"),
            (b"weird", b"Weird"),
        ];
        write_app_table(&mut machine.bus, table_addr, &apps);
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let _ = ui.service(&mut machine.bus, 0);
        let type_key = |machine: &mut sver_vm::Machine, ui: &mut UiService, character: char| {
            machine
                .bus
                .push_key_event(key_event(character as u32, 0, 0));
            let _ = ui.service(&mut machine.bus, 0);
        };

        ui.toggle_launcher();
        let rows = ui.launcher_rows();
        assert!(matches!(rows[0], LauncherRow::Header(b"Games")));
        assert!(matches!(rows[1], LauncherRow::App(1)));
        assert!(matches!(rows[2], LauncherRow::Header(b"Tools")));
        assert!(matches!(rows[3], LauncherRow::App(0)));
        assert!(matches!(rows[4], LauncherRow::Header(b"System")));
        assert!(matches!(rows[5], LauncherRow::App(2)));
        assert!(matches!(rows[6], LauncherRow::Header(b"Other")));
        assert!(matches!(rows[7], LauncherRow::App(3)));

        // Filter "ed" and launch Editor.
        type_key(&mut machine, &mut ui, 'e');
        type_key(&mut machine, &mut ui, 'd');
        let rows = ui.launcher_rows();
        assert_eq!(rows.len(), 1);
        assert!(matches!(rows[0], LauncherRow::App(0)));
        machine.bus.push_key_event(key_event(0, key_code::ENTER, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.launcher.is_none());
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 0);
        assert_eq!(ui.recent, vec![b"editor".to_vec()]);

        // Reopen: the query is empty and Recent comes first.
        ui.toggle_launcher();
        let rows = ui.launcher_rows();
        assert!(matches!(rows[0], LauncherRow::Header(b"Recent")));
        assert!(matches!(rows[1], LauncherRow::App(0)));
        assert!(matches!(rows[2], LauncherRow::Header(b"Games")));
        assert!(matches!(rows[3], LauncherRow::App(1)));
        // Down selects Balls; Enter launches it.
        machine.bus.push_key_event(key_event(0, key_code::DOWN, 0));
        let _ = ui.service(&mut machine.bus, 0);
        machine.bus.push_key_event(key_event(0, key_code::ENTER, 0));
        let _ = ui.service(&mut machine.bus, 0);
        let slot = event_addr + event_slot_offset(1);
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), 1);
        assert_eq!(ui.recent, vec![b"balls".to_vec(), b"editor".to_vec()]);

        // No match shows one empty row; Enter does nothing; Escape closes.
        ui.toggle_launcher();
        for character in "zzz".chars() {
            type_key(&mut machine, &mut ui, character);
        }
        let rows = ui.launcher_rows();
        assert_eq!(rows.len(), 1);
        assert!(matches!(rows[0], LauncherRow::Empty));
        machine.bus.push_key_event(key_event(0, key_code::ENTER, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.launcher.is_some());
        machine
            .bus
            .push_key_event(key_event(0, key_code::ESCAPE, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.launcher.is_none());

        // A click on an app row launches it.
        ui.toggle_launcher();
        let _ = ui.service(&mut machine.bus, 0);
        let rows = ui.launcher_rows();
        let (x, _y, _w, _h, _fx, _fy, _fw, row_y, row_w, _lh) = ui.launcher_geom(&rows);
        let mut cursor_y = row_y;
        let mut target = None;
        for row in &rows {
            let rh = UiService::launcher_row_height(row) as i32;
            if let LauncherRow::App(index) = row {
                target = Some((cursor_y + rh / 2, *index));
                break;
            }
            cursor_y += rh;
        }
        let (click_y, index) = target.unwrap();
        let click_x = x + LAUNCHER_PAD as i32 + row_w as i32 / 2;
        machine
            .bus
            .push_mouse_sample(click_x as u32, click_y as u32, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(click_x as u32, click_y as u32, 0);
        machine.bus.set_mouse(click_x as u32, click_y as u32, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.launcher.is_none());
        let slot = event_addr + event_slot_offset(2);
        assert_eq!(machine.bus.read_ram32(slot + 8).unwrap(), index as u32);

        // The launcher key toggles it closed again.
        ui.toggle_launcher();
        assert!(ui.launcher.is_some());
        ui.toggle_launcher();
        assert!(ui.launcher.is_none());
    }

    #[test]
    fn service_quit_sends_close_and_force_exits() {
        use sver_vm::input::key_event;
        let (mut machine, request_addr, event_addr, _table_addr) = app_test_machine();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let _ = ui.service(&mut machine.bus, 0);
        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);
        assert_ne!(handle, 0);

        let click = |machine: &mut sver_vm::Machine, ui: &mut UiService, x: u32, y: u32| {
            machine.bus.push_mouse_sample(x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(x, y, 0);
            machine.bus.set_mouse(x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        // No apps: (no apps), Settings, About, Quit.
        click(&mut machine, &mut ui, 10, 350);
        let menu = ui.menu.as_ref().unwrap();
        assert_eq!(menu.items.last().unwrap().label, b"Quit");
        let quit_x = menu.x as u32 + 10;
        let quit_y = menu.y as u32 + 1 + 3 * MENU_ROW_H + 8;
        click(&mut machine, &mut ui, quit_x, quit_y);
        // Left moves to Yes; Enter sends WINDOW_EVENT_CLOSE to the window.
        machine.bus.push_key_event(key_event(0, key_code::LEFT, 0));
        machine.bus.push_key_event(key_event(0, key_code::ENTER, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(!ui.take_exit_request());
        let slot = event_addr + event_slot_offset(0);
        assert_eq!(machine.bus.read_ram32(slot).unwrap(), handle);
        assert_eq!(
            machine.bus.read_ram32(slot + 4).unwrap(),
            WINDOW_EVENT_CLOSE
        );
        // The app does not close: the host force-closes at the deadline.
        ui.quit_deadline = Some(Instant::now() - Duration::from_millis(1));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.windows.iter().all(|window| !window.open));
        assert!(ui.take_exit_request());
    }

    #[test]
    fn service_quit_exits_when_windows_close() {
        let (mut machine, request_addr, event_addr, _table_addr) = app_test_machine();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let _ = ui.service(&mut machine.bus, 0);
        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);
        assert_ne!(handle, 0);
        ui.start_quit(&mut machine.bus, event_addr);
        assert!(!ui.take_exit_request());
        // The app closes its window with a WINDOW_CLOSE request.
        let mut close = [0u32; REQUEST_WORDS];
        close[0] = request::WINDOW_CLOSE;
        close[2] = handle;
        write_request(&mut machine, request_addr, 1, &close);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.windows.iter().all(|window| !window.open));
        assert!(ui.take_exit_request());
    }

    #[test]
    fn service_menubar_sets_height_draws_and_sends_item() {
        use sver_vm::Machine;
        use sver_vm::input::key_event;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 4;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = u32::from_le_bytes(*b"Test");
        write_request(&mut machine, request_addr, 0, &create);
        assert!(ui.service(&mut machine.bus, 0));
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();
        assert_ne!(handle, 0);

        write_stage_text(&mut machine, stage_addr, b"Hi");
        let mut set_label = [0u32; REQUEST_WORDS];
        set_label[0] = request::CONTROL_SET;
        set_label[1] = 1;
        set_label[2] = handle;
        set_label[3] = (2 << 16) | control_kind::LABEL;
        set_label[4] = 1;
        set_label[5] = (4 << 16) | 8;
        set_label[6] = (16 << 16) | 80;
        set_label[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_label);
        assert!(!ui.service(&mut machine.bus, 0));

        let mut def = Vec::new();
        let add_menu = |def: &mut Vec<u8>, title: &[u8], items: &[(u32, &[u8])]| {
            def.extend_from_slice(&(title.len() as u32).to_le_bytes());
            def.extend_from_slice(title);
            def.extend_from_slice(&(items.len() as u32).to_le_bytes());
            for &(id, label) in items {
                def.extend_from_slice(&id.to_le_bytes());
                def.extend_from_slice(&(label.len() as u32).to_le_bytes());
                def.extend_from_slice(label);
            }
        };
        def.extend_from_slice(&2u32.to_le_bytes());
        add_menu(
            &mut def,
            b"File",
            &[(1u32, &b"Save"[..]), (2u32, &b"Close"[..])],
        );
        add_menu(&mut def, b"Edit", &[(3u32, &b"Copy"[..])]);
        write_stage_text(&mut machine, stage_addr, &def);
        let mut menubar = [0u32; REQUEST_WORDS];
        menubar[0] = request::MENUBAR_SET;
        menubar[1] = 1;
        menubar[2] = handle;
        menubar[3] = def.len() as u32;
        menubar[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 2, &menubar);
        assert!(!ui.service(&mut machine.bus, 0));
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        assert_eq!(ui.windows[0].h, 133);
        let snapshot = ui.snapshot();
        assert_eq!(snapshot[0].h, 133);
        assert_eq!(snapshot[0].controls[0].y, 76);

        let mut present = [0u32; REQUEST_WORDS];
        present[0] = request::WINDOW_PRESENT;
        present[1] = 1;
        present[2] = handle;
        write_request(&mut machine, request_addr, 3, &present);
        assert!(ui.service(&mut machine.bus, 0));
        ui.render_if_dirty(&mut machine.bus, 0);
        // The title bar ends at y=56; the menu bar fills y=56..72 at x=41.
        assert_eq!(machine.bus.display().gray_pixel(42, 60), Some(13));

        let click = |machine: &mut Machine, ui: &mut UiService, x: u32, y: u32| {
            machine.bus.push_mouse_sample(x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(x, y, 0);
            machine.bus.set_mouse(x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
            ui.render_if_dirty(&mut machine.bus, 0);
        };
        click(&mut machine, &mut ui, 50, 62);
        let menu = ui.menu.as_ref().unwrap();
        assert_eq!(
            menu.source,
            MenuSource::Window {
                window: handle,
                menu: 0
            }
        );
        assert_eq!(menu.items[0].label, b"Save");
        assert_eq!(machine.bus.display().gray_pixel(42, 60), Some(15));

        // Click Save in the popup. It sends WINDOW_EVENT_MENU with id 1.
        let item_x = menu.x as u32 + 10;
        let item_y = menu.y as u32 + 1 + 8;
        click(&mut machine, &mut ui, item_x, item_y);
        assert!(ui.menu.is_none());
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_MENU);
        assert_eq!(&event[..5], &[handle, WINDOW_EVENT_MENU, 1, 0, 0]);

        // Moving to Edit while File is open switches the popup.
        click(&mut machine, &mut ui, 50, 62);
        assert_eq!(
            ui.menu.as_ref().unwrap().source,
            MenuSource::Window {
                window: handle,
                menu: 0
            }
        );
        machine.bus.set_mouse(90, 62, 0);
        let _ = ui.service(&mut machine.bus, 0);
        let menu = ui.menu.as_ref().unwrap();
        assert_eq!(
            menu.source,
            MenuSource::Window {
                window: handle,
                menu: 1
            }
        );
        assert_eq!(menu.items[0].label, b"Copy");
        let item_x = menu.x as u32 + 10;
        let item_y = menu.y as u32 + 1 + 8;
        click(&mut machine, &mut ui, item_x, item_y);
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_MENU);
        assert_eq!(&event[..5], &[handle, WINDOW_EVENT_MENU, 3, 0, 0]);

        // Escape closes the open menu.
        click(&mut machine, &mut ui, 50, 62);
        machine
            .bus
            .push_key_event(key_event(0, key_code::ESCAPE, 0));
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.menu.is_none());

        // Clearing the menu bar removes its height and closes its popup.
        click(&mut machine, &mut ui, 50, 62);
        assert!(ui.menu.is_some());
        let mut clear = [0u32; REQUEST_WORDS];
        clear[0] = request::MENUBAR_SET;
        clear[1] = 1;
        clear[2] = handle;
        clear[3] = 0;
        write_request(&mut machine, request_addr, 4, &clear);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        assert!(ui.menu.is_none());
        assert_eq!(ui.windows[0].h, 117);
        assert_eq!(ui.snapshot()[0].controls[0].y, 60);
    }

    #[test]
    fn control_set_text_mode_appends_and_keeps_caret_and_scroll() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8003_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (140u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();

        // Text area 6 at client (8, 8), 120 x 50: 3 rows.
        write_stage_text(&mut machine, stage_addr, b"Write");
        let mut set_area = [0u32; REQUEST_WORDS];
        set_area[0] = request::CONTROL_SET;
        set_area[1] = 1;
        set_area[2] = handle;
        set_area[3] = (5 << 16) | control_kind::TEXT_AREA;
        set_area[4] = 6;
        set_area[5] = (8 << 16) | 8;
        set_area[6] = (50 << 16) | 120;
        set_area[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_area);
        let _ = ui.service(&mut machine.bus, 0);

        // Text field 7 at client (8, 60), 120 x 18.
        write_stage_text(&mut machine, stage_addr, b"Name");
        let mut set_field = [0u32; REQUEST_WORDS];
        set_field[0] = request::CONTROL_SET;
        set_field[1] = 1;
        set_field[2] = handle;
        set_field[3] = (4 << 16) | control_kind::TEXT_FIELD;
        set_field[4] = 7;
        set_field[5] = (60 << 16) | 8;
        set_field[6] = (18 << 16) | 120;
        set_field[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 2, &set_field);
        let _ = ui.service(&mut machine.bus, 0);

        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 6;
        set_text[5] = stage_addr;

        // Replace with eight lines: caret and top line start at 0.
        let base = b"L0\nL1\nL2\nL3\nL4\nL5\nL6\nL7";
        write_stage_text(&mut machine, stage_addr, base);
        set_text[4] = base.len() as u32;
        set_text[6] = text_mode::REPLACE;
        write_request(&mut machine, request_addr, 3, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!((area.caret, area.top_line), (0, 0));

        // Append with KEEP_CARET and KEEP_SCROLL: the view and caret stay.
        {
            let area = ui
                .text_areas
                .iter_mut()
                .find(|area| area.window == handle && area.control == 6)
                .unwrap();
            area.top_line = 2;
            area.caret = 5;
        }
        write_stage_text(&mut machine, stage_addr, b"\nL8\nL9");
        set_text[4] = 6;
        set_text[6] = text_mode::APPEND | text_mode::KEEP_CARET | text_mode::KEEP_SCROLL;
        write_request(&mut machine, request_addr, 4, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!(
            &area.text[..],
            &b"L0\nL1\nL2\nL3\nL4\nL5\nL6\nL7\nL8\nL9"[..]
        );
        assert_eq!((area.caret, area.top_line), (5, 2));

        // Append without keep flags moves the caret to the end and follows it.
        write_stage_text(&mut machine, stage_addr, b"!");
        set_text[4] = 1;
        set_text[6] = text_mode::APPEND;
        write_request(&mut machine, request_addr, 5, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
        assert_eq!(area.caret, area.text.len());
        assert_eq!(area.top_line, 7);
        assert_eq!(reply_value(&machine, request_addr), 1);

        // A bad mode or an append over the limit is rejected.
        set_text[6] = 0x80;
        write_request(&mut machine, request_addr, 6, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 0);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 6)
                .unwrap()
                .text
                .len(),
            base.len() + 7
        );

        // Text field: replace, then append with the caret kept.
        set_text[3] = 7;
        write_stage_text(&mut machine, stage_addr, b"abc");
        set_text[4] = 3;
        set_text[6] = text_mode::REPLACE;
        write_request(&mut machine, request_addr, 7, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        write_stage_text(&mut machine, stage_addr, b"de");
        set_text[4] = 2;
        set_text[6] = text_mode::APPEND;
        write_request(&mut machine, request_addr, 8, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        {
            let field = &ui.windows[0].controls[1];
            assert_eq!(&field.value[..field.value_len], &b"abcde"[..]);
            assert_eq!(field.caret, 5);
        }
        write_stage_text(&mut machine, stage_addr, b"f");
        set_text[4] = 1;
        set_text[6] = text_mode::APPEND | text_mode::KEEP_CARET;
        write_request(&mut machine, request_addr, 9, &set_text);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        {
            let field = &ui.windows[0].controls[1];
            assert_eq!(&field.value[..field.value_len], &b"abcdef"[..]);
            assert_eq!(field.caret, 5);
        }
    }

    #[test]
    fn service_answers_host_info_queries() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        machine.bus.set_host_display(1920, 1000);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let length = info_query(
            &mut machine,
            &mut ui,
            request_addr,
            stage_addr,
            0,
            b"host.width",
            255,
        );
        assert_eq!(length, 4);
        assert_eq!(&stage_bytes(&machine, stage_addr, 4)[..], b"1920");
        let length = info_query(
            &mut machine,
            &mut ui,
            request_addr,
            stage_addr,
            1,
            b"host.height",
            255,
        );
        assert_eq!(length, 4);
        assert_eq!(&stage_bytes(&machine, stage_addr, 4)[..], b"1000");
        let length = info_query(
            &mut machine,
            &mut ui,
            request_addr,
            stage_addr,
            2,
            b"sver.version",
            255,
        );
        assert_eq!(length as usize, env!("CARGO_PKG_VERSION").len());
        assert_eq!(
            &stage_bytes(&machine, stage_addr, length as usize)[..],
            env!("CARGO_PKG_VERSION").as_bytes()
        );
        // Unknown names give NO INFO, and a short buffer is refused.
        let length = info_query(
            &mut machine,
            &mut ui,
            request_addr,
            stage_addr,
            3,
            b"nope",
            255,
        );
        assert_eq!(length, 7);
        assert_eq!(&stage_bytes(&machine, stage_addr, 7)[..], b"NO INFO");
        let length = info_query(
            &mut machine,
            &mut ui,
            request_addr,
            stage_addr,
            4,
            b"host.width",
            2,
        );
        assert_eq!(length, ERR_TOO_SMALL);
    }

    struct FakeClipboard(std::rc::Rc<std::cell::RefCell<String>>);

    impl HostClipboard for FakeClipboard {
        fn get_text(&mut self) -> Result<String, ()> {
            Ok(self.0.borrow().clone())
        }

        fn set_text(&mut self, text: &str) -> Result<(), ()> {
            *self.0.borrow_mut() = text.to_string();
            Ok(())
        }
    }

    #[test]
    fn clipboard_requests_read_and_write_the_host_clipboard() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));

        write_stage_text(&mut machine, stage_addr, b"hello");
        let mut set = [0u32; REQUEST_WORDS];
        set[0] = request::CLIP_SET;
        set[3] = 5;
        set[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 0, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        assert_eq!(*clip.borrow(), "hello");

        let mut get = [0u32; REQUEST_WORDS];
        get[0] = request::CLIP_GET;
        get[3] = 8;
        get[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &get);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 5);
        assert_eq!(&stage_bytes(&machine, stage_addr, 5)[..], b"hello");

        // A short buffer is refused and the stage keeps its old bytes.
        write_stage_text(&mut machine, stage_addr, b"xxxx");
        get[3] = 3;
        write_request(&mut machine, request_addr, 2, &get);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), ERR_TOO_SMALL);
        assert_eq!(&stage_bytes(&machine, stage_addr, 4)[..], b"xxxx");

        // Text with a NUL byte is not sent to the host clipboard.
        write_stage_text(&mut machine, stage_addr, b"a\0b");
        set[3] = 3;
        write_request(&mut machine, request_addr, 3, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 0);
        assert_eq!(*clip.borrow(), "hello");

        // An empty clipboard gives zero bytes.
        *clip.borrow_mut() = String::new();
        get[3] = 8;
        write_request(&mut machine, request_addr, 4, &get);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 0);
    }

    fn demo_capability_machine(manifest: &[u8]) -> (sver_vm::Machine, u32, u32, u32, u32) {
        let mut machine =
            sver_vm::Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        machine.bus.set_host_files(Box::new(MockFiles {
            dirs: vec![
                "apps".to_string(),
                "host".to_string(),
                "host/apps".to_string(),
            ],
            files: vec![("apps/demo/manifest".to_string(), manifest.to_vec())],
            handles: Vec::new(),
        }));
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        let table_addr = 0x8002_0000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        machine.bus.write32(UI_APP_TABLE, table_addr).unwrap();
        write_app_table(
            &mut machine.bus,
            table_addr,
            &[(&b"demo"[..], &b"Demo"[..])],
        );
        (machine, request_addr, event_addr, stage_addr, table_addr)
    }

    fn click_notice_button(
        machine: &mut sver_vm::Machine,
        ui: &mut UiService,
        event_addr: u32,
        button: usize,
    ) {
        let (x, y, w, h) = ui.notice_button_rects()[button];
        ui.handle_notice_click(
            x + (w / 2) as i32,
            y + (h / 2) as i32,
            &mut machine.bus,
            event_addr,
        );
    }

    #[test]
    fn clipboard_request_prompts_then_runs_after_allow() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let (mut machine, request_addr, event_addr, stage_addr, _table_addr) =
            demo_capability_machine(b"name=Demo\nentry=demo.elf\nperm=clipboard\n");
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.apps.len(), 1);
        assert_eq!(ui.apps[0].perm, perm::CLIPBOARD);

        write_stage_text(&mut machine, stage_addr, b"hello");
        let mut set = [0u32; REQUEST_WORDS];
        set[0] = request::CLIP_SET;
        set[3] = 5;
        set[REQUEST_APP_WORD] = 0;
        set[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 0, &set);
        let _ = ui.service(&mut machine.bus, 0);
        // The call waits and the Allow/Deny prompt is open.
        assert!(ui.has_perm_prompt());
        assert_eq!(ui.notice.unwrap().kind, NoticeKind::Permission);
        assert_eq!(ui.notice.unwrap().focus, 1);
        assert_eq!(reply_value(&machine, request_addr), 0);
        assert_eq!(*clip.borrow(), "");

        click_notice_button(&mut machine, &mut ui, event_addr, 0);
        assert!(!ui.has_perm_prompt());
        assert!(ui.take_perm_answer() == Some(true));
        assert!(ui.permissions().borrow().allows(b"demo", perm::CLIPBOARD));
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        assert_eq!(*clip.borrow(), "hello");

        // A later call uses the stored answer without a prompt.
        write_stage_text(&mut machine, stage_addr, b"world");
        write_request(&mut machine, request_addr, 1, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        assert_eq!(*clip.borrow(), "world");
        assert!(!ui.has_perm_prompt());
    }

    #[test]
    fn clipboard_request_prompt_deny_is_stored_and_returns_denied() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let (mut machine, request_addr, event_addr, stage_addr, _table_addr) =
            demo_capability_machine(b"name=Demo\nentry=demo.elf\nperm=clipboard\n");
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));
        let _ = ui.service(&mut machine.bus, 0);

        write_stage_text(&mut machine, stage_addr, b"hello");
        let mut set = [0u32; REQUEST_WORDS];
        set[0] = request::CLIP_SET;
        set[3] = 5;
        set[REQUEST_APP_WORD] = 0;
        set[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 0, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(ui.has_perm_prompt());

        click_notice_button(&mut machine, &mut ui, event_addr, 1);
        assert_eq!(ui.take_perm_answer(), Some(false));
        assert!(ui.permissions().borrow().has_answer(b"demo"));
        assert!(!ui.permissions().borrow().allows(b"demo", perm::CLIPBOARD));
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), ERR_DENIED);
        assert_eq!(*clip.borrow(), "");

        // The stored Deny answers later calls without a prompt.
        write_request(&mut machine, request_addr, 1, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), ERR_DENIED);
        assert!(!ui.has_perm_prompt());
    }

    #[test]
    fn clipboard_call_without_perm_is_denied_without_prompt() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let (mut machine, request_addr, _event_addr, stage_addr, _table_addr) =
            demo_capability_machine(b"name=Demo\nentry=demo.elf\nperm=files\n");
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));
        let _ = ui.service(&mut machine.bus, 0);

        write_stage_text(&mut machine, stage_addr, b"hello");
        let mut set = [0u32; REQUEST_WORDS];
        set[0] = request::CLIP_SET;
        set[3] = 5;
        set[REQUEST_APP_WORD] = 0;
        set[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 0, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(!ui.has_perm_prompt());
        assert_eq!(reply_value(&machine, request_addr), ERR_DENIED);
        assert_eq!(*clip.borrow(), "");

        // Kernel calls (NO_APP) pass.
        set[REQUEST_APP_WORD] = NO_APP;
        write_request(&mut machine, request_addr, 1, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        assert_eq!(*clip.borrow(), "hello");

        // No requested bits means no prompt even for a new app.
        ui.permissions().borrow_mut().set_answer(b"demo", 0);
        write_stage_text(&mut machine, stage_addr, b"world");
        set[REQUEST_APP_WORD] = 0;
        write_request(&mut machine, request_addr, 2, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(!ui.has_perm_prompt());
        assert_eq!(reply_value(&machine, request_addr), ERR_DENIED);
        assert_eq!(*clip.borrow(), "hello");
    }

    #[test]
    fn text_field_clipboard_shortcut_prompts_and_replays_after_allow() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use sver_vm::input::{key_event, key_flag, mouse_button};
        let (mut machine, request_addr, event_addr, stage_addr, _table_addr) =
            demo_capability_machine(b"name=Demo\nentry=demo.elf\nperm=clipboard\n");
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);

        write_stage_text(&mut machine, stage_addr, b"Name");
        let mut set_field = [0u32; REQUEST_WORDS];
        set_field[0] = request::CONTROL_SET;
        set_field[1] = 1;
        set_field[2] = handle;
        set_field[3] = (4 << 16) | control_kind::TEXT_FIELD;
        set_field[4] = 3;
        set_field[5] = (8 << 16) | 8;
        set_field[6] = (18 << 16) | 120;
        set_field[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_field);
        let _ = ui.service(&mut machine.bus, 0);

        write_stage_text(&mut machine, stage_addr, b"hello");
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 3;
        set_text[4] = 5;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 2, &set_text);
        let _ = ui.service(&mut machine.bus, 0);

        let click_x = (ui.windows[0].client_left(&ui.theme) + 8 + 10) as u32;
        let click_y = (ui.windows[0].client_top(&ui.theme) + 8 + 9) as u32;
        machine
            .bus
            .push_mouse_sample(click_x, click_y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(click_x, click_y, 0);
        machine.bus.set_mouse(click_x, click_y, 0);
        let _ = ui.service(&mut machine.bus, 0);
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'a' as u32, 0, key_flag::CTRL),
        );

        // The first copy from a new app opens the prompt and copies nothing.
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'c' as u32, 0, key_flag::CTRL),
        );
        assert!(ui.has_perm_prompt());
        assert_eq!(*clip.borrow(), "");

        // Allow stores the answer and replays the key event.
        click_notice_button(&mut machine, &mut ui, event_addr, 0);
        let _ = ui.service(&mut machine.bus, 0);
        assert!(!ui.has_perm_prompt());
        assert_eq!(*clip.borrow(), "hello");
    }

    #[test]
    fn file_dialog_hides_host_and_host_apps_without_capabilities() {
        let (mut machine, request_addr, _event_addr, _stage_addr, _table_addr) =
            demo_capability_machine(b"name=Demo\nentry=demo.elf\nperm=share,install\n");
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);
        ui.file_dialogs.push(FileDialog {
            window: handle,
            kind: FILE_DIALOG_OPEN,
            title: [0; DIALOG_TITLE_MAX],
            title_len: 0,
            dir: String::new(),
            entries: Vec::new(),
            selected: None,
            top: 0,
            name: Vec::new(),
            caret: 0,
            anchor: 0,
            overwrite: false,
            confirm_focus: 1,
            focus: 0,
        });
        let names = |ui: &UiService| -> Vec<String> {
            ui.file_dialogs[0]
                .entries
                .iter()
                .map(|entry| entry.name.clone())
                .collect()
        };
        ui.file_dialog_load(&mut machine.bus, 0);
        assert!(names(&ui).contains(&"apps".to_string()));
        assert!(!names(&ui).contains(&"host".to_string()));

        ui.permissions()
            .borrow_mut()
            .set_answer(b"demo", perm::SHARE);
        ui.file_dialog_load(&mut machine.bus, 0);
        assert!(names(&ui).contains(&"host".to_string()));

        ui.file_dialogs[0].dir = "host".to_string();
        ui.file_dialog_load(&mut machine.bus, 0);
        assert!(!names(&ui).contains(&"apps".to_string()));
        ui.permissions()
            .borrow_mut()
            .set_answer(b"demo", perm::SHARE | perm::INSTALL);
        ui.file_dialog_load(&mut machine.bus, 0);
        assert!(names(&ui).contains(&"apps".to_string()));
    }

    #[test]
    fn text_field_selection_cut_copy_and_paste_use_clipboard() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event, key_flag};
        use sver_vm::syscall::WINDOW_EVENT_CHANGE;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (100u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);

        write_stage_text(&mut machine, stage_addr, b"Name");
        let mut set_field = [0u32; REQUEST_WORDS];
        set_field[0] = request::CONTROL_SET;
        set_field[1] = 1;
        set_field[2] = handle;
        set_field[3] = (4 << 16) | control_kind::TEXT_FIELD;
        set_field[4] = 3;
        set_field[5] = (8 << 16) | 8;
        set_field[6] = (18 << 16) | 120;
        set_field[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_field);
        let _ = ui.service(&mut machine.bus, 0);

        write_stage_text(&mut machine, stage_addr, b"hello");
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 3;
        set_text[4] = 5;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 2, &set_text);
        let _ = ui.service(&mut machine.bus, 0);

        // Focus the field with a click.
        let click_x = (ui.windows[0].client_left(&ui.theme) + 8 + 10) as u32;
        let click_y = (ui.windows[0].client_top(&ui.theme) + 8 + 9) as u32;
        machine
            .bus
            .push_mouse_sample(click_x, click_y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(click_x, click_y, 0);
        machine.bus.set_mouse(click_x, click_y, 0);
        let _ = ui.service(&mut machine.bus, 0);

        // Ctrl+A selects all, Ctrl+C copies the selection to the host.
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'a' as u32, 0, key_flag::CTRL),
        );
        {
            let field = &ui.windows[0].controls[0];
            assert_eq!((field.anchor, field.caret), (0, 5));
        }
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'c' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(*clip.borrow(), "hello");

        // Right collapses the selection to its end; Ctrl+V pastes there.
        push_key(&mut machine, &mut ui, key_event(0, key_code::RIGHT, 0));
        {
            let field = &ui.windows[0].controls[0];
            assert_eq!((field.anchor, field.caret), (5, 5));
        }
        *clip.borrow_mut() = " world".to_string();
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        {
            let field = &ui.windows[0].controls[0];
            assert_eq!(&field.value[..field.value_len], b"hello world");
        }
        let event = last_event(&machine, event_addr);
        assert_eq!(event[1], WINDOW_EVENT_CHANGE);
        assert_eq!(event[3], 11);

        // Ctrl+X copies the selection and removes it.
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'a' as u32, 0, key_flag::CTRL),
        );
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'x' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(*clip.borrow(), "hello world");
        assert_eq!(ui.windows[0].controls[0].value_len, 0);

        // Multi-line clipboard text goes in as spaces.
        *clip.borrow_mut() = "one\r\ntwo".to_string();
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        {
            let field = &ui.windows[0].controls[0];
            assert_eq!(&field.value[..field.value_len], b"one two");
        }

        // A mouse drag from column 1 to column 4 selects "ne ".
        let wx = ui.windows[0].client_left(&ui.theme);
        let wy = ui.windows[0].client_top(&ui.theme);
        let press_x = (wx + 8 + 4 + 8 + 4) as u32;
        let drag_x = (wx + 8 + 4 + 32 + 4) as u32;
        let y = (wy + 8 + 9) as u32;
        machine
            .bus
            .push_mouse_sample(press_x, y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(drag_x, y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(drag_x, y, 0);
        machine.bus.set_mouse(drag_x, y, 0);
        let _ = ui.service(&mut machine.bus, 0);
        {
            let field = &ui.windows[0].controls[0];
            assert_eq!((field.anchor, field.caret), (1, 4));
        }
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'c' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(*clip.borrow(), "ne ");
    }

    #[test]
    fn text_area_selection_cut_copy_and_paste_use_clipboard() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event, key_flag};
        use sver_vm::syscall::WINDOW_EVENT_CHANGE;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (120u32 << 16) | 200;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);

        write_stage_text(&mut machine, stage_addr, b"Write");
        let mut set_area = [0u32; REQUEST_WORDS];
        set_area[0] = request::CONTROL_SET;
        set_area[1] = 1;
        set_area[2] = handle;
        set_area[3] = (5 << 16) | control_kind::TEXT_AREA;
        set_area[4] = 6;
        set_area[5] = (8 << 16) | 8;
        set_area[6] = (50 << 16) | 120;
        set_area[REQUEST_HEADER_WORDS] = stage_addr;
        write_request(&mut machine, request_addr, 1, &set_area);
        let _ = ui.service(&mut machine.bus, 0);

        let text = b"one\ntwo\nthree";
        write_stage_text(&mut machine, stage_addr, text);
        let mut set_text = [0u32; REQUEST_WORDS];
        set_text[0] = request::CONTROL_SET_TEXT;
        set_text[1] = 1;
        set_text[2] = handle;
        set_text[3] = 6;
        set_text[4] = text.len() as u32;
        set_text[5] = stage_addr;
        write_request(&mut machine, request_addr, 2, &set_text);
        let _ = ui.service(&mut machine.bus, 0);

        // Focus the text area with a click.
        let click_x = (ui.windows[0].client_left(&ui.theme) + 8 + 10) as u32;
        let click_y = (ui.windows[0].client_top(&ui.theme) + 8 + 9) as u32;
        machine
            .bus
            .push_mouse_sample(click_x, click_y, mouse_button::LEFT);
        machine.bus.push_mouse_sample(click_x, click_y, 0);
        machine.bus.set_mouse(click_x, click_y, 0);
        let _ = ui.service(&mut machine.bus, 0);

        push_key(
            &mut machine,
            &mut ui,
            key_event(b'a' as u32, 0, key_flag::CTRL),
        );
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'c' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(*clip.borrow(), "one\ntwo\nthree");

        // Pasting replaces the selection; CRLF becomes LF.
        *clip.borrow_mut() = "X\r\nY".to_string();
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        {
            let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
            assert_eq!(&area.text[..], b"X\nY");
            assert_eq!((area.anchor, area.caret), (3, 3));
        }
        let event = last_event(&machine, event_addr);
        assert_eq!(event[1], WINDOW_EVENT_CHANGE);
        assert_eq!(event[3], 3);

        // Shift+Home selects "Y"; Ctrl+X copies it and deletes it.
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::HOME, key_flag::SHIFT),
        );
        {
            let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
            assert_eq!((area.anchor, area.caret), (3, 2));
        }
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'x' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(*clip.borrow(), "Y");
        {
            let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
            assert_eq!(&area.text[..], b"X\n");
            assert_eq!((area.anchor, area.caret), (2, 2));
        }
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        {
            let area = find_text_area(&ui.text_areas, handle, 6).unwrap();
            assert_eq!(&area.text[..], b"X\nY");
        }
    }

    fn info_query(
        machine: &mut sver_vm::Machine,
        ui: &mut UiService,
        request_addr: u32,
        stage_addr: u32,
        index: u32,
        name: &[u8],
        capacity: u32,
    ) -> u32 {
        write_stage_text(machine, stage_addr, name);
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::INFO_TEXT;
        words[3] = name.len() as u32;
        words[4] = capacity;
        words[5] = stage_addr;
        write_request(machine, request_addr, index, &words);
        let _ = ui.service(&mut machine.bus, 0);
        reply_value(machine, request_addr)
    }

    fn reply_value(machine: &sver_vm::Machine, request_addr: u32) -> u32 {
        machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap()
    }

    fn send_request(
        machine: &mut sver_vm::Machine,
        ui: &mut UiService,
        request_addr: u32,
        index: &mut u32,
        words: [u32; REQUEST_WORDS],
    ) -> u32 {
        write_request(machine, request_addr, *index, &words);
        *index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        reply_value(machine, request_addr)
    }

    fn terminal_write_request(
        machine: &mut sver_vm::Machine,
        ui: &mut UiService,
        request_addr: u32,
        index: &mut u32,
        stage_addr: u32,
        handle: u32,
        id: u32,
        text: &[u8],
        mode: u32,
    ) -> u32 {
        write_stage_text(machine, stage_addr, text);
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::TERMINAL_WRITE;
        words[1] = 1;
        words[2] = handle;
        words[3] = id;
        words[4] = text.len() as u32;
        words[5] = mode;
        words[6] = stage_addr;
        send_request(machine, ui, request_addr, index, words)
    }

    fn terminal_read_request(
        machine: &mut sver_vm::Machine,
        ui: &mut UiService,
        request_addr: u32,
        index: &mut u32,
        stage_addr: u32,
        handle: u32,
        id: u32,
        capacity: u32,
    ) -> u32 {
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::TERMINAL_READ;
        words[1] = 1;
        words[2] = handle;
        words[3] = id;
        words[4] = capacity;
        words[5] = stage_addr;
        send_request(machine, ui, request_addr, index, words)
    }

    #[test]
    fn frame_pace_holds_an_early_present_to_the_deadline() {
        let start = Instant::now();
        let interval = Duration::from_millis(10);
        let mut pace = FramePace::with_start(interval, start);
        assert_eq!(pace.wait(start), None);
        assert!(!pace.due_now(start));
        pace.request();
        // The first deadline is 10 ms after the clock starts.
        assert_eq!(pace.wait(start), Some(interval));
        assert!(!pace.due_now(start + Duration::from_millis(4)));
        assert!(pace.due_now(start + interval));
        assert!(!pace.due_now(start + interval));
        // The next show waits for the next slot on the same grid.
        pace.request();
        assert_eq!(
            pace.wait(start + Duration::from_millis(12)),
            Some(Duration::from_millis(8))
        );
        assert!(pace.due_now(start + Duration::from_millis(20)));
    }

    #[test]
    fn frame_pace_late_show_moves_to_the_next_grid_slot() {
        let start = Instant::now();
        let mut pace = FramePace::with_start(Duration::from_millis(10), start);
        pace.request();
        // 45 ms is between slots 40 and 50; show now and keep the 10 ms grid.
        assert!(pace.due_now(start + Duration::from_millis(45)));
        pace.request();
        assert_eq!(
            pace.wait(start + Duration::from_millis(46)),
            Some(Duration::from_millis(4))
        );
        assert!(!pace.due_now(start + Duration::from_millis(49)));
        assert!(pace.due_now(start + Duration::from_millis(50)));
    }

    #[test]
    fn frame_ms_targets_the_next_window_and_skips_an_open_one() {
        let start = Instant::now();
        let pace = FramePace::with_start(Duration::from_millis(10), start);
        // With a 6 ms margin, the window for deadline 10 opens at 4 ms.
        assert_eq!(pace.ms_to_window(start), 4);
        assert_eq!(pace.ms_to_window(start + Duration::from_millis(1)), 3);
        assert_eq!(pace.ms_to_window(start + Duration::from_millis(3)), 1);
        // A fractional wait rounds up, so the caller wakes in the window.
        assert_eq!(pace.ms_to_window(start + Duration::from_micros(500)), 4);
        // A window that is open now is skipped; the next opens at 14 ms.
        assert_eq!(pace.ms_to_window(start + Duration::from_millis(4)), 10);
        assert_eq!(pace.ms_to_window(start + Duration::from_millis(5)), 9);
        assert_eq!(pace.ms_to_window(start + Duration::from_millis(10)), 4);
        // After a long idle, use the first window still ahead.
        assert_eq!(pace.ms_to_window(start + Duration::from_millis(105)), 9);
    }

    #[test]
    fn host_window_drag_requests_a_frame_for_the_next_deadline() {
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 200, 100, 0);
        assert_ne!(handle, 0);
        // The create pass asks for the first frame. Show it, then restart the
        // display clock so only the drag can request a frame.
        let far = Instant::now() + Duration::from_secs(1);
        assert!(ui.frame_due(far));
        ui.set_frame_interval(Duration::from_millis(10));

        // Dragging the title bar moves the window and marks the screen dirty.
        machine
            .bus
            .set_mouse(100, 48, sver_vm::input::mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(100, 48, sver_vm::input::mouse_button::LEFT);
        let _ = ui.service(&mut machine.bus, 0);
        machine
            .bus
            .set_mouse(120, 48, sver_vm::input::mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(120, 48, sver_vm::input::mouse_button::LEFT);
        assert!(ui.service(&mut machine.bus, 0));
        assert_eq!((ui.windows[0].x, ui.windows[0].y), (60, 40));

        // The frame waits for the next deadline and does not show early.
        let now = Instant::now();
        let wait = ui.frame_wait(now).expect("host input requested a frame");
        assert!(wait <= Duration::from_millis(10));
        assert!(!ui.frame_due(now));
        assert!(ui.frame_due(now + Duration::from_millis(11)));
    }

    #[test]
    fn frame_ms_request_returns_a_time_up_to_one_frame() {
        use sver_vm::Machine;
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        ui.set_frame_interval(Duration::from_millis(50));
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::FRAME_MS;
        write_request(&mut machine, request_addr, 0, &words);
        let _ = ui.service(&mut machine.bus, 0);
        let value = reply_value(&machine, request_addr);
        assert!((1..=48).contains(&value), "frame_ms gave {value}");
    }

    #[test]
    fn layout_kit_stacks_children_and_tab_follows_creation_order() {
        use sver_vm::Machine;
        use sver_vm::input::{key_code, key_event, key_flag};
        let mut machine = Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        let stage_addr = 0x8001_4000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;

        let mut create = [0u32; REQUEST_WORDS];
        create[0] = request::WINDOW_CREATE;
        create[1] = 1;
        create[3] = (200u32 << 16) | 300;
        create[4] = 1;
        create[5] = 42;
        create[REQUEST_HEADER_WORDS] = b'T' as u32;
        write_request(&mut machine, request_addr, 0, &create);
        let _ = ui.service(&mut machine.bus, 0);
        let handle = reply_value(&machine, request_addr);
        let mut req_index = 1u32;

        #[allow(clippy::too_many_arguments)]
        let set = |machine: &mut Machine,
                   ui: &mut UiService,
                   req_index: &mut u32,
                   kind: u32,
                   id: u32,
                   x: u16,
                   y: u16,
                   w: u16,
                   h: u16,
                   parent: u32,
                   padding: u32,
                   spacing: u32,
                   anchors: u32|
         -> u32 {
            write_stage_text(machine, stage_addr, b"");
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_SET;
            words[1] = 1;
            words[2] = handle;
            words[3] = kind;
            words[4] = id;
            words[5] = ((y as u32) << 16) | x as u32;
            words[6] = ((h as u32) << 16) | w as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            words[CONTROL_SET_PARENT_WORD] = parent;
            words[CONTROL_SET_PADDING_WORD] = padding;
            words[CONTROL_SET_SPACING_WORD] = spacing;
            words[CONTROL_SET_ANCHORS_WORD] = anchors;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            reply_value(machine, request_addr)
        };
        let rect = |ui: &UiService, id: u32| {
            let slot = find_control(&ui.windows[0], id).expect("control missing");
            let c = &ui.windows[0].controls[slot];
            (c.x, c.y, c.w, c.h)
        };

        // Row container at (10, 20), 200x40, padding 4, spacing 6.
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::ROW,
                1,
                10,
                20,
                200,
                40,
                0,
                4,
                6,
                0
            ),
            1
        );
        // Children stack left to right in creation order.
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                2,
                99,
                99,
                30,
                16,
                1,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::LABEL,
                3,
                99,
                99,
                20,
                16,
                1,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                4,
                99,
                99,
                40,
                16,
                1,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(rect(&ui, 2), (14, 24, 30, 16));
        assert_eq!(rect(&ui, 3), (50, 24, 20, 16));
        assert_eq!(rect(&ui, 4), (76, 24, 40, 16));
        // Overflow is allowed: a wide child still succeeds and extends past
        // the row edge.
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                5,
                0,
                0,
                180,
                16,
                1,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(rect(&ui, 5), (122, 24, 180, 16));

        // A column nested in the row places its own children.
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::COLUMN,
                6,
                0,
                0,
                40,
                80,
                1,
                2,
                3,
                0
            ),
            1
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                7,
                0,
                0,
                20,
                14,
                6,
                0,
                0,
                0
            ),
            1
        );
        let (col_x, col_y, _, _) = rect(&ui, 6);
        assert_eq!(rect(&ui, 7), (col_x + 2, col_y + 2, 20, 14));

        // Layout values and parent rules are checked.
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                8,
                0,
                0,
                20,
                14,
                99,
                0,
                0,
                0
            ),
            0
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                8,
                0,
                0,
                20,
                14,
                3,
                0,
                0,
                0
            ),
            0
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::ROW,
                1,
                10,
                20,
                200,
                40,
                1,
                4,
                6,
                0
            ),
            0
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::ROW,
                1,
                10,
                20,
                200,
                40,
                6,
                4,
                6,
                0
            ),
            0
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                8,
                0,
                0,
                20,
                14,
                1,
                0,
                0,
                16
            ),
            0
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                8,
                0,
                0,
                20,
                14,
                1,
                70000,
                0,
                0
            ),
            0
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                1,
                0,
                0,
                20,
                14,
                0,
                0,
                0,
                0
            ),
            0
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::ROW,
                1,
                10,
                20,
                200,
                40,
                0,
                4,
                6,
                anchor::LEFT
            ),
            1
        );
        assert_eq!(rect(&ui, 2), (14, 24, 30, 16));

        // Removing a container removes its children too.
        let remove =
            |machine: &mut Machine, ui: &mut UiService, req_index: &mut u32, id: u32| -> u32 {
                let mut words = [0u32; REQUEST_WORDS];
                words[0] = request::CONTROL_REMOVE;
                words[1] = 1;
                words[2] = handle;
                words[3] = id;
                write_request(machine, request_addr, *req_index, &words);
                *req_index += 1;
                let _ = ui.service(&mut machine.bus, 0);
                reply_value(machine, request_addr)
            };
        assert_eq!(remove(&mut machine, &mut ui, &mut req_index, 1), 1);
        for id in 1..=7u32 {
            assert!(find_control(&ui.windows[0], id).is_none());
        }
        assert_eq!(remove(&mut machine, &mut ui, &mut req_index, 1), 0);

        // Tab order follows creation order and skips labels and containers.
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::LABEL,
                20,
                8,
                8,
                80,
                16,
                0,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::ROW,
                21,
                8,
                28,
                200,
                40,
                0,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                22,
                0,
                0,
                40,
                16,
                21,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_FIELD,
                23,
                0,
                0,
                80,
                18,
                21,
                0,
                0,
                0
            ),
            1
        );
        assert_eq!(
            set(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                24,
                0,
                0,
                40,
                16,
                21,
                0,
                0,
                0
            ),
            1
        );
        let focused = |ui: &UiService| ui.windows[0].focus_control;
        assert_eq!(focused(&ui), 0);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(focused(&ui), 22);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(focused(&ui), 23);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(focused(&ui), 24);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(focused(&ui), 22);
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::TAB, key_flag::SHIFT),
        );
        assert_eq!(focused(&ui), 24);
        // Arrow keys stay in the focused control.
        push_key(&mut machine, &mut ui, key_event(0, key_code::RIGHT, 0));
        assert_eq!(focused(&ui), 24);
    }

    #[test]
    fn read_only_and_no_focus_control_flags() {
        use sver_vm::input::{key_code, key_event, mouse_button};
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let stage_addr = 0x8001_4000u32;
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 220, 160, 0);
        assert_ne!(handle, 0);
        let mut req_index = 1u32;
        let set_control = |machine: &mut sver_vm::Machine,
                           ui: &mut UiService,
                           req_index: &mut u32,
                           kind: u32,
                           id: u32,
                           x: u16,
                           y: u16,
                           w: u16,
                           h: u16,
                           label: &[u8]|
         -> u32 {
            write_stage_text(machine, stage_addr, label);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_SET;
            words[1] = 1;
            words[2] = handle;
            words[3] = ((label.len() as u32) << 16) | kind;
            words[4] = id;
            words[5] = ((y as u32) << 16) | x as u32;
            words[6] = ((h as u32) << 16) | w as u32;
            words[REQUEST_HEADER_WORDS] = stage_addr;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            reply_value(machine, request_addr)
        };
        let set_text = |machine: &mut sver_vm::Machine,
                        ui: &mut UiService,
                        req_index: &mut u32,
                        id: u32,
                        text: &[u8]|
         -> u32 {
            write_stage_text(machine, stage_addr, text);
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_SET_TEXT;
            words[1] = 1;
            words[2] = handle;
            words[3] = id;
            words[4] = text.len() as u32;
            words[5] = stage_addr;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            reply_value(machine, request_addr)
        };
        // A read-only text area that Tab skips, one normal button and one
        // button that Tab skips.
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_AREA | control_flag::READ_ONLY | control_flag::NO_FOCUS,
                5,
                8,
                8,
                120,
                50,
                b"Read"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON,
                6,
                8,
                70,
                80,
                20,
                b"Btn"
            ),
            1
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON | control_flag::NO_FOCUS,
                7,
                100,
                70,
                80,
                20,
                b"Skip"
            ),
            1
        );
        // READ_ONLY is rejected on other kinds and unknown flag bits fail.
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_FIELD | control_flag::READ_ONLY,
                8,
                8,
                94,
                120,
                18,
                b"No"
            ),
            0
        );
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::BUTTON | (1 << 26),
                9,
                8,
                116,
                80,
                18,
                b"Bad"
            ),
            0
        );
        // A read-only text area without NO_FOCUS for edit checks.
        assert_eq!(
            set_control(
                &mut machine,
                &mut ui,
                &mut req_index,
                control_kind::TEXT_AREA | control_flag::READ_ONLY,
                10,
                8,
                104,
                120,
                48,
                b""
            ),
            1
        );
        // App text updates work on a read-only area.
        assert_eq!(
            set_text(&mut machine, &mut ui, &mut req_index, 5, b"ab\ncd"),
            1
        );
        assert_eq!(
            set_text(&mut machine, &mut ui, &mut req_index, 10, b"ab\ncd"),
            1
        );
        let value = |ui: &UiService, id: u32| -> String {
            ui.snapshot()[0]
                .controls
                .iter()
                .find(|control| control.id == id)
                .map(|control| control.value.clone())
                .unwrap_or_default()
        };
        assert_eq!(value(&ui, 5), "ab\ncd");

        let click = |machine: &mut sver_vm::Machine, ui: &mut UiService, x: u32, y: u32| {
            machine.bus.set_mouse(x, y, mouse_button::LEFT);
            machine.bus.push_mouse_sample(x, y, mouse_button::LEFT);
            let _ = ui.service(&mut machine.bus, 0);
            machine.bus.set_mouse(x, y, 0);
            machine.bus.push_mouse_sample(x, y, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        // A mouse click on a NO_FOCUS control does not focus it. Tab skips
        // the NO_FOCUS controls and visits normal controls in order.
        click(&mut machine, &mut ui, 70, 80);
        assert_eq!(ui.windows[0].focus_control, 0);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(ui.windows[0].focus_control, 6);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(ui.windows[0].focus_control, 10);
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(ui.windows[0].focus_control, 6);
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::TAB, key_flag::SHIFT),
        );
        assert_eq!(ui.windows[0].focus_control, 10);
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::TAB, key_flag::SHIFT),
        );
        assert_eq!(ui.windows[0].focus_control, 6);

        // control_focus rejects NO_FOCUS controls and sets focusable ones.
        let focus_req = |machine: &mut sver_vm::Machine,
                         ui: &mut UiService,
                         req_index: &mut u32,
                         id: u32|
         -> u32 {
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::CONTROL_FOCUS;
            words[1] = 1;
            words[2] = handle;
            words[3] = id;
            write_request(machine, request_addr, *req_index, &words);
            *req_index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            reply_value(machine, request_addr)
        };
        assert_eq!(focus_req(&mut machine, &mut ui, &mut req_index, 5), 0);
        assert_eq!(ui.windows[0].focus_control, 6);
        assert_eq!(focus_req(&mut machine, &mut ui, &mut req_index, 10), 1);
        assert_eq!(ui.windows[0].focus_control, 10);

        // User edits and cut or paste do nothing on a read-only area and send
        // no change event.
        let before = machine
            .bus
            .read_ram32(event_addr + (RING_WRITE as u32) * 4)
            .unwrap();
        push_key(&mut machine, &mut ui, key_event(b'x' as u32, 0, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::BACKSPACE, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::DELETE, 0));
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'x' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(value(&ui, 10), "ab\ncd");
        assert_eq!(
            machine
                .bus
                .read_ram32(event_addr + (RING_WRITE as u32) * 4)
                .unwrap(),
            before
        );
        // An app text update still replaces the text, with no change event.
        let before_set = machine
            .bus
            .read_ram32(event_addr + (RING_WRITE as u32) * 4)
            .unwrap();
        assert_eq!(
            set_text(&mut machine, &mut ui, &mut req_index, 5, b"new\ntext"),
            1
        );
        assert_eq!(value(&ui, 5), "new\ntext");
        assert_eq!(
            machine
                .bus
                .read_ram32(event_addr + (RING_WRITE as u32) * 4)
                .unwrap(),
            before_set
        );
    }

    #[test]
    fn terminal_control_writes_reads_history_and_input_events() {
        use sver_vm::input::{key_code, key_event};
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let stage_addr = 0x8001_4000u32;
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 340, 160, 0);
        assert_ne!(handle, 0);
        let mut req_index = 1u32;
        write_stage_text(&mut machine, stage_addr, b"");
        control_request(
            &mut machine,
            request_addr,
            req_index,
            handle,
            control_kind::TERMINAL,
            1,
            8,
            8,
            320,
            140,
            0,
            0,
            0,
            0,
        );
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        let mut focus = [0u32; REQUEST_WORDS];
        focus[0] = request::CONTROL_FOCUS;
        focus[1] = 1;
        focus[2] = handle;
        focus[3] = 1;
        assert_eq!(
            send_request(&mut machine, &mut ui, request_addr, &mut req_index, focus),
            1
        );
        assert_eq!(ui.windows[0].focus_control, 1);

        // Output appends before the input line; the placeholder is hidden.
        assert_eq!(
            terminal_write_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                b"> ",
                0
            ),
            1
        );
        let snap = ui.snapshot();
        let control = snap[0].controls.iter().find(|c| c.id == 1).unwrap();
        assert_eq!(control.role, "terminal");
        assert_eq!(control.value, "");
        assert_eq!(control.text_scroll, Some((1, 0)));

        // Invalid control characters and bad modes are rejected.
        assert_eq!(
            terminal_write_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                b"bad\x07",
                0
            ),
            0
        );
        assert_eq!(
            terminal_write_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                b"x",
                2
            ),
            0
        );

        // Typing edits the input line; Enter commits it and sends INPUT.
        push_key(&mut machine, &mut ui, key_event(b'l' as u32, 0, 0));
        push_key(&mut machine, &mut ui, key_event(b's' as u32, 0, 0));
        let value = |ui: &UiService| -> String {
            ui.snapshot()[0]
                .controls
                .iter()
                .find(|c| c.id == 1)
                .map(|c| c.value.clone())
                .unwrap_or_default()
        };
        let input = |ui: &UiService| -> String {
            find_terminal(&ui.terminals, handle, 1)
                .map(|t| String::from_utf8_lossy(&t.input).into_owned())
                .unwrap_or_default()
        };
        assert_eq!(value(&ui), "ls");
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        let write_events = |machine: &sver_vm::Machine| -> u32 {
            machine
                .bus
                .read_ram32(event_addr + (RING_WRITE as u32) * 4)
                .unwrap()
        };
        let after_first = write_events(&machine);
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_INPUT);
        assert_eq!(&event[..5], &[handle, WINDOW_EVENT_INPUT, 1, 0, 0]);
        assert_eq!(value(&ui), "");
        assert_eq!(
            find_terminal(&ui.terminals, handle, 1).unwrap().pending,
            Some(b"ls".to_vec())
        );

        // While a line is pending, Enter does nothing and keeps the text.
        push_key(&mut machine, &mut ui, key_event(b'x' as u32, 0, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(value(&ui), "x");
        assert_eq!(write_events(&machine), after_first);

        // terminal_read returns the line without a newline and clears it.
        write_stage_text(&mut machine, stage_addr, b"");
        assert_eq!(
            terminal_read_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                8
            ),
            2
        );
        assert_eq!(&stage_bytes(&machine, stage_addr, 2)[..], b"ls");
        assert_eq!(
            terminal_read_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                8
            ),
            ERR_NOT_FOUND
        );
        // A short buffer keeps the pending line.
        push_key(&mut machine, &mut ui, key_event(0, key_code::ENTER, 0));
        assert_eq!(
            terminal_read_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                0
            ),
            ERR_TOO_SMALL
        );
        assert_eq!(
            terminal_read_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                4
            ),
            1
        );
        assert_eq!(&stage_bytes(&machine, stage_addr, 1)[..], b"x");

        // Up and Down recall history and restore the draft past the newest.
        push_key(&mut machine, &mut ui, key_event(b'a' as u32, 0, 0));
        push_key(&mut machine, &mut ui, key_event(0, key_code::UP, 0));
        assert_eq!(value(&ui), "x");
        push_key(&mut machine, &mut ui, key_event(0, key_code::UP, 0));
        assert_eq!(value(&ui), "ls");
        push_key(&mut machine, &mut ui, key_event(0, key_code::DOWN, 0));
        assert_eq!(value(&ui), "x");
        push_key(&mut machine, &mut ui, key_event(0, key_code::DOWN, 0));
        assert_eq!(value(&ui), "a");

        // CLEAR empties output and input and keeps history.
        assert_eq!(
            terminal_write_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                b"fresh\n",
                terminal_mode::CLEAR
            ),
            1
        );
        let terminal = find_terminal(&ui.terminals, handle, 1).unwrap();
        assert_eq!(terminal.output, b"fresh\n".to_vec());
        assert_eq!(input(&ui), "");
        assert_eq!(terminal.pending, None);
        push_key(&mut machine, &mut ui, key_event(0, key_code::UP, 0));
        assert_eq!(value(&ui), "x");
        // Output trimming keeps at most 16384 bytes and drops whole lines.
        let mut lines = Vec::new();
        for _ in 0..100 {
            lines.extend_from_slice(&[b'a'; 99]);
            lines.push(b'\n');
        }
        assert_eq!(
            terminal_write_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                &lines,
                terminal_mode::CLEAR
            ),
            1
        );
        assert_eq!(
            terminal_write_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                &lines,
                0
            ),
            1
        );
        let terminal = find_terminal(&ui.terminals, handle, 1).unwrap();
        assert!(terminal.output.len() <= TERMINAL_TEXT_MAX);
        assert_eq!(terminal.output.len() % 100, 0);
        assert_eq!(terminal.output[0], b'a');
        assert_eq!(terminal.output[99], b'\n');
    }

    #[test]
    fn terminal_selection_clipboard_and_ctrl_tab_tabs() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use sver_vm::input::{key_code, key_event, key_flag};
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let stage_addr = 0x8001_4000u32;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 340, 160, 0);
        assert_ne!(handle, 0);
        let mut req_index = 1u32;
        let _ = event_addr;
        write_stage_text(&mut machine, stage_addr, b"");
        control_request(
            &mut machine,
            request_addr,
            req_index,
            handle,
            control_kind::TERMINAL,
            1,
            8,
            8,
            320,
            140,
            0,
            0,
            0,
            0,
        );
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        let mut focus = [0u32; REQUEST_WORDS];
        focus[0] = request::CONTROL_FOCUS;
        focus[1] = 1;
        focus[2] = handle;
        focus[3] = 1;
        assert_eq!(
            send_request(&mut machine, &mut ui, request_addr, &mut req_index, focus),
            1
        );
        assert_eq!(
            terminal_write_request(
                &mut machine,
                &mut ui,
                request_addr,
                &mut req_index,
                stage_addr,
                handle,
                1,
                b"> ",
                0
            ),
            1
        );
        // Ctrl+Tab inserts a literal tab in the terminal input line.
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::TAB, key_flag::CTRL),
        );
        let terminal = find_terminal(&ui.terminals, handle, 1).unwrap();
        assert_eq!(terminal.input, b"\t".to_vec());
        // Ctrl+A selects all combined text and Ctrl+C copies it.
        for ch in b"hi" {
            push_key(&mut machine, &mut ui, key_event(*ch as u32, 0, 0));
        }
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'a' as u32, 0, key_flag::CTRL),
        );
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'c' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(*clip.borrow(), "> \thi");
        // Ctrl+X does nothing when the selection reaches the output.
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'x' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(
            find_terminal(&ui.terminals, handle, 1).unwrap().input,
            b"\thi".to_vec()
        );
        // Ctrl+V pastes at the input caret: tabs stay, newlines become spaces.
        *clip.borrow_mut() = "P\tQ\nR".to_string();
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(
            find_terminal(&ui.terminals, handle, 1).unwrap().input,
            b"\thiP\tQ R".to_vec()
        );
    }

    #[test]
    fn ctrl_tab_inserts_tabs_in_text_field_and_text_area() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use sver_vm::input::{key_code, key_event, key_flag};
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        let stage_addr = 0x8001_4000u32;
        let clip = Rc::new(RefCell::new(String::new()));
        ui.set_clipboard(Box::new(FakeClipboard(clip.clone())));
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 220, 160, 0);
        assert_ne!(handle, 0);
        let mut req_index = 1u32;
        write_stage_text(&mut machine, stage_addr, b"");
        control_request(
            &mut machine,
            request_addr,
            req_index,
            handle,
            control_kind::TEXT_FIELD,
            1,
            8,
            8,
            200,
            18,
            0,
            0,
            0,
            0,
        );
        req_index += 1;
        let _ = ui.service(&mut machine.bus, 0);
        control_request(
            &mut machine,
            request_addr,
            req_index,
            handle,
            control_kind::TEXT_AREA,
            2,
            8,
            32,
            200,
            60,
            0,
            0,
            0,
            0,
        );
        let _ = ui.service(&mut machine.bus, 0);
        // Tab focuses the field; Ctrl+Tab inserts a tab there.
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(ui.windows[0].focus_control, 1);
        push_key(&mut machine, &mut ui, key_event(b'a' as u32, 0, 0));
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::TAB, key_flag::CTRL),
        );
        push_key(&mut machine, &mut ui, key_event(b'b' as u32, 0, 0));
        assert_eq!(ui.windows[0].focus_control, 1);
        let field_value = |ui: &UiService| -> String {
            ui.snapshot()[0]
                .controls
                .iter()
                .find(|c| c.id == 1)
                .map(|c| c.value.clone())
                .unwrap_or_default()
        };
        assert_eq!(field_value(&ui), "a\tb");
        // Pasting into the field keeps tabs and turns line breaks to spaces.
        *clip.borrow_mut() = "x\ty\nz".to_string();
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(field_value(&ui), "a\tbx\ty z");
        // Tab moves to the text area; Ctrl+Tab inserts a tab and keeps focus.
        push_key(&mut machine, &mut ui, key_event(0, key_code::TAB, 0));
        assert_eq!(ui.windows[0].focus_control, 2);
        push_key(
            &mut machine,
            &mut ui,
            key_event(0, key_code::TAB, key_flag::CTRL),
        );
        assert_eq!(ui.windows[0].focus_control, 2);
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 2).unwrap().text,
            b"\t".to_vec()
        );
        // Pasting into the text area keeps tabs and newlines.
        push_key(
            &mut machine,
            &mut ui,
            key_event(b'v' as u32, 0, key_flag::CTRL),
        );
        assert_eq!(
            find_text_area(&ui.text_areas, handle, 2).unwrap().text,
            b"\tx\ty\nz".to_vec()
        );
    }

    fn drag_mouse(
        machine: &mut sver_vm::Machine,
        ui: &mut UiService,
        from: (u32, u32),
        to: (u32, u32),
    ) {
        use sver_vm::input::mouse_button;
        machine.bus.set_mouse(from.0, from.1, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(from.0, from.1, mouse_button::LEFT);
        let _ = ui.service(&mut machine.bus, 0);
        machine.bus.set_mouse(to.0, to.1, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(to.0, to.1, mouse_button::LEFT);
        let _ = ui.service(&mut machine.bus, 0);
        machine.bus.set_mouse(to.0, to.1, 0);
        machine.bus.push_mouse_sample(to.0, to.1, 0);
        let _ = ui.service(&mut machine.bus, 0);
    }

    fn test_machine() -> (sver_vm::Machine, u32, u32, UiService) {
        let mut machine =
            sver_vm::Machine::with_display(1024 * 1024, Box::new(Vec::new()), 640, 360);
        let request_addr = 0x8001_0000u32;
        let event_addr = 0x8001_2000u32;
        machine.bus.write32(UI_REQUEST_RING, request_addr).unwrap();
        machine.bus.write32(UI_EVENT_RING, event_addr).unwrap();
        let mut ui = UiService::new();
        ui.theme.border_w = 1;
        (machine, request_addr, event_addr, ui)
    }

    fn create_window_request(
        machine: &mut sver_vm::Machine,
        ui: &mut UiService,
        request_addr: u32,
        index: u32,
        width: u16,
        height: u16,
        resize: u32,
    ) -> u32 {
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::WINDOW_CREATE;
        words[1] = 1;
        words[3] = ((height as u32) << 16) | width as u32;
        words[4] = 4;
        words[5] = index as u32 + 1;
        words[6] = resize;
        words[REQUEST_HEADER_WORDS] = u32::from_le_bytes(*b"Test");
        write_request(machine, request_addr, index, &words);
        let _ = ui.service(&mut machine.bus, 0);
        machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap()
    }

    #[allow(clippy::too_many_arguments)]
    fn control_request(
        machine: &mut sver_vm::Machine,
        request_addr: u32,
        index: u32,
        handle: u32,
        kind: u32,
        id: u32,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        parent: u32,
        padding: u32,
        spacing: u32,
        anchors: u32,
    ) {
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::CONTROL_SET;
        words[1] = 1;
        words[2] = handle;
        words[3] = kind;
        words[4] = id;
        words[5] = ((y as u32) << 16) | x as u32;
        words[6] = ((h as u32) << 16) | w as u32;
        words[REQUEST_HEADER_WORDS] = 0x8001_4000;
        words[CONTROL_SET_PARENT_WORD] = parent;
        words[CONTROL_SET_PADDING_WORD] = padding;
        words[CONTROL_SET_SPACING_WORD] = spacing;
        words[CONTROL_SET_ANCHORS_WORD] = anchors;
        write_request(machine, request_addr, index, &words);
    }

    #[test]
    fn theme_defaults_match_classic_chrome() {
        let theme = Theme::new();
        assert_eq!(theme.desktop, 2);
        assert_eq!(theme.border_w, 2);
        assert_eq!(theme.title_h, 16);
        assert_eq!(theme.taskbar_h, 16);
        assert_eq!(theme.border_on, 4);
        assert_eq!(theme.border_off, 8);
        assert_eq!(theme.title_on, 13);
        assert_eq!(theme.title_off, 7);
        assert_eq!(theme.title_fg, 0);
        assert_eq!(theme.taskbar_bg, 11);
        assert_eq!(theme.taskbar_fg, 0);
        assert_eq!(theme.control_bg, 15);
        assert_eq!(theme.control_fg, 0);
    }

    #[test]
    fn theme_controls_window_geometry_and_resize_zones() {
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        ui.theme.border_w = 3;
        ui.theme.title_h = 20;
        ui.theme.taskbar_h = 24;
        let handle = create_window_request(
            &mut machine,
            &mut ui,
            request_addr,
            0,
            200,
            100,
            window_resize::pack(100, 50),
        );
        assert_ne!(handle, 0);
        let window = &ui.windows[0];
        assert_eq!((window.x, window.y), (40, 40));
        assert_eq!((window.w, window.h), (206, 123));
        assert_eq!(window.client_left(&ui.theme), 43);
        assert_eq!(window.menubar_top(&ui.theme), 60);
        assert_eq!(window.client_top(&ui.theme), 60);
        let (close_x, close_y, close_size) = window.close_box(&ui.theme);
        assert_eq!((close_x, close_y, close_size), (40 + 206 - 20, 40, 20));
        // The resize zone is 4px inside the outer rectangle whatever the border.
        let window = &ui.windows[0];
        assert_eq!(window.resize_edges_at(&ui.theme, 41, 100), anchor::LEFT);
        assert_eq!(window.resize_edges_at(&ui.theme, 244, 100), anchor::RIGHT);
        assert_eq!(window.resize_edges_at(&ui.theme, 100, 41), anchor::TOP);
        assert_eq!(window.resize_edges_at(&ui.theme, 100, 161), anchor::BOTTOM);
        assert_eq!(
            window.resize_edges_at(&ui.theme, 41, 41),
            anchor::LEFT | anchor::TOP
        );
        assert_eq!(
            window.resize_edges_at(&ui.theme, 244, 161),
            anchor::RIGHT | anchor::BOTTOM
        );
        assert_eq!(window.resize_edges_at(&ui.theme, 100, 100), 0);
        // Compositing uses the theme sizes: a taller task bar starts higher.
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(machine.bus.display().gray_pixel(1, 360 - 24 - 1), Some(2));
        assert_eq!(machine.bus.display().gray_pixel(1, 360 - 24 + 1), Some(11));
    }

    #[test]
    fn resize_request_rejects_bad_resize_words() {
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        // Flag without a minimum, a non-zero word without the flag, and a
        // minimum larger than the initial client size are rejected.
        assert_eq!(
            create_window_request(
                &mut machine,
                &mut ui,
                request_addr,
                0,
                200,
                100,
                window_resize::RESIZABLE
            ),
            0
        );
        assert_eq!(
            create_window_request(&mut machine, &mut ui, request_addr, 1, 200, 100, 1),
            0
        );
        assert_eq!(
            create_window_request(
                &mut machine,
                &mut ui,
                request_addr,
                2,
                200,
                100,
                window_resize::pack(201, 50)
            ),
            0
        );
        assert_eq!(ui.open_count(), 0);
    }

    #[test]
    fn resizable_window_drags_edges_with_limits_and_sends_resize_event() {
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let handle = create_window_request(
            &mut machine,
            &mut ui,
            request_addr,
            0,
            200,
            100,
            window_resize::pack(120, 80),
        );
        assert_ne!(handle, 0);
        assert!(ui.windows[0].resizable);
        assert_eq!((ui.windows[0].min_w, ui.windows[0].min_h), (120, 80));
        // Outer rectangle is 202x117 at (40, 40).
        drag_mouse(&mut machine, &mut ui, (240, 90), (260, 90));
        assert_eq!(ui.windows[0].client_w, 220);
        assert_eq!(ui.windows[0].w, 222);
        assert_eq!(ui.windows[0].x, 40);
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_RESIZE);
        assert_eq!(&event[..5], &[handle, WINDOW_EVENT_RESIZE, 220, 100, 0]);
        assert!(machine.bus.ui_resize_surface(handle, 220, 100));
        // Left edge: the right edge stays at 262.
        drag_mouse(&mut machine, &mut ui, (41, 90), (31, 90));
        assert_eq!(ui.windows[0].client_w, 230);
        assert_eq!(ui.windows[0].x, 30);
        // Bottom edge grows the client height.
        drag_mouse(&mut machine, &mut ui, (100, 155), (100, 165));
        assert_eq!(ui.windows[0].client_h, 110);
        // Top-left corner moves the origin and grows both sides.
        drag_mouse(&mut machine, &mut ui, (31, 41), (21, 31));
        assert_eq!(ui.windows[0].client_w, 240);
        assert_eq!(ui.windows[0].client_h, 120);
        assert_eq!((ui.windows[0].x, ui.windows[0].y), (20, 30));
        // Dragging the right edge left stops at the minimum width.
        drag_mouse(&mut machine, &mut ui, (260, 100), (30, 100));
        assert_eq!(ui.windows[0].client_w, 120);
        assert_eq!(ui.windows[0].x, 20);
        // Dragging past the screen edge stops at the screen width.
        drag_mouse(&mut machine, &mut ui, (140, 100), (639, 100));
        assert_eq!(ui.windows[0].client_w, 618);
        assert_eq!(ui.windows[0].x + ui.windows[0].w as i32, 640);
        // An open dialog blocks resize drags.
        ui.dialogs.push(Dialog {
            window: handle,
            kind: DIALOG_ALERT,
            buttons: 0,
            title: [0; DIALOG_TITLE_MAX],
            title_len: 0,
            message: [0; DIALOG_MESSAGE_MAX],
            message_len: 0,
            focus: 0,
            color: 0,
            channel: 0,
        });
        drag_mouse(&mut machine, &mut ui, (638, 100), (600, 100));
        assert_eq!(ui.windows[0].client_w, 618);
        ui.dialogs.clear();
        // A size request replies with the packed client size.
        let mut size_req = [0u32; REQUEST_WORDS];
        size_req[0] = request::WINDOW_GET_SIZE;
        size_req[1] = 1;
        size_req[2] = handle;
        write_request(&mut machine, request_addr, 1, &size_req);
        let _ = ui.service(&mut machine.bus, 0);
        let packed = machine
            .bus
            .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
            .unwrap();
        assert_eq!(packed, (120u32 << 16) | 618);
        // A fixed window keeps its size when its edge is dragged.
        let fixed = create_window_request(&mut machine, &mut ui, request_addr, 2, 200, 100, 0);
        assert_ne!(fixed, 0);
        let index = ui.find_window(fixed).unwrap();
        let before = (ui.windows[index].x, ui.windows[index].y);
        let right = before.0 + ui.windows[index].w as i32;
        drag_mouse(
            &mut machine,
            &mut ui,
            ((right - 2) as u32, (before.1 + 80) as u32),
            ((right + 20) as u32, (before.1 + 80) as u32),
        );
        assert_eq!(ui.windows[index].client_w, 200);
        assert_eq!((ui.windows[index].x, ui.windows[index].y), before);
    }

    #[test]
    fn anchors_apply_on_client_resize_and_containers_relayout() {
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 200, 100, 0);
        assert_ne!(handle, 0);
        let mut index = 1u32;
        let set = |machine: &mut sver_vm::Machine,
                   ui: &mut UiService,
                   index: &mut u32,
                   kind: u32,
                   id: u32,
                   x: u16,
                   y: u16,
                   w: u16,
                   h: u16,
                   parent: u32,
                   padding: u32,
                   spacing: u32,
                   anchors: u32| {
            control_request(
                machine,
                request_addr,
                *index,
                handle,
                kind,
                id,
                x,
                y,
                w,
                h,
                parent,
                padding,
                spacing,
                anchors,
            );
            *index += 1;
            let _ = ui.service(&mut machine.bus, 0);
            assert_eq!(
                machine
                    .bus
                    .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                    .unwrap(),
                1
            );
        };
        // 1: fixed top-left label.
        set(
            &mut machine,
            &mut ui,
            &mut index,
            control_kind::LABEL,
            1,
            4,
            4,
            50,
            16,
            0,
            0,
            0,
            anchor::LEFT | anchor::TOP,
        );
        // 2: bottom-right label follows the corner.
        set(
            &mut machine,
            &mut ui,
            &mut index,
            control_kind::LABEL,
            2,
            100,
            50,
            40,
            16,
            0,
            0,
            0,
            anchor::RIGHT | anchor::BOTTOM,
        );
        // 3: text area stretches on all sides.
        set(
            &mut machine,
            &mut ui,
            &mut index,
            control_kind::TEXT_AREA,
            3,
            4,
            24,
            192,
            70,
            0,
            0,
            0,
            anchor::LEFT | anchor::RIGHT | anchor::TOP | anchor::BOTTOM,
        );
        // 4: column container anchored bottom-right with padding 2, spacing 3.
        set(
            &mut machine,
            &mut ui,
            &mut index,
            control_kind::COLUMN,
            4,
            10,
            10,
            60,
            80,
            0,
            2,
            3,
            anchor::RIGHT | anchor::BOTTOM,
        );
        // 5 and 6: stack children. Anchors on a stack child are ignored.
        set(
            &mut machine,
            &mut ui,
            &mut index,
            control_kind::BUTTON,
            5,
            0,
            0,
            40,
            20,
            4,
            0,
            0,
            anchor::RIGHT | anchor::BOTTOM,
        );
        set(
            &mut machine,
            &mut ui,
            &mut index,
            control_kind::LABEL,
            6,
            0,
            0,
            30,
            16,
            4,
            0,
            0,
            0,
        );
        // 7: no anchors keeps its rectangle.
        set(
            &mut machine,
            &mut ui,
            &mut index,
            control_kind::LABEL,
            7,
            8,
            8,
            20,
            16,
            0,
            0,
            0,
            0,
        );
        let control = |ui: &UiService, id: u32| {
            let slot = find_control(&ui.windows[0], id).unwrap();
            let c = &ui.windows[0].controls[slot];
            (c.x, c.y, c.w, c.h)
        };
        assert_eq!(control(&ui, 5), (12, 12, 40, 20));
        assert_eq!(control(&ui, 6), (12, 35, 30, 16));
        // Grow the client from 200x100 to 240x130.
        ui.apply_client_size(&mut machine.bus, event_addr, 0, 40, 40, 240, 130);
        assert_eq!((ui.windows[0].client_w, ui.windows[0].client_h), (240, 130));
        assert_eq!(control(&ui, 1), (4, 4, 50, 16));
        assert_eq!(control(&ui, 2), (140, 80, 40, 16));
        assert_eq!(control(&ui, 3), (4, 24, 232, 100));
        assert_eq!(control(&ui, 4), (50, 40, 60, 80));
        assert_eq!(control(&ui, 5), (52, 42, 40, 20));
        assert_eq!(control(&ui, 6), (52, 65, 30, 16));
        assert_eq!(control(&ui, 7), (8, 8, 20, 16));
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_RESIZE);
        assert_eq!(&event[..5], &[handle, WINDOW_EVENT_RESIZE, 240, 130, 0]);
        // Shrink: stretched sizes stay at least 1 and moved controls clamp at 0.
        ui.apply_client_size(&mut machine.bus, event_addr, 0, 40, 40, 100, 60);
        assert_eq!(control(&ui, 3), (4, 24, 92, 30));
        assert_eq!(control(&ui, 2), (0, 10, 40, 16));
        assert_eq!(control(&ui, 5), (2, 2, 40, 20));
    }

    #[test]
    fn service_slider_requests_click_and_snapshot() {
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 200, 100, 0);
        let mut set = [0u32; REQUEST_WORDS];
        set[0] = request::CONTROL_SET;
        set[1] = 1;
        set[2] = handle;
        set[3] = control_kind::SLIDER;
        set[4] = 5;
        set[5] = (20 << 16) | 10;
        set[6] = (16 << 16) | 120;
        set[REQUEST_HEADER_WORDS] = 0;
        write_request(&mut machine, request_addr, 1, &set);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        // Set the range to 10..20.
        let mut range = [0u32; REQUEST_WORDS];
        range[0] = request::CONTROL_SET_SLIDER;
        range[1] = 1;
        range[2] = handle;
        range[3] = 5;
        range[4] = 10;
        range[5] = 20;
        write_request(&mut machine, request_addr, 2, &range);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        // Set and clamp the value through the requests.
        let mut value = [0u32; REQUEST_WORDS];
        value[0] = request::CONTROL_SET_SLIDER_VALUE;
        value[1] = 1;
        value[2] = handle;
        value[3] = 5;
        value[4] = 15;
        write_request(&mut machine, request_addr, 3, &value);
        let _ = ui.service(&mut machine.bus, 0);
        let mut get = [0u32; REQUEST_WORDS];
        get[0] = request::CONTROL_GET_SLIDER;
        get[1] = 1;
        get[2] = handle;
        get[3] = 5;
        write_request(&mut machine, request_addr, 4, &get);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            15
        );
        let windows = ui.snapshot();
        let slider = &windows[0].controls[0];
        assert_eq!(slider.role, "slider");
        assert_eq!(slider.value, "15");
        // Click the right end of the slider: the value goes to the maximum.
        let screen_x = windows[0].controls[0].x + 120 - 4;
        let screen_y = windows[0].controls[0].y + 8;
        machine
            .bus
            .push_mouse_sample(screen_x as u32, screen_y as u32, mouse_button::LEFT);
        machine
            .bus
            .push_mouse_sample(screen_x as u32, screen_y as u32, 0);
        machine.bus.set_mouse(screen_x as u32, screen_y as u32, 0);
        let _ = ui.service(&mut machine.bus, 0);
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_CHANGE);
        assert_eq!(&event[..4], &[handle, WINDOW_EVENT_CHANGE, 5, 20]);
    }

    #[test]
    fn service_gray_and_rgb_pickers_return_colors() {
        let (mut machine, request_addr, event_addr, mut ui) = test_machine();
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 200, 100, 0);
        let stage = 0x8001_4000u32;
        let open_picker = |machine: &mut sver_vm::Machine,
                           ui: &mut UiService,
                           index: u32,
                           kind: u32,
                           initial: u32| {
            write_stage_text(machine, stage, b"Pick");
            let mut words = [0u32; REQUEST_WORDS];
            words[0] = request::DIALOG_REQUEST;
            words[1] = 1;
            words[2] = handle;
            words[3] = kind;
            words[4] = 0;
            words[5] = 4;
            words[6] = 0;
            words[REQUEST_HEADER_WORDS] = stage;
            words[REQUEST_HEADER_WORDS + 1] = initial;
            write_request(machine, request_addr, index, &words);
            let _ = ui.service(&mut machine.bus, 0);
        };
        open_picker(&mut machine, &mut ui, 1, DIALOG_GRAY_PICKER, 7);
        assert_eq!(ui.dialogs.len(), 1);
        assert_eq!(ui.dialogs[0].color, 7);
        let layout = ui.dialog_layout(&ui.dialogs[0]);
        let (sx, sy, sw, sh) = layout.swatches[12];
        let click = |machine: &mut sver_vm::Machine, ui: &mut UiService, x: i32, y: i32| {
            machine
                .bus
                .push_mouse_sample(x as u32, y as u32, mouse_button::LEFT);
            machine.bus.push_mouse_sample(x as u32, y as u32, 0);
            machine.bus.set_mouse(x as u32, y as u32, 0);
            let _ = ui.service(&mut machine.bus, 0);
        };
        click(
            &mut machine,
            &mut ui,
            sx + sw as i32 / 2,
            sy + sh as i32 / 2,
        );
        assert_eq!(ui.dialogs[0].color, 12);
        let (_, bx, bw) = layout.buttons[0];
        click(
            &mut machine,
            &mut ui,
            bx + bw as i32 / 2,
            layout.button_y + 10,
        );
        assert!(ui.dialogs.is_empty());
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_DIALOG);
        assert_eq!(
            &event[..4],
            &[handle, WINDOW_EVENT_DIALOG, DIALOG_BUTTON_OK, 12]
        );

        // RGB picker starts at 0x112233; clicking the right end of red sets 255.
        open_picker(
            &mut machine,
            &mut ui,
            3,
            DIALOG_RGB_PICKER,
            sver_vm::settings::RGB_FLAG | 0x112233,
        );
        assert_eq!(ui.dialogs[0].color, 0x112233);
        let layout = ui.dialog_layout(&ui.dialogs[0]);
        let (sx, sy, sw, _sh) = layout.sliders[0];
        click(&mut machine, &mut ui, sx + sw as i32 - 4, sy + 8);
        assert_eq!(ui.dialogs[0].color, 0xff2233);
        let (_, bx, bw) = layout.buttons[0];
        click(
            &mut machine,
            &mut ui,
            bx + bw as i32 / 2,
            layout.button_y + 10,
        );
        let event = last_event_of(&machine, event_addr, WINDOW_EVENT_DIALOG);
        assert_eq!(
            &event[..4],
            &[handle, WINDOW_EVENT_DIALOG, DIALOG_BUTTON_OK, 0xff2233]
        );
    }

    fn gray_svi(width: u32, height: u32, pixel: impl Fn(u32, u32) -> u8) -> Vec<u8> {
        let stride = (width as usize).div_ceil(2);
        let mut bytes = vec![0u8; 8 + stride * height as usize];
        bytes[..4].copy_from_slice(b"SVI1");
        bytes[4] = 1;
        bytes[5] = 0;
        bytes[6] = width as u8;
        bytes[7] = height as u8;
        for y in 0..height {
            for x in 0..width {
                let level = pixel(x, y) & 0x0f;
                let index = 8 + y as usize * stride + (x as usize) / 2;
                if x % 2 == 0 {
                    bytes[index] |= level << 4;
                } else {
                    bytes[index] |= level;
                }
            }
        }
        bytes
    }

    fn test_theme_files() -> MockFiles {
        let focus = gray_svi(8, 22, |x, y| {
            if y < 16 && (2..6).contains(&x) {
                (9 + (x - 2)) as u8
            } else {
                5
            }
        });
        let unfocused = gray_svi(8, 22, |_, _| 6);
        let close_focus = gray_svi(36, 12, |x, _| match x / 12 {
            0 => 3,
            1 => 4,
            _ => 5,
        });
        let close_unfocused = gray_svi(36, 12, |x, _| match x / 12 {
            0 => 7,
            1 => 8,
            _ => 9,
        });
        MockFiles {
            dirs: vec![
                "themes".to_string(),
                "themes/test".to_string(),
                "themes/test2".to_string(),
            ],
            files: vec![
                ("settings".to_string(), b"theme=test\n".to_vec()),
                (
                    "themes/test/manifest".to_string(),
                    b"frame_focus=focus.svi 2,16,4,4\nframe_unfocused=unfocused.svi 2,16,4,4\nclose_focus=cf.svi\nclose_unfocused=cu.svi\n".to_vec(),
                ),
                ("themes/test/focus.svi".to_string(), focus),
                ("themes/test/unfocused.svi".to_string(), unfocused),
                ("themes/test/cf.svi".to_string(), close_focus),
                ("themes/test/cu.svi".to_string(), close_unfocused),
            ],
            handles: Vec::new(),
        }
    }

    #[test]
    fn service_theme_art_draws_frame_tiles_and_close_cells() {
        use sver_vm::Machine;
        use sver_vm::input::mouse_button;
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        machine.bus.set_host_files(Box::new(test_theme_files()));
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 39, 20, 0);
        assert_ne!(handle, 0);
        assert_eq!((ui.windows[0].w, ui.windows[0].h), (43, 38));
        assert_eq!(ui.theme_art.id, b"test");
        ui.render_if_dirty(&mut machine.bus, 0);
        let gray = |machine: &Machine, x: u32, y: u32| {
            machine.bus.display().gray_pixel(x as usize, y as usize)
        };
        // Top left corner, tiled top edge, clipped last tile and right corner.
        assert_eq!(gray(&machine, 40, 41), Some(5));
        assert_eq!(gray(&machine, 42, 41), Some(9));
        assert_eq!(gray(&machine, 43, 41), Some(10));
        assert_eq!(gray(&machine, 44, 41), Some(11));
        assert_eq!(gray(&machine, 45, 41), Some(12));
        assert_eq!(gray(&machine, 80, 41), Some(11));
        assert_eq!(gray(&machine, 81, 41), Some(5));
        assert_eq!(gray(&machine, 40, 76), Some(5));
        // Close art sits before the right corner, centered in the title bar.
        let (close_x, close_y, close_size) = ui.windows[0].close_rect(&ui.theme, true);
        assert_eq!((close_x, close_y, close_size), (69, 42, 12));
        assert_eq!(gray(&machine, 70, 43), Some(3));
        // Hover and press cells follow the pointer.
        let move_mouse =
            |machine: &mut Machine, ui: &mut UiService, x: u32, y: u32, buttons: u32| {
                machine.bus.push_mouse_sample(x, y, buttons);
                machine.bus.set_mouse(x, y, buttons);
                let _ = ui.service(&mut machine.bus, 0);
                ui.render_if_dirty(&mut machine.bus, 0);
            };
        move_mouse(&mut machine, &mut ui, 70, 43, 0);
        assert_eq!(gray(&machine, 70, 43), Some(4));
        move_mouse(&mut machine, &mut ui, 70, 43, mouse_button::LEFT);
        assert_eq!(gray(&machine, 70, 43), Some(5));
        move_mouse(&mut machine, &mut ui, 70, 43, 0);
        assert_eq!(gray(&machine, 70, 43), Some(4));
        move_mouse(&mut machine, &mut ui, 10, 10, 0);
        assert_eq!(gray(&machine, 70, 43), Some(3));
        // A new focused window makes the first one use the unfocused art.
        let second = create_window_request(&mut machine, &mut ui, request_addr, 1, 20, 20, 0);
        assert_ne!(second, 0);
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(gray(&machine, 40, 41), Some(6));
        assert_eq!(gray(&machine, 70, 43), Some(7));
        assert_eq!(gray(&machine, 64, 65), Some(5));
    }

    #[test]
    fn service_dialogs_use_focused_frame_and_content_area() {
        use sver_vm::Machine;
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        machine.bus.set_host_files(Box::new(test_theme_files()));
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 80, 60, 0);
        assert_ne!(handle, 0);
        let stage = 0x8001_4000u32;
        write_stage_text(&mut machine, stage, b"AlertHello");
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::DIALOG_REQUEST;
        words[1] = 1;
        words[2] = handle;
        words[3] = DIALOG_ALERT;
        words[4] = 0;
        words[5] = 5;
        words[6] = 5;
        words[REQUEST_HEADER_WORDS] = stage;
        write_request(&mut machine, request_addr, 1, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(ui.dialogs.len(), 1);
        let layout = ui.dialog_layout(&ui.dialogs[0]);
        assert_eq!(layout.content_x, layout.x + 2);
        assert_eq!(layout.content_y, layout.y + 16);
        assert_eq!(layout.content_w, layout.w - 4);
        assert_eq!(layout.h, 16 + layout.content_h + 2);
        assert_eq!(layout.text_x, layout.content_x + DIALOG_PAD as i32);
        assert_eq!(layout.text_y, layout.content_y + DIALOG_PAD as i32);
        ui.render_if_dirty(&mut machine.bus, 0);
        let gray = |machine: &Machine, x: u32, y: u32| {
            machine.bus.display().gray_pixel(x as usize, y as usize)
        };
        // Frame corner art and frame body fill.
        assert_eq!(
            gray(&machine, layout.x as u32, (layout.y + 1) as u32),
            Some(5)
        );
        assert_eq!(
            gray(
                &machine,
                (layout.content_x + 1) as u32,
                (layout.content_y + 1) as u32
            ),
            Some(15)
        );
    }

    /// Fill a `SET_THEME` request with a descriptor and theme id bytes.
    fn set_theme_request(words: &mut [u32; REQUEST_WORDS], theme: &AbiTheme, id: &[u8]) {
        for word in words.iter_mut() {
            *word = 0;
        }
        words[0] = request::SET_THEME;
        words[3] = id.len() as u32;
        for (index, &word) in theme.to_words().iter().enumerate() {
            words[REQUEST_HEADER_WORDS + index] = word;
        }
        for (index, &byte) in id.iter().enumerate() {
            words[SET_THEME_ID_WORD + index / 4] |= u32::from(byte) << ((index % 4) * 8);
        }
    }

    #[test]
    fn service_set_theme_uses_request_theme_id() {
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        machine.bus.set_host_files(Box::new(test_theme_files()));
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 40, 30, 0);
        assert_ne!(handle, 0);
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(machine.bus.display().gray_pixel(40, 41), Some(5));
        // A SET_THEME request with the id of theme test2 loads its art, even
        // though the settings file still says theme=test.
        let focus = gray_svi(8, 22, |_, _| 4);
        let unfocused = gray_svi(8, 22, |_, _| 3);
        let close = gray_svi(36, 12, |_, _| 2);
        let files = MockFiles {
            dirs: vec!["themes".to_string(), "themes/test2".to_string()],
            files: vec![
                ("settings".to_string(), b"theme=test\n".to_vec()),
                (
                    "themes/test2/manifest".to_string(),
                    b"frame_focus=f.svi 2,16,4,4\nframe_unfocused=u.svi 2,16,4,4\nclose_focus=c.svi\nclose_unfocused=c.svi\n".to_vec(),
                ),
                ("themes/test2/f.svi".to_string(), focus),
                ("themes/test2/u.svi".to_string(), unfocused),
                ("themes/test2/c.svi".to_string(), close),
            ],
            handles: Vec::new(),
        };
        machine.bus.set_host_files(Box::new(files));
        let mut words = [0u32; REQUEST_WORDS];
        set_theme_request(&mut words, &AbiTheme::default(), b"test2");
        write_request(&mut machine, request_addr, 1, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        assert_eq!(ui.theme_art.id, b"test2");
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(machine.bus.display().gray_pixel(40, 41), Some(4));
        // The same theme id does not reload the art.
        let focus = gray_svi(8, 22, |_, _| 13);
        let unfocused = gray_svi(8, 22, |_, _| 12);
        let close = gray_svi(36, 12, |_, _| 11);
        let files = MockFiles {
            dirs: vec!["themes".to_string(), "themes/test2".to_string()],
            files: vec![
                ("settings".to_string(), b"theme=test\n".to_vec()),
                (
                    "themes/test2/manifest".to_string(),
                    b"frame_focus=f.svi 2,16,4,4\nframe_unfocused=u.svi 2,16,4,4\nclose_focus=c.svi\nclose_unfocused=c.svi\n".to_vec(),
                ),
                ("themes/test2/f.svi".to_string(), focus),
                ("themes/test2/u.svi".to_string(), unfocused),
                ("themes/test2/c.svi".to_string(), close),
            ],
            handles: Vec::new(),
        };
        machine.bus.set_host_files(Box::new(files));
        write_request(&mut machine, request_addr, 2, &words);
        let _ = ui.service(&mut machine.bus, 0);
        ui.render_if_dirty(&mut machine.bus, 0);
        assert_eq!(machine.bus.display().gray_pixel(40, 41), Some(4));
        // An empty id drops the art and returns to the flat look.
        set_theme_request(&mut words, &AbiTheme::default(), b"");
        write_request(&mut machine, request_addr, 3, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 1);
        assert!(ui.theme_art.id.is_empty());
        assert!(ui.theme_art.frames.is_none());
        // A bad theme id is rejected and leaves the theme alone.
        set_theme_request(&mut words, &AbiTheme::default(), b"bad id");
        write_request(&mut machine, request_addr, 4, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(reply_value(&machine, request_addr), 0);
    }

    #[test]
    fn service_set_theme_applies_live_and_resyncs_windows() {
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 200, 100, 0);
        assert_eq!((ui.windows[0].w, ui.windows[0].h), (202, 117));
        let mut theme = AbiTheme::default();
        theme.desktop = 5;
        theme.border_w = 3;
        theme.title_h = 20;
        theme.taskbar_h = 24;
        let words16 = theme.to_words();
        let mut words = [0u32; REQUEST_WORDS];
        words[0] = request::SET_THEME;
        for (index, &word) in words16.iter().enumerate() {
            words[REQUEST_HEADER_WORDS + index] = word;
        }
        write_request(&mut machine, request_addr, 1, &words);
        let _ = ui.service(&mut machine.bus, 0);
        assert_eq!(
            machine
                .bus
                .read_ram32(request_addr + (RING_REPLY_VALUE as u32) * 4)
                .unwrap(),
            1
        );
        assert_eq!(ui.theme.desktop, 5);
        assert_eq!(ui.theme.border_w, 3);
        assert_eq!(ui.theme.title_h, 20);
        assert_eq!(ui.theme.taskbar_h, 24);
        assert_eq!((ui.windows[0].w, ui.windows[0].h), (206, 123));
        assert_ne!(handle, 0);
    }

    #[test]
    fn hostile_raw_requests_are_rejected_without_panic() {
        let (mut machine, request_addr, _event_addr, mut ui) = test_machine();
        let handle = create_window_request(&mut machine, &mut ui, request_addr, 0, 200, 100, 0);
        assert_ne!(handle, 0);
        let handles = [0, handle, handle.wrapping_add(1), 0x7fff_ffff, 0xffff_ffff];
        let mut state = 0x1234_5678_9abc_def0u64;
        let mut index = 1u32;
        // Every opcode, with random fields, bad handles and stage pointers at
        // and above the top of the RAM window.
        for opcode in 1..=31u32 {
            for scenario in 0..16u32 {
                let mut words = [0u32; REQUEST_WORDS];
                for word in words.iter_mut() {
                    state = state
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    *word = (state >> 32) as u32;
                }
                words[0] = opcode;
                words[1] = u32::MAX; // NO_APP: no app quota applies.
                words[2] = handles[(scenario as usize + opcode as usize) % handles.len()];
                if scenario % 4 == 0 {
                    words[3] = 0xffff_ffff;
                }
                if scenario % 4 == 1 {
                    words[REQUEST_HEADER_WORDS] = 0x8000_0000;
                    words[REQUEST_HEADER_WORDS + 1] = 0xffff_fff0;
                }
                write_request(&mut machine, request_addr, index, &words);
                let _ = ui.service(&mut machine.bus, 0);
                index += 1;
                assert!(ui.windows.len() < 64);
            }
        }
    }
}

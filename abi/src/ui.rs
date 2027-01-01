//! UI service channel between the guest kernel and the host UI service.
//!
//! The channel has two fixed-size rings in guest kernel RAM: a request ring
//! (guest to host) and an event ring (host to guest). The kernel writes the
//! physical address of each ring to a 32-bit device register at boot. The host
//! reads and writes the rings directly from guest RAM between VM chunks.
//!
//! Each ring starts with a 4-word header, then fixed-size slots:
//!
//! - Header: `[write, read, reply token, reply value]`. The producer owns
//!   `write` and the consumer owns `read`. Both count total slots written or
//!   read and wrap as `u32`; the ring is full when `write - read` equals the
//!   slot count. The host writes the reply value and then the reply token for
//!   a synchronous request.
//! - Request slot: 8 header words, then data bytes. Header words:
//!   `[opcode, owner, handle, arg0, arg1, arg2, arg3, 0]`.
//! - Event slot: `[handle, event type, word 1, word 2, word 3, 0, 0, 0]`,
//!   where the event type and words match a `WINDOW_EVENT_*` record. Handle 0
//!   is reserved for system events (`system_event`).

/// UI channel registers start here. All are 32-bit words.
pub const UI_BASE: u32 = 0x1000_0700;
/// Read/write: guest physical address of the request ring (supervisor only).
pub const UI_REQUEST_RING: u32 = UI_BASE;
/// Read/write: guest physical address of the event ring (supervisor only).
pub const UI_EVENT_RING: u32 = UI_BASE + 4;
/// Write-only: write 1 to wake the host UI service. A read returns 0.
pub const UI_DOORBELL: u32 = UI_BASE + 8;
/// Read/write: guest physical address of the kernel app table (supervisor
/// only). The host reads the table to show the app launcher menu. The table
/// starts with a count word and then `APP_ENTRY_BYTES` bytes per app.
pub const UI_APP_TABLE: u32 = UI_BASE + 12;
/// Read/write: the earliest guest wake deadline from `window_wait_event`
/// timeout, low word. 0 means no deadline. The kernel writes it before the
/// guest stops in `wfi`; the runner reads it to pick the idle wait time. The
/// two words hold a 64-bit monotonic millisecond time (supervisor only).
pub const UI_WAKE_MILLIS_LO: u32 = UI_BASE + 16;
/// Read/write: high word of the earliest guest wake deadline.
pub const UI_WAKE_MILLIS_HI: u32 = UI_BASE + 20;
/// End of the UI channel register block.
pub const UI_REGS_END: u32 = UI_BASE + 24;

/// Words in a ring header.
pub const RING_HEADER_WORDS: usize = 4;
/// Ring header index of the producer's write count.
pub const RING_WRITE: usize = 0;
/// Ring header index of the consumer's read count.
pub const RING_READ: usize = 1;
/// Ring header index of the reply token (host writes).
pub const RING_REPLY_TOKEN: usize = 2;
/// Ring header index of the reply value (host writes).
pub const RING_REPLY_VALUE: usize = 3;

/// Request slots in the request ring.
pub const REQUEST_SLOTS: usize = 16;
/// 32-bit words in one request slot.
pub const REQUEST_WORDS: usize = 64;
/// Header words at the start of a request slot. Data bytes follow them.
pub const REQUEST_HEADER_WORDS: usize = 8;
/// Request header word that holds the app table index of the calling app.
pub const REQUEST_APP_WORD: usize = 7;
/// App table index for kernel calls that have no app identity.
pub const NO_APP: u32 = u32::MAX;
/// Largest title that fits in a request slot.
pub const REQUEST_TITLE_MAX: usize = 31;

/// Event slots in the event ring.
pub const EVENT_SLOTS: usize = 128;
/// 32-bit words in one event slot.
pub const EVENT_WORDS: usize = 8;
/// Largest window title in bytes.
pub const TITLE_MAX: usize = 31;

/// Largest number of controls in one window.
pub const CONTROL_MAX: usize = 64;
/// Largest control label or text length in bytes. Text areas use
/// `TEXT_AREA_TEXT_MAX` instead.
pub const CONTROL_TEXT_MAX: usize = 255;
/// Largest text area text length in bytes.
pub const TEXT_AREA_TEXT_MAX: usize = 8192;
/// Largest terminal output text length in bytes.
pub const TERMINAL_TEXT_MAX: usize = 32768;
/// Largest terminal input line length in bytes.
pub const TERMINAL_LINE_MAX: usize = 4096;
/// Number of submitted lines a terminal keeps for recall.
pub const TERMINAL_HISTORY_MAX: usize = 32;
/// Largest dialog title length in bytes.
pub const DIALOG_TITLE_MAX: usize = 31;
/// Largest file dialog title length in bytes.
pub const FILE_DIALOG_TITLE_MAX: usize = 31;
/// Largest dialog message length in bytes.
pub const DIALOG_MESSAGE_MAX: usize = 160;
/// Largest control id. Id 0 is invalid.
pub const CONTROL_ID_MAX: u32 = 65535;
/// Largest number of pages in one window. Page ids are 1 to `PAGE_MAX`.
pub const PAGE_MAX: usize = 32;
/// Largest page title (tab label) length in bytes.
pub const PAGE_TITLE_MAX: usize = 31;
/// Largest number of items in one list control.
pub const LIST_ITEMS_MAX: usize = 256;

/// Largest menu title length in a window menu bar, in bytes.
pub const MENUBAR_TITLE_MAX: usize = 31;
/// Largest item label length in a window menu bar, in bytes.
pub const MENUBAR_ITEM_TEXT_MAX: usize = 31;
/// Largest number of menus in one window menu bar.
pub const MENUBAR_MENUS_MAX: usize = 8;
/// Largest number of items in one window menu.
pub const MENUBAR_ITEMS_MAX: usize = 16;
/// Largest menu bar definition block in bytes.
pub const MENUBAR_BYTES_MAX: usize = 8192;

/// Mode flags for `CONTROL_SET_TEXT` and `control_set_text`.
pub mod text_mode {
    /// Replace the whole text.
    pub const REPLACE: u32 = 0;
    /// Append the new text to the end of the existing text.
    pub const APPEND: u32 = 1;
    /// Keep the caret where it is. Without this flag, a replace puts the
    /// caret at the start of a text area or the end of a text field, and an
    /// append puts it at the end of the text.
    pub const KEEP_CARET: u32 = 1 << 1;
    /// Keep the scroll position. Without this flag, the text area scroll
    /// follows the caret.
    pub const KEEP_SCROLL: u32 = 1 << 2;
    /// All valid mode bits.
    pub const MASK: u32 = 0x7;
}

/// Flag bits in the control kind word of a `control_set` descriptor. The kind
/// word holds the kind in bits 0-15, zero in bits 16-23 and these flags in
/// bits 24-31. In the UI channel request the label length uses bits 16-23.
pub mod control_flag {
    /// The user cannot edit the text area. App reads, app text updates, caret
    /// movement, selection, copy and scrolling still work.
    pub const READ_ONLY: u32 = 1 << 24;
    /// The control never gets keyboard focus: Tab and Shift+Tab skip it,
    /// mouse clicks do not focus it, and `control_focus` rejects it. A click
    /// still runs actions that do not need keyboard focus: button press,
    /// check box or radio toggle, slider drag, list selection, scrollbar drag
    /// and wheel scroll. Clicking a `NO_FOCUS` text field, text area or
    /// terminal does not move its caret or select text.
    pub const NO_FOCUS: u32 = 1 << 25;
    /// All valid flag bits.
    pub const MASK: u32 = READ_ONLY | NO_FOCUS;
}

/// Control kinds for control requests.
pub mod control_kind {
    /// Static text. The control text is drawn at the control rectangle.
    pub const LABEL: u32 = 1;
    /// Push button. A click focuses it and sends a press event.
    pub const BUTTON: u32 = 2;
    /// Single-line text field. The system edits its text value. The label is
    /// placeholder text shown while the value is empty.
    pub const TEXT_FIELD: u32 = 3;
    /// List of text items. The system draws the items, handles selection and
    /// sends select events. The label is placeholder text shown while the list
    /// is empty. Items are added with `CONTROL_LIST_ADD`.
    pub const LIST: u32 = 4;
    /// Scroll area for app-drawn content. The app draws content on its window
    /// surface in the control rectangle. The system clips the content to the
    /// control and draws a scrollbar. The label is placeholder text shown
    /// while the content height is zero. Set the content height with
    /// `CONTROL_SCROLL_SET`; the app reads the scroll position with
    /// `CONTROL_SCROLL_GET` and gets scroll events.
    pub const SCROLL_AREA: u32 = 5;
    /// Multi-line text area. The system edits its text value with a caret
    /// and sends change events. The label is placeholder text shown while the
    /// value is empty. Up to `TEXT_AREA_TEXT_MAX` bytes. Setting the text
    /// replaces it and moves the caret to the start unless the mode flags in
    /// `text_mode` say otherwise. With `control_flag::READ_ONLY` user edits
    /// are ignored.
    pub const TEXT_AREA: u32 = 6;
    /// Check box. The control is on or off and shows the label to its right.
    /// A click or the Enter/Space key toggles it and sends a change event with
    /// data 1 (on) or 0 (off). Set or read the state with `CONTROL_SET_CHECKED`
    /// and `CONTROL_GET_CHECKED`.
    pub const CHECKBOX: u32 = 7;
    /// Radio button. The control shows a round box and the label to its right.
    /// Radios in one window with the same group number form one group; at
    /// most one radio in a group is on. The default group is 0; set the group
    /// with `CONTROL_SET_GROUP`. A click or the Enter/Space key turns it on,
    /// turns off the other radios in its group and sends a change event with
    /// data 1. Clicking a radio that is already on does nothing.
    pub const RADIO: u32 = 8;
    /// Horizontal slider. The range is set with `control_set_slider`; the
    /// value starts at the minimum. A click, drag, or Left/Right key changes
    /// the value by step 1 and sends a change event with the new value.
    pub const SLIDER: u32 = 9;
    /// Row container. Its children with this control as parent stack left to
    /// right in creation order. The container draws nothing.
    pub const ROW: u32 = 10;
    /// Column container. Its children with this control as parent stack top
    /// to bottom in creation order. The container draws nothing.
    pub const COLUMN: u32 = 11;
    /// Terminal. One combined area with committed output and an editable
    /// input line at the end. App output goes before the input line with
    /// `terminal_write`. Enter commits the line, adds it to history and sends
    /// `WINDOW_EVENT_INPUT`; the app reads the line with `terminal_read`. The
    /// label is placeholder text shown while output and input are empty.
    pub const TERMINAL: u32 = 12;
    /// Tab strip. Shows one tab for each window page, in creation order, with
    /// the page title. The active tab is the window active page. A click or
    /// Left/Right/Home/End sets the active page and sends
    /// `WINDOW_EVENT_PAGE`. The control has no text, list or value of its
    /// own and the label is unused.
    pub const TAB: u32 = 13;
}

/// Mode flags for `TERMINAL_WRITE` and `terminal_write`.
pub mod terminal_mode {
    /// Empty the output, input line, pending line, selection and scroll
    /// position before the new text is appended. History stays.
    pub const CLEAR: u32 = 1 << 0;
    /// All valid mode bits.
    pub const MASK: u32 = CLEAR;
}

/// Anchor bits for the anchors word of a `control_set` descriptor. They
/// decide which edges follow a change of the client area. 0 keeps the
/// control at its own rectangle. Children of a row or column ignore anchors.
pub mod anchor {
    /// Follow the left edge.
    pub const LEFT: u32 = 1;
    /// Follow the right edge.
    pub const RIGHT: u32 = 2;
    /// Follow the top edge.
    pub const TOP: u32 = 4;
    /// Follow the bottom edge.
    pub const BOTTOM: u32 = 8;
    /// All valid anchor bits.
    pub const MASK: u32 = 0xf;
}

/// Packed resize word of `window_create` (`a3`). Bit 31 is the resizable
/// flag. Bits 0–15 hold the minimum client width and bits 16–30 the minimum
/// client height. A fixed window passes 0. A resizable window needs a
/// non-zero minimum width and height that do not exceed the initial client
/// size.
pub mod window_resize {
    /// Resizable window flag.
    pub const RESIZABLE: u32 = 1 << 31;
    /// Mask of the minimum client width in bits 0–15.
    pub const MIN_W_MASK: u32 = 0xffff;
    /// Mask of the minimum client height in bits 16–30.
    pub const MIN_H_MASK: u32 = 0x7fff_0000;
    /// Shift of the minimum client height.
    pub const MIN_H_SHIFT: u32 = 16;

    /// Pack a resizable flag and minimum client size into the resize word.
    pub const fn pack(min_w: u16, min_h: u16) -> u32 {
        RESIZABLE | (min_w as u32) | (((min_h as u32) & 0x7fff) << MIN_H_SHIFT)
    }

    /// True when the word has the resizable flag.
    pub const fn is_resizable(word: u32) -> bool {
        word & RESIZABLE != 0
    }

    /// Minimum client width from the resize word.
    pub const fn min_w(word: u32) -> u32 {
        word & MIN_W_MASK
    }

    /// Minimum client height from the resize word.
    pub const fn min_h(word: u32) -> u32 {
        (word & MIN_H_MASK) >> MIN_H_SHIFT
    }
}

/// Host-to-kernel system events. These use handle 0 in the event ring.
pub mod system_event {
    /// Start app `word 1` from the app table with an empty argument.
    pub const APP_LAUNCH: u32 = 1;
}

/// App table layout. The kernel publishes it at `UI_APP_TABLE`. The table is
/// `[count, 0, 0, 0]` followed by `count` entries. An entry is
/// `[id_len, name_len, id bytes (APP_ENTRY_ID_MAX), name bytes
/// (APP_ENTRY_NAME_MAX), zero pad, perm bits]`, `APP_ENTRY_BYTES` in total.
/// `perm` holds the capabilities the app asks for (see `sver_abi::app::perm`),
/// or 0 when the manifest has no `perm` key.
pub const APP_TABLE_MAX: usize = 64;
pub const APP_ENTRY_ID_MAX: usize = 64;
pub const APP_ENTRY_NAME_MAX: usize = 31;
pub const APP_TABLE_HEADER_BYTES: u32 = 4;
pub const APP_ENTRY_ID_OFFSET: u32 = 8;
pub const APP_ENTRY_NAME_OFFSET: u32 = 72;
pub const APP_ENTRY_PERM_OFFSET: u32 = 104;
pub const APP_ENTRY_BYTES: u32 = 108;

/// Byte offset of app table entry `index` from the table start.
pub const fn app_table_entry_offset(index: u32) -> u32 {
    APP_TABLE_HEADER_BYTES + index * APP_ENTRY_BYTES
}

/// Request opcodes. The first 8 words of a request slot are the header; the
/// rest is op-specific data.
pub mod request {
    /// Create a window. `arg0` packs `(height << 16) | width`, `arg1` is the
    /// title byte length, `arg2` is the reply token, `arg3` is the packed
    /// resize word from `window_resize`, and the title bytes start at word
    /// `REQUEST_HEADER_WORDS`. The host replies with the window handle, or 0
    /// on failure.
    pub const WINDOW_CREATE: u32 = 1;
    /// Set the title of `handle`. `arg0` is the title byte length; title bytes
    /// start at word `REQUEST_HEADER_WORDS`.
    pub const WINDOW_SET_TITLE: u32 = 2;
    /// Close `handle` and destroy its surface.
    pub const WINDOW_CLOSE: u32 = 3;
    /// Composite the screen and present `handle`.
    pub const WINDOW_PRESENT: u32 = 4;
    /// Create or update a control. `arg0` packs
    /// `(flags << 24) | (label_len << 16) | kind`: `kind` is a
    /// `control_kind` value, `label_len` is 0 to 255, and `flags` holds the
    /// `control_flag` bits in bits 24-31 (`READ_ONLY` only with `TEXT_AREA`).
    /// `arg1` is the control id, `arg2` packs `(y << 16) | x`, `arg3` packs
    /// `(h << 16) | w`, and data word `REQUEST_HEADER_WORDS` is the guest
    /// physical address of the label bytes in kernel RAM. Data words
    /// `CONTROL_SET_PARENT_WORD` to `CONTROL_SET_PAGE_WORD` hold parent,
    /// padding, spacing, anchors and the page id (0 = shared, visible on all
    /// pages). The host replies 1 when it stored the control and 0 when it
    /// rejected it.
    pub const CONTROL_SET: u32 = 5;
    /// Remove control `arg0` from `handle`. The host replies 1 when it removed
    /// the control and 0 when the control does not exist.
    pub const CONTROL_REMOVE: u32 = 6;
    /// Read the text of control `arg0`. `arg1` is the buffer size, `arg2` is
    /// the guest physical address of the buffer in kernel RAM. The host writes
    /// up to `arg1` bytes there and replies with the full text length, or an
    /// error value when the control does not exist. A text area stores up to
    /// `TEXT_AREA_TEXT_MAX` bytes; other kinds store up to `CONTROL_TEXT_MAX`.
    pub const CONTROL_GET_TEXT: u32 = 7;
    /// Set the text of control `arg0`. `arg1` is the byte length, `arg2` is
    /// the guest physical address of the text in kernel RAM, and `arg3` is
    /// the mode from `text_mode`. The host replies 1 when it stored the text
    /// and 0 when the control does not exist, the mode is invalid, or the
    /// text is too long for the control kind. Text areas accept up to
    /// `TEXT_AREA_TEXT_MAX` bytes; other kinds accept up to `CONTROL_TEXT_MAX`.
    pub const CONTROL_SET_TEXT: u32 = 8;
    /// Remove all items from list control `arg0`. The host replies 1 when it
    /// cleared the list and 0 when the control is not a list.
    pub const CONTROL_LIST_CLEAR: u32 = 9;
    /// Append an item to list control `arg0`. `arg1` is the byte length and
    /// `arg2` is the guest physical address of the text in kernel RAM. The
    /// host replies 1 when it added the item, `ERR_NO_SPACE` when the list is
    /// full, or 0 when the control is not a list.
    pub const CONTROL_LIST_ADD: u32 = 10;
    /// Set the content height in pixels of scroll area control `arg0`. `arg1`
    /// is the content height. The host clamps the scroll position to the new
    /// range. The host replies 1 when it stored the height and 0 when the
    /// control is not a scroll area.
    pub const CONTROL_SCROLL_SET: u32 = 11;
    /// Read the scroll position in pixels of scroll area control `arg0`. The
    /// host replies with the scroll position, or `ERR_BAD_COMMAND` when the
    /// control is not a scroll area.
    pub const CONTROL_SCROLL_GET: u32 = 12;
    /// Show a modal dialog for window `handle`. `arg0` is the kind
    /// (`DIALOG_ALERT`, `DIALOG_CONFIRM`, `DIALOG_GRAY_PICKER` or
    /// `DIALOG_RGB_PICKER`), `arg1` is the button mask (0 for alert and
    /// pickers; YES, NO and CANCEL bits for confirm), `arg2` is the title
    /// byte length, `arg3` is the message byte length, and data word
    /// `REQUEST_HEADER_WORDS` is the guest physical address of the title
    /// bytes followed by the message bytes in kernel RAM. Data word
    /// `REQUEST_HEADER_WORDS + 1` is the initial color value for pickers.
    /// The host replies 1 when it opened the dialog and 0 when it rejected
    /// it.
    pub const DIALOG_REQUEST: u32 = 13;
    /// Set the menu bar of `handle`. `arg0` is the definition byte length and
    /// data word `REQUEST_HEADER_WORDS` is the guest physical address of the
    /// definition bytes in kernel RAM. A zero length clears the menu bar.
    /// The definition is little-endian:
    /// `u32 menu_count`, then for each menu `u32 title_len, title bytes,
    /// u32 item_count`, then for each item `u32 item_id, u32 label_len,
    /// label bytes`. Counts, lengths and IDs must be non-zero and within the
    /// `MENUBAR_*` limits. The host replies 1 when it stored the menu bar and
    /// 0 when it rejected it.
    pub const MENUBAR_SET: u32 = 14;
    /// Set the state of check box or radio `arg0` in `handle`. `arg1` is 1
    /// for on or 0 for off. Turning a radio on turns off the other radios in
    /// its group. No event is sent. The host replies 1 when it stored the
    /// state and 0 when the control is not a check box or radio or `arg1` is
    /// not 0 or 1.
    pub const CONTROL_SET_CHECKED: u32 = 15;
    /// Read the state of check box or radio `arg0` in `handle`. The host
    /// replies 1 when on, 0 when off, or `ERR_BAD_COMMAND` when the control is
    /// not a check box or radio.
    pub const CONTROL_GET_CHECKED: u32 = 16;
    /// Set the radio group of radio `arg0` in `handle` to `arg1`. Radios in
    /// one window with the same group number form one group. The host replies
    /// 1 when it stored the group and 0 when the control is not a radio.
    pub const CONTROL_SET_GROUP: u32 = 17;
    /// Ask the host for a text info value. `arg0` is the name byte length,
    /// `arg1` is the output capacity, and `arg2` is the guest physical
    /// address of the staging buffer in kernel RAM. The name bytes start
    /// there. The host writes the text to the same buffer and replies with
    /// its byte count, `ERR_TOO_SMALL` when the capacity is too small, or the
    /// text `info::NO_INFO` for an unknown name. Names are at most
    /// `info::NAME_MAX` bytes and text at most `info::TEXT_MAX`.
    pub const INFO_TEXT: u32 = 18;
    /// Write text to the host clipboard. `arg0` is the byte length, and data
    /// word `REQUEST_HEADER_WORDS` is the guest physical address of the text
    /// in kernel RAM. The host replies 1 when it stored the text and 0 when
    /// it failed.
    pub const CLIP_SET: u32 = 19;
    /// Read text from the host clipboard into the guest staging buffer.
    /// `arg0` is the buffer capacity, and data word `REQUEST_HEADER_WORDS` is
    /// the guest physical address of the buffer in kernel RAM. The host
    /// writes the text there and replies with its byte count, `ERR_TOO_SMALL`
    /// when the text does not fit, or `ERR_IO` on failure.
    pub const CLIP_GET: u32 = 20;
    /// Apply a theme descriptor and a theme folder id. Data words
    /// `REQUEST_HEADER_WORDS` to `REQUEST_HEADER_WORDS + 15` hold the 16-word
    /// descriptor, `arg0` is the theme id byte length (0 to 63), `arg1` is 0
    /// to reload art only when the id differs from the loaded id or 1 to
    /// reload art even when the id matches, and data words from
    /// `SET_THEME_ID_WORD` hold the id bytes, little-endian inside each word.
    /// The kernel validates the descriptor and id and handles the preview
    /// timer. The host applies the theme, loads the art for the id by the
    /// `arg1` rule, and replies 1 when it accepted it or 0 when it rejected the
    /// descriptor or id. An empty id means no art and the flat look.
    pub const SET_THEME: u32 = 21;
    /// Ask the host for the time to the next frame draw window. A window is
    /// the `FRAME_MARGIN_MS` milliseconds before a frame deadline. The host
    /// replies with the whole milliseconds until the next window that has not
    /// opened yet, rounded up (at least 1) so the caller wakes inside the
    /// window. If the current window is open, the host skips it and replies
    /// for the next one. No arguments.
    pub const FRAME_MS: u32 = 22;
    /// Open a file dialog for `handle`. `arg0` is the kind (1 open, 2 save),
    /// `arg1` is the title byte length, `arg2` is the app id byte length, and
    /// data word `REQUEST_HEADER_WORDS` is the guest physical address of the
    /// title bytes followed by the app id bytes in kernel RAM. The host replies
    /// 1 when it opened the dialog and 0 when it rejected it.
    pub const FILE_DIALOG: u32 = 23;
    /// Read the chosen path from the last finished file dialog for `handle`.
    /// `arg0` is the buffer capacity. Data word `REQUEST_HEADER_WORDS` is the
    /// guest physical address of the buffer in kernel RAM. The host writes the
    /// path there and replies with its byte count, `ERR_BAD_COMMAND` when no
    /// path is chosen, or `ERR_TOO_SMALL` when the capacity is too small.
    pub const FILE_DIALOG_PATH: u32 = 24;
    /// Read the client size of `handle`. The host replies with
    /// `(height << 16) | width` in client pixels, or `ERR_BAD_WINDOW`.
    pub const WINDOW_GET_SIZE: u32 = 25;
    /// Set the range of slider control `arg0` in `handle`. `arg1` is the
    /// minimum and `arg2` the maximum (`arg1 < arg2`, both 0 to 65535). The
    /// step is 1. The current value clamps into the new range. The host
    /// replies 1 when it stored the range and 0 when the control is not a
    /// slider or the range is bad.
    pub const CONTROL_SET_SLIDER: u32 = 26;
    /// Read the value of slider control `arg0` in `handle`. The host replies
    /// with the value, or `ERR_BAD_COMMAND` when the control is not a slider.
    pub const CONTROL_GET_SLIDER: u32 = 27;
    /// Set the value of slider control `arg0` in `handle` to `arg1`, clamped
    /// into its range. Sends no event. The host replies 1 when it stored the
    /// value and 0 when the control is not a slider.
    pub const CONTROL_SET_SLIDER_VALUE: u32 = 28;
    /// Set the keyboard focus control of `handle` to `arg0`. The host rejects
    /// labels, containers, unknown ids and controls with `NO_FOCUS` and
    /// replies 1 when it set the focus. The reply is 0 when it rejected the
    /// control and `ERR_BAD_WINDOW` when the window does not exist.
    pub const CONTROL_FOCUS: u32 = 29;
    /// Write terminal output before the input line. `arg0` is the control id,
    /// `arg1` is the byte length (0 to `TERMINAL_TEXT_MAX`), `arg2` is the
    /// mode from `terminal_mode`, and `arg3` is the guest physical address of
    /// the text in kernel RAM. The host replies 1 when it stored the text and
    /// 0 when the control is not a terminal or the arguments are bad.
    pub const TERMINAL_WRITE: u32 = 30;
    /// Read the pending terminal line. `arg0` is the control id, `arg1` is
    /// the capacity, and `arg2` is the guest physical address of the staging
    /// buffer in kernel RAM. The host writes the pending line without a
    /// newline and replies with its byte count, `ERR_TOO_SMALL` when the
    /// capacity is too small (the pending line stays), or `ERR_NOT_FOUND`
    /// when there is no pending line.
    pub const TERMINAL_READ: u32 = 31;
    /// Set the host window fullscreen state. `arg0` is 1 for fullscreen or 0
    /// for windowed. The host replies 1 when it accepts the request and 0 when
    /// `arg0` is not 0 or 1. The runner applies the state on its next poll.
    pub const SET_FULLSCREEN: u32 = 32;
    /// Create page `arg0` in `handle`. `arg1` is the title byte length (1 to
    /// `PAGE_TITLE_MAX`) and the title bytes start at data word
    /// `REQUEST_HEADER_WORDS`. The host replies 1 when it created the page
    /// and 0 when the page id or title is bad or the page already exists.
    pub const PAGE_CREATE: u32 = 33;
    /// Remove page `arg0` from `handle` and all controls on it. The host
    /// replies 1 when it removed the page and 0 when the page does not exist.
    pub const PAGE_REMOVE: u32 = 34;
    /// Set the active page of `handle` to `arg0` (0 or an existing page id).
    /// No event is sent. The host replies 1 when it stored the page and 0
    /// when the page id is bad.
    pub const PAGE_SET: u32 = 35;
    /// Set the title of page `arg0` in `handle`. `arg1` is the title byte
    /// length (1 to `PAGE_TITLE_MAX`) and the title bytes start at data word
    /// `REQUEST_HEADER_WORDS`. The host replies 1 when it stored the title and
    /// 0 when the page or title is bad.
    pub const PAGE_SET_TITLE: u32 = 36;
}

/// Request data word index of the parent control id in `CONTROL_SET`.
pub const CONTROL_SET_PARENT_WORD: usize = REQUEST_HEADER_WORDS + 1;
/// Request data word index of the container padding in `CONTROL_SET`.
pub const CONTROL_SET_PADDING_WORD: usize = REQUEST_HEADER_WORDS + 2;
/// Request data word index of the container spacing in `CONTROL_SET`.
pub const CONTROL_SET_SPACING_WORD: usize = REQUEST_HEADER_WORDS + 3;
/// Request data word index of the anchors in `CONTROL_SET`.
pub const CONTROL_SET_ANCHORS_WORD: usize = REQUEST_HEADER_WORDS + 4;
/// Request data word index of the page id in `CONTROL_SET`.
pub const CONTROL_SET_PAGE_WORD: usize = REQUEST_HEADER_WORDS + 5;

/// Number of data words of the theme descriptor in `SET_THEME`.
pub const SET_THEME_WORDS: usize = 16;
/// Request data word index of the theme folder id bytes in `SET_THEME`.
pub const SET_THEME_ID_WORD: usize = REQUEST_HEADER_WORDS + SET_THEME_WORDS;

/// Time before a frame deadline at which the draw window opens, in
/// milliseconds.
pub const FRAME_MARGIN_MS: u32 = 6;

/// Byte offset of the slots after the ring header.
pub const RING_SLOTS_OFFSET: u32 = (RING_HEADER_WORDS * 4) as u32;

/// Byte offset of one request slot from the start of the request ring.
pub const fn request_slot_offset(slot: u32) -> u32 {
    RING_SLOTS_OFFSET + slot * (REQUEST_WORDS as u32) * 4
}

/// Byte offset of one event slot from the start of the event ring.
pub const fn event_slot_offset(slot: u32) -> u32 {
    RING_SLOTS_OFFSET + slot * (EVENT_WORDS as u32) * 4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_block_is_word_aligned_and_ordered() {
        assert_eq!(UI_REQUEST_RING, UI_BASE);
        assert_eq!(UI_EVENT_RING, UI_BASE + 4);
        assert_eq!(UI_DOORBELL, UI_BASE + 8);
        assert_eq!(UI_APP_TABLE, UI_BASE + 12);
        assert_eq!(UI_WAKE_MILLIS_LO, UI_BASE + 16);
        assert_eq!(UI_WAKE_MILLIS_HI, UI_BASE + 20);
        assert_eq!(UI_REGS_END, UI_BASE + 24);
    }

    #[test]
    fn layout_kind_and_anchor_values_are_stable() {
        assert_eq!(control_kind::SLIDER, 9);
        assert_eq!(control_kind::ROW, 10);
        assert_eq!(control_kind::COLUMN, 11);
        assert_eq!(control_kind::TERMINAL, 12);
        assert_eq!(control_kind::TAB, 13);
        assert_eq!(PAGE_MAX, 32);
        assert_eq!(PAGE_TITLE_MAX, 31);
        assert_eq!(CONTROL_SET_PAGE_WORD, REQUEST_HEADER_WORDS + 5);
        assert_eq!(request::PAGE_CREATE, 33);
        assert_eq!(request::PAGE_REMOVE, 34);
        assert_eq!(request::PAGE_SET, 35);
        assert_eq!(request::PAGE_SET_TITLE, 36);
        assert_eq!(TERMINAL_TEXT_MAX, 32768);
        assert_eq!(TERMINAL_LINE_MAX, 4096);
        assert_eq!(TERMINAL_HISTORY_MAX, 32);
        assert_eq!(terminal_mode::CLEAR, 1);
        assert_eq!(terminal_mode::MASK, 1);
        assert_eq!(control_flag::READ_ONLY, 1 << 24);
        assert_eq!(control_flag::NO_FOCUS, 1 << 25);
        assert_eq!(control_flag::MASK, 0x0300_0000);
        assert_eq!(control_flag::MASK & 0xffff, 0);
        assert_eq!(anchor::LEFT, 1);
        assert_eq!(anchor::RIGHT, 2);
        assert_eq!(anchor::TOP, 4);
        assert_eq!(anchor::BOTTOM, 8);
        assert_eq!(anchor::MASK, 0xf);
        assert_eq!(CONTROL_SET_PARENT_WORD, REQUEST_HEADER_WORDS + 1);
        assert_eq!(CONTROL_SET_ANCHORS_WORD, REQUEST_HEADER_WORDS + 4);
    }

    #[test]
    fn window_resize_word_packs_flag_and_minimum_size() {
        assert_eq!(window_resize::pack(240, 140), 0x8000_00f0 | (140 << 16));
        let word = window_resize::pack(320, 200);
        assert!(window_resize::is_resizable(word));
        assert_eq!(window_resize::min_w(word), 320);
        assert_eq!(window_resize::min_h(word), 200);
        assert!(!window_resize::is_resizable(0));
        assert_eq!(window_resize::min_w(0), 0);
        assert_eq!(window_resize::min_h(0), 0);
    }

    #[test]
    fn info_text_request_opcode_is_stable() {
        assert_eq!(request::INFO_TEXT, 18);
        assert_eq!(request::CLIP_SET, 19);
        assert_eq!(request::CLIP_GET, 20);
        assert_eq!(request::SET_THEME, 21);
        assert_eq!(request::FRAME_MS, 22);
        assert_eq!(request::FILE_DIALOG, 23);
        assert_eq!(request::FILE_DIALOG_PATH, 24);
        assert_eq!(request::WINDOW_GET_SIZE, 25);
        assert_eq!(request::CONTROL_SET_SLIDER, 26);
        assert_eq!(request::CONTROL_GET_SLIDER, 27);
        assert_eq!(request::CONTROL_SET_SLIDER_VALUE, 28);
        assert_eq!(request::CONTROL_FOCUS, 29);
        assert_eq!(request::TERMINAL_WRITE, 30);
        assert_eq!(request::TERMINAL_READ, 31);
        assert_eq!(request::SET_FULLSCREEN, 32);
        assert_eq!(control_kind::SLIDER, 9);
        assert_eq!(FRAME_MARGIN_MS, 6);
    }

    #[test]
    fn slots_are_word_aligned_after_the_header() {
        assert_eq!(RING_SLOTS_OFFSET, 16);
        assert_eq!(request_slot_offset(1), 16 + 256);
        assert_eq!(event_slot_offset(1), 16 + 32);
        assert!(REQUEST_TITLE_MAX < (REQUEST_WORDS - REQUEST_HEADER_WORDS) * 4 - 1);
    }

    #[test]
    fn app_table_entry_layout_is_word_sized() {
        assert_eq!(
            APP_ENTRY_ID_OFFSET + APP_ENTRY_ID_MAX as u32,
            APP_ENTRY_NAME_OFFSET
        );
        assert_eq!(
            APP_ENTRY_NAME_OFFSET + APP_ENTRY_NAME_MAX as u32 + 1,
            APP_ENTRY_PERM_OFFSET
        );
        assert_eq!(APP_ENTRY_PERM_OFFSET + 4, APP_ENTRY_BYTES);
        assert_eq!(APP_ENTRY_BYTES % 4, 0);
        assert_eq!(
            app_table_entry_offset(1),
            APP_TABLE_HEADER_BYTES + APP_ENTRY_BYTES
        );
    }
}

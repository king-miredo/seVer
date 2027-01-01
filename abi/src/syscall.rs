//! System call numbers and user-side call wrappers.
//!
//! User code executes `ecall` with the number in `a7`, arguments in `a0` to
//! `a5`, and receives the result in `a0`. A result below
//! [`crate::syscall::ERR_NO_FIT`] is a value; an error is at or above it (and
//! is negative as a signed 32-bit integer). Use [`is_error`] to test.

#![allow(dead_code)]

/// Save the caller and switch to the next runnable process. Returns 0 when
/// the caller runs again.
pub const YIELD: u32 = 0;
/// Mark the process exited with the code in `a0`.
pub const EXIT: u32 = 1;
/// Copy `a1` bytes from the user address in `a0` to the console.
pub const CONSOLE_WRITE: u32 = 2;
/// Submit a draw list at user address `a0` with byte length `a1`.
pub const DRAW_SUBMIT: u32 = 3;
/// Create a window. `a0` packs `(height << 16) | width`, `a1` is the title
/// address, `a2` the title length and `a3` is the packed resize word from
/// `ui::window_resize` (0 for a fixed window). Returns the window handle.
pub const WINDOW_CREATE: u32 = 4;
/// Set the title of window `a0` from the user address `a1`, length `a2`.
pub const WINDOW_SET_TITLE: u32 = 5;
/// Composite and present the screen for window `a0`.
pub const WINDOW_PRESENT: u32 = 6;
/// Pop the next event for window `a0` and write its `WINDOW_EVENT_BYTES`
/// record to the user buffer at `a1`, length `a2`. Returns 1 when an event
/// was written, 0 when none is ready, or an error.
pub const WINDOW_GET_EVENT: u32 = 7;
/// Open a file at path `a0`, length `a1`, mode `a2` (`file::open_mode`).
/// Returns a file descriptor.
pub const FILE_OPEN: u32 = 8;
/// Read up to `a2` bytes from file descriptor `a0` into the user buffer at
/// `a1`. Returns the byte count.
pub const FILE_READ: u32 = 9;
/// Write up to `a2` bytes from the user buffer at `a1` to file descriptor
/// `a0`. Returns the byte count.
pub const FILE_WRITE: u32 = 10;
/// Close file descriptor `a0`.
pub const FILE_CLOSE: u32 = 11;
/// Write the 8-byte stat record for path `a0`, length `a1`, to the user
/// buffer at `a2`.
pub const FILE_STAT: u32 = 12;
/// List directory path `a0`, length `a1`, into the user buffer at `a2`,
/// length `a3`. Returns the byte count.
pub const FILE_LIST: u32 = 13;
/// Create or truncate the file at path `a0`, length `a1`.
pub const FILE_CREATE: u32 = 14;
/// Delete the file at path `a0`, length `a1`. Directories are not deleted.
pub const FILE_DELETE: u32 = 15;
/// Create the directory at path `a0`, length `a1`. Fails when the path exists
/// or the parent folder is missing.
pub const FILE_MKDIR: u32 = 65;
/// Start a new process for app id `a0`, length `a1`, with launch argument
/// `a2`, length `a3`. Returns 0 or an error.
pub const APP_LAUNCH: u32 = 16;
/// Copy the current process's launch argument into the user buffer at `a0`,
/// length `a1`. Returns the byte count or an error.
pub const APP_ARG: u32 = 17;
/// Create or update a control in window `a0`. `a1` points to a 4-word
/// descriptor `[kind, id, (y << 16) | x, (h << 16) | w]`, `a2` is the label
/// address and `a3` the label length. Returns 0 or an error.
pub const CONTROL_SET: u32 = 18;
/// Remove control `a1` from window `a0`. Returns 0 or an error.
pub const CONTROL_REMOVE: u32 = 19;
/// Read the text of control `a1` in window `a0` into the user buffer at `a2`,
/// length `a3`. Returns the byte count or an error.
pub const CONTROL_GET_TEXT: u32 = 20;
/// Set the text of control `a1` in window `a0` from the user address `a2`.
/// `a3` packs the text length in bits 0–15 and the mode in bits 16–31. Mode
/// bits are the `ui::text_mode` flags `APPEND`, `KEEP_CARET` and
/// `KEEP_SCROLL`. Returns 0 or an error.
pub const CONTROL_SET_TEXT: u32 = 21;
/// Remove all items from list control `a1` in window `a0`. Returns 0 or an
/// error.
pub const CONTROL_LIST_CLEAR: u32 = 22;
/// Append an item to list control `a1` in window `a0` from the user address
/// `a2`, length `a3`. Returns 0 or an error.
pub const CONTROL_LIST_ADD: u32 = 23;
/// Set the content height in pixels of scroll area `a1` in window `a0` to
/// `a2`. Returns 0 or an error.
pub const CONTROL_SCROLL_SET: u32 = 24;
/// Read the scroll position in pixels of scroll area `a1` in window `a0`.
/// Returns the scroll position or an error.
pub const CONTROL_SCROLL_GET: u32 = 25;
/// Show a modal dialog for window `a0`. `a1` is the kind (`DIALOG_ALERT` or
/// `DIALOG_CONFIRM`), `a2` is the button mask (0 for alert; `DIALOG_BUTTON_YES`,
/// `DIALOG_BUTTON_NO` and `DIALOG_BUTTON_CANCEL` bits for confirm), and `a3`
/// points to a 4-word descriptor `[title_ptr, title_len, message_ptr,
/// message_len]`. The answer arrives later as a `WINDOW_EVENT_DIALOG` event.
/// Returns 0 or an error.
pub const DIALOG_REQUEST: u32 = 26;
/// Read the screen mode: `DISPLAY_MODE_GRAY` or `DISPLAY_MODE_COLOR`.
pub const DISPLAY_GET_MODE: u32 = 27;
/// Set the screen mode from `a0` (`DISPLAY_MODE_GRAY` or
/// `DISPLAY_MODE_COLOR`). Returns 0 or an error.
pub const DISPLAY_SET_MODE: u32 = 28;
/// Set the 16-entry color ramp from `a0`, a user address with 16
/// `0x00RRGGBB` words. Cancels any active preview. Returns 0 or an error.
pub const DISPLAY_SET_RAMP: u32 = 29;
/// Show the 16-entry color ramp at `a0` as a preview. The kernel restores the
/// ramp before the preview after `settings::PREVIEW_SECONDS` seconds. Returns
/// 0 or an error.
pub const DISPLAY_PREVIEW_RAMP: u32 = 30;
/// Set the menu bar of window `a0` from the definition bytes at `a1`, length
/// `a2` (up to `ui::MENUBAR_BYTES_MAX`). A zero length clears the menu bar.
/// The host adds or removes the menu bar height. Returns 0 or an error.
pub const MENUBAR_SET: u32 = 31;
/// Wait until window `a0` has an event or `a1` milliseconds pass. `a1` 0 waits
/// with no time limit. Returns 0 when at least one event is ready to read
/// with `WINDOW_GET_EVENT`, 1 when the time passed with no event, or an
/// error. While the queue is empty the calling process sleeps and the kernel
/// returns to its idle loop. The timeout is at least `a1` ms; a late wake is
/// possible. An event that arrives at the same time as the timeout returns 0.
pub const WINDOW_WAIT_EVENT: u32 = 32;
/// Set check box or radio `a1` in window `a0` on (`a2` = 1) or off (`a2` = 0).
/// Turning a radio on turns off the other radios in its group. No event is
/// sent. Returns 0 or an error.
pub const CONTROL_SET_CHECKED: u32 = 33;
/// Read the state of check box or radio `a1` in window `a0`. Returns 1 when
/// on, 0 when off, or an error when the control is not a check box or radio.
pub const CONTROL_GET_CHECKED: u32 = 34;
/// Set the radio group of radio `a1` in window `a0` to `a2`. Radios in one
/// window with the same group number form one group. Returns 0 or an error.
pub const CONTROL_SET_GROUP: u32 = 35;
/// Wait for a child process started by the caller with `APP_LAUNCH` to exit.
/// `a0` is a user buffer of at least 4 bytes and `a1` its length (at least 4).
/// On success the kernel writes the child process id there as a little-endian
/// `u32` and returns the child exit code. Returns `ERR_NOT_FOUND` when the
/// caller has no live child and no child exit to collect. While a child runs,
/// the caller sleeps and the kernel returns to its idle loop.
pub const APP_WAIT: u32 = 36;
/// Read the screen size. Returns `(height << 16) | width` (see
/// `display::pack_size`), or an error.
pub const DISPLAY_GET_SIZE: u32 = 37;
/// Read the host pixel scale in use, 1 to `DISPLAY_MAX_SCALE`, or an error.
pub const DISPLAY_GET_SCALE: u32 = 38;
/// Set the screen size and host pixel scale at once. `a0` is the width,
/// `a1` the height (1 to `DISPLAY_MAX_SIDE`) and `a2` the scale (1 to
/// `DISPLAY_MAX_SCALE`). The kernel lowers the scale to fit the host screen.
/// Returns 0, `ERR_BAD_COMMAND` for bad values, or `ERR_NO_FIT` when the size
/// does not fit the host screen at scale 1; then nothing changes.
pub const DISPLAY_SET_GEOMETRY: u32 = 39;
/// Read the monotonic host millisecond count. `a0` points to an 8-byte user
/// buffer; the kernel writes the 64-bit little-endian count there and returns
/// 0, or `ERR_BAD_BUFFER` when the buffer is not writable.
pub const CLOCK_MILLIS: u32 = 40;
/// Ask for one fact as text. `a0` is the name address, `a1` the name length,
/// `a2` the output buffer address and `a3` the output buffer length. The
/// kernel answers guest facts and forwards host facts to the runner. Returns
/// the byte count written. An unknown name gives the text `info::NO_INFO`
/// (`NO INFO`). A buffer too small for the text returns `ERR_TOO_SMALL` and
/// writes nothing; bad user memory returns `ERR_BAD_BUFFER`. Names are at
/// most `info::NAME_MAX` bytes and text at most `info::TEXT_MAX` bytes.
pub const INFO_TEXT: u32 = 41;
/// Write text to the host clipboard. `a0` is the text address and `a1` the
/// byte length. The text must be UTF-8 with no NUL byte and at most
/// `clip::TEXT_MAX` bytes. Returns 0, `ERR_BAD_COMMAND` for bad text,
/// `ERR_BAD_BUFFER` for bad user memory, or `ERR_IO` when the host clipboard
/// cannot be written.
pub const CLIP_SET: u32 = 42;
/// Read text from the host clipboard into the user buffer at `a0`, length
/// `a1`. Returns the byte count written. A buffer too small returns
/// `ERR_TOO_SMALL` and writes nothing; bad user memory returns
/// `ERR_BAD_BUFFER`. An empty clipboard returns 0. Text is UTF-8 with no NUL
/// byte and at most `clip::TEXT_MAX` bytes; a larger host clipboard text
/// returns `ERR_TOO_SMALL`, and a host clipboard failure returns `ERR_IO`.
pub const CLIP_GET: u32 = 43;
/// Read the whole milliseconds until the next frame draw window opens,
/// rounded up to at least 1 so the caller wakes inside the window. A window
/// is `ui::FRAME_MARGIN_MS` milliseconds before a frame deadline. If the
/// current window is already open, the host skips it and returns the time to
/// the next one. The call takes no arguments. An app waits with
/// `WINDOW_WAIT_EVENT` timeout set to this value, handles events, draws and
/// presents.
pub const FRAME_MS: u32 = 44;
/// Open a host file dialog for window `a0`. `a1` is the kind (`FILE_DIALOG_OPEN`
/// or `FILE_DIALOG_SAVE`), `a2` is the title address and `a3` the title length
/// (0 to 31). The dialog starts in the app folder `apps/<id>`. The result
/// arrives later as a `WINDOW_EVENT_FILE_DIALOG` event. Returns 0 or an error.
pub const FILE_DIALOG: u32 = 45;
/// Copy the chosen path from the last finished file dialog for window `a0`
/// into the user buffer at `a1`, length `a2`. Returns the byte count or an
/// error. The path is relative to the volume root and at most 255 bytes.
pub const FILE_DIALOG_PATH: u32 = 46;
/// Set the range of slider control `a1` in window `a0`. `a2` is the minimum
/// and `a3` the maximum (0 to 65535, minimum < maximum). The step is 1. The
/// current value clamps into the new range. Returns 0 or an error.
pub const CONTROL_SET_SLIDER: u32 = 47;
/// Read the value of slider control `a1` in window `a0`. Returns the value,
/// or an error.
pub const CONTROL_GET_SLIDER: u32 = 48;
/// Set the value of slider control `a1` in window `a0` to `a2`, clamped into
/// the slider range. Sends no event. Returns 0 or an error.
pub const CONTROL_SET_SLIDER_VALUE: u32 = 49;
/// Apply a 16-word theme descriptor at user address `a0`. Returns 0,
/// `ERR_BAD_BUFFER` or `ERR_BAD_COMMAND`.
pub const THEME_SET: u32 = 50;
/// Show a 16-word theme descriptor at user address `a0` as a preview. Returns
/// 0, `ERR_BAD_BUFFER` or `ERR_BAD_COMMAND`.
pub const THEME_PREVIEW: u32 = 51;
/// Read the client size of window `a0`. Returns `(height << 16) | width` in
/// client pixels, or an error.
pub const WINDOW_GET_SIZE: u32 = 52;
/// Set the keyboard focus control of window `a0` to control `a1`. Returns 0,
/// `ERR_BAD_WINDOW` or `ERR_BAD_COMMAND`. Labels, containers, unknown ids and
/// controls with `control_flag::NO_FOCUS` are rejected.
pub const CONTROL_FOCUS: u32 = 53;
/// Write output to terminal control `a1` in window `a0`. `a2` is the text
/// address and `a3` packs `(mode << 16) | length`, with length 0 to
/// `ui::TERMINAL_TEXT_MAX` and mode from `ui::terminal_mode`. The text is
/// valid UTF-8 with no NUL and no control characters other than newline and
/// tab. Returns 0 or an error.
pub const TERMINAL_WRITE: u32 = 54;
/// Read the pending input line of terminal control `a1` in window `a0` into
/// the user buffer at `a2`, length `a3`. The line has no trailing newline.
/// Returns the byte count, `ERR_TOO_SMALL` when the buffer is too small (the
/// pending line stays), `ERR_NOT_FOUND` when there is no pending line, or
/// another error.
pub const TERMINAL_READ: u32 = 55;
/// Open a TCP connection through the host bridge. `a0` is the host name or
/// address, `a1` its byte length (1 to `net::NET_HOST_MAX`) and `a2` the port
/// (`net::valid_port`). Returns a socket descriptor (1 or more), 0 when the
/// host is waiting for the user's permission answer (retry after the prompt),
/// or an error. The host resolves the name and connects in the background;
/// use `NET_STATE` to wait for `net::state::OPEN` or `net::state::ERROR`.
pub const NET_OPEN: u32 = 56;
/// Read the state flags of socket descriptor `a0`. Returns a mask of the
/// `net::state` bits, or `ERR_BAD_FD`.
pub const NET_STATE: u32 = 57;
/// Queue bytes for sending on socket `a0`. `a1` is the buffer address and
/// `a2` the byte count (0 to `net::NET_IO_MAX`). Returns the byte count
/// accepted (0 when the send buffer is full or the connection is still
/// connecting), or an error. The host sends the bytes in the background.
pub const NET_SEND: u32 = 58;
/// Receive bytes from socket `a0` into the buffer at `a1`, length `a2` (0 to
/// `net::NET_IO_MAX`). Returns the byte count (0 when no bytes are ready or
/// the connection ended; check `NET_STATE`), or an error. The host receives
/// bytes in the background into a buffer; calls do not wait.
pub const NET_RECV: u32 = 59;
/// Close socket descriptor `a0` and free its descriptor and host handle.
/// Returns 0 or `ERR_BAD_FD`.
pub const NET_CLOSE: u32 = 60;
/// Open a TLS connection over TCP through the host bridge. `a0` is the host
/// name or address, `a1` its byte length (1 to `net::NET_HOST_MAX`) and `a2`
/// the port (`net::valid_port`). The host does DNS, the TCP connect, the TLS
/// handshake, certificate check and SNI; the guest reads and writes plain
/// bytes with `NET_STATE`, `NET_SEND`, `NET_RECV` and `NET_CLOSE`. Returns a
/// socket descriptor (1 or more), 0 while the host waits for the user's
/// permission answer (retry after the prompt), or an error. Use `NET_STATE`
/// to wait for `net::state::OPEN` or `net::state::ERROR`; a TLS failure sets
/// `net::state::ERROR`.
pub const TLS_OPEN: u32 = 66;
/// Create page `a1` (1 to `ui::PAGE_MAX`) in window `a0` with title `a2`, length
/// `a3` (1 to `ui::PAGE_TITLE_MAX`). The first page created becomes the active
/// page. Returns 0 or an error.
pub const PAGE_CREATE: u32 = 67;
/// Remove page `a1` from window `a0` and all controls on it. If it was the
/// active page, the next page in creation order becomes active, else the
/// previous one, else 0. Returns 0 or an error.
pub const PAGE_REMOVE: u32 = 68;
/// Set the active page of window `a0` to `a1` (0 or an existing page id). No
/// event is sent. Returns 0 or an error.
pub const PAGE_SET: u32 = 69;
/// Set the title of page `a1` in window `a0` from `a2`, length `a3` (1 to
/// `ui::PAGE_TITLE_MAX`). Returns 0 or an error.
pub const PAGE_SET_TITLE: u32 = 70;
/// Return the current heap size of the calling process in bytes. The heap
/// starts at `USER_HEAP_BASE` and is empty at process start.
pub const MEM_GET_SIZE: u32 = 61;
/// Set the total heap size of the calling process to `a0` bytes. The kernel
/// rounds the size up to a 4 KiB page, then allocates, zeroes and maps all
/// pages of the new heap range with read and write permission. Shrinking
/// frees the pages above the new size. On failure the old size and mappings
/// stay unchanged. Returns the rounded size, `ERR_BAD_COMMAND` when the size
/// is larger than `USER_HEAP_MAX_SIZE`, or `ERR_NO_SPACE` when RAM runs out.
pub const MEM_SET_SIZE: u32 = 62;
/// Show a preview of the display. `a0` is the 16-entry color ramp (16
/// `0x00RRGGBB` words), `a1` is the screen size packed `(height << 16) |
/// width`, `a2` is the host pixel scale (1 to `DISPLAY_MAX_SCALE`), and `a3`
/// holds the mode in bit 0 (0 gray, 1 color) and the fullscreen state in bit
/// 1 (0 windowed, 1 fullscreen). The first preview saves the current ramp,
/// mode, fullscreen state, size, scale and remembered geometry; the kernel
/// restores them after `settings::PREVIEW_SECONDS` seconds. Later previews
/// keep the saved values and restart the time. Returns 0, `ERR_BAD_BUFFER`,
/// `ERR_BAD_COMMAND`, or `ERR_NO_FIT` when the size does not fit the host
/// screen at scale 1; then nothing changes.
pub const DISPLAY_PREVIEW: u32 = 63;
/// Set the host window fullscreen state from `a0` (0 windowed, 1 fullscreen).
/// Cancels any active display preview. Returns 0 or an error.
pub const DISPLAY_SET_FULLSCREEN: u32 = 64;

/// The user buffer is not readable/writable or the range overflows.
pub const ERR_BAD_BUFFER: u32 = u32::MAX;
/// The syscall number is unknown.
pub const ERR_BAD_NUMBER: u32 = u32::MAX - 1;
/// The window handle is unknown, closed, or not owned by the caller.
pub const ERR_BAD_WINDOW: u32 = u32::MAX - 2;
/// A command has bad arguments, bad dimensions, bad title length, or no slot.
pub const ERR_BAD_COMMAND: u32 = u32::MAX - 3;
/// The file descriptor is not open or not owned by the caller.
pub const ERR_BAD_FD: u32 = u32::MAX - 4;
/// The path is empty where a file is needed, too long, not UTF-8, or unsafe.
pub const ERR_BAD_PATH: u32 = u32::MAX - 5;
/// The path does not exist.
pub const ERR_NOT_FOUND: u32 = u32::MAX - 6;
/// The list buffer is too small for all directory entries.
pub const ERR_TOO_SMALL: u32 = u32::MAX - 7;
/// Alert dialog: one OK button. Pass 0 as the button mask.
pub const DIALOG_ALERT: u32 = 1;
/// Confirm dialog: shows the buttons in the button mask.
pub const DIALOG_CONFIRM: u32 = 2;
/// Gray color picker dialog: shows the 16 gray levels. Pass 0 as the button
/// mask. The answer color is the chosen level 0 to 15.
pub const DIALOG_GRAY_PICKER: u32 = 3;
/// RGB color picker dialog: shows red, green and blue sliders and a preview.
/// Pass 0 as the button mask. The answer color is `0x00RRGGBB`.
pub const DIALOG_RGB_PICKER: u32 = 4;
/// Dialog answer button: OK (the only button of an alert dialog).
pub const DIALOG_BUTTON_OK: u32 = 1;
/// Dialog button mask bit and answer for a confirm dialog: Yes.
pub const DIALOG_BUTTON_YES: u32 = 2;
/// Dialog button mask bit and answer for a confirm dialog: No.
pub const DIALOG_BUTTON_NO: u32 = 4;
/// Dialog button mask bit and answer for a confirm dialog: Cancel.
pub const DIALOG_BUTTON_CANCEL: u32 = 8;
/// File dialog kind: open an existing file.
pub const FILE_DIALOG_OPEN: u32 = 1;
/// File dialog kind: choose a name to save a file.
pub const FILE_DIALOG_SAVE: u32 = 2;
/// The host file operation failed, or the runner has no host folder.
pub const ERR_IO: u32 = u32::MAX - 8;
/// No free file descriptor or host file handle is available.
pub const ERR_NO_SPACE: u32 = u32::MAX - 9;
/// The requested screen size does not fit the host screen at scale 1.
pub const ERR_NO_FIT: u32 = u32::MAX - 10;
/// The app does not hold a capability the call needs. The call changes
/// nothing.
pub const ERR_DENIED: u32 = u32::MAX - 11;

/// True for every syscall error value.
pub const fn is_error(value: u32) -> bool {
    value >= ERR_DENIED
}

/// No window event is ready.
pub const WINDOW_EVENT_NONE: u32 = 0;
/// The user asked to close the window. The app should exit or destroy it.
pub const WINDOW_EVENT_CLOSE: u32 = 1;
/// A keyboard event. Word 1 is the key event word from `input::key_event`.
pub const WINDOW_EVENT_KEY: u32 = 2;
/// A mouse change. Word 1 is signed client X, word 2 is signed client Y, and
/// word 3 is the `input::mouse_button` state bits.
pub const WINDOW_EVENT_MOUSE: u32 = 3;
/// A control was pressed. Word 1 is the control id, word 2 is data (1 for a
/// left click or the Enter/Space key), and word 3 is 0.
pub const WINDOW_EVENT_PRESS: u32 = 4;
/// A control value changed. Word 1 is the control id, word 2 is data and
/// word 3 is 0. For a text field or text area, data is the new text byte
/// length. For a check box or radio, data is 1 when it is on and 0 when it is
/// off.
pub const WINDOW_EVENT_CHANGE: u32 = 5;
/// A list item was selected. Word 1 is the control id, word 2 is the item
/// index and word 3 is 0.
pub const WINDOW_EVENT_SELECT: u32 = 6;
/// A scroll area was scrolled. Word 1 is the control id, word 2 is the new
/// scroll position in pixels and word 3 is 0.
pub const WINDOW_EVENT_SCROLL: u32 = 7;
/// A dialog was answered. Word 1 is the button value (`DIALOG_BUTTON_OK`,
/// `DIALOG_BUTTON_YES`, `DIALOG_BUTTON_NO` or `DIALOG_BUTTON_CANCEL`). Word 2
/// is the chosen color for a picker (`0` on cancel or for other dialogs) and
/// word 3 is 0.
pub const WINDOW_EVENT_DIALOG: u32 = 8;
/// A menu bar item was chosen. Word 1 is the item ID given in the menu bar
/// definition; words 2 and 3 are 0.
pub const WINDOW_EVENT_MENU: u32 = 9;
/// A file dialog finished. Word 1 is 1 for a chosen path or 0 for cancel;
/// words 2 and 3 are 0. Read the path with `file_dialog_path`.
pub const WINDOW_EVENT_FILE_DIALOG: u32 = 10;
/// The user resized the window. Word 1 is the new client width in pixels,
/// word 2 is the new client height in pixels and word 3 is 0. The host has
/// already resized the client surface, applied control anchors and re-laid
/// out row and column containers. The surface content is cleared; the app
/// must redraw it.
pub const WINDOW_EVENT_RESIZE: u32 = 11;
/// A terminal input line was submitted. Word 1 is the control id; words 2
/// and 3 are 0. Read the line with `terminal_read`.
pub const WINDOW_EVENT_INPUT: u32 = 12;
/// The mouse wheel turned over the client area with no control under the
/// pointer. Word 1 is signed client X, word 2 is signed client Y and word 3
/// is the signed number of whole wheel notches, positive up. Queue to the
/// window even when it is not focused. No event is sent while a menu, notice,
/// launcher, dialog or file dialog blocks input.
pub const WINDOW_EVENT_WHEEL: u32 = 13;
/// A tab control changed the active page. Word 1 is the new page id and word 2
/// is the control id that caused it. The host sends this only for changes it
/// made (a click or a key on a tab control); `page_set` sends no event.
pub const WINDOW_EVENT_PAGE: u32 = 14;
/// Size of one window event record in bytes: 4 words.
pub const WINDOW_EVENT_BYTES: u32 = 16;
/// Largest title length accepted by the window server, in bytes.
pub const WINDOW_TITLE_MAX: u32 = 31;

#[cfg(target_arch = "riscv32")]
fn call6(
    number: u32,
    a0: u32,
    a1: u32,
    a2: u32,
    a3: u32,
    a4: u32,
    a5: u32,
) -> u32 {
    let mut result = a0;
    // SAFETY: the kernel preserves all registers except a0 and advances sepc
    // past the ecall instruction.
    unsafe {
        core::arch::asm!(
            "ecall",
            in("a7") number,
            in("a1") a1,
            in("a2") a2,
            in("a3") a3,
            in("a4") a4,
            in("a5") a5,
            inlateout("a0") result,
            options(nostack)
        );
    }
    result
}

#[cfg(target_arch = "riscv32")]
fn call(number: u32, a0: u32, a1: u32, a2: u32, a3: u32) -> u32 {
    call6(number, a0, a1, a2, a3, 0, 0)
}

/// Write bytes to the console through the kernel. Returns the byte count, or
/// `ERR_BAD_BUFFER` if the buffer is not readable user memory.
#[cfg(target_arch = "riscv32")]
pub fn console_write(bytes: &[u8]) -> u32 {
    call(
        CONSOLE_WRITE,
        bytes.as_ptr() as u32,
        bytes.len() as u32,
        0,
        0,
    )
}

/// Yield the CPU to the next runnable process.
#[cfg(target_arch = "riscv32")]
pub fn yield_now() -> u32 {
    call(YIELD, 0, 0, 0, 0)
}

/// Exit the current process with `code`. Does not return.
#[cfg(target_arch = "riscv32")]
pub fn exit(code: u32) -> ! {
    let _ = call(EXIT, code, 0, 0, 0);
    loop {
        core::hint::spin_loop();
    }
}

/// Submit a draw list made of 32-bit words. Returns a `draw::status` code, or
/// a syscall error for a bad user buffer or buffer over the kernel limit.
#[cfg(target_arch = "riscv32")]
pub fn draw_submit(words: &[u32]) -> u32 {
    call(
        DRAW_SUBMIT,
        words.as_ptr() as u32,
        (words.len() * 4) as u32,
        0,
        0,
    )
}

/// Create a fixed window with a private client surface. Returns the window
/// handle, or a negative syscall error.
#[cfg(target_arch = "riscv32")]
pub fn window_create(width: u16, height: u16, title: &[u8]) -> u32 {
    window_create_with(width, height, 0, title)
}

/// Create a resizable window with a private client surface. The user can
/// resize it down to `min_w` by `min_h` client pixels. Returns the window
/// handle, or a negative syscall error. The minimum must be non-zero and must
/// not exceed the initial client size.
#[cfg(target_arch = "riscv32")]
pub fn window_create_resizable(
    width: u16,
    height: u16,
    min_w: u16,
    min_h: u16,
    title: &[u8],
) -> u32 {
    window_create_with(
        width,
        height,
        crate::ui::window_resize::pack(min_w, min_h),
        title,
    )
}

/// Create a window with a packed `ui::window_resize` word.
#[cfg(target_arch = "riscv32")]
pub fn window_create_with(width: u16, height: u16, resize: u32, title: &[u8]) -> u32 {
    call(
        WINDOW_CREATE,
        ((height as u32) << 16) | width as u32,
        title.as_ptr() as u32,
        title.len() as u32,
        resize,
    )
}

/// Read the client size of window `handle` as `(width, height)` in pixels.
#[cfg(target_arch = "riscv32")]
pub fn window_get_size(handle: u32) -> u32 {
    call(WINDOW_GET_SIZE, handle, 0, 0, 0)
}

/// Set the window title. Returns 0 or a negative syscall error.
#[cfg(target_arch = "riscv32")]
pub fn window_set_title(handle: u32, title: &[u8]) -> u32 {
    call(
        WINDOW_SET_TITLE,
        handle,
        title.as_ptr() as u32,
        title.len() as u32,
        0,
    )
}

/// Composite and present the screen. Returns 0 or a negative syscall error.
#[cfg(target_arch = "riscv32")]
pub fn window_present(handle: u32) -> u32 {
    call(WINDOW_PRESENT, handle, 0, 0, 0)
}

/// Pop the next window event into `out`: 1 when an event was written, 0 when
/// none is ready, or an error. Word 0 is the event type (`WINDOW_EVENT_*`).
#[cfg(target_arch = "riscv32")]
pub fn window_get_event(handle: u32, out: &mut [u32; 4]) -> u32 {
    call(
        WINDOW_GET_EVENT,
        handle,
        out.as_mut_ptr() as u32,
        WINDOW_EVENT_BYTES,
        0,
    )
}

/// Sleep until window `handle` has at least one event. Returns 0 when an
/// event is ready, or a negative syscall error.
#[cfg(target_arch = "riscv32")]
pub fn window_wait_event(handle: u32) -> u32 {
    call(WINDOW_WAIT_EVENT, handle, 0, 0, 0)
}

/// Sleep until window `handle` has at least one event or `timeout_ms`
/// milliseconds pass. Returns 0 when an event is ready, 1 when the time
/// passed with no event, or a negative syscall error.
#[cfg(target_arch = "riscv32")]
pub fn window_wait_event_timeout(handle: u32, timeout_ms: u32) -> u32 {
    call(WINDOW_WAIT_EVENT, handle, timeout_ms, 0, 0)
}

/// Open an existing file. `write` is false for read mode and true for write
/// mode. Returns a file descriptor, or a negative syscall error.
#[cfg(target_arch = "riscv32")]
pub fn file_open(path: &[u8], write: bool) -> u32 {
    let mode = if write {
        crate::file::open_mode::WRITE
    } else {
        crate::file::open_mode::READ
    };
    call(FILE_OPEN, path.as_ptr() as u32, path.len() as u32, mode, 0)
}

/// Read into `buf` from an open file. Returns the byte count or an error.
#[cfg(target_arch = "riscv32")]
pub fn file_read(fd: u32, buf: &mut [u8]) -> u32 {
    call(FILE_READ, fd, buf.as_mut_ptr() as u32, buf.len() as u32, 0)
}

/// Write bytes from `buf` to an open file. Returns the byte count or an error.
#[cfg(target_arch = "riscv32")]
pub fn file_write(fd: u32, buf: &[u8]) -> u32 {
    call(FILE_WRITE, fd, buf.as_ptr() as u32, buf.len() as u32, 0)
}

/// Close an open file. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn file_close(fd: u32) -> u32 {
    call(FILE_CLOSE, fd, 0, 0, 0)
}

/// Read a file or directory stat record (`file::FILE_STAT_BYTES` bytes).
/// Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn file_stat(path: &[u8], out: &mut [u8; crate::file::FILE_STAT_BYTES]) -> u32 {
    call(
        FILE_STAT,
        path.as_ptr() as u32,
        path.len() as u32,
        out.as_mut_ptr() as u32,
        0,
    )
}

/// List a directory. An empty path lists the volume root. Returns the byte
/// count, `ERR_TOO_SMALL`, or another error.
#[cfg(target_arch = "riscv32")]
pub fn file_list(path: &[u8], out: &mut [u8]) -> u32 {
    call(
        FILE_LIST,
        path.as_ptr() as u32,
        path.len() as u32,
        out.as_mut_ptr() as u32,
        out.len() as u32,
    )
}

/// Create or truncate a file. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn file_create(path: &[u8]) -> u32 {
    call(FILE_CREATE, path.as_ptr() as u32, path.len() as u32, 0, 0)
}

/// Delete a file. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn file_delete(path: &[u8]) -> u32 {
    call(FILE_DELETE, path.as_ptr() as u32, path.len() as u32, 0, 0)
}

/// Create a directory. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn file_mkdir(path: &[u8]) -> u32 {
    call(FILE_MKDIR, path.as_ptr() as u32, path.len() as u32, 0, 0)
}

/// Start a new process for app `app` (id bytes) with launch argument `arg`.
/// Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn app_launch(app: &[u8], arg: &[u8]) -> u32 {
    call(
        APP_LAUNCH,
        app.as_ptr() as u32,
        app.len() as u32,
        arg.as_ptr() as u32,
        arg.len() as u32,
    )
}

/// Copy the launch argument of the current process into `buf`. Returns the
/// byte count or an error.
#[cfg(target_arch = "riscv32")]
pub fn app_arg(buf: &mut [u8]) -> u32 {
    call(APP_ARG, buf.as_mut_ptr() as u32, buf.len() as u32, 0, 0)
}

/// Create or update a control in `window` with a fixed rectangle. `kind` is a
/// `crate::ui::control_kind` value, optionally with `crate::ui::control_flag`
/// bits. The control is shared (visible on all pages). Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn control_set(
    window: u32,
    kind: u32,
    id: u32,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    label: &[u8],
) -> u32 {
    control_set_desc(
        window,
        [
            kind,
            id,
            ((y as u32) << 16) | x as u32,
            ((h as u32) << 16) | w as u32,
            0,
            0,
            0,
            0,
            0,
        ],
        label,
    )
}

/// Create or update a control in `window` from a 9-word descriptor:
/// `[kind, id, (y << 16) | x, (h << 16) | w, parent, padding, spacing,
/// anchors, page]`. The kind word holds the kind in bits 0-15, zero in bits
/// 16-23 and flags in bits 24-31. `page` is 0 for a shared control or an
/// existing page id. Returns 0 or an error. See `crate::ui` for the kind,
/// flag and anchor values.
#[cfg(target_arch = "riscv32")]
pub fn control_set_desc(window: u32, desc: [u32; 9], label: &[u8]) -> u32 {
    call(
        CONTROL_SET,
        window,
        desc.as_ptr() as u32,
        label.as_ptr() as u32,
        label.len() as u32,
    )
}

/// Remove control `id` from `window`. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn control_remove(window: u32, id: u32) -> u32 {
    call(CONTROL_REMOVE, window, id, 0, 0)
}

/// Create page `page` in `window` with `title`. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn page_create(window: u32, page: u32, title: &[u8]) -> u32 {
    call(
        PAGE_CREATE,
        window,
        page,
        title.as_ptr() as u32,
        title.len() as u32,
    )
}

/// Remove page `page` from `window` and all controls on it. Returns 0 or an
/// error.
#[cfg(target_arch = "riscv32")]
pub fn page_remove(window: u32, page: u32) -> u32 {
    call(PAGE_REMOVE, window, page, 0, 0)
}

/// Set the active page of `window` to `page` (0 or an existing page id).
/// Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn page_set(window: u32, page: u32) -> u32 {
    call(PAGE_SET, window, page, 0, 0)
}

/// Set the title of page `page` in `window`. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn page_set_title(window: u32, page: u32, title: &[u8]) -> u32 {
    call(
        PAGE_SET_TITLE,
        window,
        page,
        title.as_ptr() as u32,
        title.len() as u32,
    )
}

/// Read the text of control `id` in `window` into `buf`. Returns the byte
/// count or an error.
#[cfg(target_arch = "riscv32")]
pub fn control_get_text(window: u32, id: u32, buf: &mut [u8]) -> u32 {
    call(
        CONTROL_GET_TEXT,
        window,
        id,
        buf.as_mut_ptr() as u32,
        buf.len() as u32,
    )
}

/// Set the text of control `id` in `window` with mode flags from
/// `crate::ui::text_mode`. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn control_set_text_mode(window: u32, id: u32, text: &[u8], mode: u32) -> u32 {
    call(
        CONTROL_SET_TEXT,
        window,
        id,
        text.as_ptr() as u32,
        (mode << 16) | ((text.len() as u32) & 0xffff),
    )
}

/// Set the text of control `id` in `window`, replacing the old text. Returns
/// 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn control_set_text(window: u32, id: u32, text: &[u8]) -> u32 {
    control_set_text_mode(window, id, text, crate::ui::text_mode::REPLACE)
}

/// Remove all items from list control `id` in `window`. Returns 0 or an
/// error.
#[cfg(target_arch = "riscv32")]
pub fn control_list_clear(window: u32, id: u32) -> u32 {
    call(CONTROL_LIST_CLEAR, window, id, 0, 0)
}

/// Append an item to list control `id` in `window`. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn control_list_add(window: u32, id: u32, text: &[u8]) -> u32 {
    call(
        CONTROL_LIST_ADD,
        window,
        id,
        text.as_ptr() as u32,
        text.len() as u32,
    )
}

/// Set the content height in pixels of scroll area `id` in `window`. Returns 0
/// or an error.
#[cfg(target_arch = "riscv32")]
pub fn control_scroll_set(window: u32, id: u32, content_h: u32) -> u32 {
    call(CONTROL_SCROLL_SET, window, id, content_h, 0)
}

/// Read the scroll position in pixels of scroll area `id` in `window`. Returns
/// the scroll position or an error.
#[cfg(target_arch = "riscv32")]
pub fn control_scroll_get(window: u32, id: u32) -> u32 {
    call(CONTROL_SCROLL_GET, window, id, 0, 0)
}

/// Set check box or radio `id` in `window` on or off. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn control_set_checked(window: u32, id: u32, on: bool) -> u32 {
    call(CONTROL_SET_CHECKED, window, id, on as u32, 0)
}

/// Read the state of check box or radio `id` in `window`. Returns 1 when on,
/// 0 when off, or an error.
#[cfg(target_arch = "riscv32")]
pub fn control_get_checked(window: u32, id: u32) -> u32 {
    call(CONTROL_GET_CHECKED, window, id, 0, 0)
}

/// Set the radio group of radio `id` in `window`. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn control_set_group(window: u32, id: u32, group: u32) -> u32 {
    call(CONTROL_SET_GROUP, window, id, group, 0)
}

/// Wait for a child process started by the caller to exit. Writes the child
/// process id to `pid_out` and returns the child exit code, `ERR_NOT_FOUND`
/// when there is no child to wait for, or another error.
#[cfg(target_arch = "riscv32")]
pub fn app_wait(pid_out: &mut u32) -> u32 {
    call(APP_WAIT, pid_out as *mut u32 as u32, 4, 0, 0)
}

/// Read the screen mode. Returns `DISPLAY_MODE_GRAY`, `DISPLAY_MODE_COLOR` or
/// an error.
#[cfg(target_arch = "riscv32")]
pub fn display_get_mode() -> u32 {
    call(DISPLAY_GET_MODE, 0, 0, 0, 0)
}

/// Set the screen mode. `mode` is `DISPLAY_MODE_GRAY` or `DISPLAY_MODE_COLOR`.
/// Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn display_set_mode(mode: u32) -> u32 {
    call(DISPLAY_SET_MODE, mode, 0, 0, 0)
}

/// Set the 16-entry color ramp and cancel any active preview. Returns 0 or an
/// error.
#[cfg(target_arch = "riscv32")]
pub fn display_set_ramp(ramp: &[u32; crate::DISPLAY_RAMP_ENTRIES]) -> u32 {
    call(DISPLAY_SET_RAMP, ramp.as_ptr() as u32, 0, 0, 0)
}

/// Show a color ramp as a preview. The kernel restores the previous ramp after
/// `crate::settings::PREVIEW_SECONDS` seconds. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn display_preview_ramp(ramp: &[u32; crate::DISPLAY_RAMP_ENTRIES]) -> u32 {
    call(DISPLAY_PREVIEW_RAMP, ramp.as_ptr() as u32, 0, 0, 0)
}

/// Read the screen size as `(height << 16) | width`.
#[cfg(target_arch = "riscv32")]
pub fn display_get_size() -> u32 {
    call(DISPLAY_GET_SIZE, 0, 0, 0, 0)
}

/// Read the host pixel scale in use.
#[cfg(target_arch = "riscv32")]
pub fn display_get_scale() -> u32 {
    call(DISPLAY_GET_SCALE, 0, 0, 0, 0)
}

/// Set the screen size and host pixel scale. Returns 0, `ERR_BAD_COMMAND` or
/// `ERR_NO_FIT`.
#[cfg(target_arch = "riscv32")]
pub fn display_set_geometry(width: u32, height: u32, scale: u32) -> u32 {
    call(DISPLAY_SET_GEOMETRY, width, height, scale, 0)
}

/// Show a display preview: ramp, size, scale, mode and fullscreen state.
/// Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn display_preview(
    ramp: &[u32; crate::DISPLAY_RAMP_ENTRIES],
    width: u32,
    height: u32,
    scale: u32,
    mode: u32,
    fullscreen: bool,
) -> u32 {
    let size = ((height & 0xffff) << 16) | (width & 0xffff);
    let flags = (mode & 1) | ((fullscreen as u32) << 1);
    call(DISPLAY_PREVIEW, ramp.as_ptr() as u32, size, scale, flags)
}

/// Set the host window fullscreen state. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn display_set_fullscreen(fullscreen: bool) -> u32 {
    call(DISPLAY_SET_FULLSCREEN, fullscreen as u32, 0, 0, 0)
}

/// Ask for one fact as text. `name` is a query name from `crate::info::name`
/// and `out` receives the UTF-8 text. Returns the byte count written, the
/// text `info::NO_INFO` for an unknown name, `ERR_TOO_SMALL` when `out` is
/// too small for the text, or `ERR_BAD_BUFFER` for bad user memory.
#[cfg(target_arch = "riscv32")]
pub fn info_text(name: &[u8], out: &mut [u8]) -> u32 {
    call(
        INFO_TEXT,
        name.as_ptr() as u32,
        name.len() as u32,
        out.as_mut_ptr() as u32,
        out.len() as u32,
    )
}

/// Write text to the host clipboard. The text must be UTF-8 with no NUL byte
/// and at most `clip::TEXT_MAX` bytes. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn clip_set(text: &[u8]) -> u32 {
    call(CLIP_SET, text.as_ptr() as u32, text.len() as u32, 0, 0)
}

/// Read text from the host clipboard into `out`. Returns the byte count,
/// `ERR_TOO_SMALL` when the text does not fit, or another error.
#[cfg(target_arch = "riscv32")]
pub fn clip_get(out: &mut [u8]) -> u32 {
    call(CLIP_GET, out.as_mut_ptr() as u32, out.len() as u32, 0, 0)
}

/// Read the whole milliseconds until the next frame draw window opens,
/// rounded up to at least 1 so the caller wakes inside the window.
#[cfg(target_arch = "riscv32")]
pub fn frame_ms() -> Result<u32, u32> {
    let result = call(FRAME_MS, 0, 0, 0, 0);
    if is_error(result) {
        Err(result)
    } else {
        Ok(result)
    }
}

/// Read the monotonic host millisecond count.
#[cfg(target_arch = "riscv32")]
pub fn clock_millis() -> Result<u64, u32> {
    let mut bytes = [0u8; 8];
    let result = call(CLOCK_MILLIS, bytes.as_mut_ptr() as u32, 8, 0, 0);
    if is_error(result) {
        Err(result)
    } else {
        Ok(u64::from_le_bytes(bytes))
    }
}

/// Set the menu bar of `window` from the definition bytes. An empty slice
/// clears the menu bar. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn menubar_set(window: u32, data: &[u8]) -> u32 {
    call(
        MENUBAR_SET,
        window,
        data.as_ptr() as u32,
        data.len() as u32,
        0,
    )
}

/// Show a modal dialog. `kind` is `DIALOG_ALERT` or `DIALOG_CONFIRM`;
/// `buttons` is 0 for alert or a mask of `DIALOG_BUTTON_YES`,
/// `DIALOG_BUTTON_NO` and `DIALOG_BUTTON_CANCEL` for confirm. Returns 0 or an
/// error. The answer arrives as a `WINDOW_EVENT_DIALOG` event.
/// Open a host file dialog for `window`. `kind` is `FILE_DIALOG_OPEN` or
/// `FILE_DIALOG_SAVE`. `start` is the start folder (at most
/// `file::FILE_PATH_MAX` bytes); empty uses the app folder `apps/<id>`. A
/// missing or bad start folder falls back to the app folder, then the root.
/// Returns 0 or an error; the result arrives as a
/// `WINDOW_EVENT_FILE_DIALOG` event.
#[cfg(target_arch = "riscv32")]
pub fn file_dialog(window: u32, kind: u32, title: &[u8], start: &[u8]) -> u32 {
    call6(
        FILE_DIALOG,
        window,
        kind,
        title.as_ptr() as u32,
        title.len() as u32,
        start.as_ptr() as u32,
        start.len() as u32,
    )
}

/// Copy the chosen path from the last finished file dialog for `window` into
/// `buf`. Returns the byte count or an error.
#[cfg(target_arch = "riscv32")]
pub fn file_dialog_path(window: u32, buf: &mut [u8]) -> u32 {
    call(
        FILE_DIALOG_PATH,
        window,
        buf.as_mut_ptr() as u32,
        buf.len() as u32,
        0,
    )
}

/// Set the range of slider `id` in `window`. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn control_set_slider(window: u32, id: u32, min: u32, max: u32) -> u32 {
    call(CONTROL_SET_SLIDER, window, id, min, max)
}

/// Read the value of slider `id` in `window`. Returns the value or an error.
#[cfg(target_arch = "riscv32")]
pub fn control_get_slider(window: u32, id: u32) -> u32 {
    call(CONTROL_GET_SLIDER, window, id, 0, 0)
}

/// Set the value of slider `id` in `window`. The value clamps into the slider
/// range and no event is sent. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn control_set_slider_value(window: u32, id: u32, value: u32) -> u32 {
    call(CONTROL_SET_SLIDER_VALUE, window, id, value, 0)
}

/// Set the keyboard focus control of `window` to control `id`. Returns 0,
/// `ERR_BAD_WINDOW` or `ERR_BAD_COMMAND`.
#[cfg(target_arch = "riscv32")]
pub fn control_focus(window: u32, id: u32) -> u32 {
    call(CONTROL_FOCUS, window, id, 0, 0)
}

/// Write text to terminal control `id` in `window` with mode flags from
/// `ui::terminal_mode`. Returns 0 or an error.
#[cfg(target_arch = "riscv32")]
pub fn terminal_write(window: u32, id: u32, text: &[u8], mode: u32) -> u32 {
    call(
        TERMINAL_WRITE,
        window,
        id,
        text.as_ptr() as u32,
        (mode << 16) | ((text.len() as u32) & 0xffff),
    )
}

/// Read the pending input line of terminal control `id` in `window` into
/// `buf`. Returns the byte count or an error.
#[cfg(target_arch = "riscv32")]
pub fn terminal_read(window: u32, id: u32, buf: &mut [u8]) -> u32 {
    call(
        TERMINAL_READ,
        window,
        id,
        buf.as_mut_ptr() as u32,
        buf.len() as u32,
    )
}

/// Open a TCP connection through the host bridge. Returns a socket
/// descriptor (1 or more), 0 when the host waits for the user's permission
/// answer (retry), or an error.
#[cfg(target_arch = "riscv32")]
pub fn net_open(host: &[u8], port: u16) -> u32 {
    call(
        NET_OPEN,
        host.as_ptr() as u32,
        host.len() as u32,
        port as u32,
        0,
    )
}

/// Read the state flags of socket `fd`.
#[cfg(target_arch = "riscv32")]
pub fn net_state(fd: u32) -> u32 {
    call(NET_STATE, fd, 0, 0, 0)
}

/// Queue bytes for sending on socket `fd`. Returns the byte count accepted
/// (0 when the send buffer is full) or an error.
#[cfg(target_arch = "riscv32")]
pub fn net_send(fd: u32, data: &[u8]) -> u32 {
    call(NET_SEND, fd, data.as_ptr() as u32, data.len() as u32, 0)
}

/// Receive bytes from socket `fd` into `buf`. Returns the byte count
/// (0 when none are ready) or an error.
#[cfg(target_arch = "riscv32")]
pub fn net_recv(fd: u32, buf: &mut [u8]) -> u32 {
    call(NET_RECV, fd, buf.as_mut_ptr() as u32, buf.len() as u32, 0)
}

/// Close socket `fd`.
#[cfg(target_arch = "riscv32")]
pub fn net_close(fd: u32) -> u32 {
    call(NET_CLOSE, fd, 0, 0, 0)
}

/// Open a TLS connection over TCP through the host bridge. Returns a socket
/// descriptor (1 or more), 0 when the host waits for the user's permission
/// answer (retry), or an error. The host does the TLS handshake; use the
/// plain socket calls on the descriptor.
#[cfg(target_arch = "riscv32")]
pub fn tls_open(host: &[u8], port: u16) -> u32 {
    call(
        TLS_OPEN,
        host.as_ptr() as u32,
        host.len() as u32,
        port as u32,
        0,
    )
}

/// Return the current heap size of the calling process in bytes.
#[cfg(target_arch = "riscv32")]
pub fn mem_get_size() -> u32 {
    call(MEM_GET_SIZE, 0, 0, 0, 0)
}

/// Set the heap size of the calling process to `bytes`. Returns the rounded
/// size or an error.
#[cfg(target_arch = "riscv32")]
pub fn mem_set_size(bytes: u32) -> u32 {
    call(MEM_SET_SIZE, bytes, 0, 0, 0)
}

/// Apply a 16-word theme descriptor and a theme folder id. Returns 0 or an
/// error. An empty id means no theme art.
#[cfg(target_arch = "riscv32")]
pub fn theme_set(theme: &[u32; crate::settings::THEME_WORDS], id: &[u8]) -> u32 {
    call(
        THEME_SET,
        theme.as_ptr() as u32,
        id.as_ptr() as u32,
        id.len() as u32,
        0,
    )
}

/// Show a 16-word theme descriptor and a theme folder id as a preview.
/// Returns 0 or an error. An empty id means no theme art.
#[cfg(target_arch = "riscv32")]
pub fn theme_preview(theme: &[u32; crate::settings::THEME_WORDS], id: &[u8]) -> u32 {
    call(
        THEME_PREVIEW,
        theme.as_ptr() as u32,
        id.as_ptr() as u32,
        id.len() as u32,
        0,
    )
}

#[cfg(target_arch = "riscv32")]
pub fn dialog_request(window: u32, kind: u32, buttons: u32, title: &[u8], message: &[u8]) -> u32 {
    dialog_request_color(window, kind, buttons, title, message, 0)
}

/// Show a modal dialog with an initial color value for pickers. Returns 0 or
/// an error.
#[cfg(target_arch = "riscv32")]
pub fn dialog_request_color(
    window: u32,
    kind: u32,
    buttons: u32,
    title: &[u8],
    message: &[u8],
    initial_color: u32,
) -> u32 {
    let desc = [
        title.as_ptr() as u32,
        title.len() as u32,
        message.as_ptr() as u32,
        message.len() as u32,
        initial_color,
    ];
    call(DIALOG_REQUEST, window, kind, buttons, desc.as_ptr() as u32)
}

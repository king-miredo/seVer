/* seVer window, control, menu and dialog syscalls for C desktop apps. */
#ifndef SVER_WINDOW_H
#define SVER_WINDOW_H

#include "sver_syscall.h"

/* Control kinds for sver_control_set. */
#define SVER_CONTROL_LABEL       1u
#define SVER_CONTROL_BUTTON      2u
#define SVER_CONTROL_TEXT_FIELD  3u
#define SVER_CONTROL_LIST        4u
#define SVER_CONTROL_SCROLL_AREA 5u
#define SVER_CONTROL_TEXT_AREA   6u
#define SVER_CONTROL_CHECKBOX    7u
#define SVER_CONTROL_RADIO       8u
#define SVER_CONTROL_SLIDER      9u
#define SVER_CONTROL_ROW         10u
#define SVER_CONTROL_COLUMN      11u
#define SVER_CONTROL_TERMINAL    12u
#define SVER_CONTROL_TAB         13u

/* Flag bits for the kind word of sver_control_set and sver_control_set_desc.
   READ_ONLY is valid only with SVER_CONTROL_TEXT_AREA. NO_FOCUS means the
   control never gets keyboard focus: Tab, clicks and sver_control_focus skip
   it. */
#define SVER_CONTROL_READ_ONLY   (1u << 24)
#define SVER_CONTROL_NO_FOCUS    (1u << 25)

/* Mode flags for sver_terminal_write. */
#define SVER_TERMINAL_CLEAR      (1u << 0)

/* Anchor bits for sver_control_set_desc. */
#define SVER_ANCHOR_LEFT   1u
#define SVER_ANCHOR_RIGHT  2u
#define SVER_ANCHOR_TOP    4u
#define SVER_ANCHOR_BOTTOM 8u

/* Mode flags for sver_control_set_text_mode. */
#define SVER_TEXT_REPLACE     0u
#define SVER_TEXT_APPEND      1u
#define SVER_TEXT_KEEP_CARET  (1u << 1)
#define SVER_TEXT_KEEP_SCROLL (1u << 2)

/* Limits from the UI service. */
#define SVER_CONTROL_TEXT_MAX    255u
#define SVER_TEXT_AREA_TEXT_MAX  8192u
#define SVER_TERMINAL_TEXT_MAX   32768u
#define SVER_TERMINAL_LINE_MAX   4096u
#define SVER_WINDOW_TITLE_MAX    31u
#define SVER_PAGE_MAX            32u
#define SVER_PAGE_TITLE_MAX      31u

/* Create a window. Returns the window handle or SVER_ERR_*. */
static inline uint32_t sver_window_create(uint16_t width, uint16_t height, sver_str title) {
    uint32_t packed = ((uint32_t)height << 16) | (uint32_t)width;
    return sver_syscall(SVER_SYSCALL_WINDOW_CREATE, packed, (uint32_t)(uintptr_t)title.ptr,
                        title.len, 0u);
}

/* Create a resizable window with a minimum client size. */
static inline uint32_t sver_window_create_resizable(uint16_t width, uint16_t height,
                                                    uint16_t min_w, uint16_t min_h,
                                                    sver_str title) {
    uint32_t packed = ((uint32_t)height << 16) | (uint32_t)width;
    uint32_t resize = 0x80000000u | (uint32_t)min_w | ((uint32_t)(min_h & 0x7fffu) << 16);
    return sver_syscall(SVER_SYSCALL_WINDOW_CREATE, packed, (uint32_t)(uintptr_t)title.ptr,
                        title.len, resize);
}

/* Read the client size as (height << 16) | width, or an error. */
static inline uint32_t sver_window_get_size(uint32_t window) {
    return sver_syscall(SVER_SYSCALL_WINDOW_GET_SIZE, window, 0u, 0u, 0u);
}

/* Set the window title. Returns 0 or an error. */
static inline uint32_t sver_window_set_title(uint32_t window, sver_str title) {
    return sver_syscall(SVER_SYSCALL_WINDOW_SET_TITLE, window,
                        (uint32_t)(uintptr_t)title.ptr, title.len, 0u);
}

/* Show the window. Returns 0 or an error. */
static inline uint32_t sver_window_present(uint32_t window) {
    return sver_syscall(SVER_SYSCALL_WINDOW_PRESENT, window, 0u, 0u, 0u);
}

/* Pop the next event into record[0..3]. Returns 1 when an event was written,
   0 when none is ready, or an error. */
static inline uint32_t sver_window_get_event(uint32_t window, uint32_t record[4]) {
    return sver_syscall(SVER_SYSCALL_WINDOW_GET_EVENT, window,
                        (uint32_t)(uintptr_t)record, SVER_EVENT_BYTES, 0u);
}

/* Sleep until the window has an event. Returns 0 or an error. */
static inline uint32_t sver_window_wait_event(uint32_t window) {
    return sver_syscall(SVER_SYSCALL_WINDOW_WAIT_EVENT, window, 0u, 0u, 0u);
}

/* Sleep until the window has an event or timeout_ms milliseconds pass.
   Returns 0 when an event is ready, 1 on timeout, or an error. */
static inline uint32_t sver_window_wait_event_timeout(uint32_t window, uint32_t timeout_ms) {
    return sver_syscall(SVER_SYSCALL_WINDOW_WAIT_EVENT, window, timeout_ms, 0u, 0u);
}

/* Create or update a control from a full 9-word descriptor:
   kind word, id, (y << 16) | x, (h << 16) | w, parent, padding, spacing,
   anchors, page. The kind word may include SVER_CONTROL_* flag bits. page is
   0 for a shared control (visible on all pages) or an existing page id. */
static inline uint32_t sver_control_set_desc(uint32_t window, const uint32_t desc[9],
                                             sver_str label) {
    return sver_syscall(SVER_SYSCALL_CONTROL_SET, window, (uint32_t)(uintptr_t)desc,
                        (uint32_t)(uintptr_t)label.ptr, label.len);
}

/* Create or update a shared fixed control. Returns 0 or an error. */
static inline uint32_t sver_control_set(uint32_t window, uint32_t kind, uint32_t id,
                                        uint16_t x, uint16_t y, uint16_t width,
                                        uint16_t height, sver_str label) {
    uint32_t desc[9];
    desc[0] = kind;
    desc[1] = id;
    desc[2] = ((uint32_t)y << 16) | (uint32_t)x;
    desc[3] = ((uint32_t)height << 16) | (uint32_t)width;
    desc[4] = 0u;
    desc[5] = 0u;
    desc[6] = 0u;
    desc[7] = 0u;
    desc[8] = 0u;
    return sver_control_set_desc(window, desc, label);
}

/* Create page page (1 to SVER_PAGE_MAX) with a title. Returns 0 or an error. */
static inline uint32_t sver_page_create(uint32_t window, uint32_t page, sver_str title) {
    return sver_syscall(SVER_SYSCALL_PAGE_CREATE, window, page,
                        (uint32_t)(uintptr_t)title.ptr, title.len);
}

/* Remove page and all controls on it. Returns 0 or an error. */
static inline uint32_t sver_page_remove(uint32_t window, uint32_t page) {
    return sver_syscall(SVER_SYSCALL_PAGE_REMOVE, window, page, 0u, 0u);
}

/* Set the active page (0 or an existing page id). No event is sent. */
static inline uint32_t sver_page_set(uint32_t window, uint32_t page) {
    return sver_syscall(SVER_SYSCALL_PAGE_SET, window, page, 0u, 0u);
}

/* Set the title of an existing page. Returns 0 or an error. */
static inline uint32_t sver_page_set_title(uint32_t window, uint32_t page, sver_str title) {
    return sver_syscall(SVER_SYSCALL_PAGE_SET_TITLE, window, page,
                        (uint32_t)(uintptr_t)title.ptr, title.len);
}

/* Remove control id. Returns 0 or an error. */
static inline uint32_t sver_control_remove(uint32_t window, uint32_t id) {
    return sver_syscall(SVER_SYSCALL_CONTROL_REMOVE, window, id, 0u, 0u);
}

/* Read control text into buf. Returns the byte count or an error. */
static inline uint32_t sver_control_get_text(uint32_t window, uint32_t id, char *buf,
                                             uint32_t len) {
    return sver_syscall(SVER_SYSCALL_CONTROL_GET_TEXT, window, id,
                        (uint32_t)(uintptr_t)buf, len);
}

/* Set control text with mode flags (SVER_TEXT_*). Returns 0 or an error. */
static inline uint32_t sver_control_set_text_mode(uint32_t window, uint32_t id,
                                                  sver_str text, uint32_t mode) {
    uint32_t packed = (mode << 16) | (text.len & 0xffffu);
    return sver_syscall(SVER_SYSCALL_CONTROL_SET_TEXT, window, id,
                        (uint32_t)(uintptr_t)text.ptr, packed);
}

/* Set control text and replace the old text. Returns 0 or an error. */
static inline uint32_t sver_control_set_text(uint32_t window, uint32_t id, sver_str text) {
    return sver_control_set_text_mode(window, id, text, SVER_TEXT_REPLACE);
}

/* Remove all items from a list control. Returns 0 or an error. */
static inline uint32_t sver_control_list_clear(uint32_t window, uint32_t id) {
    return sver_syscall(SVER_SYSCALL_CONTROL_LIST_CLEAR, window, id, 0u, 0u);
}

/* Append an item to a list control. Returns 0 or an error. */
static inline uint32_t sver_control_list_add(uint32_t window, uint32_t id, sver_str item) {
    return sver_syscall(SVER_SYSCALL_CONTROL_LIST_ADD, window, id,
                        (uint32_t)(uintptr_t)item.ptr, item.len);
}

/* Set the content height in pixels of a scroll area. Returns 0 or an error. */
static inline uint32_t sver_control_scroll_set(uint32_t window, uint32_t id,
                                               uint32_t content_height) {
    return sver_syscall(SVER_SYSCALL_CONTROL_SCROLL_SET, window, id, content_height, 0u);
}

/* Read the scroll position in pixels of a scroll area. Returns the position or an error. */
static inline uint32_t sver_control_scroll_get(uint32_t window, uint32_t id) {
    return sver_syscall(SVER_SYSCALL_CONTROL_SCROLL_GET, window, id, 0u, 0u);
}

/* Set a check box or radio on (1) or off (0). Returns 0 or an error. */
static inline uint32_t sver_control_set_checked(uint32_t window, uint32_t id, int on) {
    return sver_syscall(SVER_SYSCALL_CONTROL_SET_CHECKED, window, id, on ? 1u : 0u, 0u);
}

/* Read a check box or radio state. Returns 1 (on), 0 (off) or an error. */
static inline uint32_t sver_control_get_checked(uint32_t window, uint32_t id) {
    return sver_syscall(SVER_SYSCALL_CONTROL_GET_CHECKED, window, id, 0u, 0u);
}

/* Set the radio group of a radio control. Returns 0 or an error. */
static inline uint32_t sver_control_set_group(uint32_t window, uint32_t id, uint32_t group) {
    return sver_syscall(SVER_SYSCALL_CONTROL_SET_GROUP, window, id, group, 0u);
}

/* Set the range of a slider (minimum < maximum, 0 to 65535). */
static inline uint32_t sver_control_set_slider(uint32_t window, uint32_t id,
                                               uint32_t min, uint32_t max) {
    return sver_syscall(SVER_SYSCALL_CONTROL_SET_SLIDER, window, id, min, max);
}

/* Read the value of a slider. Returns the value or an error. */
static inline uint32_t sver_control_get_slider(uint32_t window, uint32_t id) {
    return sver_syscall(SVER_SYSCALL_CONTROL_GET_SLIDER, window, id, 0u, 0u);
}

/* Set the value of a slider (clamped into its range, no event). */
static inline uint32_t sver_control_set_slider_value(uint32_t window, uint32_t id,
                                                     uint32_t value) {
    return sver_syscall(SVER_SYSCALL_CONTROL_SET_SLIDER_VALUE, window, id, value, 0u);
}

/* Set the keyboard focus control of a window. Labels, containers, unknown
   ids and NO_FOCUS controls are rejected. Returns 0 or an error. */
static inline uint32_t sver_control_focus(uint32_t window, uint32_t id) {
    return sver_syscall(SVER_SYSCALL_CONTROL_FOCUS, window, id, 0u, 0u);
}

/* Write output to a terminal control before its input line. mode uses
   SVER_TERMINAL_CLEAR. Returns 0 or an error. */
static inline uint32_t sver_terminal_write_mode(uint32_t window, uint32_t id,
                                                sver_str text, uint32_t mode) {
    uint32_t packed = (mode << 16) | (text.len & 0xffffu);
    return sver_syscall(SVER_SYSCALL_TERMINAL_WRITE, window, id,
                        (uint32_t)(uintptr_t)text.ptr, packed);
}

/* Append output to a terminal control. Returns 0 or an error. */
static inline uint32_t sver_terminal_write(uint32_t window, uint32_t id, sver_str text) {
    return sver_terminal_write_mode(window, id, text, 0u);
}

/* Read the pending input line of a terminal control into buf. Returns the
   byte count or an error. */
static inline uint32_t sver_terminal_read(uint32_t window, uint32_t id, char *buf,
                                          uint32_t len) {
    return sver_syscall(SVER_SYSCALL_TERMINAL_READ, window, id,
                        (uint32_t)(uintptr_t)buf, len);
}

/* Show a dialog with an initial color for pickers. The answer arrives later as
   a SVER_EVENT_DIALOG event; word 2 is the chosen color. */
static inline uint32_t sver_dialog_request_color(uint32_t window, uint32_t kind,
                                                 uint32_t buttons, sver_str title,
                                                 sver_str message, uint32_t initial_color) {
    uint32_t desc[5];
    desc[0] = (uint32_t)(uintptr_t)title.ptr;
    desc[1] = title.len;
    desc[2] = (uint32_t)(uintptr_t)message.ptr;
    desc[3] = message.len;
    desc[4] = initial_color;
    return sver_syscall(SVER_SYSCALL_DIALOG_REQUEST, window, kind, buttons,
                        (uint32_t)(uintptr_t)desc);
}

/* Show a dialog. kind is SVER_DIALOG_ALERT or SVER_DIALOG_CONFIRM. */
static inline uint32_t sver_dialog_request(uint32_t window, uint32_t kind, uint32_t buttons,
                                           sver_str title, sver_str message) {
    return sver_dialog_request_color(window, kind, buttons, title, message, 0u);
}

/* Show an alert dialog with one OK button. Returns 0 or an error. */
static inline uint32_t sver_alert(uint32_t window, sver_str title, sver_str message) {
    return sver_dialog_request(window, SVER_DIALOG_ALERT, 0u, title, message);
}

/* Show a confirm dialog with the given button mask. Returns 0 or an error. */
static inline uint32_t sver_confirm(uint32_t window, sver_str title, sver_str message,
                                    uint32_t buttons) {
    return sver_dialog_request(window, SVER_DIALOG_CONFIRM, buttons, title, message);
}

/* Show the gray color picker (answer level 0 to 15 in event word 2). */
static inline uint32_t sver_gray_picker(uint32_t window, sver_str title, sver_str message,
                                        uint32_t initial_color) {
    return sver_dialog_request_color(window, SVER_DIALOG_GRAY_PICKER, 0u, title, message,
                                     initial_color);
}

/* Show the RGB color picker (answer 0x00RRGGBB in event word 2). */
static inline uint32_t sver_rgb_picker(uint32_t window, sver_str title, sver_str message,
                                       uint32_t initial_color) {
    return sver_dialog_request_color(window, SVER_DIALOG_RGB_PICKER, 0u, title, message,
                                     initial_color);
}

/* Open a host file dialog. start is the start folder; empty uses apps/<id>.
   The result arrives as SVER_EVENT_FILE_DIALOG. */
static inline uint32_t sver_file_dialog(uint32_t window, uint32_t kind, sver_str title,
                                        sver_str start) {
    return sver_syscall6(SVER_SYSCALL_FILE_DIALOG, window, kind,
                         (uint32_t)(uintptr_t)title.ptr, title.len,
                         (uint32_t)(uintptr_t)start.ptr, start.len);
}

/* Copy the chosen path from the last file dialog into buf. */
static inline uint32_t sver_file_dialog_path(uint32_t window, char *buf, uint32_t len) {
    return sver_syscall(SVER_SYSCALL_FILE_DIALOG_PATH, window,
                        (uint32_t)(uintptr_t)buf, len, 0u);
}

/* Apply a 16-word theme descriptor and a theme folder id live and cancel any
   preview. An empty id (len 0) means no theme art. */
static inline uint32_t sver_theme_set(const uint32_t theme[16], sver_str id) {
    return sver_syscall(SVER_SYSCALL_THEME_SET, (uint32_t)(uintptr_t)theme,
                        (uint32_t)(uintptr_t)id.ptr, id.len, 0u);
}

/* Show a 16-word theme descriptor and a theme folder id as a preview. An
   empty id (len 0) means no theme art. */
static inline uint32_t sver_theme_preview(const uint32_t theme[16], sver_str id) {
    return sver_syscall(SVER_SYSCALL_THEME_PREVIEW, (uint32_t)(uintptr_t)theme,
                        (uint32_t)(uintptr_t)id.ptr, id.len, 0u);
}

/* Set the window menu bar from a packed definition. An empty slice clears it. */
static inline uint32_t sver_menubar_set(uint32_t window, const void *data, uint32_t len) {
    return sver_syscall(SVER_SYSCALL_MENUBAR_SET, window, (uint32_t)(uintptr_t)data,
                        len, 0u);
}

#endif

/* seVer key event decoding for C desktop apps. */
#ifndef SVER_INPUT_H
#define SVER_INPUT_H

#include "sver_syscall.h"

/* Keyboard event layout: bits 0-15 are a Unicode code point (0 for special
   keys), bits 16-23 are a key code (0 for character keys), and bits 24-31 are
   flag bits. */
#define SVER_KEY_CHAR_MASK  0x0000ffffu
#define SVER_KEY_CODE_MASK  0x00ff0000u
#define SVER_KEY_CODE_SHIFT 16u
#define SVER_KEY_FLAG_SHIFT 24u

/* Keyboard event flags. */
#define SVER_KEY_RELEASED 1u
#define SVER_KEY_SHIFT    2u
#define SVER_KEY_CTRL     4u
#define SVER_KEY_ALT      8u

/* Special key codes. Character keys use code 0. */
#define SVER_KEY_UP        1u
#define SVER_KEY_DOWN      2u
#define SVER_KEY_LEFT      3u
#define SVER_KEY_RIGHT     4u
#define SVER_KEY_ESCAPE    5u
#define SVER_KEY_ENTER     6u
#define SVER_KEY_BACKSPACE 7u
#define SVER_KEY_TAB       8u
#define SVER_KEY_DELETE    9u
#define SVER_KEY_HOME      10u
#define SVER_KEY_END       11u
#define SVER_KEY_PAGE_UP   12u
#define SVER_KEY_PAGE_DOWN 13u
#define SVER_KEY_INSERT    14u
#define SVER_KEY_F1        15u
#define SVER_KEY_F2        16u
#define SVER_KEY_F3        17u
#define SVER_KEY_F4        18u
#define SVER_KEY_F5        19u
#define SVER_KEY_F6        20u
#define SVER_KEY_F7        21u
#define SVER_KEY_F8        22u
#define SVER_KEY_F9        23u
#define SVER_KEY_F10       24u
#define SVER_KEY_F11       25u
#define SVER_KEY_F12       26u

/* Mouse button bits in SVER_EVENT_MOUSE word 3. */
#define SVER_MOUSE_LEFT   1u
#define SVER_MOUSE_RIGHT  2u
#define SVER_MOUSE_MIDDLE 4u

/* Unicode code point of a key event, or 0 for a special key. */
static inline uint32_t sver_key_char(uint32_t event) {
    return event & SVER_KEY_CHAR_MASK;
}

/* Special key code of a key event, or 0 for a character key. */
static inline uint32_t sver_key_code(uint32_t event) {
    return (event & SVER_KEY_CODE_MASK) >> SVER_KEY_CODE_SHIFT;
}

/* Flag bits of a key event. */
static inline uint32_t sver_key_flags(uint32_t event) {
    return event >> SVER_KEY_FLAG_SHIFT;
}

#endif

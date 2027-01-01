/* seVer syscall ABI for C desktop apps: ecall wrapper, call numbers, errors. */
#ifndef SVER_SYSCALL_H
#define SVER_SYSCALL_H

#include <stddef.h>
#include <stdint.h>

/* Byte string with an explicit length. The ABI has no NUL terminator. */
typedef struct {
    const char *ptr;
    uint32_t len;
} sver_str;

/* Make a sver_str from a string literal. */
#define SVER_STRLIT(text) { (text), (uint32_t)(sizeof(text) - 1u) }

/* Make a sver_str from a NUL-terminated string (uses strlen). */
sver_str sver_cstr(const char *text);

/* Issue one system call. Number in a7, arguments in a0 to a5, result in a0. */
static inline uint32_t sver_syscall6(uint32_t number, uint32_t a0, uint32_t a1,
                                     uint32_t a2, uint32_t a3, uint32_t a4, uint32_t a5) {
    register uint32_t r_a0 __asm__("a0") = a0;
    register uint32_t r_a1 __asm__("a1") = a1;
    register uint32_t r_a2 __asm__("a2") = a2;
    register uint32_t r_a3 __asm__("a3") = a3;
    register uint32_t r_a4 __asm__("a4") = a4;
    register uint32_t r_a5 __asm__("a5") = a5;
    register uint32_t r_a7 __asm__("a7") = number;
    __asm__ volatile("ecall"
                     : "+r"(r_a0)
                     : "r"(r_a1), "r"(r_a2), "r"(r_a3), "r"(r_a4), "r"(r_a5), "r"(r_a7)
                     : "memory");
    return r_a0;
}

static inline uint32_t sver_syscall(uint32_t number, uint32_t a0, uint32_t a1,
                                    uint32_t a2, uint32_t a3) {
    return sver_syscall6(number, a0, a1, a2, a3, 0u, 0u);
}

/* System call numbers. */
#define SVER_SYSCALL_YIELD              0u
#define SVER_SYSCALL_EXIT               1u
#define SVER_SYSCALL_CONSOLE_WRITE      2u
#define SVER_SYSCALL_DRAW_SUBMIT        3u
#define SVER_SYSCALL_WINDOW_CREATE      4u
#define SVER_SYSCALL_WINDOW_SET_TITLE   5u
#define SVER_SYSCALL_WINDOW_PRESENT     6u
#define SVER_SYSCALL_WINDOW_GET_EVENT   7u
#define SVER_SYSCALL_FILE_OPEN          8u
#define SVER_SYSCALL_FILE_READ          9u
#define SVER_SYSCALL_FILE_WRITE         10u
#define SVER_SYSCALL_FILE_CLOSE         11u
#define SVER_SYSCALL_FILE_STAT          12u
#define SVER_SYSCALL_FILE_LIST          13u
#define SVER_SYSCALL_FILE_CREATE        14u
#define SVER_SYSCALL_FILE_DELETE        15u
#define SVER_SYSCALL_FILE_MKDIR         65u
#define SVER_SYSCALL_APP_LAUNCH         16u
#define SVER_SYSCALL_APP_ARG            17u
#define SVER_SYSCALL_CONTROL_SET        18u
#define SVER_SYSCALL_CONTROL_REMOVE     19u
#define SVER_SYSCALL_CONTROL_GET_TEXT   20u
#define SVER_SYSCALL_CONTROL_SET_TEXT   21u
#define SVER_SYSCALL_CONTROL_LIST_CLEAR 22u
#define SVER_SYSCALL_CONTROL_LIST_ADD   23u
#define SVER_SYSCALL_CONTROL_SCROLL_SET 24u
#define SVER_SYSCALL_CONTROL_SCROLL_GET 25u
#define SVER_SYSCALL_DIALOG_REQUEST     26u
#define SVER_SYSCALL_DISPLAY_GET_MODE   27u
#define SVER_SYSCALL_DISPLAY_SET_MODE   28u
#define SVER_SYSCALL_DISPLAY_SET_RAMP   29u
#define SVER_SYSCALL_DISPLAY_PREVIEW_RAMP 30u
#define SVER_SYSCALL_MENUBAR_SET        31u
#define SVER_SYSCALL_WINDOW_WAIT_EVENT  32u
#define SVER_SYSCALL_CONTROL_SET_CHECKED 33u
#define SVER_SYSCALL_CONTROL_GET_CHECKED 34u
#define SVER_SYSCALL_CONTROL_SET_GROUP  35u
#define SVER_SYSCALL_APP_WAIT           36u
#define SVER_SYSCALL_DISPLAY_GET_SIZE   37u
#define SVER_SYSCALL_DISPLAY_GET_SCALE  38u
#define SVER_SYSCALL_DISPLAY_SET_GEOMETRY 39u
#define SVER_SYSCALL_CLOCK_MILLIS       40u
#define SVER_SYSCALL_INFO_TEXT          41u
#define SVER_SYSCALL_CLIP_SET           42u
#define SVER_SYSCALL_CLIP_GET           43u
#define SVER_SYSCALL_FRAME_MS           44u
#define SVER_SYSCALL_FILE_DIALOG        45u
#define SVER_SYSCALL_FILE_DIALOG_PATH   46u
#define SVER_SYSCALL_CONTROL_SET_SLIDER 47u
#define SVER_SYSCALL_CONTROL_GET_SLIDER 48u
#define SVER_SYSCALL_CONTROL_SET_SLIDER_VALUE 49u
#define SVER_SYSCALL_THEME_SET          50u
#define SVER_SYSCALL_THEME_PREVIEW      51u
#define SVER_SYSCALL_WINDOW_GET_SIZE    52u
#define SVER_SYSCALL_CONTROL_FOCUS      53u
#define SVER_SYSCALL_TERMINAL_WRITE     54u
#define SVER_SYSCALL_TERMINAL_READ      55u
#define SVER_SYSCALL_NET_OPEN           56u
#define SVER_SYSCALL_NET_STATE          57u
#define SVER_SYSCALL_NET_SEND           58u
#define SVER_SYSCALL_NET_RECV           59u
#define SVER_SYSCALL_NET_CLOSE          60u
#define SVER_SYSCALL_MEM_GET_SIZE       61u
#define SVER_SYSCALL_MEM_SET_SIZE       62u
#define SVER_SYSCALL_DISPLAY_PREVIEW    63u
#define SVER_SYSCALL_DISPLAY_SET_FULLSCREEN 64u
#define SVER_SYSCALL_TLS_OPEN           66u
#define SVER_SYSCALL_PAGE_CREATE        67u
#define SVER_SYSCALL_PAGE_REMOVE        68u
#define SVER_SYSCALL_PAGE_SET           69u
#define SVER_SYSCALL_PAGE_SET_TITLE     70u

/* Error results (negative as a signed 32-bit integer). */
#define SVER_ERR_BAD_BUFFER  0xffffffffu
#define SVER_ERR_BAD_NUMBER  0xfffffffeu
#define SVER_ERR_BAD_WINDOW  0xfffffffdu
#define SVER_ERR_BAD_COMMAND 0xfffffffcu
#define SVER_ERR_BAD_FD      0xfffffffbu
#define SVER_ERR_BAD_PATH    0xfffffffau
#define SVER_ERR_NOT_FOUND   0xfffffff9u
#define SVER_ERR_TOO_SMALL   0xfffffff8u
#define SVER_ERR_IO          0xfffffff7u
#define SVER_ERR_NO_SPACE    0xfffffff6u
#define SVER_ERR_NO_FIT      0xfffffff5u
#define SVER_ERR_DENIED      0xfffffff4u

/* True for every system call error result. */
static inline int sver_is_error(uint32_t value) {
    return value >= SVER_ERR_DENIED;
}

/* Window event types. Word 0 of an event record holds one of these. */
#define SVER_EVENT_NONE   0u
#define SVER_EVENT_CLOSE  1u
#define SVER_EVENT_KEY    2u
#define SVER_EVENT_MOUSE  3u
#define SVER_EVENT_PRESS  4u
#define SVER_EVENT_CHANGE 5u
#define SVER_EVENT_SELECT 6u
#define SVER_EVENT_SCROLL 7u
#define SVER_EVENT_DIALOG 8u
#define SVER_EVENT_MENU   9u
#define SVER_EVENT_FILE_DIALOG 10u
#define SVER_EVENT_RESIZE 11u
#define SVER_EVENT_INPUT  12u
#define SVER_EVENT_WHEEL  13u
#define SVER_EVENT_PAGE   14u

/* Size of one window event record in bytes: 4 words. */
#define SVER_EVENT_BYTES 16u

/* Dialog kinds, button mask bits and answers. */
#define SVER_DIALOG_ALERT       1u
#define SVER_DIALOG_CONFIRM     2u
#define SVER_DIALOG_GRAY_PICKER 3u
#define SVER_DIALOG_RGB_PICKER  4u
#define SVER_DIALOG_BUTTON_OK  1u
#define SVER_DIALOG_BUTTON_YES 2u
#define SVER_DIALOG_BUTTON_NO  4u
#define SVER_DIALOG_BUTTON_CANCEL 8u

/* Limits used by several calls. */
#define SVER_CLIP_TEXT_MAX 8192u
#define SVER_INFO_NAME_MAX 31u
#define SVER_INFO_TEXT_MAX 255u
#define SVER_THEME_WORDS   16u
#define SVER_FILE_DIALOG_OPEN 1u
#define SVER_FILE_DIALOG_SAVE 2u

#endif

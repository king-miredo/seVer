/* C desktop app example: a window with built-in controls.
   Shows a label, a Count button, a Reset button and a terminal that logs
   button presses and echoes typed lines. Closing the window exits. */

#include "sver.h"

#define WIN_W 300
#define WIN_H 176
#define TITLE_ID 1
#define LABEL_ID 2
#define COUNT_ID 3
#define RESET_ID 4
#define LOG_ID 5

static sver_draw_list draw_list;

static void format_count(uint32_t value, char *out, uint32_t *out_len) {
    char digits[10];
    uint32_t count = 0;
    if (value == 0u) {
        out[0] = '0';
        *out_len = 1u;
        return;
    }
    while (value > 0u) {
        digits[count] = (char)('0' + value % 10u);
        count++;
        value /= 10u;
    }
    for (uint32_t i = 0; i < count; i++) {
        out[i] = digits[count - 1u - i];
    }
    *out_len = count;
}

static void show_count(uint32_t window, uint32_t count) {
    static const char prefix[] = "Count: ";
    char text[32];
    uint32_t prefix_len = (uint32_t)(sizeof(prefix) - 1u);
    for (uint32_t i = 0; i < prefix_len; i++) {
        text[i] = prefix[i];
    }
    uint32_t digits_len = 0;
    format_count(count, text + prefix_len, &digits_len);
    sver_str label;
    label.ptr = text;
    label.len = prefix_len + digits_len;
    (void)sver_control_set_text(window, LABEL_ID, label);
}

int main(void) {
    uint32_t window = sver_window_create(WIN_W, WIN_H, sver_cstr("C Counter"));
    if (sver_is_error(window)) {
        (void)sver_console_write(sver_cstr("hello-app: cannot create window\n"));
        sver_exit(1u);
    }

    if (sver_is_error(sver_control_set(window, SVER_CONTROL_LABEL, TITLE_ID, 12, 10, 276,
                                      24, sver_cstr("Hello from C on seVer")))) {
        sver_exit(1u);
    }
    if (sver_is_error(sver_control_set(window, SVER_CONTROL_LABEL, LABEL_ID, 12, 40, 180,
                                      24, sver_cstr("Count: 0")))) {
        sver_exit(1u);
    }
    if (sver_is_error(sver_control_set(window, SVER_CONTROL_BUTTON, COUNT_ID, 12, 72, 128,
                                      28, sver_cstr("Count")))) {
        sver_exit(1u);
    }
    if (sver_is_error(sver_control_set(window, SVER_CONTROL_BUTTON, RESET_ID, 152, 72, 128,
                                      28, sver_cstr("Reset")))) {
        sver_exit(1u);
    }
    if (sver_is_error(sver_control_set(window, SVER_CONTROL_TERMINAL, LOG_ID, 12, 108, 276,
                                      56, sver_cstr("Log")))) {
        sver_exit(1u);
    }
    (void)sver_control_focus(window, LOG_ID);
    (void)sver_terminal_write(window, LOG_ID, sver_cstr("Ready\n"));

    /* The host draws the controls; fill the window background once. */
    sver_draw_begin(&draw_list, window);
    sver_draw_fill(&draw_list, 0, 0, WIN_W, WIN_H, sver_gray(15));
    if (sver_draw_submit(&draw_list) != 0u) {
        sver_console_write(sver_cstr("hello-app: draw failed\n"));
        sver_exit(1u);
    }
    if (sver_is_error(sver_window_present(window))) {
        sver_exit(1u);
    }

    uint32_t count = 0u;
    for (;;) {
        int changed = 0;
        uint32_t record[4];
        for (;;) {
            uint32_t got = sver_window_get_event(window, record);
            if (sver_is_error(got)) {
                sver_exit(1u);
            }
            if (got == 0u) {
                break;
            }
            if (record[0] == SVER_EVENT_CLOSE) {
                sver_exit(0u);
            }
            if (record[0] == SVER_EVENT_PRESS && record[1] == COUNT_ID) {
                count++;
                show_count(window, count);
                (void)sver_terminal_write(window, LOG_ID, sver_cstr("Count pressed\n"));
                changed = 1;
            } else if (record[0] == SVER_EVENT_PRESS && record[1] == RESET_ID) {
                count = 0u;
                show_count(window, count);
                (void)sver_terminal_write(window, LOG_ID, sver_cstr("Reset pressed\n"));
                changed = 1;
            } else if (record[0] == SVER_EVENT_INPUT && record[1] == LOG_ID) {
                char line[128];
                uint32_t len = sver_terminal_read(window, LOG_ID, line, (uint32_t)sizeof(line));
                if (!sver_is_error(len)) {
                    if (len == 4u && line[0] == 'c' && line[1] == 'l' && line[2] == 'i' &&
                        line[3] == 'p') {
                        /* The `clip` line shows the clipboard or a denied call. */
                        char clip[128];
                        uint32_t got = sver_clip_get(clip, (uint32_t)sizeof(clip));
                        if (got == SVER_ERR_DENIED) {
                            (void)sver_terminal_write(
                                window, LOG_ID, sver_cstr("clipboard denied\n"));
                        } else if (!sver_is_error(got)) {
                            sver_str text;
                            text.ptr = clip;
                            text.len = got;
                            (void)sver_terminal_write(window, LOG_ID, sver_cstr("clip: "));
                            (void)sver_terminal_write(window, LOG_ID, text);
                            (void)sver_terminal_write(window, LOG_ID, sver_cstr("\n"));
                        }
                        changed = 1;
                    } else {
                        sver_str text;
                        text.ptr = line;
                        text.len = len;
                        (void)sver_terminal_write(window, LOG_ID, sver_cstr("echo: "));
                        (void)sver_terminal_write(window, LOG_ID, text);
                        (void)sver_terminal_write(window, LOG_ID, sver_cstr("\n"));
                        changed = 1;
                    }
                }
            }
        }
        if (changed && sver_is_error(sver_window_present(window))) {
            sver_exit(1u);
        }
        if (sver_is_error(sver_window_wait_event(window))) {
            sver_exit(1u);
        }
    }
}

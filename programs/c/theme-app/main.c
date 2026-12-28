/* C desktop app example: slider, gray and RGB pickers, and theme preview.
   Left/Right also change the focused slider. Closing the window exits. */

#include "sver.h"

#define WIN_W 320
#define WIN_H 156
#define LABEL_ID 1
#define SLIDER_ID 2
#define GRAY_ID 3
#define RGB_ID 4
#define PREVIEW_ID 5

static sver_draw_list draw_list;

static void show_value(uint32_t window, uint32_t label_id, const char *prefix,
                       uint32_t value) {
    char text[40];
    uint32_t len = 0u;
    while (prefix[len] != '\0' && len < sizeof(text) - 11u) {
        text[len] = prefix[len];
        len++;
    }
    char digits[10];
    uint32_t count = 0u;
    if (value == 0u) {
        digits[count++] = '0';
    } else {
        while (value > 0u) {
            digits[count++] = (char)('0' + value % 10u);
            value /= 10u;
        }
    }
    for (uint32_t i = 0; i < count; i++) {
        text[len + i] = digits[count - 1u - i];
    }
    sver_str label;
    label.ptr = text;
    label.len = len + count;
    (void)sver_control_set_text(window, label_id, label);
}

int main(void) {
    uint32_t window = sver_window_create(WIN_W, WIN_H, sver_cstr("C Theme"));
    if (sver_is_error(window)) {
        sver_exit(1u);
    }
    uint32_t size = sver_window_get_size(window);
    if (!sver_is_error(size)) {
        (void)sver_console_write(sver_cstr("theme-app: window ready\n"));
    }
    if (sver_is_error(sver_control_set(window, SVER_CONTROL_LABEL, LABEL_ID, 12, 10, 296,
                                       24, sver_cstr("Slider: 0")))) {
        sver_exit(1u);
    }
    if (sver_is_error(sver_control_set(window, SVER_CONTROL_SLIDER, SLIDER_ID, 12, 40,
                                       296, 20, sver_cstr("")))) {
        sver_exit(1u);
    }
    if (sver_is_error(sver_control_set_slider(window, SLIDER_ID, 0u, 15u))) {
        sver_exit(1u);
    }
    if (sver_is_error(sver_control_set(window, SVER_CONTROL_BUTTON, GRAY_ID, 12, 76, 88,
                                       28, sver_cstr("Gray")))) {
        sver_exit(1u);
    }
    if (sver_is_error(sver_control_set(window, SVER_CONTROL_BUTTON, RGB_ID, 108, 76, 88,
                                       28, sver_cstr("RGB")))) {
        sver_exit(1u);
    }
    if (sver_is_error(sver_control_set(window, SVER_CONTROL_BUTTON, PREVIEW_ID, 204, 76,
                                       104, 28, sver_cstr("Preview theme")))) {
        sver_exit(1u);
    }

    sver_draw_begin(&draw_list, window);
    sver_draw_fill(&draw_list, 0, 0, WIN_W, WIN_H, sver_gray(15));
    if (sver_draw_submit(&draw_list) != 0u || sver_is_error(sver_window_present(window))) {
        sver_exit(1u);
    }

    uint32_t theme[16] = {2u, 3u, 24u, 20u, 15u, 8u, 12u, 7u,
                          0u, 11u, 0u, 15u, 0u, 0u, 0u, 0u};
    uint32_t level = 0u;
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
            if (record[0] == SVER_EVENT_CHANGE && record[1] == SLIDER_ID) {
                level = record[2] > 15u ? 15u : record[2];
                show_value(window, LABEL_ID, "Slider: ", level);
                changed = 1;
            } else if (record[0] == SVER_EVENT_PRESS && record[1] == GRAY_ID) {
                (void)sver_gray_picker(window, sver_cstr("Gray level"),
                                       sver_cstr("Pick a gray level"), sver_gray(level));
            } else if (record[0] == SVER_EVENT_PRESS && record[1] == RGB_ID) {
                (void)sver_rgb_picker(window, sver_cstr("RGB color"),
                                      sver_cstr("Pick a color"), sver_rgb(255u, 0u, 0u));
            } else if (record[0] == SVER_EVENT_PRESS && record[1] == PREVIEW_ID) {
                (void)sver_theme_preview(theme, sver_cstr(""));
                show_value(window, LABEL_ID, "Slider: ", level);
                changed = 1;
            } else if (record[0] == SVER_EVENT_DIALOG) {
                show_value(window, LABEL_ID, "Chosen: ", record[2]);
                changed = 1;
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

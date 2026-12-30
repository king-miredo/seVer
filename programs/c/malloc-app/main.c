/* C desktop app example: malloc, calloc, realloc and free over the process
   heap. The self test runs on start and prints a console result line. Closing
   the window exits. */

#include "sver.h"

#define WIN_W 380
#define WIN_H 200
#define STATUS_ID 1
#define TEST_ID 2
#define ALLOC_ID 3
#define REALLOC_ID 4
#define FREE_ID 5
#define LOG_ID 6

static sver_draw_list draw_list;
static uint8_t *buffer;
static uint32_t buffer_size;

static void log_line(uint32_t window, const char *text) {
    sver_str line = sver_cstr(text);
    (void)sver_terminal_write(window, LOG_ID, line);
    sver_str label;
    label.ptr = line.ptr;
    label.len = line.len;
    if (label.len > 0u && label.ptr[label.len - 1u] == '\n') {
        label.len--;
    }
    (void)sver_control_set_text(window, STATUS_ID, label);
}

static int self_test(void) {
    uint8_t *a = (uint8_t *)malloc(100u);
    if (a == NULL) {
        return 0;
    }
    for (uint32_t i = 0; i < 100u; i++) {
        a[i] = (uint8_t)(i + 1u);
    }
    uint8_t *b = (uint8_t *)calloc(16u, 16u);
    if (b == NULL) {
        free(a);
        return 0;
    }
    for (uint32_t i = 0; i < 256u; i++) {
        if (b[i] != 0u) {
            free(a);
            free(b);
            return 0;
        }
    }
    uint8_t *grown = (uint8_t *)realloc(a, 300u);
    if (grown == NULL) {
        free(a);
        free(b);
        return 0;
    }
    a = grown;
    for (uint32_t i = 0; i < 100u; i++) {
        if (a[i] != (uint8_t)(i + 1u)) {
            free(a);
            free(b);
            return 0;
        }
    }
    uint8_t *small = (uint8_t *)realloc(a, 50u);
    if (small == NULL) {
        free(a);
        free(b);
        return 0;
    }
    a = small;
    for (uint32_t i = 0; i < 50u; i++) {
        if (a[i] != (uint8_t)(i + 1u)) {
            free(a);
            free(b);
            return 0;
        }
    }
    uint8_t *c = (uint8_t *)malloc(64u);
    if (c == NULL) {
        free(a);
        free(b);
        return 0;
    }
    c[0] = 0x12u;
    c[63] = 0x34u;
    free(a);
    free(b);
    free(c);
    uint8_t *d = (uint8_t *)malloc(128u);
    if (d == NULL) {
        return 0;
    }
    d[0] = 0x56u;
    d[127] = 0x78u;
    int ok = d[0] == 0x56u && d[127] == 0x78u;
    free(d);
    return ok && sver_mem_get_size() > 0u;
}

static void show_result(uint32_t window, int ok) {
    if (ok) {
        (void)sver_console_write(sver_cstr("malloc-app: ok\n"));
        log_line(window, "self test: ok\n");
    } else {
        (void)sver_console_write(sver_cstr("malloc-app: FAIL\n"));
        log_line(window, "self test: FAIL\n");
    }
}

int main(void) {
    uint32_t window = sver_window_create(WIN_W, WIN_H, sver_cstr("C Malloc"));
    if (sver_is_error(window)) {
        sver_exit(1u);
    }
    if (sver_is_error(sver_control_set(window, SVER_CONTROL_LABEL, STATUS_ID, 12, 10, 356, 24,
                                       sver_cstr("Allocator"))) ||
        sver_is_error(sver_control_set(window, SVER_CONTROL_BUTTON, TEST_ID, 12, 42, 84, 28,
                                       sver_cstr("Test"))) ||
        sver_is_error(sver_control_set(window, SVER_CONTROL_BUTTON, ALLOC_ID, 104, 42, 84, 28,
                                       sver_cstr("Alloc 1K"))) ||
        sver_is_error(sver_control_set(window, SVER_CONTROL_BUTTON, REALLOC_ID, 196, 42, 84, 28,
                                       sver_cstr("Realloc 4K"))) ||
        sver_is_error(sver_control_set(window, SVER_CONTROL_BUTTON, FREE_ID, 288, 42, 80, 28,
                                       sver_cstr("Free"))) ||
        sver_is_error(sver_control_set(window, SVER_CONTROL_TERMINAL, LOG_ID, 12, 82, 356, 106,
                                       sver_cstr("Log")))) {
        sver_exit(1u);
    }

    sver_draw_begin(&draw_list, window);
    sver_draw_fill(&draw_list, 0, 0, WIN_W, WIN_H, sver_gray(15));
    if (sver_draw_submit(&draw_list) != 0u || sver_is_error(sver_window_present(window))) {
        sver_exit(1u);
    }

    show_result(window, self_test());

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
                free(buffer);
                sver_exit(0u);
            }
            if (record[0] == SVER_EVENT_PRESS && record[1] == TEST_ID) {
                show_result(window, self_test());
                changed = 1;
            } else if (record[0] == SVER_EVENT_PRESS && record[1] == ALLOC_ID) {
                free(buffer);
                buffer = (uint8_t *)malloc(1024u);
                if (buffer == NULL) {
                    buffer_size = 0u;
                    log_line(window, "malloc(1024) failed\n");
                } else {
                    buffer_size = 1024u;
                    buffer[0] = 0x12u;
                    buffer[buffer_size - 1u] = 0x34u;
                    log_line(window, "malloc(1024) ok\n");
                }
                changed = 1;
            } else if (record[0] == SVER_EVENT_PRESS && record[1] == REALLOC_ID) {
                if (buffer == NULL) {
                    log_line(window, "nothing to realloc\n");
                } else {
                    uint8_t *fresh = (uint8_t *)realloc(buffer, 4096u);
                    if (fresh == NULL) {
                        log_line(window, "realloc(4096) failed\n");
                    } else {
                        buffer = fresh;
                        buffer_size = 4096u;
                        if (buffer[0] != 0x12u || buffer[1023] != 0x34u) {
                            log_line(window, "realloc lost data\n");
                        } else {
                            buffer[buffer_size - 1u] = 0x56u;
                            log_line(window, "realloc(4096) ok\n");
                        }
                    }
                }
                changed = 1;
            } else if (record[0] == SVER_EVENT_PRESS && record[1] == FREE_ID) {
                free(buffer);
                buffer = NULL;
                buffer_size = 0u;
                log_line(window, "freed\n");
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

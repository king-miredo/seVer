/* C desktop app example: grow and shrink the process heap with the memory
   syscalls, then read and write the new memory. Closing the window exits. */

#include "sver.h"

#define WIN_W 380
#define WIN_H 190
#define STATUS_ID 1
#define GROW_ID 2
#define SHRINK_ID 3
#define LOG_ID 4

static sver_draw_list draw_list;

static uint32_t format_u32(uint32_t value, char *out) {
    char digits[10];
    uint32_t count = 0u;
    if (value == 0u) {
        out[0] = '0';
        return 1u;
    }
    while (value > 0u) {
        digits[count] = (char)('0' + value % 10u);
        count++;
        value /= 10u;
    }
    for (uint32_t i = 0; i < count; i++) {
        out[i] = digits[count - 1u - i];
    }
    return count;
}

static void log_value(uint32_t window, const char *prefix, uint32_t value) {
    char line[80];
    uint32_t len = 0u;
    while (prefix[len] != '\0') {
        line[len] = prefix[len];
        len++;
    }
    len += format_u32(value, line + len);
    line[len] = '\n';
    len++;
    sver_str msg;
    msg.ptr = line;
    msg.len = len;
    (void)sver_terminal_write(window, LOG_ID, msg);
    msg.len = len - 1u;
    (void)sver_control_set_text(window, STATUS_ID, msg);
}

static void check_heap(uint32_t window, uint32_t size) {
    if (size == 0u) {
        return;
    }
    volatile uint8_t *heap = (volatile uint8_t *)(uintptr_t)SVER_USER_HEAP_BASE;
    heap[0] = 0x5au;
    heap[size - 1u] = 0xa5u;
    if (heap[0] == 0x5au && heap[size - 1u] == 0xa5u) {
        (void)sver_terminal_write(window, LOG_ID, sver_cstr("memory read/write ok\n"));
    } else {
        (void)sver_terminal_write(window, LOG_ID, sver_cstr("memory check failed\n"));
    }
}

int main(void) {
    uint32_t window = sver_window_create(WIN_W, WIN_H, sver_cstr("C Memory"));
    if (sver_is_error(window)) {
        sver_exit(1u);
    }
    if (sver_is_error(sver_control_set(window, SVER_CONTROL_LABEL, STATUS_ID, 12, 10, 356, 24,
                                       sver_cstr("Heap = 0 bytes"))) ||
        sver_is_error(sver_control_set(window, SVER_CONTROL_BUTTON, GROW_ID, 12, 42, 160, 28,
                                       sver_cstr("Grow 4 KiB"))) ||
        sver_is_error(sver_control_set(window, SVER_CONTROL_BUTTON, SHRINK_ID, 188, 42, 160, 28,
                                       sver_cstr("Shrink to 0"))) ||
        sver_is_error(sver_control_set(window, SVER_CONTROL_TERMINAL, LOG_ID, 12, 82, 356, 96,
                                       sver_cstr("Log")))) {
        sver_exit(1u);
    }

    sver_draw_begin(&draw_list, window);
    sver_draw_fill(&draw_list, 0, 0, WIN_W, WIN_H, sver_gray(15));
    if (sver_draw_submit(&draw_list) != 0u || sver_is_error(sver_window_present(window))) {
        sver_exit(1u);
    }

    uint32_t size = sver_mem_get_size();
    log_value(window, "Heap = ", size);
    uint32_t first = sver_mem_set_size(2u * 4096u);
    if (sver_is_error(first) || first != 8192u) {
        (void)sver_terminal_write(window, LOG_ID, sver_cstr("set 8192 failed\n"));
    } else {
        size = first;
        log_value(window, "Heap = ", size);
        check_heap(window, size);
    }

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
            if (record[0] == SVER_EVENT_PRESS && record[1] == GROW_ID) {
                uint32_t target = size + 4096u;
                if (target > SVER_USER_HEAP_MAX) {
                    (void)sver_terminal_write(window, LOG_ID, sver_cstr("heap limit\n"));
                    changed = 1;
                } else {
                    uint32_t result = sver_mem_set_size(target);
                    if (sver_is_error(result) || result != target) {
                        (void)sver_terminal_write(window, LOG_ID, sver_cstr("grow failed\n"));
                    } else {
                        size = result;
                        log_value(window, "Heap = ", size);
                        check_heap(window, size);
                    }
                    changed = 1;
                }
            } else if (record[0] == SVER_EVENT_PRESS && record[1] == SHRINK_ID) {
                uint32_t result = sver_mem_set_size(0u);
                if (sver_is_error(result) || result != 0u) {
                    (void)sver_terminal_write(window, LOG_ID, sver_cstr("shrink failed\n"));
                } else {
                    size = 0u;
                    log_value(window, "Heap = ", size);
                    (void)sver_terminal_write(window, LOG_ID, sver_cstr("heap freed\n"));
                }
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

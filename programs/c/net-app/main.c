/* C desktop app example: plain TCP through the host network bridge.
   Connects to NET_HOST:NET_PORT on start, sends one line and logs received
   bytes in the terminal. The manifest asks for the network capability, so the
   host shows an Allow/Deny prompt the first time. Closing the window exits. */

#include "sver.h"

#define NET_HOST "127.0.0.1"
#define NET_PORT 7000u
#define NET_GREETING "hello from severnet\n"

#define WIN_W 380
#define WIN_H 220
#define STATUS_ID 1
#define LOG_ID 2
#define RECONNECT_ID 3

static sver_draw_list draw_list;

static void show_status(uint32_t window, sver_str text) {
    (void)sver_control_set_text(window, STATUS_ID, text);
    (void)sver_window_present(window);
}

static void open_socket(uint32_t window, uint32_t *fd) {
    for (;;) {
        uint32_t result = sver_net_open(sver_cstr(NET_HOST), NET_PORT);
        if (result == 0u) {
            /* The host waits for the permission answer. Let the UI run and
               try again. */
            (void)sver_window_wait_event_timeout(window, 50u);
            continue;
        }
        if (sver_is_error(result)) {
            *fd = 0u;
            show_status(window, sver_cstr("Open failed"));
            return;
        }
        *fd = result;
        show_status(window, sver_cstr("Connecting..."));
        return;
    }
}

int main(void) {
    uint32_t window = sver_window_create(WIN_W, WIN_H, sver_cstr("C Net"));
    if (sver_is_error(window)) {
        sver_exit(1u);
    }
    if (sver_is_error(sver_control_set(window, SVER_CONTROL_LABEL, STATUS_ID, 12, 10, 356,
                                       24, sver_cstr("Starting"))) ||
        sver_is_error(sver_control_set(window, SVER_CONTROL_BUTTON, RECONNECT_ID, 12, 42, 120,
                                       28, sver_cstr("Reconnect"))) ||
        sver_is_error(sver_control_set(window, SVER_CONTROL_TERMINAL, LOG_ID, 12, 80, 356,
                                       128, sver_cstr("Log")))) {
        sver_exit(1u);
    }
    (void)sver_terminal_write(window, LOG_ID, sver_cstr("Net test\n"));

    sver_draw_begin(&draw_list, window);
    sver_draw_fill(&draw_list, 0, 0, WIN_W, WIN_H, sver_gray(15));
    if (sver_draw_submit(&draw_list) != 0u || sver_is_error(sver_window_present(window))) {
        sver_exit(1u);
    }

    uint32_t fd = 0u;
    int sent = 0;
    open_socket(window, &fd);
    for (;;) {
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
                if (fd != 0u) {
                    (void)sver_net_close(fd);
                }
                sver_exit(0u);
            }
            if (record[0] == SVER_EVENT_PRESS && record[1] == RECONNECT_ID) {
                if (fd != 0u) {
                    (void)sver_net_close(fd);
                    fd = 0u;
                }
                sent = 0;
                open_socket(window, &fd);
            }
        }
        if (fd != 0u) {
            uint32_t state = sver_net_state(fd);
            if (sver_is_error(state)) {
                (void)sver_net_close(fd);
                fd = 0u;
                show_status(window, sver_cstr("Socket failed"));
            } else if ((state & SVER_NET_ERROR) != 0u) {
                char data[256];
                uint32_t count = sver_net_recv(fd, data, (uint32_t)sizeof(data));
                if (!sver_is_error(count) && count > 0u) {
                    sver_str text;
                    text.ptr = data;
                    text.len = count;
                    (void)sver_terminal_write(window, LOG_ID, text);
                } else {
                    (void)sver_net_close(fd);
                    fd = 0u;
                    show_status(window, sver_cstr("Connection failed"));
                }
            } else {
                if ((state & SVER_NET_OPEN) != 0u && !sent) {
                    uint32_t count =
                        sver_net_send(fd, NET_GREETING, (uint32_t)(sizeof(NET_GREETING) - 1u));
                    if (sver_is_error(count)) {
                        (void)sver_net_close(fd);
                        fd = 0u;
                        show_status(window, sver_cstr("Send failed"));
                    } else if (count > 0u) {
                        sent = 1;
                        show_status(window, sver_cstr("Open, sent hello"));
                    }
                }
                if (fd != 0u) {
                    char data[256];
                    for (;;) {
                        uint32_t count = sver_net_recv(fd, data, (uint32_t)sizeof(data));
                        if (sver_is_error(count)) {
                            (void)sver_net_close(fd);
                            fd = 0u;
                            show_status(window, sver_cstr("Recv failed"));
                            break;
                        }
                        if (count == 0u) {
                            break;
                        }
                        sver_str text;
                        text.ptr = data;
                        text.len = count;
                        (void)sver_terminal_write(window, LOG_ID, text);
                        (void)sver_window_present(window);
                    }
                }
                if (fd != 0u && (state & SVER_NET_EOF) != 0u) {
                    (void)sver_net_close(fd);
                    fd = 0u;
                    show_status(window, sver_cstr("Closed by peer"));
                }
            }
        }
        /* Wait with a timeout so socket state is polled while the app waits
           for window events. Without a timeout network data never arrives. */
        uint32_t waited = sver_window_wait_event_timeout(window, 50u);
        if (sver_is_error(waited)) {
            sver_exit(1u);
        }
    }
}

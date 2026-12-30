/* n_sver.c - Archaic's network on seVer: plain TCP through the host bridge.
   One connection at a time, as upstream. n_read waits at most a short time
   and lets the window run between polls. There is no select() or file
   descriptor: g_fd() returns -1. */

#include "archaic.h"
#include "sver.h"

extern uint32_t sver_archaic_window;

static void ncopy(char *dst, const char *src, int max) {
    int i = 0;
    if (max <= 0) {
        return;
    }
    while (i + 1 < max && src[i] != '\0') {
        dst[i] = src[i];
        i++;
    }
    dst[i] = '\0';
}

static long nclock(void) {
    uint64_t millis = 0u;
    if (sver_is_error(sver_clock_millis(&millis))) {
        return 0L;
    }
    return (long)(uint32_t)millis;
}

/* Sleep up to ms milliseconds, but wake early when a window event is ready
   so the event loop can run. */
static void nwait(long ms) {
    if (ms <= 0) {
        return;
    }
    if (sver_archaic_window != 0u) {
        (void)sver_window_wait_event_timeout(sver_archaic_window, (uint32_t)ms);
        return;
    }
    long start = nclock();
    while (nclock() - start < ms) {
        sver_yield();
    }
}

int n_open(char *host, int port, char *err) {
    uint32_t fd = 0u;
    long start = nclock();

    /* Ask for the socket until the host has an answer, including the
       first-launch permission prompt. Let the window run while we wait. */
    for (;;) {
        uint32_t result = sver_net_open(sver_cstr(host), (uint16_t)port);
        if (result == 0u) {
            if (ui_poll()) {
                ncopy(err, "stopped", 160);
                return -1;
            }
            nwait(50L);
            if (nclock() - start > 20000L) {
                ncopy(err, "no answer", 160);
                return -1;
            }
            continue;
        }
        if (sver_is_error(result)) {
            if (result == SVER_ERR_DENIED) {
                ncopy(err, "permission denied", 160);
            } else if (result == SVER_ERR_NO_SPACE) {
                ncopy(err, "too many sockets", 160);
            } else {
                ncopy(err, "connection refused", 160);
            }
            return -1;
        }
        fd = result;
        break;
    }

    start = nclock();
    for (;;) {
        uint32_t state = sver_net_state(fd);
        if (sver_is_error(state)) {
            (void)sver_net_close(fd);
            ncopy(err, "connection failed", 160);
            return -1;
        }
        if ((state & SVER_NET_ERROR) != 0u) {
            (void)sver_net_close(fd);
            ncopy(err, "connection refused", 160);
            return -1;
        }
        if ((state & SVER_NET_OPEN) != 0u) {
            return (int)fd;
        }
        if (ui_poll()) {
            (void)sver_net_close(fd);
            ncopy(err, "stopped", 160);
            return -1;
        }
        nwait(10L);
        if (nclock() - start > 20000L) {
            (void)sver_net_close(fd);
            ncopy(err, "no answer", 160);
            return -1;
        }
    }
}

/* Up to n bytes. wait 1 waits a short time; wait 0 returns -2 at once.
   Returns the count, -2 nothing yet, 0 end of stream, -1 error. */
int n_read(int h, char *buf, int n, int wait) {
    if (h <= 0 || buf == NULL || n <= 0) {
        return 0;
    }
    long start = nclock();
    for (;;) {
        uint32_t state = sver_net_state((uint32_t)h);
        if (sver_is_error(state)) {
            return -1;
        }
        if ((state & SVER_NET_ERROR) != 0u) {
            uint32_t got = sver_net_recv((uint32_t)h, buf,
                                         (uint32_t)(n > 4096 ? 4096 : n));
            if (!sver_is_error(got) && got > 0u) {
                return (int)got;
            }
            return -1;
        }
        if ((state & (SVER_NET_OPEN | SVER_NET_READABLE)) != 0u) {
            uint32_t want = (uint32_t)(n > 4096 ? 4096 : n);
            uint32_t got = sver_net_recv((uint32_t)h, buf, want);
            if (sver_is_error(got)) {
                return -1;
            }
            if (got > 0u) {
                return (int)got;
            }
            if ((state & SVER_NET_EOF) != 0u) {
                return 0;
            }
        } else if ((state & SVER_NET_EOF) != 0u) {
            return 0;
        }
        if (!wait) {
            return -2;
        }
        if (nclock() - start >= 50L) {
            return -2;
        }
        nwait(10L);
    }
}

int n_write(int h, char *buf, int n) {
    if (h <= 0 || buf == NULL || n < 0) {
        return -1;
    }
    int sent = 0;
    long start = nclock();
    while (sent < n) {
        uint32_t state = sver_net_state((uint32_t)h);
        if (sver_is_error(state) || (state & (SVER_NET_ERROR | SVER_NET_EOF)) != 0u) {
            return -1;
        }
        int left = n - sent;
        uint32_t chunk = (uint32_t)(left > 4096 ? 4096 : left);
        uint32_t result = sver_net_send((uint32_t)h, buf + sent, chunk);
        if (sver_is_error(result)) {
            return -1;
        }
        if (result > 0u) {
            sent += (int)result;
            continue;
        }
        if (ui_poll()) {
            return -1;
        }
        nwait(10L);
        if (nclock() - start > 30000L) {
            return -1;
        }
    }
    return sent;
}

void n_close(int h) {
    if (h > 0) {
        (void)sver_net_close((uint32_t)h);
    }
}

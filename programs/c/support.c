/* seVer C support: halt and the memory routines the compiler may call. */

#include "sver.h"

void sver_halt(int code) {
    *(volatile uint32_t *)SVER_HALT_ADDR = (uint32_t)(code & 0xFF);
    for (;;) {
    }
}

void *memset(void *dst, int value, size_t count) {
    uint8_t *out = (uint8_t *)dst;
    while (count > 0) {
        *out = (uint8_t)value;
        out++;
        count--;
    }
    return dst;
}

void *memcpy(void *dst, const void *src, size_t count) {
    uint8_t *out = (uint8_t *)dst;
    const uint8_t *in = (const uint8_t *)src;
    while (count > 0) {
        *out = *in;
        out++;
        in++;
        count--;
    }
    return dst;
}

void *memmove(void *dst, const void *src, size_t count) {
    uint8_t *out = (uint8_t *)dst;
    const uint8_t *in = (const uint8_t *)src;
    if (out < in) {
        while (count > 0) {
            *out = *in;
            out++;
            in++;
            count--;
        }
    } else if (out > in) {
        out += count;
        in += count;
        while (count > 0) {
            out--;
            in--;
            *out = *in;
            count--;
        }
    }
    return dst;
}

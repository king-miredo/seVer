/* seVer C app support: sver_cstr and the memory routines the compiler may call. */

#include "sver_syscall.h"

size_t strlen(const char *text) {
    size_t len = 0;
    while (text[len] != '\0') {
        len++;
    }
    return len;
}

sver_str sver_cstr(const char *text) {
    sver_str result;
    result.ptr = text;
    result.len = (uint32_t)strlen(text);
    return result;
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

int memcmp(const void *left, const void *right, size_t count) {
    const uint8_t *a = (const uint8_t *)left;
    const uint8_t *b = (const uint8_t *)right;
    while (count > 0) {
        if (*a != *b) {
            return (int)*a - (int)*b;
        }
        a++;
        b++;
        count--;
    }
    return 0;
}

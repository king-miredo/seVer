/* sver_libc.c - the small part of the C library the Archaic core uses:
   printf/sprintf/fprintf, FILE over the seVer file syscalls, getenv and
   time. The heap functions come from ../app/app_support.c. */

#include <stdarg.h>
#include <stdio.h>
#include <time.h>
#include "sver.h"

/* ---- string and memory helpers (the shared runtime has them too, but keep
   this file independent of its declarations) ---- */

static uint32_t sv_len(const char *s) {
    uint32_t n = 0;
    while (s[n] != '\0') {
        n++;
    }
    return n;
}

/* ---- formatted output ---- */

typedef struct {
    char *dst;
    uint32_t max;
    uint32_t len;
} sv_out;

static void out_char(sv_out *out, char ch) {
    if (out->len < out->max) {
        out->dst[out->len] = ch;
    }
    out->len++;
}

static void out_char_n(sv_out *out, char ch, uint32_t count) {
    while (count > 0u) {
        out_char(out, ch);
        count--;
    }
}

static int format_to(char *dst, uint32_t cap, const char *format, va_list ap) {
    sv_out out;
    out.dst = dst;
    out.max = cap > 0u ? cap - 1u : 0u;
    out.len = 0u;

    for (; *format != '\0'; format++) {
        if (*format != '%') {
            out_char(&out, *format);
            continue;
        }
        format++;
        if (*format == '%') {
            out_char(&out, '%');
            continue;
        }
        int left = 0, zero = 0, plus = 0, space = 0;
        for (;;) {
            if (*format == '-') {
                left = 1;
            } else if (*format == '0') {
                zero = 1;
            } else if (*format == '+') {
                plus = 1;
            } else if (*format == ' ') {
                space = 1;
            } else {
                break;
            }
            format++;
        }
        int width = 0;
        if (*format == '*') {
            width = va_arg(ap, int);
            if (width < 0) {
                left = 1;
                width = -width;
            }
            format++;
        } else {
            while (*format >= '0' && *format <= '9') {
                width = width * 10 + (*format - '0');
                format++;
            }
        }
        int prec = -1;
        if (*format == '.') {
            format++;
            prec = 0;
            if (*format == '*') {
                prec = va_arg(ap, int);
                if (prec < 0) {
                    prec = -1;
                }
                format++;
            } else {
                while (*format >= '0' && *format <= '9') {
                    prec = prec * 10 + (*format - '0');
                    format++;
                }
            }
        }
        int is_long = 0;
        while (*format == 'l' || *format == 'h' || *format == 'z') {
            if (*format == 'l') {
                is_long = 1;
            }
            format++;
        }
        char conv = *format;
        if (conv == '\0') {
            break;
        }

        char text[32];
        uint32_t n = 0u;
        char *str = text;
        int numeric = 0;
        char sign = 0;

        if (conv == 'c') {
            text[0] = (char)va_arg(ap, int);
            n = 1u;
        } else if (conv == 's') {
            str = va_arg(ap, char *);
            if (str == NULL) {
                str = "(null)";
            }
            n = sv_len(str);
            if (prec >= 0 && (uint32_t)prec < n) {
                n = (uint32_t)prec;
            }
        } else if (conv == 'd' || conv == 'i' || conv == 'u' || conv == 'x' ||
                   conv == 'X' || conv == 'p') {
            numeric = 1;
            uint32_t value;
            if (conv == 'd' || conv == 'i') {
                long v = is_long ? va_arg(ap, long) : (long)va_arg(ap, int);
                if (v < 0) {
                    sign = '-';
                    value = (uint32_t)(-(v + 1)) + 1u;
                } else {
                    sign = plus ? '+' : (space ? ' ' : 0);
                    value = (uint32_t)v;
                }
            } else if (conv == 'p') {
                value = (uint32_t)(uintptr_t)va_arg(ap, void *);
            } else if (is_long) {
                value = va_arg(ap, unsigned long);
            } else {
                value = va_arg(ap, unsigned int);
            }
            unsigned base = 10u;
            if (conv == 'x' || conv == 'X' || conv == 'p') {
                base = 16u;
            }
            char tmp[16];
            uint32_t digits = 0u;
            if (value == 0u) {
                tmp[digits++] = '0';
            } else {
                static const char lower[] = "0123456789abcdef";
                static const char upper[] = "0123456789ABCDEF";
                const char *set = conv == 'X' ? upper : lower;
                while (value != 0u) {
                    tmp[digits++] = set[value % base];
                    value /= base;
                }
            }
            while (prec >= 0 && digits < (uint32_t)prec) {
                tmp[digits++] = '0';
            }
            while (digits > 0u) {
                text[n++] = tmp[--digits];
            }
        } else {
            out_char(&out, conv);
            continue;
        }

        uint32_t total = n + (sign != 0 ? 1u : 0u);
        char pad = (zero && !left && numeric && prec < 0) ? '0' : ' ';
        uint32_t fill = width > 0 && (uint32_t)width > total ? (uint32_t)width - total : 0u;
        if (!left) {
            if (pad == '0' && sign != 0) {
                out_char(&out, sign);
                sign = 0;
            }
            out_char_n(&out, pad, fill);
        }
        if (sign != 0) {
            out_char(&out, sign);
        }
        for (uint32_t i = 0u; i < n; i++) {
            out_char(&out, str[i]);
        }
        if (left) {
            out_char_n(&out, ' ', fill);
        }
    }
    out.dst[out.len < out.max ? out.len : out.max] = '\0';
    return (int)out.len;
}

/* ---- FILE and the console ---- */

#define SV_FILE_CONSOLE 1
#define SV_FILE_INPUT   2
#define SV_FILE_DISK    3

struct sv_file {
    uint32_t fd;
    int kind;
};

static struct sv_file sv_stdin = {0u, SV_FILE_INPUT};
static struct sv_file sv_stdout = {0u, SV_FILE_CONSOLE};
static struct sv_file sv_stderr = {0u, SV_FILE_CONSOLE};

FILE *stdin = &sv_stdin;
FILE *stdout = &sv_stdout;
FILE *stderr = &sv_stderr;

static char sv_print_buf[4096];

static void console_write(const char *data, uint32_t len) {
    sver_str text;
    text.ptr = data;
    text.len = len;
    (void)sver_console_write(text);
}

int printf(const char *format, ...) {
    va_list ap;
    va_start(ap, format);
    int n = format_to(sv_print_buf, (uint32_t)sizeof(sv_print_buf), format, ap);
    va_end(ap);
    if (n > 0) {
        uint32_t len = (uint32_t)n;
        if (len >= (uint32_t)sizeof(sv_print_buf)) {
            len = (uint32_t)sizeof(sv_print_buf) - 1u;
        }
        console_write(sv_print_buf, len);
    }
    return n;
}

int fprintf(FILE *file, const char *format, ...) {
    va_list ap;
    va_start(ap, format);
    int n = format_to(sv_print_buf, (uint32_t)sizeof(sv_print_buf), format, ap);
    va_end(ap);
    if (file == NULL) {
        return n;
    }
    uint32_t len = n > 0 ? (uint32_t)n : 0u;
    if (len >= (uint32_t)sizeof(sv_print_buf)) {
        len = (uint32_t)sizeof(sv_print_buf) - 1u;
    }
    if (file->kind == SV_FILE_CONSOLE) {
        console_write(sv_print_buf, len);
    } else if (file->kind == SV_FILE_DISK) {
        (void)fwrite(sv_print_buf, 1u, len, file);
    }
    return n;
}

int sprintf(char *out, const char *format, ...) {
    va_list ap;
    va_start(ap, format);
    int n = format_to(out, 4096u, format, ap);
    va_end(ap);
    return n;
}

FILE *fopen(const char *path, const char *mode) {
    uint32_t write = 0u;
    if (mode != NULL && (mode[0] == 'w' || mode[0] == 'a')) {
        write = 1u;
    }
    uint32_t fd = sver_file_open(sver_cstr(path), write);
    if (sver_is_error(fd)) {
        return NULL;
    }
    struct sv_file *file = (struct sv_file *)malloc(sizeof(struct sv_file));
    if (file == NULL) {
        (void)sver_file_close(fd);
        return NULL;
    }
    file->fd = fd;
    file->kind = SV_FILE_DISK;
    return file;
}

int getc(FILE *file) {
    if (file == NULL || file->kind != SV_FILE_DISK) {
        return EOF;
    }
    unsigned char ch = 0u;
    uint32_t got = sver_file_read(file->fd, &ch, 1u);
    if (sver_is_error(got) || got == 0u) {
        return EOF;
    }
    return (int)ch;
}

int putc(int ch, FILE *file) {
    if (file == NULL) {
        return EOF;
    }
    unsigned char byte = (unsigned char)ch;
    if (file->kind == SV_FILE_CONSOLE) {
        console_write((const char *)&byte, 1u);
        return (int)byte;
    }
    if (file->kind != SV_FILE_DISK) {
        return EOF;
    }
    uint32_t wrote = sver_file_write(file->fd, &byte, 1u);
    if (sver_is_error(wrote) || wrote != 1u) {
        return EOF;
    }
    return (int)byte;
}

size_t fwrite(const void *ptr, size_t size, size_t count, FILE *file) {
    if (file == NULL || size == 0u || count == 0u) {
        return 0u;
    }
    size_t total = size * count;
    const char *data = (const char *)ptr;
    if (file->kind == SV_FILE_CONSOLE) {
        console_write(data, (uint32_t)total);
        return count;
    }
    if (file->kind != SV_FILE_DISK) {
        return 0u;
    }
    size_t done = 0u;
    while (done < total) {
        uint32_t chunk = (uint32_t)(total - done);
        if (chunk > 2048u) {
            chunk = 2048u;
        }
        uint32_t wrote = sver_file_write(file->fd, data + done, chunk);
        if (sver_is_error(wrote) || wrote == 0u) {
            break;
        }
        done += wrote;
    }
    return done / size;
}

int fflush(FILE *file) {
    (void)file;
    return 0;
}

int fclose(FILE *file) {
    if (file == NULL) {
        return EOF;
    }
    if (file->kind == SV_FILE_DISK) {
        uint32_t result = sver_file_close(file->fd);
        free(file);
        return sver_is_error(result) ? EOF : 0;
    }
    return 0;
}

/* ---- the few stdlib and time calls ---- */

char *getenv(const char *name) {
    (void)name;
    return NULL;
}

int atoi(const char *text) {
    int value = 0;
    int neg = 0;
    while (*text == ' ' || *text == '\t') {
        text++;
    }
    if (*text == '-') {
        neg = 1;
        text++;
    } else if (*text == '+') {
        text++;
    }
    while (*text >= '0' && *text <= '9') {
        value = value * 10 + (*text - '0');
        text++;
    }
    return neg ? -value : value;
}

long atol(const char *text) {
    return (long)atoi(text);
}

time_t time(time_t *out) {
    uint64_t millis = 0u;
    (void)sver_clock_millis(&millis);
    time_t seconds = (time_t)((uint32_t)millis / 1000u);
    if (out != NULL) {
        *out = seconds;
    }
    return seconds;
}

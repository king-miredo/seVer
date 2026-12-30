/* g_sver.c - Archaic's display on seVer: one resizable window, draw lists,
   the 6x13 font as mask blits, and the screen mode colors. The core still
   draws in its own 0 white / 1 black colors and its own scroll bar. */

#include "archaic.h"
#include "font6x13.h"
#include "sver.h"

/* Window handle, also used as the draw target surface. n_sver.c waits on it
   between network polls. */
uint32_t sver_archaic_window;

int g_bar = 1;

static int win_w, win_h;
static int screen_mode = SVER_DISPLAY_MODE_GRAY;
static uint32_t mouse_prev;
static int mouse_x = -1, mouse_y = -1;

/* ---- draw list buffer ---- */

#define GL_WORDS      4096u
#define GL_BYTES      (GL_WORDS * 4u)
#define GL_DATA_BASE  1024u
#define GL_OP_MAX     (GL_DATA_BASE / 4u)
#define GL_MAX_MASK   12000u
#define GL_MAX_PIX    12000u

static uint32_t gl[GL_WORDS];
static uint32_t gl_ops;
static uint32_t gl_data;

static void gl_reset(void) {
    gl[0] = 0x4c445653u; /* SVDL */
    gl[1] = 1u;
    gl[2] = sver_archaic_window;
    gl[3] = 0u;
    gl_ops = 4u;
    gl_data = 0u;
}

static void gl_submit(void) {
    if (gl_ops == 4u && gl_data == 0u) {
        return;
    }
    if (gl_ops + 2u <= GL_OP_MAX) {
        gl[gl_ops++] = 7u; /* END */
        gl[gl_ops++] = 2u;
    }
    uint32_t bytes = GL_DATA_BASE + ((gl_data + 3u) & ~3u);
    (void)sver_syscall(SVER_SYSCALL_DRAW_SUBMIT, (uint32_t)(uintptr_t)gl, bytes, 0u, 0u);
    gl_reset();
}

static int gl_room(uint32_t words, uint32_t bytes) {
    uint32_t data_start = GL_DATA_BASE + ((gl_data + 3u) & ~3u);
    /* Keep two words for the END op so every submitted list is complete. */
    return gl_ops + words + 2u <= GL_OP_MAX && data_start + bytes <= GL_BYTES;
}

static int gl_ensure(uint32_t words, uint32_t bytes) {
    if (!gl_room(words, bytes)) {
        gl_submit();
    }
    return gl_room(words, bytes);
}

static uint32_t gl_data_offset(void) {
    gl_data = (gl_data + 3u) & ~3u;
    return GL_DATA_BASE + gl_data;
}

static void push_word(uint32_t word) {
    gl[gl_ops++] = word;
}

static int is_color(void) {
    return screen_mode == SVER_DISPLAY_MODE_COLOR;
}

static uint32_t white_color(void) {
    return is_color() ? sver_rgb(255u, 255u, 255u) : sver_gray(15u);
}

static uint32_t black_color(void) {
    return is_color() ? sver_rgb(0u, 0u, 0u) : sver_gray(0u);
}

static void push_fill(int x, int y, int w, int h, uint32_t color) {
    push_word(1u); /* FILL */
    push_word(7u);
    push_word((uint32_t)x);
    push_word((uint32_t)y);
    push_word((uint32_t)w);
    push_word((uint32_t)h);
    push_word(color);
}

static void push_mask(uint32_t offset, int x, int y, int w, int h, uint32_t color) {
    push_word(3u); /* MASK_BLIT */
    push_word(9u);
    push_word((uint32_t)x);
    push_word((uint32_t)y);
    push_word((uint32_t)w);
    push_word((uint32_t)h);
    push_word(color);
    push_word(offset);
    push_word(1u); /* scale */
}

static void push_image(uint32_t offset, int x, int y, int w, int h, uint32_t format) {
    push_word(6u); /* IMAGE_BLIT */
    push_word(9u);
    push_word((uint32_t)x);
    push_word((uint32_t)y);
    push_word((uint32_t)w);
    push_word((uint32_t)h);
    push_word(offset);
    push_word(format);
    push_word(1u); /* scale */
}

static void emit_fill(int x, int y, int w, int h, uint32_t color) {
    if (w <= 0 || h <= 0) {
        return;
    }
    if (!gl_ensure(7u, 0u)) {
        return;
    }
    push_fill(x, y, w, h, color);
}

static void emit_invert(int x, int y, int w, int h) {
    if (w <= 0 || h <= 0) {
        return;
    }
    if (!gl_ensure(6u, 0u)) {
        return;
    }
    push_word(8u); /* INVERT */
    push_word(6u);
    push_word((uint32_t)x);
    push_word((uint32_t)y);
    push_word((uint32_t)w);
    push_word((uint32_t)h);
}

/* Pack w pixels of a 1-bit row (high bit leftmost in src) as an LSB-first
   mask row for MASK_BLIT. */
static void pack_bits(const unsigned char *src, int bpl, int w, int rows, unsigned char *dst) {
    int obpl = (w + 7) / 8;
    for (int r = 0; r < rows; r++) {
        unsigned char *out = dst + r * obpl;
        for (int i = 0; i < obpl; i++) {
            out[i] = 0u;
        }
        const unsigned char *in = src + r * bpl;
        for (int c = 0; c < w; c++) {
            if ((in[c >> 3] & (0x80u >> (c & 7))) != 0u) {
                out[c >> 3] |= (unsigned char)(1u << (c & 7));
            }
        }
    }
}

/* ---- display calls ---- */

void g_sbar(long pos, long max, long vis) {
    (void)pos;
    (void)max;
    (void)vis;
}

int g_open(char *geom, int *w, int *h) {
    (void)geom;
    int gw = 632;
    int gh = 320;
    uint32_t handle = sver_window_create_resizable((uint16_t)gw, (uint16_t)gh, 300u, 180u,
                                                   sver_cstr("Archaic"));
    if (sver_is_error(handle)) {
        return -1;
    }
    sver_archaic_window = handle;
    uint32_t mode = sver_display_get_mode();
    screen_mode = (mode == SVER_DISPLAY_MODE_COLOR) ? SVER_DISPLAY_MODE_COLOR
                                                     : SVER_DISPLAY_MODE_GRAY;
    uint32_t size = sver_window_get_size(handle);
    if (!sver_is_error(size)) {
        gw = (int)(size & 0xffffu);
        gh = (int)(size >> 16);
    }
    win_w = gw;
    win_h = gh;
    mouse_prev = 0u;
    mouse_x = -1;
    mouse_y = -1;
    gl_reset();
    *w = win_w;
    *h = win_h;
    return 0;
}

void g_close(void) {
    gl_submit();
    if (sver_archaic_window != 0u) {
        (void)sver_window_present(sver_archaic_window);
    }
}

void g_title(char *s) {
    char title[32];
    int i = 0;
    while (i < 31 && s[i] != '\0') {
        title[i] = s[i];
        i++;
    }
    title[i] = '\0';
    (void)sver_window_set_title(sver_archaic_window, sver_cstr(title));
}

void g_fill(int x, int y, int w, int h, int c) {
    emit_fill(x, y, w, h, c ? black_color() : white_color());
}

void g_invert(int x, int y, int w, int h) {
    emit_invert(x, y, w, h);
}

void g_text(int x, int y, char *s, int n, int inv) {
    if (s == NULL || n <= 0) {
        return;
    }
    /* 13 rows of 1-bit glyphs for one character is about 13 bytes. Keep a
       chunk well inside the staging buffer. */
    int max_chars = (int)(GL_MAX_MASK * 8u / (13u * 6u));
    uint32_t bg = inv ? black_color() : white_color();
    uint32_t fg = inv ? white_color() : black_color();
    while (n > 0) {
        int cnt = n > max_chars ? max_chars : n;
        int width = cnt * 6;
        int obpl = (width + 7) / 8;
        uint32_t bytes = (uint32_t)(obpl * 13);
        if (!gl_ensure(16u, bytes)) {
            return;
        }
        push_fill(x, y, width, 13, bg);
        uint32_t offset = gl_data_offset();
        unsigned char *dst = (unsigned char *)gl + offset;
        for (int r = 0; r < 13; r++) {
            unsigned char *out = dst + r * obpl;
            for (int i = 0; i < obpl; i++) {
                out[i] = 0u;
            }
            for (int i = 0; i < cnt; i++) {
                unsigned char ch = (unsigned char)s[i];
                unsigned char glyph = font6x13[ch][r];
                for (int k = 0; k < 6; k++) {
                    if ((glyph & (0x80u >> k)) != 0u) {
                        int bit = i * 6 + k;
                        out[bit >> 3] |= (unsigned char)(1u << (bit & 7));
                    }
                }
            }
        }
        gl_data += bytes;
        push_mask(offset, x, y, width, 13, fg);
        x += width;
        s += cnt;
        n -= cnt;
    }
}

int g_textw(char *s, int n) {
    (void)s;
    return n * 6;
}

void g_font(int *height, int *base) {
    *height = 13;
    *base = 11;
}

void g_bits(int x, int y, int w, int h, unsigned char *bits, int bpl) {
    if (w <= 0 || h <= 0 || bits == NULL || bpl <= 0) {
        return;
    }
    int obpl = (w + 7) / 8;
    int rows_per = (int)(GL_MAX_MASK / (uint32_t)obpl);
    if (rows_per < 1) {
        rows_per = 1;
    }
    for (int r0 = 0; r0 < h; r0 += rows_per) {
        int rows = h - r0;
        if (rows > rows_per) {
            rows = rows_per;
        }
        uint32_t bytes = (uint32_t)(obpl * rows);
        if (!gl_ensure(16u, bytes)) {
            return;
        }
        push_fill(x, y + r0, w, rows, white_color());
        uint32_t offset = gl_data_offset();
        pack_bits(bits + r0 * bpl, bpl, w, rows, (unsigned char *)gl + offset);
        gl_data += bytes;
        push_mask(offset, x, y + r0, w, rows, black_color());
    }
}

long g_colors(void) {
    /* Gray mode shows the 16-tone ramp, so WRP may send color pictures.
       Color mode takes RGB32 pixels. */
    return is_color() ? (1L << 24) : 16L;
}

static uint8_t gray_level(unsigned char r, unsigned char g, unsigned char b) {
    uint32_t lum = 77u * (uint32_t)r + 150u * (uint32_t)g + 29u * (uint32_t)b;
    uint32_t level = (lum * 15u + 32640u) / 65280u;
    if (level > 15u) {
        level = 15u;
    }
    return (uint8_t)level;
}

long g_ms(void) {
    uint64_t millis = 0u;
    if (sver_is_error(sver_clock_millis(&millis))) {
        return -1L;
    }
    return (long)(uint32_t)millis;
}

void g_pix(int x, int y, int w, int h, unsigned char *pix, int bpl, unsigned char *pal) {
    if (w <= 0 || h <= 0 || pix == NULL || pal == NULL || bpl <= 0) {
        return;
    }
    if (is_color()) {
        uint32_t row_bytes = (uint32_t)w * 4u;
        int rows_per = (int)(GL_MAX_PIX / row_bytes);
        if (rows_per < 1) {
            rows_per = 1;
        }
        for (int r0 = 0; r0 < h; r0 += rows_per) {
            int rows = h - r0;
            if (rows > rows_per) {
                rows = rows_per;
            }
            uint32_t bytes = row_bytes * (uint32_t)rows;
            if (!gl_ensure(9u, bytes)) {
                return;
            }
            uint32_t offset = gl_data_offset();
            unsigned char *dst = (unsigned char *)gl + offset;
            for (int r = 0; r < rows; r++) {
                const unsigned char *src = pix + (r0 + r) * bpl;
                for (int c = 0; c < w; c++) {
                    unsigned char idx = src[c];
                    dst[0] = pal[3 * idx + 2u];
                    dst[1] = pal[3 * idx + 1u];
                    dst[2] = pal[3 * idx];
                    dst[3] = 0u;
                    dst += 4;
                }
            }
            gl_data += bytes;
            push_image(offset, x, y + r0, w, rows, SVER_IMAGE_RGB32);
        }
        return;
    }

    uint32_t row_bytes = (uint32_t)((w + 1) / 2);
    int rows_per = (int)(GL_MAX_PIX / row_bytes);
    if (rows_per < 1) {
        rows_per = 1;
    }
    for (int r0 = 0; r0 < h; r0 += rows_per) {
        int rows = h - r0;
        if (rows > rows_per) {
            rows = rows_per;
        }
        uint32_t bytes = row_bytes * (uint32_t)rows;
        if (!gl_ensure(9u, bytes)) {
            return;
        }
        uint32_t offset = gl_data_offset();
        unsigned char *dst = (unsigned char *)gl + offset;
        for (int r = 0; r < rows; r++) {
            const unsigned char *src = pix + (r0 + r) * bpl;
            for (int c = 0; c < w; c += 2) {
                unsigned char i0 = src[c];
                uint8_t level0 = gray_level(pal[3 * i0], pal[3 * i0 + 1u], pal[3 * i0 + 2u]);
                uint8_t level1 = 0u;
                if (c + 1 < w) {
                    unsigned char i1 = src[c + 1];
                    level1 = gray_level(pal[3 * i1], pal[3 * i1 + 1u], pal[3 * i1 + 2u]);
                }
                *dst++ = (unsigned char)(level0 | (uint8_t)(level1 << 4));
            }
        }
        gl_data += bytes;
        push_image(offset, x, y + r0, w, rows, SVER_IMAGE_GRAY4);
    }
}

int g_copy(int x, int y, int w, int h, int dy) {
    if (w <= 0 || h <= 0) {
        return 0;
    }
    if (!gl_ensure(9u, 0u)) {
        return 0;
    }
    push_word(2u); /* COPY */
    push_word(9u);
    push_word((uint32_t)x);
    push_word((uint32_t)(y + dy));
    push_word((uint32_t)w);
    push_word((uint32_t)h);
    push_word(sver_archaic_window);
    push_word((uint32_t)x);
    push_word((uint32_t)y);
    return 1;
}

void g_flush(void) {
    gl_submit();
    (void)sver_window_present(sver_archaic_window);
}

int g_fd(void) {
    return -1;
}

static int map_key(uint32_t word, Event *e) {
    uint32_t flags = sver_key_flags(word);
    if ((flags & SVER_KEY_RELEASED) != 0u) {
        return 0;
    }
    uint32_t code = sver_key_code(word);
    uint32_t ch = sver_key_char(word);
    e->x = 0;
    e->y = 0;
    e->w = 0;
    e->h = 0;
    if (code == 0u) {
        if ((flags & SVER_KEY_CTRL) != 0u) {
            if (ch >= 'A' && ch <= 'Z') {
                ch = ch - 'A' + 1u;
            } else if (ch >= 'a' && ch <= 'z') {
                ch = ch - 'a' + 1u;
            }
        }
        if (ch > 255u) {
            ch = '?';
        }
        e->type = E_KEY;
        e->key = (int)ch;
        return 1;
    }
    switch (code) {
    case SVER_KEY_UP:
        e->type = E_SCROLL;
        e->y = -1;
        e->key = S_STEP;
        return 1;
    case SVER_KEY_DOWN:
        e->type = E_SCROLL;
        e->y = 1;
        e->key = S_STEP;
        return 1;
    case SVER_KEY_PAGE_UP:
        e->type = E_SCROLL;
        e->y = -1;
        e->key = S_PAGE;
        return 1;
    case SVER_KEY_PAGE_DOWN:
        e->type = E_SCROLL;
        e->y = 1;
        e->key = S_PAGE;
        return 1;
    case SVER_KEY_ENTER:
        e->type = E_KEY;
        e->key = '\r';
        return 1;
    case SVER_KEY_BACKSPACE:
        e->type = E_KEY;
        e->key = '\b';
        return 1;
    case SVER_KEY_TAB:
        e->type = E_KEY;
        e->key = '\t';
        return 1;
    case SVER_KEY_ESCAPE:
        e->type = E_KEY;
        e->key = 27;
        return 1;
    case SVER_KEY_DELETE:
        e->type = E_KEY;
        e->key = 127;
        return 1;
    default:
        return 0;
    }
}

static int map_mouse(const uint32_t rec[4], Event *e) {
    int x = (int)rec[1];
    int y = (int)rec[2];
    uint32_t buttons = rec[3] & 7u;
    uint32_t changed = buttons ^ mouse_prev;
    if ((changed & buttons) != 0u) {
        uint32_t pressed = changed & buttons;
        mouse_prev = buttons;
        mouse_x = x;
        mouse_y = y;
        e->type = E_DOWN;
        e->x = x;
        e->y = y;
        e->key = (pressed & SVER_MOUSE_LEFT) ? 1 : ((pressed & SVER_MOUSE_MIDDLE) ? 2 : 3);
        return 1;
    }
    if ((changed & mouse_prev) != 0u) {
        uint32_t released = changed & mouse_prev;
        mouse_prev = buttons;
        mouse_x = x;
        mouse_y = y;
        e->type = E_UP;
        e->x = x;
        e->y = y;
        e->key = (released & SVER_MOUSE_LEFT) ? 1 : ((released & SVER_MOUSE_MIDDLE) ? 2 : 3);
        return 1;
    }
    int moved = x != mouse_x || y != mouse_y;
    mouse_prev = buttons;
    mouse_x = x;
    mouse_y = y;
    if (buttons != 0u && moved) {
        e->type = E_MOVE;
        e->x = x;
        e->y = y;
        e->key = 0;
        return 1;
    }
    return 0;
}

/* wait: 0 don't wait, 1 wait for an event, 2 wait at most about 1/10 s. */
int g_event(Event *e, int wait) {
    uint32_t rec[4];
    for (;;) {
        uint32_t got = sver_window_get_event(sver_archaic_window, rec);
        if (sver_is_error(got)) {
            e->type = E_QUIT;
            return 1;
        }
        if (got == 0u) {
            if (wait == 0) {
                return 0;
            }
            if (wait == 2) {
                uint32_t result = sver_window_wait_event_timeout(sver_archaic_window, 100u);
                if (sver_is_error(result)) {
                    e->type = E_QUIT;
                    return 1;
                }
                if (result != 0u) {
                    return 0;
                }
            } else {
                if (sver_is_error(sver_window_wait_event(sver_archaic_window))) {
                    e->type = E_QUIT;
                    return 1;
                }
            }
            continue;
        }
        switch (rec[0]) {
        case SVER_EVENT_CLOSE:
            e->type = E_QUIT;
            return 1;
        case SVER_EVENT_RESIZE:
            win_w = (int)rec[1];
            win_h = (int)rec[2];
            e->type = E_SIZE;
            e->w = win_w;
            e->h = win_h;
            return 1;
        case SVER_EVENT_KEY:
            if (map_key(rec[1], e)) {
                return 1;
            }
            break;
        case SVER_EVENT_MOUSE:
            if (map_mouse(rec, e)) {
                return 1;
            }
            break;
        case SVER_EVENT_WHEEL: {
            int delta = (int)rec[3];
            if (delta != 0) {
                e->type = E_SCROLL;
                e->x = 0;
                e->y = -delta;
                e->w = 0;
                e->h = 0;
                e->key = S_STEP;
                return 1;
            }
            break;
        }
        default:
            break;
        }
    }
}

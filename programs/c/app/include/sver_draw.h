/* seVer draw list builder for C desktop apps. */
#ifndef SVER_DRAW_H
#define SVER_DRAW_H

#include "sver_syscall.h"

/* List buffer: the first 4 KiB hold the header and ops, the rest text and
   image data. The buffer comes from the app's own memory. */
#define SVER_LIST_WORDS     2048u
#define SVER_LIST_DATA_BASE 4096u

/* Draw list format constants. */
#define SVER_DRAW_MAGIC   0x4c445653u /* ASCII "SVDL" */
#define SVER_DRAW_VERSION 1u
#define SVER_DRAW_OP_END  7u
#define SVER_DRAW_OP_FILL 1u
#define SVER_DRAW_OP_COPY 2u
#define SVER_DRAW_OP_TEXT 4u
#define SVER_DRAW_OP_LINE 5u
#define SVER_DRAW_OP_INVERT 8u

/* Image source formats for sver_draw_image. */
#define SVER_IMAGE_GRAY4 0u
#define SVER_IMAGE_RGB32 1u

/* A gray-ramp color: level 0 (dark) to 15 (bright). */
static inline uint32_t sver_gray(uint32_t level) {
    return level & 0x0fu;
}

/* A direct RGB color as a draw list color word. */
static inline uint32_t sver_rgb(uint32_t red, uint32_t green, uint32_t blue) {
    return 0x80000000u | ((red & 0xffu) << 16) | ((green & 0xffu) << 8) | (blue & 0xffu);
}

typedef struct {
    uint32_t words[SVER_LIST_WORDS];
    uint32_t word_count;
    uint32_t data_len;
} sver_draw_list;

static inline void sver_draw_push(sver_draw_list *list, uint32_t word) {
    if (list->word_count < SVER_LIST_WORDS) {
        list->words[list->word_count] = word;
        list->word_count++;
    }
}

static inline void sver_draw_push_op(sver_draw_list *list, uint32_t opcode,
                                     const uint32_t *fields, uint32_t count) {
    if (list->word_count + 2u + count > SVER_LIST_DATA_BASE / 4u) {
        return;
    }
    sver_draw_push(list, opcode);
    sver_draw_push(list, count + 2u);
    for (uint32_t i = 0; i < count; i++) {
        sver_draw_push(list, fields[i]);
    }
}

static inline uint32_t sver_draw_push_data(sver_draw_list *list, const void *bytes,
                                           uint32_t len) {
    uint8_t *base = (uint8_t *)list->words;
    list->data_len = (list->data_len + 3u) & ~3u;
    uint32_t offset = SVER_LIST_DATA_BASE + list->data_len;
    const uint8_t *src = (const uint8_t *)bytes;
    for (uint32_t i = 0; i < len; i++) {
        if (offset + i < sizeof(list->words)) {
            base[offset + i] = src[i];
        }
    }
    list->data_len += len;
    return offset;
}

/* Start a new list for the target window surface. */
static inline void sver_draw_begin(sver_draw_list *list, uint32_t target) {
    list->word_count = 0u;
    list->data_len = 0u;
    sver_draw_push(list, SVER_DRAW_MAGIC);
    sver_draw_push(list, SVER_DRAW_VERSION);
    sver_draw_push(list, target);
    sver_draw_push(list, 0u);
}

/* Add one clip rectangle. Call right after sver_draw_begin, before draw ops. */
static inline void sver_draw_clip(sver_draw_list *list, int32_t x, int32_t y,
                                  uint32_t width, uint32_t height) {
    uint32_t count = list->words[3];
    if (count >= 64u || list->word_count != 4u + 4u * count) {
        return;
    }
    sver_draw_push(list, (uint32_t)x);
    sver_draw_push(list, (uint32_t)y);
    sver_draw_push(list, width);
    sver_draw_push(list, height);
    list->words[3] = count + 1u;
}

/* Fill a rectangle with one color. */
static inline void sver_draw_fill(sver_draw_list *list, int32_t x, int32_t y,
                                  uint32_t width, uint32_t height, uint32_t color) {
    uint32_t fields[5] = {(uint32_t)x, (uint32_t)y, width, height, color};
    sver_draw_push_op(list, SVER_DRAW_OP_FILL, fields, 5u);
}

/* Draw a 1-pixel line with both endpoints included. */
static inline void sver_draw_line(sver_draw_list *list, int32_t x0, int32_t y0,
                                  int32_t x1, int32_t y1, uint32_t color) {
    uint32_t fields[5] = {(uint32_t)x0, (uint32_t)y0, (uint32_t)x1, (uint32_t)y1, color};
    sver_draw_push_op(list, SVER_DRAW_OP_LINE, fields, 5u);
}

/* Invert each pixel in the rectangle: gray levels flip 0..15, colors XOR
   0x00FFFFFF. Clips and surface bounds apply. */
static inline void sver_draw_invert(sver_draw_list *list, int32_t x, int32_t y,
                                    uint32_t width, uint32_t height) {
    uint32_t fields[4] = {(uint32_t)x, (uint32_t)y, width, height};
    sver_draw_push_op(list, SVER_DRAW_OP_INVERT, fields, 4u);
}

/* Draw UTF-8 text. A narrow glyph is 8x16 pixels and a wide glyph is 16x16. */
static inline void sver_draw_text(sver_draw_list *list, int32_t x, int32_t y,
                                  uint32_t color, sver_str text, uint32_t scale) {
    if (text.len == 0u) {
        return;
    }
    uint32_t offset = sver_draw_push_data(list, text.ptr, text.len);
    uint32_t fields[6] = {(uint32_t)x, (uint32_t)y, color, offset, text.len, scale};
    sver_draw_push_op(list, SVER_DRAW_OP_TEXT, fields, 6u);
}

/* Copy opaque pixels from one surface to another, or within one surface. */
static inline void sver_draw_copy(sver_draw_list *list, int32_t dst_x, int32_t dst_y,
                                  uint32_t width, uint32_t height, uint32_t src_surface,
                                  int32_t src_x, int32_t src_y) {
    uint32_t fields[7] = {(uint32_t)dst_x, (uint32_t)dst_y, width, height,
                          src_surface, (uint32_t)src_x, (uint32_t)src_y};
    sver_draw_push_op(list, SVER_DRAW_OP_COPY, fields, 7u);
}

/* Submit the list to the kernel. Returns the draw status: 0 is OK. */
static inline uint32_t sver_draw_submit(sver_draw_list *list) {
    sver_draw_push(list, SVER_DRAW_OP_END);
    sver_draw_push(list, 2u);
    uint32_t bytes = SVER_LIST_DATA_BASE + ((list->data_len + 3u) & ~3u);
    return sver_syscall(SVER_SYSCALL_DRAW_SUBMIT, (uint32_t)(uintptr_t)list->words,
                        bytes, 0u, 0u);
}

#endif

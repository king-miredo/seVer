/* seVer C header: device addresses and small helpers. */
#ifndef SVER_H
#define SVER_H

#include <stddef.h>
#include <stdint.h>

#define SVER_RAM_BASE          0x80000000u
#define SVER_CONSOLE_ADDR      0x10000000u
#define SVER_HALT_ADDR         0x10000004u
#define SVER_DISPLAY_BASE      0x10000100u
#define SVER_DISPLAY_WIDTH     (SVER_DISPLAY_BASE + 0u)
#define SVER_DISPLAY_HEIGHT    (SVER_DISPLAY_BASE + 4u)
#define SVER_DISPLAY_PRESENT   (SVER_DISPLAY_BASE + 8u)
#define SVER_DISPLAY_MODE      (SVER_DISPLAY_BASE + 12u)
#define SVER_DISPLAY_RAMP      (SVER_DISPLAY_BASE + 16u)
#define SVER_DISPLAY_RAMP_ENTRIES 16u
#define SVER_DISPLAY_MODE_GRAY  0u
#define SVER_DISPLAY_MODE_COLOR 1u
#define SVER_FRAMEBUFFER_BASE  0x20000000u
#define SVER_TIMER_BASE        0x10000200u
#define SVER_TIMER_MTIME_LO    (SVER_TIMER_BASE + 0u)
#define SVER_TIMER_MTIME_HI    (SVER_TIMER_BASE + 4u)
#define SVER_TIMER_MTIMECMP_LO (SVER_TIMER_BASE + 8u)
#define SVER_TIMER_MTIMECMP_HI (SVER_TIMER_BASE + 12u)

/* Write one byte to the console. */
static inline void sver_putchar(char byte) {
    *(volatile uint8_t *)SVER_CONSOLE_ADDR = (uint8_t)byte;
}

/* Write a zero-terminated string to the console. */
static inline void sver_puts(const char *text) {
    while (*text != '\0') {
        sver_putchar(*text);
        text++;
    }
}

/* Stop the machine with an exit code. Defined in support.c. */
void sver_halt(int code);

/* Framebuffer size in pixels. */
static inline uint32_t sver_display_width(void) {
    return *(volatile uint32_t *)SVER_DISPLAY_WIDTH;
}

static inline uint32_t sver_display_height(void) {
    return *(volatile uint32_t *)SVER_DISPLAY_HEIGHT;
}

/* Screen mode: SVER_DISPLAY_MODE_GRAY or SVER_DISPLAY_MODE_COLOR. */
static inline uint32_t sver_display_mode(void) {
    return *(volatile uint32_t *)SVER_DISPLAY_MODE;
}

/* Ask the runner to show the current framebuffer. */
static inline void sver_present(void) {
    *(volatile uint32_t *)SVER_DISPLAY_PRESENT = 1u;
}

/* Set one gray-mode pixel to level 0 (dark) to 15 (bright).
   Out-of-bounds coordinates are ignored. */
static inline void sver_set_gray(uint32_t x, uint32_t y, uint32_t level) {
    uint32_t width = sver_display_width();
    uint32_t height = sver_display_height();
    if (x >= width || y >= height) {
        return;
    }
    uint32_t stride = (width + 1u) / 2u;
    volatile uint8_t *cell = (volatile uint8_t *)SVER_FRAMEBUFFER_BASE + y * stride + x / 2u;
    uint8_t value = (uint8_t)(level & 0x0fu);
    if ((x & 1u) != 0u) {
        *cell = (uint8_t)((*cell & 0x0fu) | (value << 4));
    } else {
        *cell = (uint8_t)((*cell & 0xf0u) | value);
    }
}

/* Set one color-mode pixel to 0x00RRGGBB. Out-of-bounds coordinates are
   ignored. */
static inline void sver_set_color(uint32_t x, uint32_t y, uint32_t rgb) {
    uint32_t width = sver_display_width();
    uint32_t height = sver_display_height();
    if (x >= width || y >= height) {
        return;
    }
    volatile uint32_t *cell = (volatile uint32_t *)SVER_FRAMEBUFFER_BASE + y * width + x;
    *cell = rgb & 0x00ffffffu;
}

#endif

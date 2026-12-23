/* seVer process, display and launch syscalls for C desktop apps. */
#ifndef SVER_APP_H
#define SVER_APP_H

#include "sver_syscall.h"

/* Write bytes to the console through the kernel. Returns the byte count or an error. */
static inline uint32_t sver_console_write(sver_str text) {
    return sver_syscall(SVER_SYSCALL_CONSOLE_WRITE, (uint32_t)(uintptr_t)text.ptr,
                        text.len, 0u, 0u);
}

/* Yield the CPU to the next runnable process. */
static inline uint32_t sver_yield(void) {
    return sver_syscall(SVER_SYSCALL_YIELD, 0u, 0u, 0u, 0u);
}

/* Exit the process with code. Does not return. */
__attribute__((noreturn)) static inline void sver_exit(uint32_t code) {
    (void)sver_syscall(SVER_SYSCALL_EXIT, code, 0u, 0u, 0u);
    for (;;) {
    }
}

/* Start the app named id with launch argument arg. Returns 0 or an error. */
static inline uint32_t sver_app_launch(sver_str id, sver_str arg) {
    return sver_syscall(SVER_SYSCALL_APP_LAUNCH, (uint32_t)(uintptr_t)id.ptr, id.len,
                        (uint32_t)(uintptr_t)arg.ptr, arg.len);
}

/* Copy the launch argument of this process into buf. Returns the byte count or an error. */
static inline uint32_t sver_app_arg(char *buf, uint32_t len) {
    return sver_syscall(SVER_SYSCALL_APP_ARG, (uint32_t)(uintptr_t)buf, len, 0u, 0u);
}

/* Wait for a child started by sver_app_launch. Writes its process id to pid_out
   and returns the child exit code, SVER_ERR_NOT_FOUND, or another error. */
static inline uint32_t sver_app_wait(uint32_t *pid_out) {
    return sver_syscall(SVER_SYSCALL_APP_WAIT, (uint32_t)(uintptr_t)pid_out, 4u, 0u, 0u);
}

/* Screen mode values. */
#define SVER_DISPLAY_MODE_GRAY  0u
#define SVER_DISPLAY_MODE_COLOR 1u

/* Read the screen mode. Returns the mode or an error. */
static inline uint32_t sver_display_get_mode(void) {
    return sver_syscall(SVER_SYSCALL_DISPLAY_GET_MODE, 0u, 0u, 0u, 0u);
}

/* Set the screen mode. Returns 0 or an error. */
static inline uint32_t sver_display_set_mode(uint32_t mode) {
    return sver_syscall(SVER_SYSCALL_DISPLAY_SET_MODE, mode, 0u, 0u, 0u);
}

/* Set the 16-entry color ramp (0x00RRGGBB words) and cancel any preview. */
static inline uint32_t sver_display_set_ramp(const uint32_t ramp[16]) {
    return sver_syscall(SVER_SYSCALL_DISPLAY_SET_RAMP, (uint32_t)(uintptr_t)ramp, 0u, 0u, 0u);
}

/* Show the 16-entry color ramp as a preview for a few seconds. */
static inline uint32_t sver_display_preview_ramp(const uint32_t ramp[16]) {
    return sver_syscall(SVER_SYSCALL_DISPLAY_PREVIEW_RAMP, (uint32_t)(uintptr_t)ramp,
                        0u, 0u, 0u);
}

#endif

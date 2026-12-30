/* seVer heap syscalls for C desktop apps. The heap is private to the process. */
#ifndef SVER_MEM_H
#define SVER_MEM_H

#include "sver_syscall.h"

/* User image area and heap base: the heap starts at 0x41000000. */
#define SVER_USER_IMAGE_SIZE (16u * 1024u * 1024u)
#define SVER_USER_HEAP_BASE  0x41000000u
/* Largest heap size in bytes: 1008 MiB. */
#define SVER_USER_HEAP_MAX   (1008u * 1024u * 1024u)

/* Current heap size in bytes. It is 0 at process start. */
static inline uint32_t sver_mem_get_size(void) {
    return sver_syscall(SVER_SYSCALL_MEM_GET_SIZE, 0u, 0u, 0u, 0u);
}

/* Set the total heap size to bytes. The kernel rounds up to a 4 KiB page and
   returns the rounded size, or an error. On failure nothing changes. */
static inline uint32_t sver_mem_set_size(uint32_t bytes) {
    return sver_syscall(SVER_SYSCALL_MEM_SET_SIZE, bytes, 0u, 0u, 0u);
}

#endif

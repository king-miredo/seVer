/* seVer file syscalls for C desktop apps. */
#ifndef SVER_FILE_H
#define SVER_FILE_H

#include "sver_syscall.h"

/* Open modes for sver_file_open. */
#define SVER_FILE_READ  0u
#define SVER_FILE_WRITE 1u

/* Entry kinds in stat data and list records. */
#define SVER_FILE_KIND_FILE 1u
#define SVER_FILE_KIND_DIR  2u

/* Stat record size in bytes: kind (u32), size (u32). */
#define SVER_FILE_STAT_BYTES 8u
/* List record header size in bytes: name length, kind, size (three u32). */
#define SVER_FILE_LIST_HEADER_BYTES 12u

/* Open a file. write is 0 for read mode and 1 for write mode.
   Returns a file descriptor or an error. */
static inline uint32_t sver_file_open(sver_str path, uint32_t write) {
    return sver_syscall(SVER_SYSCALL_FILE_OPEN, (uint32_t)(uintptr_t)path.ptr, path.len,
                        write ? SVER_FILE_WRITE : SVER_FILE_READ, 0u);
}

/* Read up to len bytes into buf. Returns the byte count or an error. */
static inline uint32_t sver_file_read(uint32_t fd, void *buf, uint32_t len) {
    return sver_syscall(SVER_SYSCALL_FILE_READ, fd, (uint32_t)(uintptr_t)buf, len, 0u);
}

/* Write up to len bytes from buf. Returns the byte count or an error. */
static inline uint32_t sver_file_write(uint32_t fd, const void *buf, uint32_t len) {
    return sver_syscall(SVER_SYSCALL_FILE_WRITE, fd, (uint32_t)(uintptr_t)buf, len, 0u);
}

/* Close a file descriptor. Returns 0 or an error. */
static inline uint32_t sver_file_close(uint32_t fd) {
    return sver_syscall(SVER_SYSCALL_FILE_CLOSE, fd, 0u, 0u, 0u);
}

/* Read the 8-byte stat record for path into out. Returns 0 or an error. */
static inline uint32_t sver_file_stat(sver_str path, uint8_t out[8]) {
    return sver_syscall(SVER_SYSCALL_FILE_STAT, (uint32_t)(uintptr_t)path.ptr, path.len,
                        (uint32_t)(uintptr_t)out, 0u);
}

/* List a folder into buf. An empty path lists the volume root. Returns the
   byte count, SVER_ERR_TOO_SMALL, or another error. */
static inline uint32_t sver_file_list(sver_str path, void *buf, uint32_t len) {
    return sver_syscall(SVER_SYSCALL_FILE_LIST, (uint32_t)(uintptr_t)path.ptr, path.len,
                        (uint32_t)(uintptr_t)buf, len);
}

/* Create or truncate a file. Returns 0 or an error. */
static inline uint32_t sver_file_create(sver_str path) {
    return sver_syscall(SVER_SYSCALL_FILE_CREATE, (uint32_t)(uintptr_t)path.ptr,
                        path.len, 0u, 0u);
}

/* Delete a file. Folders cannot be deleted. Returns 0 or an error. */
static inline uint32_t sver_file_delete(sver_str path) {
    return sver_syscall(SVER_SYSCALL_FILE_DELETE, (uint32_t)(uintptr_t)path.ptr,
                        path.len, 0u, 0u);
}

/* Create a folder. Fails when the path exists or the parent is missing.
   Returns 0 or an error. */
static inline uint32_t sver_file_mkdir(sver_str path) {
    return sver_syscall(SVER_SYSCALL_FILE_MKDIR, (uint32_t)(uintptr_t)path.ptr,
                        path.len, 0u, 0u);
}

/* Read a little-endian u32 from bytes at offset. */
static inline uint32_t sver_read_u32(const uint8_t *bytes, uint32_t offset) {
    return (uint32_t)bytes[offset] | ((uint32_t)bytes[offset + 1u] << 8) |
           ((uint32_t)bytes[offset + 2u] << 16) | ((uint32_t)bytes[offset + 3u] << 24);
}

/* Bytes used by one file list record for a name of name_len bytes. */
static inline uint32_t sver_file_list_entry_bytes(uint32_t name_len) {
    return SVER_FILE_LIST_HEADER_BYTES + ((name_len + 3u) & ~3u);
}

#endif

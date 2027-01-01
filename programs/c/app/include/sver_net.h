/* seVer network syscalls for C desktop apps: plain TCP and TLS through the
   host. */
#ifndef SVER_NET_H
#define SVER_NET_H

#include "sver_syscall.h"

/* Largest host name or address in bytes. */
#define SVER_NET_HOST_MAX 255u
/* Largest byte count in one send or receive call. */
#define SVER_NET_IO_MAX 4096u

/* Connection state flags returned by sver_net_state. */
#define SVER_NET_CONNECTING 1u
#define SVER_NET_OPEN       2u
#define SVER_NET_EOF        4u
#define SVER_NET_ERROR      8u
#define SVER_NET_READABLE   16u
#define SVER_NET_WRITABLE   32u

/* Open a TCP connection to host at port. The host resolves the name and
   connects in the background. Returns a socket descriptor, 0 when the host
   waits for the user's permission answer (call again), or an error. */
static inline uint32_t sver_net_open(sver_str host, uint16_t port) {
    return sver_syscall(SVER_SYSCALL_NET_OPEN, (uint32_t)(uintptr_t)host.ptr, host.len,
                        (uint32_t)port, 0u);
}

/* Open a TLS connection over TCP to host at port. The host does DNS, the TCP
   connect, the TLS handshake, certificate check and SNI; use the plain socket
   calls on the descriptor. Returns a socket descriptor, 0 when the host waits
   for the user's permission answer (call again), or an error. */
static inline uint32_t sver_tls_open(sver_str host, uint16_t port) {
    return sver_syscall(SVER_SYSCALL_TLS_OPEN, (uint32_t)(uintptr_t)host.ptr, host.len,
                        (uint32_t)port, 0u);
}

/* Read the state flags of a socket. Returns the flag mask or an error. */
static inline uint32_t sver_net_state(uint32_t fd) {
    return sver_syscall(SVER_SYSCALL_NET_STATE, fd, 0u, 0u, 0u);
}

/* Queue up to len bytes from buf for sending. Returns the accepted count
   (0 when the send buffer is full) or an error. */
static inline uint32_t sver_net_send(uint32_t fd, const void *buf, uint32_t len) {
    return sver_syscall(SVER_SYSCALL_NET_SEND, fd, (uint32_t)(uintptr_t)buf, len, 0u);
}

/* Receive up to len bytes into buf. Returns the count (0 when no bytes are
   ready; check sver_net_state) or an error. */
static inline uint32_t sver_net_recv(uint32_t fd, void *buf, uint32_t len) {
    return sver_syscall(SVER_SYSCALL_NET_RECV, fd, (uint32_t)(uintptr_t)buf, len, 0u);
}

/* Close a socket. Returns 0 or an error. */
static inline uint32_t sver_net_close(uint32_t fd) {
    return sver_syscall(SVER_SYSCALL_NET_CLOSE, fd, 0u, 0u, 0u);
}

#endif

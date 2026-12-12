/* Internal wait policy shared by unistd and the socket facade. */
#ifndef ORBITA_SOCKET_WAIT_H
#define ORBITA_SOCKET_WAIT_H
#include "orbita.h"
#include <threads.h>

extern uint64_t orb_std_millis(void);
uint64_t orb_socket_deadline(int fd, int sending);

static inline int socket_expired(uint64_t deadline)
{
    return deadline && orb_std_millis() >= deadline;
}

/* Reject stream I/O on listeners and finish a pending connect first. */
int64_t orb_posix_tcp_prepare(int fd, int dontwait);

/* Called after a nonblocking ABI operation reports a pending result.
 * Recheck readiness only on a network change, IRQ or timer wake. */
static inline int64_t socket_wait(int fd, uint64_t token, int mask, int dontwait, uint64_t deadline)
{
    if (dontwait || orb_posix_nonblocking((uint64_t)fd)) return -ORB_FS_BUSY;
    for (;;) {
        if (socket_expired(deadline)) return -ORB_FS_BUSY;
        const int64_t ready = orb_socket_poll(token);
        if (ready < 0) return ready;
        if (ready & (mask | 4)) return 0;
        const int64_t status = orb_park_network(deadline);
        if (status < 0) return status;
    }
}

static inline int64_t socket_tcp_read(int fd, uint64_t token, void *buf,
                                      size_t len, int peek, int dontwait, uint64_t deadline)
{
    if (len == 0) return 0;
    const int64_t prepared = orb_posix_tcp_prepare(fd, dontwait);
    if (prepared < 0) return prepared;
    for (;;) {
        const int64_t result = orb_socket_read(token, buf, len, peek);
        if (result != -ORB_FS_BUSY) return result;
        if (peek == 2) {
            if (socket_expired(deadline)) return orb_socket_read(token, buf, len, 5);
            const int64_t status = orb_park_network(deadline);
            if (status < 0) return status;
            continue;
        }
        const int64_t status = socket_wait(fd, token, 1, dontwait, deadline);
        if (status != 0) return status;
    }
}

static inline int64_t socket_tcp_write(int fd, uint64_t token, const void *buf,
                                       size_t len, int dontwait)
{
    const int64_t prepared = orb_posix_tcp_prepare(fd, dontwait);
    if (prepared < 0) return prepared;
    const uint64_t deadline = orb_socket_deadline(fd, 1);
    for (;;) {
        const int64_t result = orb_socket_send(token, buf, len);
        if (result != -ORB_FS_BUSY) return result;
        const int64_t status = socket_wait(fd, token, 2, dontwait, deadline);
        if (status != 0) return status;
    }
}
#endif

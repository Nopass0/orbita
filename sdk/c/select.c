/* POSIX select over the Orbita descriptor tokens and encoded socket fds.
 * The fd_set type is a compact list because socket fds live in a high range. */
#include <sys/select.h>
#include <errno.h>
#include "orbita.h"

extern uint64_t orb_std_millis(void);

extern int64_t orb_pipe_poll_fd(int fd);
extern void orb_pipe_wait(void);

static int descriptor_ready(int descriptor, int write_side, int *valid,
                            int *pipe_seen)
{
    *valid = 1;
    if (descriptor < 0) {
        *valid = 0;
        return 0;
    }
    if (descriptor == 0) {
        return write_side ? 0 : orb_stdin_pending() > 0;
    }
    {
        const int64_t pipe_bits = orb_pipe_poll_fd(descriptor);
        if (pipe_bits >= 0) {
            *pipe_seen = 1;
            if (write_side == 2) return (pipe_bits & 8) != 0;
            if (write_side) return (pipe_bits & 2) != 0 || (pipe_bits & 8) != 0;
            return (pipe_bits & 1) != 0 || (pipe_bits & 4) != 0;
        }
    }
    if (orb_socket6_is_fd(descriptor)) {
        const int64_t readiness = orb_socket6_poll(descriptor);
        if (readiness < 0) {
            *valid = 0;
            return 0;
        }
        return write_side ? (readiness & 2) != 0 : (readiness & 1) != 0;
    }
    uint64_t token = 0;
    int udp = 0;
    const int kind = orb_socket_fd_info((uint64_t)descriptor, &token, &udp);
    if (kind == 1) {
        const int64_t readiness = orb_socket_poll(token);
        if ((readiness == -ORB_SOCKET_TIMEOUT || readiness == -ORB_SOCKET_RESET)) return write_side != 2;
        if (readiness < 0) {
            *valid = 0;
            return 0;
        }
        if (write_side == 2) return (readiness & 8) != 0;
        return write_side ? (readiness & 2) != 0 : (readiness & 1) != 0;
    }
    if (kind == 2) return 0;
    if (kind == 3) {
        *valid = 0;
        return 0;
    }
    struct orb_stat info;
    if (orb_fd_stat((uint64_t)descriptor, &info) != 0) {
        *valid = 0;
        return 0;
    }
    return write_side != 2;
}

int select(int nfds, fd_set *readfds, fd_set *writefds, fd_set *exceptfds,
           struct timeval *timeout)
{
    if (nfds < 0) {
        errno = EINVAL;
        return -1;
    }
    int has_timeout = timeout != NULL;
    uint64_t timeout_ms = 0;
    if (timeout != NULL) {
        if (timeout->tv_sec < 0 || timeout->tv_usec < 0
            || timeout->tv_usec >= 1000000) {
            errno = EINVAL;
            return -1;
        }
        timeout_ms = (uint64_t)timeout->tv_sec * 1000u
            + (uint64_t)(timeout->tv_usec / 1000);
        if ((timeout->tv_sec != 0 || timeout->tv_usec != 0) && timeout_ms == 0)
            timeout_ms = 1;
    }

    const uint64_t start = orb_std_millis();
    for (;;) {
        fd_set ready_read;
        fd_set ready_write;
        fd_set ready_except;
        FD_ZERO(&ready_read);
        FD_ZERO(&ready_write);
        FD_ZERO(&ready_except);
        int ready = 0;
        int valid = 1;
        int pipes = 0;

        if (readfds != NULL) {
            for (int i = 0; i < readfds->count; ++i) {
                const int descriptor = readfds->fds[i];
                int entry_valid = 1;
                if (descriptor_ready(descriptor, 0, &entry_valid, &pipes)) {
                    FD_SET(descriptor, &ready_read);
                    ++ready;
                }
                if (!entry_valid) valid = 0;
            }
        }
        if (writefds != NULL) {
            for (int i = 0; i < writefds->count; ++i) {
                const int descriptor = writefds->fds[i];
                int entry_valid = 1;
                if (descriptor_ready(descriptor, 1, &entry_valid, &pipes)) {
                    FD_SET(descriptor, &ready_write);
                    ++ready;
                }
                if (!entry_valid) valid = 0;
            }
        }
        if (exceptfds != NULL) {
            for (int i = 0; i < exceptfds->count; ++i) {
                int entry_valid = 1;
                if (descriptor_ready(exceptfds->fds[i], 2, &entry_valid, &pipes)) {
                    FD_SET(exceptfds->fds[i], &ready_except);
                    ++ready;
                }
                if (!entry_valid) valid = 0;
            }
        }
        if (!valid) {
            errno = EBADF;
            return -1;
        }
        if (ready != 0) {
            if (readfds != NULL) *readfds = ready_read;
            if (writefds != NULL) *writefds = ready_write;
            if (exceptfds != NULL) *exceptfds = ready_except;
            return ready;
        }
        if (has_timeout
            && (timeout_ms == 0 || orb_std_millis() - start >= timeout_ms)) {
            if (readfds != NULL) FD_ZERO(readfds);
            if (writefds != NULL) FD_ZERO(writefds);
            if (exceptfds != NULL) FD_ZERO(exceptfds);
            return 0;
        }
        if (pipes) {
            orb_pipe_wait();
        } else if ((!readfds || !FD_ISSET(0, readfds))
            && ((readfds && readfds->count) || (writefds && writefds->count)
                || (exceptfds && exceptfds->count))) {
            if (orb_park_network(has_timeout ? start + timeout_ms : 0) < 0) {
                errno = ENOTSUP;
                return -1;
            }
        } else __asm__ volatile("pause");
    }
}

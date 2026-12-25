/* poll for the POSIX C surface. Regular-file descriptors are always ready;
 * stdin uses the kernel's pending-byte query. Socket descriptors occupy the
 * ORB_SOCKET_FD_* range and use SOCKET_TCP_POLL/SOCKET_UDP_POLL for readiness. */
#include "poll.h"
#include "errno.h"
#include "orbita.h"
#include <stdint.h>
#include <sys/stat.h>

extern uint64_t orb_std_millis(void);

extern int64_t orb_pipe_poll_fd(int fd);
extern void orb_pipe_wait(void);

int poll(struct pollfd *fds, nfds_t count, int timeout_ms)
{
    if ((fds == NULL && count != 0) || count > 1024) {
        errno = EINVAL;
        return -1;
    }
    const uint64_t start = orb_std_millis();
    for (;;) {
        int ready = 0;
        int sockets = 0, input = 0, pipes = 0;
        for (nfds_t i = 0; i < count; ++i) {
            struct pollfd *entry = &fds[i];
            entry->revents = 0;
            if (entry->fd < 0) continue;
            if (entry->fd == 0) {
                input = 1;
                const int64_t pending = orb_stdin_pending();
                if (pending < 0) entry->revents = POLLERR;
                else if (pending > 0)
                    entry->revents = (short)(entry->events & (POLLIN | POLLRDNORM));
            } else if (orb_pipe_poll_fd(entry->fd) >= 0) {
                const int64_t readiness = orb_pipe_poll_fd(entry->fd);
                pipes = 1;
                short bits = 0;
                if ((readiness & 1) != 0 || (readiness & 4) != 0)
                    bits = (short)(bits | (entry->events & (POLLIN | POLLRDNORM)));
                if ((readiness & 2) != 0)
                    bits = (short)(bits | (entry->events & (POLLOUT | POLLWRNORM)));
                if ((readiness & 4) != 0) bits = (short)(bits | POLLHUP);
                if ((readiness & 8) != 0) bits = (short)(bits | POLLERR);
                entry->revents = bits;
            } else if (orb_socket6_is_fd(entry->fd)) {
                const int64_t readiness = orb_socket6_poll(entry->fd);
                if (readiness < 0) {
                    entry->revents = POLLNVAL;
                } else {
                    short bits = 0;
                    if ((readiness & 1) != 0)
                        bits = (short)(bits | (entry->events & (POLLIN | POLLRDNORM)));
                    if ((readiness & 2) != 0)
                        bits = (short)(bits | (entry->events & (POLLOUT | POLLWRNORM)));
                    if ((readiness & 4) != 0) bits = (short)(bits | POLLHUP);
                    entry->revents = bits;
                }
            } else {
                uint64_t token = 0;
                int udp = 0;
                const int kind = orb_socket_fd_info((uint64_t)entry->fd, &token, &udp);
                if (kind == 1) {
                    sockets = 1;
                    const int64_t readiness = orb_socket_poll(token);
                    if (readiness < 0) {
                        entry->revents = (readiness == -ORB_SOCKET_TIMEOUT || readiness == -ORB_SOCKET_RESET) ? POLLERR : POLLNVAL;
                    } else {
                        short bits = 0;
                        if ((readiness & 1) != 0)
                            bits = (short)(bits | (entry->events & (POLLIN | POLLRDNORM)));
                        if ((readiness & 2) != 0)
                            bits = (short)(bits | (entry->events & (POLLOUT | POLLWRNORM)));
                        if (readiness & 8) bits |= entry->events & POLLPRI;
                        if ((readiness & 4) != 0) bits = (short)(bits | POLLHUP);
                        entry->revents = bits;
                    }
                } else if (kind == 3) {
                    entry->revents = POLLNVAL;
                } else if (kind == 0) {
                    struct orb_stat info;
                    const int64_t result = orb_fd_stat((uint64_t)entry->fd, &info);
                    if (result == 0) {
                        entry->revents = (short)(entry->events
                            & (POLLIN | POLLOUT | POLLRDNORM | POLLWRNORM));
                    } else {
                        entry->revents = POLLNVAL;
                    }
                }
            }
            if (entry->revents != 0) ++ready;
        }
        if (ready != 0 || timeout_ms == 0) return ready;
        if (timeout_ms > 0 && orb_std_millis() - start >= (uint64_t)timeout_ms)
            return 0;
        if (pipes) {
            orb_pipe_wait();
        } else if (sockets && !input) {
            uint64_t end = timeout_ms < 0 ? 0 : start + (uint64_t)timeout_ms;
            if (orb_park_network(end) < 0) { errno = ENOTSUP; return -1; }
        } else __asm__ volatile("pause");
    }
}

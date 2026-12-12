/* poll for the POSIX C surface. Regular-file descriptors are always ready;
 * stdin uses the kernel's pending-byte query. Socket tokens are not exposed
 * as POSIX fds by this SDK, so they report POLLNVAL here. */
#include "poll.h"
#include "errno.h"
#include "orbita.h"
#include <stdint.h>
#include <sys/stat.h>

extern uint64_t orb_std_millis(void);

int poll(struct pollfd *fds, nfds_t count, int timeout_ms)
{
    if ((fds == NULL && count != 0) || count > 1024) {
        errno = EINVAL;
        return -1;
    }
    const uint64_t start = orb_std_millis();
    for (;;) {
        int ready = 0;
        for (nfds_t i = 0; i < count; ++i) {
            struct pollfd *entry = &fds[i];
            entry->revents = 0;
            if (entry->fd < 0) continue;
            if (entry->fd == 0) {
                const int64_t pending = orb_stdin_pending();
                if (pending < 0) entry->revents = POLLERR;
                else if (pending > 0)
                    entry->revents = (short)(entry->events & (POLLIN | POLLRDNORM));
            } else {
                struct orb_stat info;
                const int64_t result = orb_fd_stat((uint64_t)entry->fd, &info);
                if (result == 0) {
                    entry->revents = (short)(entry->events
                        & (POLLIN | POLLOUT | POLLRDNORM | POLLWRNORM));
                } else {
                    entry->revents = POLLNVAL;
                }
            }
            if (entry->revents != 0) ++ready;
        }
        if (ready != 0 || timeout_ms == 0) return ready;
        if (timeout_ms > 0 && orb_std_millis() - start >= (uint64_t)timeout_ms)
            return 0;
        __asm__ volatile("pause");
    }
}

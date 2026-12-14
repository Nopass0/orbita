#ifndef ORBITA_SYS_SELECT_H
#define ORBITA_SYS_SELECT_H

/* Orbita's fd_set is a compact list, not a bitmap. Socket descriptors live
 * in a high range (ORB_SOCKET_FD_BASE), so a 1024-bit bitmap cannot address
 * them. nfds is validated but the entries in the sets drive the scan. */
#include <sys/time.h>

#ifdef __cplusplus
extern "C" {
#endif

#define FD_SETSIZE 64

typedef struct {
    int count;
    int fds[FD_SETSIZE];
} fd_set;

#define FD_ZERO(set) do { (set)->count = 0; } while (0)

#define FD_SET(fd, set) do {                                                    \
        int orb_fd_value_ = (fd);                                               \
        if (orb_fd_value_ >= 0) {                                               \
            int orb_fd_i_;                                                      \
            for (orb_fd_i_ = 0; orb_fd_i_ < (set)->count; ++orb_fd_i_)          \
                if ((set)->fds[orb_fd_i_] == orb_fd_value_) break;              \
            if (orb_fd_i_ == (set)->count && (set)->count < FD_SETSIZE)         \
                (set)->fds[(set)->count++] = orb_fd_value_;                     \
        }                                                                       \
    } while (0)

#define FD_CLR(fd, set) do {                                                    \
        int orb_fd_value_ = (fd);                                               \
        int orb_fd_i_;                                                          \
        for (orb_fd_i_ = 0; orb_fd_i_ < (set)->count; ++orb_fd_i_)              \
            if ((set)->fds[orb_fd_i_] == orb_fd_value_) {                       \
                for (int orb_fd_j_ = orb_fd_i_;                                 \
                     orb_fd_j_ + 1 < (set)->count; ++orb_fd_j_)                 \
                    (set)->fds[orb_fd_j_] = (set)->fds[orb_fd_j_ + 1];          \
                --(set)->count;                                                 \
                break;                                                          \
            }                                                                   \
    } while (0)

static inline int orb_fd_isset(int fd, const fd_set *set)
{
    for (int i = 0; i < set->count; ++i)
        if (set->fds[i] == fd) return 1;
    return 0;
}

#define FD_ISSET(fd, set) orb_fd_isset((fd), (set))

/* Wait until a descriptor is ready or the timeout expires. NULL waits
 * forever; a zero timeval polls once. Returns the number of ready descriptor
 * entries, zero on timeout, or -1 with errno. Ready sets are rewritten to the
 * ready entries only. */
int select(int nfds, fd_set *readfds, fd_set *writefds, fd_set *exceptfds,
           struct timeval *timeout);

#ifdef __cplusplus
}
#endif

#endif

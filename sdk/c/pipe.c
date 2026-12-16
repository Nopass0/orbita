/* Pipe endpoints are inherited at fork. A busy operation may switch to a
 * ready process in the kernel, or retry here for a local SDK thread. */
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <threads.h>
#include <unistd.h>

#include "orbita.h"

extern void orb_signal_broken_pipe(void) __attribute__((weak));
extern void orb_signal_poll(void) __attribute__((weak));
extern void orb_signal_reset_interrupt(void) __attribute__((weak));
extern int orb_signal_take_interrupt(void) __attribute__((weak));

static int pipe_take_signal(void) {
    return orb_signal_take_interrupt ? orb_signal_take_interrupt() : 0;
}

extern int64_t orb_fd_flags(uint64_t, int, int) __attribute__((weak));

#define PIPE_FD_LIMIT 16

static unsigned short nonblocking;

int orb_pipe_is_fd(int fd) {
    return ((uint32_t)fd & 0xF0000000u) == ORB_PIPE_FD_BASE;
}

static uint32_t pipe_id(int fd) {
    return (uint32_t)fd & ORB_PIPE_FD_ID_MASK;
}

static int pipe_writer(int fd) {
    return ((uint32_t)fd & ORB_PIPE_FD_WRITE) != 0;
}

static void pipe_set_nonblocking(uint32_t id, int enabled) {
    if (id >= PIPE_FD_LIMIT) return;
    if (enabled) nonblocking |= (unsigned short)(1u << id);
    else nonblocking &= (unsigned short)~(1u << id);
}

static int pipe_is_nonblocking(int fd) {
    if (orb_fd_flags) {
        int64_t flags = orb_fd_flags(fd, 0, 0);
        return flags >= 0 && (flags & O_NONBLOCK);
    }
    uint32_t id = pipe_id(fd);
    return id < PIPE_FD_LIMIT && (nonblocking & (1u << id)) != 0;
}

static void pipe_wait_tick(void) {
    struct timespec step = {0, 1000000};
    thrd_sleep(&step, NULL);
}

/* Slow poll/select down while waiting for pipe progress. */
void orb_pipe_wait(void) {
    pipe_wait_tick();
}

static int pipe_status_errno(int64_t status) {
    switch (status) {
        case -ORB_FS_BAD_DESCRIPTOR:
        case -ORB_FS_NOT_FOUND: return EBADF;
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_BUSY: return EAGAIN;
        default: return EIO;
    }
}

int pipe2(int fds[2], int flags) {
    if (fds == NULL || (flags & ~(O_CLOEXEC | O_NONBLOCK)) != 0) {
        errno = EINVAL;
        return -1;
    }
    const int64_t created = orb_pipe_create();
    if (created < 0) {
        errno = created == -ORB_FS_DESCRIPTOR_LIMIT ? EMFILE : EIO;
        return -1;
    }
    const uint32_t id = (uint32_t)created;
    fds[0] = (int)(ORB_PIPE_FD_BASE | id);
    fds[1] = (int)(ORB_PIPE_FD_BASE | ORB_PIPE_FD_WRITE | id);
    if (orb_fd_flags && (orb_fd_flags(fds[0], 1, flags) < 0 ||
                         orb_fd_flags(fds[1], 1, flags) < 0)) {
        orb_pipe_close(id, 0);
        orb_pipe_close(id, 1);
        errno = EIO;
        return -1;
    }
    pipe_set_nonblocking(id, (flags & O_NONBLOCK) != 0);
    return 0;
}

int pipe(int fds[2]) {
    return pipe2(fds, 0);
}

ssize_t orb_pipe_read_fd(int fd, void *buffer, size_t count) {
    if (!orb_pipe_is_fd(fd) || pipe_writer(fd)) {
        errno = EBADF;
        return -1;
    }
    if (buffer == NULL && count != 0) {
        errno = EINVAL;
        return -1;
    }
    if (count == 0) return 0;
    const uint32_t id = pipe_id(fd);
    if (orb_signal_reset_interrupt) orb_signal_reset_interrupt();
    for (;;) {
        const int64_t result = orb_pipe_read(id, buffer, count);
        if (result >= 0) return (ssize_t)result;
        if (orb_signal_poll) orb_signal_poll();
        if (result == -ORB_FS_INTERRUPTED) {
            if (pipe_take_signal() == 2) continue;
            errno = EINTR;
            return -1;
        }
        if (result == -ORB_FS_BUSY) {
            if (pipe_is_nonblocking(fd)) {
                errno = EAGAIN;
                return -1;
            }
            const int state = pipe_take_signal();
            if (state == 1) { errno = EINTR; return -1; }
            if (state == 2) continue;
            pipe_wait_tick();
            if (orb_signal_poll) orb_signal_poll();
            if (pipe_take_signal() == 1) { errno = EINTR; return -1; }
            continue;
        }
        errno = pipe_status_errno(result);
        return -1;
    }
}

ssize_t orb_pipe_write_fd(int fd, const void *buffer, size_t count) {
    if (!orb_pipe_is_fd(fd) || !pipe_writer(fd)) {
        errno = EBADF;
        return -1;
    }
    if (buffer == NULL && count != 0) {
        errno = EINVAL;
        return -1;
    }
    if (count == 0) return 0;
    const uint32_t id = pipe_id(fd);
    const unsigned char *bytes = buffer;
    size_t done = 0;
    if (orb_signal_reset_interrupt) orb_signal_reset_interrupt();
    while (done < count) {
        const int64_t result = orb_pipe_write(id, bytes + done, count - done);
        if (result > 0) {
            done += (size_t)result;
            continue;
        }
        if (orb_signal_poll) orb_signal_poll();
        if (result == -ORB_FS_INTERRUPTED) {
            if (pipe_take_signal() == 2) continue;
            if (done != 0) return (ssize_t)done;
            errno = EINTR;
            return -1;
        }
        if (result == -ORB_FS_BUSY) {
            if (pipe_is_nonblocking(fd)) break;
            const int state = pipe_take_signal();
            if (state == 1) {
                if (done != 0) return (ssize_t)done;
                errno = EINTR;
                return -1;
            }
            if (state == 2) continue;
            pipe_wait_tick();
            if (orb_signal_poll) orb_signal_poll();
            if (pipe_take_signal() == 1) {
                if (done != 0) return (ssize_t)done;
                errno = EINTR;
                return -1;
            }
            continue;
        }
        if (result == -ORB_FS_NOT_FOUND) {
            if (orb_signal_broken_pipe) orb_signal_broken_pipe();
            errno = EPIPE;
            return done != 0 ? (ssize_t)done : -1;
        }
        errno = pipe_status_errno(result);
        return done != 0 ? (ssize_t)done : -1;
    }
    if (done == 0 && count != 0) {
        errno = EAGAIN;
        return -1;
    }
    return (ssize_t)done;
}

int orb_pipe_close_fd(int fd) {
    if (!orb_pipe_is_fd(fd)) {
        errno = EBADF;
        return -1;
    }
    const uint32_t id = pipe_id(fd);
    const int64_t result = orb_pipe_close(id, pipe_writer(fd));
    if (result < 0) {
        errno = pipe_status_errno(result);
        return -1;
    }
    return 0;
}

/* Readiness bits for poll/select: 1 readable, 2 writable, 4 writer closed,
 * 8 reader closed. Returns -1 for a non-pipe descriptor. */
int64_t orb_pipe_poll_fd(int fd) {
    if (!orb_pipe_is_fd(fd)) return -1;
    return orb_pipe_status(pipe_id(fd));
}

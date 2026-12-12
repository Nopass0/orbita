/* POSIX-style adapters over the Orbita descriptor ABI. */
#include "unistd.h"
#include "orbita.h"
#include "errno.h"
#include "stdlib.h"
#include <string.h>

/* Shared mapping of the finite SDK status space onto errno. */
static int descriptor_errno(int64_t status)
{
    switch (status) {
        case -ORB_FS_NOT_FOUND: return ENOENT;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_BAD_DESCRIPTOR: return EBADF;
        case -ORB_FS_DESCRIPTOR_LIMIT: return EMFILE;
        case -ORB_FS_BUSY: return EBUSY;
        default: return EIO;
    }
}

ssize_t read(int descriptor, void *buffer, size_t count)
{
    if (buffer == NULL && count != 0) {
        errno = EINVAL;
        return -1;
    }
    const int64_t result = orb_fd_read((uint64_t)descriptor, buffer, count);
    if (result >= 0) return (ssize_t)result;
    errno = descriptor_errno(result);
    return -1;
}

ssize_t write(int descriptor, const void *buffer, size_t count)
{
    if (buffer == NULL && count != 0) {
        errno = EINVAL;
        return -1;
    }
    const int64_t result = orb_fd_write((uint64_t)descriptor, buffer, count);
    if (result >= 0) return (ssize_t)result;
    errno = descriptor_errno(result);
    return -1;
}

int close(int descriptor)
{
    const int result = orb_fd_close((uint64_t)descriptor);
    if (result == 0) return 0;
    errno = descriptor_errno(result);
    return -1;
}

off_t lseek(int descriptor, off_t offset, int whence)
{
    if (whence != SEEK_SET && whence != SEEK_CUR && whence != SEEK_END) {
        errno = EINVAL;
        return -1;
    }
    const int64_t result = orb_fd_seek((uint64_t)descriptor, offset, (unsigned)whence);
    if (result >= 0) return (off_t)result;
    errno = descriptor_errno(result);
    return -1;
}

int access(const char *path, int mode)
{
    if (path == NULL || (mode & ~(F_OK | X_OK | W_OK | R_OK)) != 0) {
        errno = EINVAL;
        return -1;
    }
    struct orb_stat info;
    const int64_t result = orb_std_stat(path, strlen(path), &info);
    if (result == 0) return 0;
    if (result == -ORB_FS_NOT_FOUND) {
        errno = ENOENT;
    } else if (result == -ORB_FS_UNSUPPORTED) {
        errno = ENOTSUP;
    } else {
        errno = EIO;
    }
    return -1;
}

pid_t getpid(void)
{
    return 1;
}

int isatty(int descriptor)
{
    (void)descriptor;
    return 0;
}

void _exit(int status)
{
    _Exit(status);
}

extern uint64_t orb_std_millis(void);

unsigned sleep(unsigned seconds)
{
    if (seconds == 0) return 0;

    /* A tick can arrive immediately after sampling; allow one extra tick
     * rather than confirming an interval rounded down at its start. */
    const uint64_t delay = (uint64_t)seconds * 1000 + 1;
    const uint64_t start = orb_std_millis();
    uint64_t last = start;
    unsigned stalled = 0;

    for (;;) {
        const uint64_t now = orb_std_millis();
        if (now < last) return seconds;
        const uint64_t elapsed = now - start;
        if (elapsed >= delay) return 0;
        if (now > last) {
            last = now;
            stalled = 0;
        } else if (++stalled > 100000) {
            const uint64_t pending_ms = delay - elapsed;
            /* Rounding the guarded interval can exceed the original request. */
            const uint64_t pending_sec = (pending_ms + 999) / 1000;
            return pending_sec < seconds ? (unsigned)pending_sec : seconds;
        }
        __asm__ volatile("pause");
    }
}

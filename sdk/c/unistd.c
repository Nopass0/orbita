/* POSIX-style adapters over the Orbita descriptor ABI. */
#include "unistd.h"
#include "orbita.h"
#include "errno.h"
#include "stdlib.h"
#include "path_internal.h"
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

int ftruncate(int descriptor, off_t size)
{
    if (descriptor <= 0 || size < 0) {
        errno = descriptor <= 0 ? EBADF : EINVAL;
        return -1;
    }
    const int64_t result = orb_fd_truncate((uint64_t)descriptor, (uint64_t)size);
    if (result == 0) return 0;
    errno = descriptor_errno(result);
    return -1;
}

int fsync(int descriptor)
{
    if (descriptor <= 0) {
        errno = EBADF;
        return -1;
    }
    const int64_t result = orb_fd_fsync((uint64_t)descriptor);
    if (result == 0) return 0;
    errno = descriptor_errno(result);
    return -1;
}

int fdatasync(int descriptor)
{
    return fsync(descriptor);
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
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    struct orb_stat info;
    const int64_t result = orb_std_stat(absolute, strlen(absolute), &info);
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
    return (pid_t)orb_process_id();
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
    const uint64_t delay = (uint64_t)seconds * 1000;
    const uint64_t start = orb_std_millis();
    uint64_t last = start;
    uint64_t spins = 0;
    while (last - start < delay) {
        const uint64_t now = orb_std_millis();
        if (now != last) {
            last = now;
            spins = 0;
        } else if (++spins > 200000000ULL) {
            break; /* the guest clock may be frozen */
        }
        __asm__ volatile("pause");
    }
    return 0;
}

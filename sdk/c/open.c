/* POSIX open/openat/fcntl over the Orbita descriptor-token ABI.
 *
 * Tokens are positive opaque ids, so a POSIX descriptor is the token itself.
 * The small table below only stores open-file flags used by fcntl; it never
 * duplicates or rewrites a token. */
#include "fcntl.h"
#include "errno.h"
#include "orbita.h"
#include "path_internal.h"
#include <limits.h>
#include <stdarg.h>
#include <string.h>
#include <unistd.h>

extern int64_t orb_fd_flags(uint64_t, int, int) __attribute__((weak));

struct open_entry {
    uint64_t token;
    int flags;
    int fd_flags;
};

static struct open_entry entries[16 + ORB_POSIX_SOCKET_SLOTS];

/* Shared mapping of the additive signed descriptor status space onto errno. */
static int descriptor_errno(int64_t status)
{
    switch (status) {
        case -ORB_FS_NOT_FOUND: return ENOENT;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_BAD_DESCRIPTOR: return EBADF;
        case -ORB_FS_PERMISSION_DENIED: return EACCES;
        case -ORB_FS_DESCRIPTOR_LIMIT: return EMFILE;
        case -ORB_FS_BUSY: return EBUSY;
        default: return EIO;
    }
}

static struct open_entry *find_entry(uint64_t token)
{
    for (size_t i = 0; i < sizeof entries / sizeof *entries; ++i)
        if (entries[i].token == token) return &entries[i];
    return NULL;
}

static int remember(uint64_t token, int flags, int fd_flags)
{
    struct open_entry *slot = find_entry(token);
    if (slot == NULL) {
        for (size_t i = 0; i < sizeof entries / sizeof *entries; ++i) {
            if (entries[i].token == 0) { slot = &entries[i]; break; }
        }
    }
    if (slot == NULL) return -1;
    if (orb_fd_flags && token < 0x40000000u &&
        orb_fd_flags(token, 1, (flags & O_NONBLOCK) | (fd_flags ? O_CLOEXEC : 0)) < 0)
        return -1;
    slot->token = token;
    slot->flags = flags & ~O_CLOEXEC;
    slot->fd_flags = fd_flags;
    return 0;
}

void orb_posix_forget(uint64_t token)
{
    struct open_entry *slot = find_entry(token);
    if (slot != NULL) *slot = (struct open_entry){0};
}

int orb_posix_nonblocking(uint64_t token)
{
    struct open_entry *slot = find_entry(token);
    return slot != NULL && (slot->flags & O_NONBLOCK) != 0;
}

int open(const char *path, int flags, ...)
{
    const int known = O_ACCMODE | O_CREAT | O_EXCL | O_TRUNC | O_APPEND
        | O_NONBLOCK | O_DIRECTORY | O_CLOEXEC;
    const int mode = flags & O_ACCMODE;
    if (path == NULL || *path == '\0' || (flags & ~known) != 0) {
        errno = EINVAL;
        return -1;
    }
    if ((flags & O_DIRECTORY) != 0) {
        errno = ENOTSUP;
        return -1;
    }
    if ((flags & O_EXCL) != 0 && (flags & O_CREAT) == 0) {
        errno = EINVAL;
        return -1;
    }

    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    const size_t length = strlen(absolute);
    struct orb_stat info;
    const int exists = orb_std_stat(absolute, length, &info) == 0;
    if ((flags & O_EXCL) != 0 && exists) {
        errno = EEXIST;
        return -1;
    }
    if (exists && info.kind == 1) {
        errno = EISDIR;
        return -1;
    }

    int64_t token;
    if (mode == O_RDONLY) {
        if ((flags & (O_CREAT | O_TRUNC | O_APPEND)) != 0) {
            errno = EINVAL;
            return -1;
        }
        token = orb_fd_open_read(absolute, length);
    } else if (mode == O_RDWR) {
        if ((flags & (O_CREAT | O_TRUNC | O_APPEND)) != 0) {
            errno = ENOTSUP;
            return -1;
        }
        token = orb_fd_open_rw(absolute, length);
    } else if ((flags & O_TRUNC) != 0) {
        token = orb_std_fd_create(absolute, length);
    } else if ((flags & O_APPEND) != 0) {
        token = (flags & O_CREAT) != 0
            ? orb_fd_append_create(absolute, length)
            : orb_std_fd_append(absolute, length);
    } else if (exists) {
        token = orb_fd_open_write(absolute, length);
    } else if ((flags & O_CREAT) != 0) {
        token = orb_std_fd_create(absolute, length);
    } else {
        errno = ENOENT;
        return -1;
    }
    if (token <= 0 || token > INT_MAX) {
        if (token > INT_MAX) (void)orb_fd_close((uint64_t)token);
        errno = token > INT_MAX ? EMFILE : orb_path_errno(token);
        return -1;
    }
    if (remember((uint64_t)token, flags, (flags & O_CLOEXEC) ? FD_CLOEXEC : 0) != 0) {
        (void)orb_fd_close((uint64_t)token);
        errno = EMFILE;
        return -1;
    }
    return (int)token;
}

int openat(int dirfd, const char *path, int flags, ...)
{
    if (dirfd != AT_FDCWD) {
        errno = EBADF;
        return -1;
    }
    return open(path, flags);
}

int fcntl(int descriptor, int command, ...)
{
    if (descriptor <= 0) {
        errno = EBADF;
        return -1;
    }
    int argument = 0;
    if (command == F_SETFD || command == F_SETFL
        || command == F_DUPFD || command == F_DUPFD_CLOEXEC) {
        va_list arguments;
        va_start(arguments, command);
        argument = va_arg(arguments, int);
        va_end(arguments);
    }

    struct open_entry *slot = find_entry((uint64_t)descriptor);
    uint64_t socket_token = 0;
    int socket_udp = 0;
    const int socket_kind = orb_socket_fd_info((uint64_t)descriptor,
                                               &socket_token, &socket_udp);
    const int socket6 = orb_socket6_is_fd(descriptor);
    if (socket_kind == 3) {
        errno = EBADF;
        return -1;
    }
    int lazy_mode = O_RDONLY;
    if (orb_fd_flags && socket_kind == 0 && !socket6) {
        const int64_t state = orb_fd_flags(descriptor, 0, 0);
        if (state < 0) { errno = EBADF; return -1; }
        if (command == F_GETFD) return (state & O_CLOEXEC) ? FD_CLOEXEC : 0;
        if (command == F_SETFD) {
            if (argument & ~FD_CLOEXEC) { errno = EINVAL; return -1; }
            if (orb_fd_flags(descriptor, 1, (state & O_NONBLOCK) |
                             (argument ? O_CLOEXEC : 0)) < 0) { errno = EBADF; return -1; }
            return 0;
        }
        if (slot == NULL) lazy_mode = (int)state & ~O_CLOEXEC;
        if ((descriptor & 0xf0000000u) == ORB_PIPE_FD_BASE) {
            if (command == F_GETFL) return lazy_mode;
            if (command == F_SETFL && !(argument & ~(O_NONBLOCK | O_ACCMODE)))
                return orb_fd_flags(descriptor, 1, (state & O_CLOEXEC) | (argument & O_NONBLOCK)) < 0 ? -1 : 0;
            errno = EINVAL;
            return -1;
        }
    } else if (slot == NULL && socket_kind == 0 && !socket6) {
        struct orb_stat info;
        if (orb_fd_stat((uint64_t)descriptor, &info) != 0) {
            errno = EBADF;
            return -1;
        }
    }
    const int lazy_flags = (socket_kind != 0 || socket6) ? O_RDWR : lazy_mode;
    switch (command) {
        case F_DUPFD:
        case F_DUPFD_CLOEXEC: {
            if (argument < 0) {
                errno = EINVAL;
                return -1;
            }
            const int original_flags = slot == NULL ? lazy_flags : slot->flags;
            const int64_t duplicated = orb_fd_dup((uint64_t)descriptor,
                                                  (uint64_t)argument);
            if (duplicated <= 0) {
                errno = descriptor_errno(duplicated == 0 ? -ORB_FS_IO_ERROR
                                                         : duplicated);
                return -1;
            }
            if (duplicated > INT_MAX) {
                (void)orb_fd_close((uint64_t)duplicated);
                errno = EMFILE;
                return -1;
            }
            const int duplicate_flags = command == F_DUPFD_CLOEXEC ? FD_CLOEXEC : 0;
            if (remember((uint64_t)duplicated, original_flags, duplicate_flags) != 0) {
                (void)orb_fd_close((uint64_t)duplicated);
                errno = EMFILE;
                return -1;
            }
            return (int)duplicated;
        }
        case F_GETFD:
            return slot == NULL ? 0 : slot->fd_flags;
        case F_SETFD:
            if ((argument & ~FD_CLOEXEC) != 0) {
                errno = EINVAL;
                return -1;
            }
            if (slot == NULL) {
                if (remember((uint64_t)descriptor, lazy_flags, 0) != 0) {
                    errno = EMFILE;
                    return -1;
                }
                slot = find_entry((uint64_t)descriptor);
            }
            slot->fd_flags = argument;
            return 0;
        case F_GETFL:
            return slot == NULL ? lazy_flags : slot->flags;
        case F_SETFL: {
            const int allowed = O_APPEND | O_NONBLOCK;
            if ((argument & ~(allowed | O_ACCMODE)) != 0) {
                errno = EINVAL;
                return -1;
            }
            if (slot == NULL) {
                if (remember((uint64_t)descriptor, lazy_flags, 0) != 0) {
                    errno = EMFILE;
                    return -1;
                }
                slot = find_entry((uint64_t)descriptor);
            }
            slot->flags = (slot->flags & O_ACCMODE) | (argument & allowed);
            return 0;
        }
        case F_GETLK:
        case F_SETLK:
        case F_SETLKW:
            errno = ENOSYS;
            return -1;
        default:
            errno = EINVAL;
            return -1;
    }
}

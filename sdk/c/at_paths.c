/* POSIX *at wrappers. The kernel volume has no open directory descriptors,
 * so AT_FDCWD is the only supported base; other values fail with EBADF. */
#include "fcntl.h"
#include "errno.h"
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static int require_cwd(int dirfd)
{
    if (dirfd == AT_FDCWD) return 0;
    errno = EBADF;
    return -1;
}

int mkdirat(int dirfd, const char *path, mode_t mode)
{
    if (require_cwd(dirfd) != 0) return -1;
    return mkdir(path, mode);
}

int unlinkat(int dirfd, const char *path, int flags)
{
    if (require_cwd(dirfd) != 0) return -1;
    if ((flags & ~(AT_REMOVEDIR)) != 0) {
        errno = EINVAL;
        return -1;
    }
    return flags & AT_REMOVEDIR ? rmdir(path) : unlink(path);
}

int renameat(int olddirfd, const char *old_path,
             int newdirfd, const char *new_path)
{
    if (require_cwd(olddirfd) != 0 || require_cwd(newdirfd) != 0) return -1;
    return rename(old_path, new_path);
}

int fstatat(int dirfd, const char *path, struct stat *out, int flags)
{
    if (require_cwd(dirfd) != 0) return -1;
    if ((flags & ~(AT_SYMLINK_NOFOLLOW | AT_EMPTY_PATH)) != 0
        || (flags & AT_SYMLINK_NOFOLLOW) != 0) {
        errno = ENOTSUP;
        return -1;
    }
    if ((flags & AT_EMPTY_PATH) != 0 && (!path || path[0] == '\0')) {
        errno = EBADF;
        return -1;
    }
    return stat(path, out);
}

int faccessat(int dirfd, const char *path, int mode, int flags)
{
    if (require_cwd(dirfd) != 0) return -1;
    if ((flags & ~(AT_EACCESS)) != 0) {
        errno = EINVAL;
        return -1;
    }
    return access(path, mode);
}

int symlinkat(const char *target, int dirfd, const char *link_path)
{
    if (require_cwd(dirfd) != 0) return -1;
    return symlink(target, link_path);
}

ssize_t readlinkat(int dirfd, const char *path, char *buffer, size_t size)
{
    if (require_cwd(dirfd) != 0) return -1;
    return readlink(path, buffer, size);
}

int linkat(int olddirfd, const char *old_path,
           int newdirfd, const char *new_path, int flags)
{
    if (require_cwd(olddirfd) != 0 || require_cwd(newdirfd) != 0) return -1;
    if ((flags & ~AT_SYMLINK_FOLLOW) != 0
        || (flags & AT_SYMLINK_FOLLOW) != 0) {
        errno = ENOTSUP;
        return -1;
    }
    return link(old_path, new_path);
}

int fchmodat(int dirfd, const char *path, mode_t mode, int flags)
{
    if (require_cwd(dirfd) != 0) return -1;
    if ((flags & ~AT_SYMLINK_NOFOLLOW) != 0
        || (flags & AT_SYMLINK_NOFOLLOW) != 0) {
        errno = ENOTSUP;
        return -1;
    }
    return chmod(path, mode);
}

int fchownat(int dirfd, const char *path, uid_t owner, gid_t group, int flags)
{
    (void)owner;
    (void)group;
    if (require_cwd(dirfd) != 0) return -1;
    if (path == NULL || (flags & ~(AT_SYMLINK_NOFOLLOW | AT_EMPTY_PATH)) != 0) {
        errno = EINVAL;
        return -1;
    }
    /* OrbitaFS stores no ownership; report the unsupported operation
     * instead of pretending to change an owner. */
    errno = ENOTSUP;
    return -1;
}

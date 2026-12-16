/* POSIX *at wrappers. The kernel volume has no open directory descriptors,
 * so AT_FDCWD is the only supported base; other values fail with EBADF. */
#include "fcntl.h"
#include "errno.h"
#include "orbita.h"
#include "path_internal.h"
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
    if ((flags & ~(AT_SYMLINK_NOFOLLOW | AT_EMPTY_PATH)) != 0) {
        errno = EINVAL;
        return -1;
    }
    if (path == NULL) {
        errno = EINVAL;
        return -1;
    }
    if (path[0] == '\0') {
        if ((flags & AT_EMPTY_PATH) == 0) {
            errno = ENOENT;
            return -1;
        }
        return fstat(dirfd, out);
    }
    if (require_cwd(dirfd) != 0) return -1;
    if ((flags & AT_SYMLINK_NOFOLLOW) != 0) return lstat(path, out);
    return stat(path, out);
}

int faccessat(int dirfd, const char *path, int mode, int flags)
{
    if (require_cwd(dirfd) != 0) return -1;
    if ((flags & ~(AT_EACCESS | AT_SYMLINK_NOFOLLOW)) != 0) {
        errno = EINVAL;
        return -1;
    }
    if (path == NULL || (mode & ~(F_OK | X_OK | W_OK | R_OK)) != 0) {
        errno = EINVAL;
        return -1;
    }
    return orb_access_path(path, mode, (flags & AT_EACCESS) != 0,
                           (flags & AT_SYMLINK_NOFOLLOW) != 0);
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
    if ((flags & ~(AT_SYMLINK_NOFOLLOW | AT_EMPTY_PATH)) != 0) {
        errno = EINVAL;
        return -1;
    }
    if (path == NULL) {
        errno = EINVAL;
        return -1;
    }
    if (path[0] == '\0') {
        if ((flags & AT_EMPTY_PATH) == 0) {
            errno = ENOENT;
            return -1;
        }
        return fchmod(dirfd, mode);
    }
    if ((flags & AT_SYMLINK_NOFOLLOW) != 0) {
        errno = ENOTSUP;
        return -1;
    }
    if (require_cwd(dirfd) != 0) return -1;
    return chmod(path, mode);
}

int chown(const char *path, uid_t owner, gid_t group)
{
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    const int64_t result = orb_std_chown(absolute, strlen(absolute), owner, group);
    if (result == 0) return 0;
    errno = orb_path_errno(result);
    return -1;
}

int lchown(const char *path, uid_t owner, gid_t group)
{
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    const int64_t result = orb_std_lchown(absolute, strlen(absolute), owner, group);
    if (result == 0) return 0;
    errno = orb_path_errno(result);
    return -1;
}

int fchownat(int dirfd, const char *path, uid_t owner, gid_t group, int flags)
{
    if ((flags & ~(AT_SYMLINK_NOFOLLOW | AT_EMPTY_PATH)) != 0) {
        errno = EINVAL;
        return -1;
    }
    if (path == NULL) {
        errno = EINVAL;
        return -1;
    }
    if (path[0] == '\0') {
        if ((flags & AT_EMPTY_PATH) == 0) {
            errno = ENOENT;
            return -1;
        }
        return fchown(dirfd, owner, group);
    }
    if (require_cwd(dirfd) != 0) return -1;
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    const int64_t result = (flags & AT_SYMLINK_NOFOLLOW) != 0
        ? orb_std_lchown(absolute, strlen(absolute), owner, group)
        : orb_std_chown(absolute, strlen(absolute), owner, group);
    if (result == 0) return 0;
    errno = orb_path_errno(result);
    return -1;
}

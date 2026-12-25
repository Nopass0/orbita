#include <sys/stat.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <orbita.h>
#include "path_internal.h"

static int status_errno(int64_t result) {
    switch (result) {
        case -ORB_FS_NOT_FOUND: return ENOENT;
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        case -ORB_FS_BUSY: return EBUSY;
        case -ORB_FS_BAD_DESCRIPTOR: return EBADF;
        case -ORB_FS_PERMISSION_DENIED: return EACCES;
        case -ORB_FS_BUFFER_TOO_SMALL: return ERANGE;
        default: return EIO;
    }
}

static int checked(int64_t result) {
    if (result == 0) return 0;
    errno = status_errno(result);
    return -1;
}

static int fill_stat(const struct orb_stat *info, struct stat *out, int allow_symlink) {
    if (info->size > INT64_MAX) { errno = EOVERFLOW; return -1; }
    mode_t type;
    switch (info->kind) {
        case 0: type = S_IFREG; break;
        case 1: type = S_IFDIR; break;
        case 2:
            if (!allow_symlink) return checked(-ORB_FS_IO_ERROR);
            type = S_IFLNK;
            break;
        default: return checked(-ORB_FS_IO_ERROR);
    }
    out->st_mode = type | (info->mode & 07777);
    out->st_size = (off_t)info->size;
    out->st_uid = info->uid;
    out->st_gid = info->gid;
    return 0;
}

int stat(const char *path, struct stat *out) {
    if (!path || !out) return checked(-ORB_FS_INVALID_ARGUMENT);
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    struct orb_stat info;
    if (checked(orb_std_stat(absolute, strlen(absolute), &info))) return -1;
    return fill_stat(&info, out, 0);
}

int lstat(const char *path, struct stat *out) {
    if (!path || !out) return checked(-ORB_FS_INVALID_ARGUMENT);
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    struct orb_stat info;
    if (checked(orb_std_lstat(absolute, strlen(absolute), &info))) return -1;
    return fill_stat(&info, out, 1);
}

int chmod(const char *path, mode_t mode) {
    if (!path) return checked(-ORB_FS_INVALID_ARGUMENT);
    if ((mode & ~07777U) != 0) {
        errno = EINVAL;
        return -1;
    }
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    return checked(orb_std_chmod(absolute, strlen(absolute), mode & 07777));
}

int remove(const char *path) {
    if (!path) return checked(-ORB_FS_INVALID_ARGUMENT);
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    return checked(-(int64_t)orb_std_delete(absolute, strlen(absolute)));
}

int rename(const char *from, const char *to) {
    if (!from || !to) return checked(-ORB_FS_INVALID_ARGUMENT);
    char absolute_from[ORB_PATH_MAX];
    char absolute_to[ORB_PATH_MAX];
    if (orb_path_absolute(from, absolute_from, sizeof absolute_from) != 0
        || orb_path_absolute(to, absolute_to, sizeof absolute_to) != 0) return -1;
    return checked(orb_std_rename(absolute_from, strlen(absolute_from),
                                  absolute_to, strlen(absolute_to)));
}

int link(const char *old_path, const char *new_path) {
    if (!old_path || !new_path) {
        errno = EINVAL;
        return -1;
    }
    char absolute_old[ORB_PATH_MAX];
    char absolute_new[ORB_PATH_MAX];
    if (orb_path_absolute(old_path, absolute_old, sizeof absolute_old) != 0
        || orb_path_absolute(new_path, absolute_new, sizeof absolute_new) != 0) return -1;
    return checked(orb_std_link(absolute_old, strlen(absolute_old),
                                absolute_new, strlen(absolute_new)));
}

int symlink(const char *target, const char *link_path) {
    if (!target || !*target || !link_path || !*link_path) {
        errno = EINVAL;
        return -1;
    }
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(link_path, absolute, sizeof absolute) != 0) return -1;
    struct orb_stat info;
    if (orb_std_stat(absolute, strlen(absolute), &info) == 0
        || orb_std_readlink(absolute, strlen(absolute), NULL, 0) >= 0) {
        errno = EEXIST;
        return -1;
    }
    return checked(orb_std_symlink(target, strlen(target), absolute, strlen(absolute)));
}

ssize_t readlink(const char *path, char *buffer, size_t size) {
    if (!path || !buffer || size == 0) {
        errno = EINVAL;
        return -1;
    }
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    const int64_t needed = orb_std_readlink(absolute, strlen(absolute), NULL, 0);
    if (needed < 0) {
        errno = status_errno(needed);
        return -1;
    }
    char *target = malloc((size_t)needed + 1);
    if (!target) {
        errno = ENOMEM;
        return -1;
    }
    const int64_t copied_size = orb_std_readlink(absolute, strlen(absolute),
                                                 target, (size_t)needed);
    if (copied_size < 0) {
        const int saved = status_errno(copied_size);
        free(target);
        errno = saved;
        return -1;
    }
    size_t copied = (size_t)copied_size < size ? (size_t)copied_size : size;
    memcpy(buffer, target, copied);
    free(target);
    return (ssize_t)copied;
}

int truncate(const char *path, off_t size) {
    if (!path || size < 0) {
        errno = EINVAL;
        return -1;
    }
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    struct orb_stat info;
    const int64_t existing = orb_std_stat(absolute, strlen(absolute), &info);
    if (existing != 0) {
        errno = status_errno(existing);
        return -1;
    }
    if (info.kind != 0) {
        errno = EISDIR;
        return -1;
    }
    return checked(orb_std_truncate(absolute, strlen(absolute), (uint64_t)size));
}

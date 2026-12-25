#include <errno.h>
#include <string.h>
#include <sys/stat.h>
#include "orbita.h"

#define ORBITA_PERMISSION_BITS 07777U

static int metadata_error(int64_t status) {
    switch (status) {
        case -ORB_FS_NOT_FOUND: return ENOENT;
        case -ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case -ORB_FS_UNSUPPORTED: return ENOTSUP;
        case -ORB_FS_PERMISSION_DENIED: return EACCES;
        default: return EIO;
    }
}

static int fill_stat(struct stat *result, const struct orb_stat *raw,
                     uint32_t max_kind) {
    if (raw->kind > max_kind) {
        errno = EIO;
        return -1;
    }
    if (raw->size > (uint64_t)INT64_MAX) {
        errno = EOVERFLOW;
        return -1;
    }
    mode_t type = S_IFREG;
    if (raw->kind == 1U) type = S_IFDIR;
    else if (raw->kind == 2U) type = S_IFLNK;
    result->st_mode = type | (raw->mode & ORBITA_PERMISSION_BITS);
    result->st_size = raw->kind == 1U ? 0 : (int64_t)raw->size;
    result->st_uid = raw->uid;
    result->st_gid = raw->gid;
    return 0;
}

int stat(const char *path, struct stat *result) {
    if (path == NULL || path[0] == '\0' || result == NULL) {
        errno = EINVAL;
        return -1;
    }
    struct orb_stat raw;
    const int64_t status = orb_std_stat(path, strlen(path), &raw);
    if (status != 0) {
        errno = metadata_error(status);
        return -1;
    }
    return fill_stat(result, &raw, 1U);
}

int lstat(const char *path, struct stat *result) {
    if (path == NULL || path[0] == '\0' || result == NULL) {
        errno = EINVAL;
        return -1;
    }
    struct orb_stat raw;
    const int64_t status = orb_std_lstat(path, strlen(path), &raw);
    if (status != 0) {
        errno = metadata_error(status);
        return -1;
    }
    return fill_stat(result, &raw, 2U);
}

int chmod(const char *path, mode_t mode) {
    if (path == NULL || path[0] == '\0' || (mode & ~ORBITA_PERMISSION_BITS) != 0) {
        errno = EINVAL;
        return -1;
    }
    const int64_t status = orb_std_chmod(path, strlen(path), mode);
    if (status == 0) return 0;
    errno = metadata_error(status);
    return -1;
}

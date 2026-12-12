#include <sys/stat.h>
#include <stdio.h>
#include <string.h>
#include <errno.h>
#include <orbita.h>
#include "path_internal.h"

static int checked(int64_t result) {
    switch (result) {
        case 0: return 0;
        case -ORB_FS_NOT_FOUND: errno = ENOENT; break;
        case -ORB_FS_INVALID_ARGUMENT: errno = EINVAL; break;
        case -ORB_FS_UNSUPPORTED: errno = ENOTSUP; break;
        case -ORB_FS_BUSY: errno = EBUSY; break;
        default: errno = EIO; break;
    }
    return -1;
}

int stat(const char *path, struct stat *out) {
    if (!path || !out) return checked(-ORB_FS_INVALID_ARGUMENT);
    char absolute[ORB_PATH_MAX];
    if (orb_path_absolute(path, absolute, sizeof absolute) != 0) return -1;
    struct orb_stat info;
    if (checked(orb_std_stat(absolute, strlen(absolute), &info))) return -1;
    if (info.size > INT64_MAX) { errno = EOVERFLOW; return -1; }
    if (info.kind > 1) return checked(-ORB_FS_IO_ERROR);
    out->st_mode = (info.kind ? S_IFDIR : S_IFREG) | (info.mode & 07777);
    out->st_size = (off_t)info.size;
    return 0;
}

int chmod(const char *path, mode_t mode) {
    if (!path) return checked(-ORB_FS_INVALID_ARGUMENT);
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

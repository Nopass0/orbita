/* ISO C path mutations, without emulating them with multiple filesystem calls. */
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include "orbita.h"

static int path_error(int error) {
    errno = error;
    return -1;
}

int remove(const char *path) {
    if (path == NULL || *path == '\0') return path_error(EINVAL);
    /* FS_DELETE uses nonnegative statuses and folds volume errors into EIO. */
    switch (orb_std_delete(path, strlen(path))) {
        case ORB_FS_OK: return 0;
        case ORB_FS_INVALID_ARGUMENT: return path_error(EINVAL);
        case ORB_FS_UNSUPPORTED: return path_error(ENOTSUP);
        default: return path_error(EIO);
    }
}

int rename(const char *source, const char *destination) {
    if (source == NULL || *source == '\0' || destination == NULL || *destination == '\0') {
        return path_error(EINVAL);
    }
    switch (orb_std_rename(source, strlen(source), destination, strlen(destination))) {
        case ORB_FS_OK: return 0;
        case -ORB_FS_NOT_FOUND: return path_error(ENOENT);
        case -ORB_FS_INVALID_ARGUMENT: return path_error(EINVAL);
        case -ORB_FS_UNSUPPORTED: return path_error(ENOTSUP);
        default: return path_error(EIO);
    }
}

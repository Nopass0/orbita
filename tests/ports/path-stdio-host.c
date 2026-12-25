#include <errno.h>
#include <stdio.h>
#include <string.h>
#include "orbita.h"

static unsigned deletes, renames;
static int delete_status;
static int error_slot;
int *orb_errno_location(void) { return &error_slot; }
static int64_t rename_status;

int orb_std_delete(const void *path, size_t length) {
    ++deletes;
    if (length != 7 || memcmp(path, "/home/a", 7) != 0) return ORB_FS_INVALID_ARGUMENT;
    return delete_status;
}
int64_t orb_std_rename(const void *source, size_t count, const void *dest, size_t length) {
    ++renames;
    if (count != 7 || length != 7 || memcmp(source, "/home/a", 7) != 0 ||
        memcmp(dest, "/home/b", 7) != 0) return -ORB_FS_INVALID_ARGUMENT;
    return rename_status;
}

int main(void) {
    errno = EDOM;
    if (rename("/home/a", "/home/b") != 0 || errno != EDOM || renames != 1 ||
        remove("/home/a") != 0 || errno != EDOM || deletes != 1) return 1;
    if (rename("", "/home/b") != -1 || errno != EINVAL || renames != 1 ||
        rename("/home/a", NULL) != -1 || errno != EINVAL || renames != 1 ||
        remove(NULL) != -1 || errno != EINVAL || deletes != 1) return 2;
    rename_status = -ORB_FS_NOT_FOUND;
    if (rename("/home/a", "/home/b") != -1 || errno != ENOENT || renames != 2) return 3;
    rename_status = -ORB_FS_UNSUPPORTED;
    if (rename("/home/a", "/home/b") != -1 || errno != ENOTSUP || renames != 3) return 4;
    rename_status = -ORB_FS_IO_ERROR;
    if (rename("/home/a", "/home/b") != -1 || errno != EIO || renames != 4) return 7;
    delete_status = ORB_FS_IO_ERROR;
    if (remove("/home/a") != -1 || errno != EIO || deletes != 2) return 5;
    delete_status = ORB_FS_UNSUPPORTED;
    if (remove("/home/a") != -1 || errno != ENOTSUP || deletes != 3) return 6;
    return 0;
}

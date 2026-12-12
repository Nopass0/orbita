#include "orbita.h"
#include "errno.h"

/* Map the finite, checked kernel SDK status space to the C library's error
 * namespace. Unknown statuses fail closed as an I/O error. */
static int fs_errno(int status) {
    switch (status) {
        case ORB_FS_BUFFER_TOO_SMALL: return ERANGE;
        case ORB_FS_NOT_FOUND: return ENOENT;
        case ORB_FS_UNSUPPORTED: return ENOTSUP;
        case ORB_FS_INVALID_ARGUMENT: return EINVAL;
        case ORB_FS_PERMISSION_DENIED: return EACCES;
        default: return EIO;
    }
}

int64_t orb_read_file(const char *path, size_t path_len, void *out, size_t capacity) {
    const int64_t result = orb_fs_read_into(path, path_len, out, capacity);
    if (result >= 0) return result;
    /* Normalize errors before negation: even an unexpected INT64_MIN is safe. */
    errno = result >= -ORB_FS_PERMISSION_DENIED ? fs_errno((int)-result) : EIO;
    return -1;
}

int orb_write_file(const char *path, size_t path_len, const void *data, size_t len) {
    const int status = orb_fs_write(path, path_len, data, len);
    if (status == ORB_FS_OK) return 0;
    errno = fs_errno(status);
    return -1;
}

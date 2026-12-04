#include "errno.h"
#include "orbita.h"
#include "string.h"

static int64_t fake_read;
static int fake_write;

int64_t orb_fs_read_into(const char *path, size_t path_len, void *out, size_t capacity) {
    (void)path; (void)path_len; (void)out; (void)capacity;
    return fake_read;
}

int orb_fs_write(const char *path, size_t path_len, const void *data, size_t len) {
    (void)path; (void)path_len; (void)data; (void)len;
    return fake_write;
}

int main(void) {
    static const int expected[] = {0, ERANGE, ENOENT, EIO, ENOTSUP, EINVAL};
    if (errno != 0 || &errno != orb_errno_location()) return 1;
    for (int status = ORB_FS_OK; status <= ORB_FS_INVALID_ARGUMENT; ++status) {
        errno = EDOM;
        fake_read = -status;
        fake_write = status;
        const int64_t read = orb_read_file("x", 1, NULL, 0);
        if (read != (status ? -1 : 0) || errno != (status ? expected[status] : EDOM)) return 2;
        errno = EDOM;
        const int write = orb_write_file("x", 1, NULL, 0);
        if (write != (status ? -1 : 0) || errno != (status ? expected[status] : EDOM)) return 3;
    }
    char output[7];
    errno = EDOM;
    fake_read = sizeof output;
    if (orb_read_file("x", 1, output, sizeof output) != sizeof output || errno != EDOM) return 4;
    fake_read = INT64_MIN;
    fake_write = -1;
    if (orb_read_file("x", 1, NULL, 0) != -1 || errno != EIO ||
        orb_write_file("x", 1, NULL, 0) != -1 || errno != EIO) return 5;
    if (strcmp(strerror(EILSEQ), "Illegal byte sequence") != 0 ||
        strcmp(strerror(1234567), "Unknown error") != 0 || errno != EIO) return 6;
    return 0;
}

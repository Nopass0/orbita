/* Exercise the C adapter without issuing Orbita system calls on a host. */
#include <errno.h>
#include <orbita.h>
#include <stdint.h>
#include <sys/random.h>
#include <unistd.h>

static int error_slot, calls, fail_at;
static uint64_t failure;
int *orb_errno_location(void) { return &error_slot; }

uint64_t orb_c_random_request(void *buffer, size_t length, uint64_t version) {
    if (!buffer || !length || length > 256 || version != UINT64_C(0x4f5242524e470001))
        return ORB_FS_INVALID_ARGUMENT;
    if (++calls == fail_at) return failure;
    for (size_t i = 0; i < length; ++i) ((unsigned char *)buffer)[i] = (unsigned char)calls;
    return version;
}

#define CHECK(test) do { if (!(test)) return __LINE__; } while (0)
int main(void) {
    unsigned char out[515] = {0};
    errno = EDOM;
    CHECK(getrandom(NULL, 0, 0) == 0 && getentropy(NULL, 0) == 0 && errno == EDOM);
    CHECK(getrandom(NULL, 1, 0) == -1 && errno == EFAULT);
    CHECK(getentropy(out, 257) == -1 && errno == EIO);
    CHECK(getrandom(out, 1, 4) == -1 && errno == EINVAL);
    CHECK(getrandom(out, SIZE_MAX, 0) == -1 && errno == EINVAL);
    CHECK(getrandom((void *)(UINTPTR_MAX - 2), 4, 0) == -1 && errno == EFAULT);
    CHECK(calls == 0);
    errno = EDOM;
    CHECK(getrandom(out + 1, 513, GRND_NONBLOCK | GRND_RANDOM) == 513);
    CHECK(errno == EDOM && calls == 3 && out[0] == 0 && out[514] == 0);
    for (size_t i = 0; i < 513; ++i) CHECK(out[i + 1] == i / 256 + 1);
    CHECK(getentropy(out, 256) == 0 && errno == EDOM && calls == 4);
    CHECK(out[0] == 4 && out[255] == 4 && out[256] == 1);

    const uint64_t replies[] = {
        0, ORB_FS_IO_ERROR, ORB_FS_UNSUPPORTED, ORB_FS_INVALID_ARGUMENT,
        UINT64_C(0x4f5242524e470002)
    };
    const int errors[] = {EIO, EIO, ENOSYS, EFAULT, EIO};
    for (size_t i = 0; i < sizeof replies / sizeof replies[0]; ++i) {
        failure = replies[i];
        fail_at = calls + 1;
        errno = 0;
        CHECK(getentropy(out, 1) == -1 && errno == errors[i] && out[0] == 4);
    }
    failure = ORB_FS_IO_ERROR;
    fail_at = calls + 2;
    CHECK(getrandom(out, 513, 0) == 256);
    CHECK(out[0] == calls - 1 && out[255] == out[0] && out[256] == 1);
    return 0;
}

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
/* Check all chunk-boundary lengths, valid flag combinations, and failure
 * positions. The mock writes exactly a successful chunk and nothing else. */
static int check_all_chunks(void) {
    const uint64_t replies[] = {
        ORB_FS_IO_ERROR, ORB_FS_UNSUPPORTED, ORB_FS_INVALID_ARGUMENT,
        0, UINT64_C(0x4f5242524e470002)
    };
    const int errors[] = {EIO, ENOSYS, EFAULT, EIO, EIO};
    const unsigned flags[] = {0, GRND_NONBLOCK, GRND_RANDOM, GRND_NONBLOCK | GRND_RANDOM};
    unsigned char guarded[1026];
    for (size_t length = 0; length <= 1024; ++length) {
        const size_t chunks = (length + 255) / 256;
        for (size_t flag = 0; flag < sizeof flags / sizeof flags[0]; ++flag) {
            for (size_t reply = 0; reply < sizeof replies / sizeof replies[0]; ++reply) {
                for (size_t fail = 1; fail <= chunks + 1; ++fail) {
                    calls = 0;
                    fail_at = (int)fail;
                    failure = replies[reply];
                    errno = EDOM;
                    for (size_t i = 0; i < sizeof guarded; ++i) guarded[i] = 0xa5;
                    const size_t done = fail > chunks ? length : (fail - 1) * 256;
                    const ssize_t expected = fail <= chunks && done == 0 ? -1 : (ssize_t)done;
                    CHECK(getrandom(guarded + 1, length, flags[flag]) == expected);
                    CHECK(calls == (int)(fail <= chunks ? fail : chunks));
                    CHECK(errno == (expected < 0 ? errors[reply] : EDOM));
                    CHECK(guarded[0] == 0xa5 && guarded[1025] == 0xa5);
                    for (size_t i = 0; i < 1024; ++i) {
                        const unsigned char expected_byte = i < done
                            ? (unsigned char)(i / 256 + 1) : 0xa5;
                        CHECK(guarded[i+1] == expected_byte);
                    }
                }
            }
        }
    }
    return 0;
}

/* getentropy has an all-or-error contract and a single 256-byte request.
 * Validate every permitted size and all recognized and unexpected replies. */
static int check_entropy_contract(void) {
    const uint64_t replies[] = {
        ORB_FS_IO_ERROR, ORB_FS_UNSUPPORTED, ORB_FS_INVALID_ARGUMENT,
        0, UINT64_C(0x4f5242524e470002)
    };
    const int errors[] = {EIO, ENOSYS, EFAULT, EIO, EIO};
    unsigned char guarded[258];
    for (size_t length = 0; length <= 257; ++length) {
        for (size_t reply = 0; reply < sizeof replies / sizeof replies[0]; ++reply) {
            for (int inject = 0; inject <= 1; ++inject) {
                calls = 0;
                fail_at = inject ? 1 : 0;
                failure = replies[reply];
                errno = EDOM;
                for (size_t i = 0; i < sizeof guarded; ++i) guarded[i] = 0xa5;
                const int oversized = length > 256;
                const int rejected = !oversized && length != 0 && inject;
                const size_t done = oversized || rejected ? 0 : length;
                CHECK(getentropy(guarded + 1, length) == (oversized || rejected ? -1 : 0));
                CHECK(calls == (!oversized && length != 0 ? 1 : 0));
                CHECK(errno == (oversized ? EIO : rejected ? errors[reply] : EDOM));
                CHECK(guarded[0] == 0xa5 && guarded[257] == 0xa5);
                for (size_t i = 0; i < 256; ++i) {
                    CHECK(guarded[i + 1] == (i < done ? 1 : 0xa5));
                }
            }
        }
    }
    return 0;
}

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
    const int chunk_result = check_all_chunks();
    if (chunk_result != 0) return chunk_result;
    return check_entropy_contract();
}

#include <errno.h>
#include <string.h>
#include <sys/stat.h>
#include "orbita.h"

static int64_t status;
static struct orb_stat source;
static unsigned calls;
static unsigned lstat_calls;
static mode_t last_mode;
static int guest_errno;

int *orb_errno_location(void) {
    return &guest_errno;
}

int64_t orb_std_stat(const void *path, size_t length, struct orb_stat *result) {
    ++calls;
    if (length != 7 || memcmp(path, "/object", 7) != 0) return -ORB_FS_INVALID_ARGUMENT;
    if (status == 0) *result = source;
    return status;
}

int64_t orb_std_lstat(const void *path, size_t length, struct orb_stat *result) {
    ++calls;
    ++lstat_calls;
    if (length != 7 || memcmp(path, "/object", 7) != 0) return -ORB_FS_INVALID_ARGUMENT;
    if (status == 0) *result = source;
    return status;
}

int64_t orb_std_chmod(const void *path, size_t length, uint32_t mode) {
    ++calls;
    if (length != 7 || memcmp(path, "/object", 7) != 0) return -ORB_FS_INVALID_ARGUMENT;
    last_mode = mode;
    return status;
}

#define REQUIRE(check) do { if (!(check)) return __LINE__; } while (0)

int main(void) {
    struct stat result;
    errno = EDOM;
    source = (struct orb_stat){.size = 34, .kind = 0, .mode = 0640, .uid = 1000, .gid = 2000};
    REQUIRE(stat("/object", &result) == 0 && S_ISREG(result.st_mode));
    REQUIRE(result.st_size == 34 && (result.st_mode & 07777U) == 0640U && errno == EDOM);
    REQUIRE(result.st_uid == 1000U && result.st_gid == 2000U);
    source = (struct orb_stat){.size = 0, .kind = 1, .mode = 01755, .uid = 0, .gid = 5};
    REQUIRE(stat("/object", &result) == 0 && S_ISDIR(result.st_mode));
    REQUIRE(result.st_size == 0 && (result.st_mode & 07777U) == 01755U);
    REQUIRE(result.st_uid == 0U && result.st_gid == 5U);

    errno = EDOM;
    source = (struct orb_stat){.size = 12, .kind = 2, .mode = 0777, .uid = 1001, .gid = 2002};
    REQUIRE(lstat("/object", &result) == 0 && S_ISLNK(result.st_mode));
    REQUIRE(result.st_size == 12 && (result.st_mode & 07777U) == 0777U && errno == EDOM);
    REQUIRE(result.st_uid == 1001U && result.st_gid == 2002U);
    source = (struct orb_stat){.size = 99, .kind = 1, .mode = 0755, .uid = 7, .gid = 8};
    REQUIRE(lstat("/object", &result) == 0 && S_ISDIR(result.st_mode));
    REQUIRE(result.st_size == 0 && (result.st_mode & 07777U) == 0755U);
    REQUIRE(result.st_uid == 7U && result.st_gid == 8U);
    REQUIRE(chmod("/object", S_IRUSR | S_IWUSR) == 0 && last_mode == 0600U && errno == EDOM);

    memset(&result, 0x3c, sizeof result);
    struct stat before;
    memcpy(&before, &result, sizeof result);
    const struct { int64_t code; int expected; } failures[] = {
        {-ORB_FS_NOT_FOUND, ENOENT}, {-ORB_FS_INVALID_ARGUMENT, EINVAL},
        {-ORB_FS_UNSUPPORTED, ENOTSUP}, {-ORB_FS_PERMISSION_DENIED, EACCES},
        {-ORB_FS_IO_ERROR, EIO}, {ORB_FS_UNSUPPORTED, EIO},
    };
    for (size_t i = 0; i < sizeof failures / sizeof *failures; ++i) {
        status = failures[i].code;
        REQUIRE(stat("/object", &result) == -1 && errno == failures[i].expected);
        REQUIRE(memcmp(&result, &before, sizeof result) == 0);
        REQUIRE(lstat("/object", &result) == -1 && errno == failures[i].expected);
        REQUIRE(memcmp(&result, &before, sizeof result) == 0);
        REQUIRE(chmod("/object", 0600) == -1 && errno == failures[i].expected);
    }
    status = 0;
    source = (struct orb_stat){.size = 0, .kind = 3, .mode = 0};
    REQUIRE(stat("/object", &result) == -1 && errno == EIO);
    REQUIRE(lstat("/object", &result) == -1 && errno == EIO);
    source = (struct orb_stat){.size = 0, .kind = 2, .mode = 0};
    REQUIRE(stat("/object", &result) == -1 && errno == EIO);
    source = (struct orb_stat){.size = UINT64_MAX, .kind = 0, .mode = 0};
    REQUIRE(stat("/object", &result) == -1 && errno == EOVERFLOW);
    source = (struct orb_stat){.size = UINT64_MAX, .kind = 2, .mode = 0};
    REQUIRE(lstat("/object", &result) == -1 && errno == EOVERFLOW);
    REQUIRE(memcmp(&result, &before, sizeof result) == 0);
    const unsigned checked_calls = calls;
    const unsigned checked_lstat_calls = lstat_calls;
    REQUIRE(stat(NULL, &result) == -1 && errno == EINVAL);
    REQUIRE(stat("", &result) == -1 && errno == EINVAL);
    REQUIRE(stat("/object", NULL) == -1 && errno == EINVAL);
    REQUIRE(lstat(NULL, &result) == -1 && errno == EINVAL);
    REQUIRE(lstat("", &result) == -1 && errno == EINVAL);
    REQUIRE(lstat("/object", NULL) == -1 && errno == EINVAL);
    REQUIRE(chmod(NULL, 0600) == -1 && errno == EINVAL);
    REQUIRE(chmod("", 0600) == -1 && errno == EINVAL);
    REQUIRE(chmod("/object", S_IFREG | 0600U) == -1 && errno == EINVAL);
    REQUIRE(calls == checked_calls && lstat_calls == checked_lstat_calls);
    REQUIRE(checked_lstat_calls > 0 && memcmp(&result, &before, sizeof result) == 0);
    return 0;
}

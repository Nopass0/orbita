#include <errno.h>
#include <stdint.h>
#include <time.h>
#include "orbita.h"

static int error_slot;
static int64_t reading;
static unsigned calls;
int *orb_errno_location(void) { return &error_slot; }
int64_t orb_c_unix_seconds(void) { ++calls; return reading; }

int main(void) {
    time_t destination = -9;
    struct timespec out = {-8, 777};
    errno = EDOM;
    if (time(&destination) != 0 || destination != 0 || errno != EDOM || calls != 1)
        return 1;
    reading = 4;
    if (timespec_get(&out, TIME_UTC) != TIME_UTC || out.tv_sec != 4 || out.tv_nsec != 0
        || errno != EDOM || calls != 2) return 2;
    reading = INT64_MAX;
    if (time(NULL) != INT64_MAX || errno != EDOM || calls != 3) return 3;
    if (timespec_get(NULL, TIME_UTC) != 0 || errno != EINVAL || calls != 3 ||
        timespec_get(&out, -1) != 0 || errno != EINVAL || calls != 3 ||
        out.tv_sec != 4 || out.tv_nsec != 0) return 4;
    reading = -ORB_FS_UNSUPPORTED;
    if (time(&destination) != -1 || destination != -1 || errno != ENOSYS ||
        timespec_get(&out, TIME_UTC) != 0 || errno != ENOSYS || out.tv_sec != 4)
        return 5;
    reading = -ORB_FS_IO_ERROR;
    out.tv_nsec = 13;
    if (time(NULL) != -1 || errno != EIO || timespec_get(&out, TIME_UTC) != 0 ||
        errno != EIO || out.tv_sec != 4 || out.tv_nsec != 13 || calls != 7) return 6;
    return 0;
}

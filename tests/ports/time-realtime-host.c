#include <errno.h>
#include <stdint.h>
#include <time.h>
#include "orbita.h"

static int error_slot;
static int64_t reading;
static unsigned calls, monotonic_calls, availability_checks;
static int realtime_available;
int orb_c_realtime_available(void) { ++availability_checks; return realtime_available; }
int *orb_errno_location(void) { return &error_slot; }
int64_t orb_c_unix_seconds(void) { ++calls; return reading; }
uint64_t orb_std_millis(void) { ++monotonic_calls; return 1001; }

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
    if (clock_gettime(CLOCK_REALTIME, &out) != -1 || errno != EIO ||
        out.tv_sec != 4 || out.tv_nsec != 13 || calls != 8) return 7;
    reading = -ORB_FS_UNSUPPORTED;
    if (clock_gettime(CLOCK_REALTIME, &out) != -1 || errno != ENOSYS ||
        out.tv_sec != 4 || out.tv_nsec != 13 || calls != 9) return 8;
    if (clock_gettime(CLOCK_REALTIME, NULL) != -1 || errno != EINVAL ||
        clock_gettime(-1, &out) != -1 || errno != EINVAL ||
        out.tv_sec != 4 || out.tv_nsec != 13 || calls != 9) return 9;
    for (unsigned n = 0; n < 2; ++n) {
        reading = n ? INT64_MAX : 0;
        errno = EDOM;
        if (clock_gettime(CLOCK_REALTIME, &out) != 0 || errno != EDOM ||
            out.tv_sec != reading || out.tv_nsec != 0 || calls != n + 10 ||
            monotonic_calls != 0) return 10;
    }
    if (clock_gettime(CLOCK_MONOTONIC, &out) != 0 || errno != EDOM ||
        out.tv_sec != 1 || out.tv_nsec != 1000000L || calls != 11 ||
        monotonic_calls != 1) return 11;
    out = (struct timespec){-8, 777};
    reading = -ORB_FS_IO_ERROR; /* A resolution query must not read the RTC. */
    if (clock_getres(-1, &out) != -1 || errno != EINVAL ||
        out.tv_sec != -8 || out.tv_nsec != 777 || availability_checks != 0) return 12;
    if (clock_getres(CLOCK_REALTIME, &out) != -1 || errno != ENOSYS ||
        out.tv_sec != -8 || out.tv_nsec != 777 || availability_checks != 1 ||
        clock_getres(CLOCK_REALTIME, NULL) != -1 || errno != ENOSYS ||
        availability_checks != 2) return 13;
    realtime_available = 1;
    errno = EDOM;
    if (clock_getres(CLOCK_REALTIME, &out) != 0 || errno != EDOM ||
        out.tv_sec != 1 || out.tv_nsec != 0 ||
        clock_getres(CLOCK_REALTIME, NULL) != 0 || errno != EDOM ||
        availability_checks != 4) return 14;
    if (clock_getres(CLOCK_MONOTONIC, &out) != 0 || errno != EDOM ||
        out.tv_sec != 0 || out.tv_nsec != 1000000L ||
        clock_getres(CLOCK_MONOTONIC, NULL) != 0 || errno != EDOM ||
        availability_checks != 4 || calls != 11 || monotonic_calls != 1) return 15;
    out = (struct timespec){-9, 321};
    if (timespec_getres(&out, 0) != 0 || errno != EINVAL ||
        out.tv_sec != -9 || out.tv_nsec != 321 ||
        timespec_getres(NULL, -1) != 0 || errno != EINVAL ||
        availability_checks != 4) return 16;
    realtime_available = 0;
    if (timespec_getres(&out, TIME_UTC) != 0 || errno != ENOSYS ||
        out.tv_sec != -9 || out.tv_nsec != 321 ||
        timespec_getres(NULL, TIME_UTC) != 0 || errno != ENOSYS ||
        availability_checks != 6) return 17;
    realtime_available = 1;
    errno = EDOM;
    if (timespec_getres(&out, TIME_UTC) != TIME_UTC || errno != EDOM ||
        out.tv_sec != 1 || out.tv_nsec != 0 ||
        timespec_getres(NULL, TIME_UTC) != TIME_UTC || errno != EDOM ||
        availability_checks != 8 || calls != 11 || monotonic_calls != 1) return 18;
    return 0;
}

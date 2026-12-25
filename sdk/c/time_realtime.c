/* RTC-backed ISO C wall clock; UTC conversions and monotonic time stay separate. */
#include <errno.h>
#include <time.h>
#include "orbita.h"

extern int64_t orb_c_unix_seconds(void);
extern int orb_c_realtime_available(void);

int clock_getres(clockid_t clock, struct timespec *out) {
    struct timespec resolution = {0, 1000000L};
    if (clock == CLOCK_REALTIME) {
        if (!orb_c_realtime_available()) {
            errno = ENOSYS;
            return -1;
        }
        resolution.tv_sec = 1;
        resolution.tv_nsec = 0;
    } else if (clock != CLOCK_MONOTONIC) {
        errno = EINVAL;
        return -1;
    }
    if (out != NULL) *out = resolution;
    return 0;
}

static time_t read_utc_seconds(void) {
    const int64_t seconds = orb_c_unix_seconds();
    if (seconds >= 0) return (time_t)seconds;
    errno = seconds == -ORB_FS_UNSUPPORTED ? ENOSYS : EIO;
    return (time_t)-1;
}

time_t time(time_t *out) {
    const time_t seconds = read_utc_seconds();
    if (out != NULL) *out = seconds;
    return seconds;
}

int timespec_get(struct timespec *out, int base) {
    if (out == NULL || base != TIME_UTC) {
        errno = EINVAL;
        return 0;
    }
    const time_t seconds = read_utc_seconds();
    if (seconds == (time_t)-1) return 0;
    const struct timespec result = {seconds, 0};
    *out = result;
    return TIME_UTC;
}

int timespec_getres(struct timespec *out, int base) {
    if (base != TIME_UTC) {
        errno = EINVAL;
        return 0;
    }
    return clock_getres(CLOCK_REALTIME, out) == 0 ? TIME_UTC : 0;
}

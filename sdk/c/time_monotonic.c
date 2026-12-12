#include <errno.h>
#include <stdint.h>
#include <time.h>

extern uint64_t orb_std_millis(void);

extern int64_t orb_rtc_seconds(void);

time_t time(time_t *out) {
    time_t seconds = orb_rtc_seconds();
    if (seconds < 0) {
        errno = EIO;
        seconds = -1;
    }
    if (out) *out = seconds;
    return seconds;
}

int timespec_get(struct timespec *out, int base) {
    if (base != TIME_UTC) return 0;
    return clock_gettime(CLOCK_REALTIME, out) == 0 ? base : 0;
}

int clock_gettime(clockid_t clock, struct timespec *out) {
    if (clock == CLOCK_REALTIME && out) {
        const time_t seconds = time(NULL);
        if (seconds < 0) return -1;
        *out = (struct timespec){seconds, 0};
        return 0;
    }
    if (clock != CLOCK_MONOTONIC || out == NULL) {
        errno = EINVAL;
        return -1;
    }
    const uint64_t millis = orb_std_millis();
    /* Even UINT64_MAX / 1000 fits in signed 64-bit time_t. */
    const struct timespec result = {
        (time_t)(millis / 1000), (long)((millis % 1000) * 1000000),
    };
    *out = result;
    return 0;
}

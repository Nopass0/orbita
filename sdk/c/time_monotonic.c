#include <errno.h>
#include <stdint.h>
#include <time.h>

extern uint64_t orb_std_millis(void);

int clock_gettime(clockid_t clock, struct timespec *out) {
    if (clock == CLOCK_REALTIME && out != NULL)
        return timespec_get(out, TIME_UTC) == TIME_UTC ? 0 : -1;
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

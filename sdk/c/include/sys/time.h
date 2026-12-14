#ifndef ORBITA_SYS_TIME_H
#define ORBITA_SYS_TIME_H

/* Orbita exposes a single microsecond-resolution timeval shape for select.
 * The kernel clock itself is millisecond resolution. */
#include <time.h>

#ifdef __cplusplus
extern "C" {
#endif

struct timeval {
    time_t tv_sec;
    int64_t tv_usec;
};

/* The ABI has no time zone database; the second argument is accepted and
 * ignored. Realtime uses the RTC at one-second resolution, so tv_usec is 0.
 * Returns 0 on success, -1 with EINVAL/ENOSYS/EIO on failure. */
struct timezone {
    int tz_minuteswest;
    int tz_dsttime;
};
int gettimeofday(struct timeval *value, struct timezone *zone);

#ifdef __cplusplus
}
#endif

#endif

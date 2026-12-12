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

#ifdef __cplusplus
}
#endif

#endif

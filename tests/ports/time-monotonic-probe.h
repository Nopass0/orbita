#ifndef ORBITA_TIME_MONOTONIC_PROBE_H
#define ORBITA_TIME_MONOTONIC_PROBE_H

#include <errno.h>
#include <time.h>

/* Run in both freestanding C and C++ fixtures. Never infer progress from
 * success alone: require a real later sample and check every observed sample. */
static int time_monotonic_probe(void) {
    struct timespec previous = {9, 37};
    if (clock_gettime(-1, &previous) != -1 || errno != EINVAL ||
        previous.tv_sec != 9 || previous.tv_nsec != 37) return 0;
    errno = ERANGE;
    if (clock_gettime(CLOCK_MONOTONIC, &previous) != 0 || errno != ERANGE ||
        previous.tv_sec < 0 || previous.tv_nsec < 0 ||
        previous.tv_nsec >= 1000000000L || previous.tv_nsec % 1000000L) return 0;
    for (unsigned i = 0; i < 1000000; ++i) {
        struct timespec current;
        if (clock_gettime(CLOCK_MONOTONIC, &current) != 0 ||
            current.tv_nsec < 0 || current.tv_nsec >= 1000000000L ||
            current.tv_nsec % 1000000L || current.tv_sec < previous.tv_sec ||
            (current.tv_sec == previous.tv_sec && current.tv_nsec < previous.tv_nsec)) return 0;
        if (current.tv_sec != previous.tv_sec || current.tv_nsec != previous.tv_nsec) return 1;
    }
    return 0;
}

#endif

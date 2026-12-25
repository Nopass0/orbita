/* POSIX gettimeofday over the existing RTC-backed wall clock. */
#include <errno.h>
#include <sys/time.h>

int gettimeofday(struct timeval *value, struct timezone *zone) {
    (void)zone;
    if (value == NULL) {
        errno = EINVAL;
        return -1;
    }
    struct timespec now;
    if (clock_gettime(CLOCK_REALTIME, &now) != 0) return -1;
    value->tv_sec = now.tv_sec;
    value->tv_usec = now.tv_nsec / 1000;
    return 0;
}

/* Use the kernel interface directly even on hosts with a vDSO. */
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

static int valid(const struct timespec *t) {
    return t->tv_sec > 0 && t->tv_nsec >= 0 && t->tv_nsec < 1000000000L;
}

int main(void) {
    time_t last = 0;
    for (unsigned i = 0; i < 8192; ++i) {
        struct timespec real, coarse;
        struct timeval tv;
        time_t copy = -1;
        long sec = syscall(SYS_time, i % 2 ? &copy : NULL);
        if (sec <= 0 || sec < last || copy != (i % 2 ? sec : -1))
            return 1;
        if (syscall(SYS_gettimeofday, &tv, NULL) || tv.tv_sec < sec ||
            tv.tv_usec < 0 || tv.tv_usec >= 1000000)
            return 2;
        if (syscall(SYS_clock_gettime, CLOCK_REALTIME, &real) || !valid(&real) ||
            real.tv_sec < tv.tv_sec ||
            (real.tv_sec == tv.tv_sec && real.tv_nsec / 1000 < tv.tv_usec))
            return 3;
        /* Coarse clocks may lag realtime across a second boundary. */
        if (syscall(SYS_clock_gettime, CLOCK_REALTIME_COARSE, &coarse) ||
            !valid(&coarse) || coarse.tv_sec + 1 < real.tv_sec)
            return 4;
        last = sec;
    }
    errno = 0;
    if (syscall(SYS_clock_gettime, CLOCK_REALTIME, NULL) != -1 || errno != EFAULT)
        return 5;
    time_t copy;
    long sec = syscall(SYS_time, &copy);
    if (sec < last || copy != sec)
        return 6;
    puts("32768 wall clock calls verified");
    return 0;
}

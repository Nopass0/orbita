/* Run the same dynamic PIE on both kernels. Only the guest measures the
 * program. Use syscall() explicitly, so libc cannot satisfy a cached call. */
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

static int valid(const struct timespec *v) {
    return v->tv_sec >= 0 && v->tv_nsec >= 0 && v->tv_nsec < 1000000000L;
}

int main(void) {
    long pid = syscall(SYS_getpid);
    long tid = syscall(SYS_gettid);
    long user = syscall(SYS_getuid);
    long group = syscall(SYS_getgid);
    if (pid <= 0 || tid <= 0 || user < 0 || group < 0) return 1;
    struct timespec prior = {0, 0}, current, tick;
    for (unsigned i = 0; i < 8192; ++i) {
        if (syscall(SYS_getpid) != pid || syscall(SYS_gettid) != tid ||
            syscall(SYS_getuid) != user || syscall(SYS_getgid) != group ||
            syscall(SYS_geteuid) != user || syscall(SYS_getegid) != group)
            return 2;
        if (syscall(SYS_clock_gettime, CLOCK_MONOTONIC, &current) ||
            !valid(&current) || current.tv_sec < prior.tv_sec ||
            (current.tv_sec == prior.tv_sec && current.tv_nsec < prior.tv_nsec))
            return 3;
        prior = current;
        if (syscall(SYS_clock_getres, CLOCK_MONOTONIC, &tick) || !valid(&tick) ||
            tick.tv_sec != 0 || tick.tv_nsec < 1)
            return 4;
    }
    /* Force the regular handler, then verify the next call still works. */
    errno = 0;
    if (syscall(SYS_clock_gettime, CLOCK_MONOTONIC, (void *)0) != -1 || errno != EFAULT)
        return 5;
    if (syscall(SYS_gettid) != tid) return 6;
    puts("65536 local calls verified");
    return 0;
}

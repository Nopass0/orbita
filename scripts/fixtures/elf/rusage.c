/* Linux x86-64 direct process accounting. Build and stage with:
 * x86_64-linux-gnu-gcc -std=c17 -O2 -Wall -Wextra -Werror -fPIE -pie \
 *   -Wl,-z,now scripts/fixtures/elf/rusage.c -o target/orb-cpu
 * orbita-build import-linux "$ROOT" target/orb-cpu target/orb-cpu.orbimg
 * orbita-build verify target/orb-cpu.orbimg
 * Install /pkg/orb-cpu.orbimg, then run qemu-linux-commands.py --cases rusage.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <stdint.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

_Static_assert(sizeof(struct rusage) == 144, "x86-64 native rusage");

static long cpu_us(const struct rusage *r) {
    return (r->ru_utime.tv_sec + r->ru_stime.tv_sec) * 1000000L
        + r->ru_utime.tv_usec + r->ru_stime.tv_usec;
}

static int usage(int who, struct rusage *r) {
    return syscall(SYS_getrusage, who, r) != 0
        || (unsigned long)r->ru_utime.tv_usec >= 1000000
        || (unsigned long)r->ru_stime.tv_usec >= 1000000;
}

static long clock_us(clockid_t id) {
    struct timespec t;
    if (syscall(SYS_clock_gettime, id, &t)) return -1;
    return t.tv_sec * 1000000L + t.tv_nsec / 1000;
}

static int same(const struct rusage *a, const struct rusage *b) {
    return a->ru_utime.tv_sec == b->ru_utime.tv_sec &&
           a->ru_utime.tv_usec == b->ru_utime.tv_usec &&
           a->ru_stime.tv_sec == b->ru_stime.tv_sec &&
           a->ru_stime.tv_usec == b->ru_stime.tv_usec &&
           a->ru_maxrss == b->ru_maxrss;
}

int main(void) {
    struct rusage a, b, peek, reaped, children;
    if (syscall(SYS_getrusage, 2, &a) != -1 || errno != EINVAL) return 1;
    if (syscall(SYS_getrusage, RUSAGE_SELF, 0L) != -1 || errno != EFAULT) return 2;
    if (usage(RUSAGE_CHILDREN, &children) || cpu_us(&children) || children.ru_maxrss)
        return 3;

    long wall = clock_us(CLOCK_MONOTONIC), proc = clock_us(CLOCK_PROCESS_CPUTIME_ID);
    long thread = clock_us(CLOCK_THREAD_CPUTIME_ID);
    if (wall < 0 || proc < 0 || thread < 0 || usage(RUSAGE_SELF, &a)) return 4;
    struct timespec delay = {0, 50000000};
    if (syscall(SYS_nanosleep, &delay, NULL) || usage(RUSAGE_SELF, &b)) return 5;
    long dt = clock_us(CLOCK_MONOTONIC) - wall;
    long dp = clock_us(CLOCK_PROCESS_CPUTIME_ID) - proc;
    long du = clock_us(CLOCK_THREAD_CPUTIME_ID) - thread;
    if (dt < 45000 || dp < 0 || du < 0 || cpu_us(&b) < cpu_us(&a)
        || dp + 20000 > dt || du + 20000 > dt || cpu_us(&b) - cpu_us(&a) + 20000 > dt)
        return 6;
    if (usage(RUSAGE_THREAD, &a) || a.ru_maxrss != b.ru_maxrss) return 7;

    long child = syscall(SYS_fork);
    if (child < 0) return 8;
    if (child == 0) {
        const size_t reserve = 64u << 20, active = 4u << 20;
        void *p = mmap(NULL, reserve, PROT_NONE, MAP_ANONYMOUS | MAP_PRIVATE, -1, 0);
        if (p == MAP_FAILED || usage(RUSAGE_SELF, &a)) _exit(31);
        if (mprotect(p, active, PROT_READ | PROT_WRITE)) _exit(32);
        for (size_t i = 0; i < active; i += 4096) ((volatile unsigned char *)p)[i] = 7;
        volatile uint64_t sum = 1;
        for (unsigned i = 1; i < 500000; ++i) sum = sum * 33 + i;
        if (usage(RUSAGE_SELF, &b) || cpu_us(&b) <= cpu_us(&a)
            || b.ru_maxrss <= a.ru_maxrss || b.ru_maxrss - a.ru_maxrss > 8192)
            _exit(33);
        if (munmap(p, reserve) || usage(RUSAGE_THREAD, &a) || a.ru_maxrss < b.ru_maxrss)
            _exit(34);
        _exit(17);
    }
    siginfo_t info;
    if (syscall(SYS_waitid, P_PID, child, &info, WEXITED | WNOWAIT, &peek)
        || info.si_pid != child || info.si_status != 17 || cpu_us(&peek) <= 0
        || peek.ru_maxrss < 2048) return 9;
    if (usage(RUSAGE_CHILDREN, &children) || cpu_us(&children) || children.ru_maxrss)
        return 10;
    int status;
    if (syscall(SYS_wait4, child, &status, 0, &reaped) != child || status != (17 << 8))
        return 11;
    if (!same(&peek, &reaped) || usage(RUSAGE_CHILDREN, &children)
        || !same(&reaped, &children)) return 12;
    static const char ok[] = "rusage cpu sleep excluded, thread, child RSS, WNOWAIT and wait4 agree\n";
    return write(1, ok, sizeof(ok) - 1) != sizeof(ok) - 1;
}

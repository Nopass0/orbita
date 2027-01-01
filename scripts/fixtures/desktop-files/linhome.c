/* Static x86-64 Linux ABI, linked without libc. The build host only imports
 * this program. Orbita executes the resulting ORBIMG in a fresh user root. */
#include "linux_call.h"

#ifdef STACK_PROBE
#include "stack_probe.h"

static long signal_call(long nr, long a, long b, long c) {
    register long width __asm__("r10") = 8;
    long result;
    __asm__ volatile ("syscall" : "=a"(result)
                      : "a"(nr), "D"(a), "S"(b), "d"(c), "r"(width)
                      : "rcx", "r11", "memory");
    return result;
}

static int signals(Word group) {
    /* First kernel read, first kernel write across a group boundary,
     * then two overlapping ranges extending into opposite guards. */
    Word *old = (Word *)(group - 8*GROUP - 8);
    if (signal_call(13, 10, group - 6*GROUP, (long)old) ||
        old[0] || old[1] || old[2] || old[3]) return 32;
    if (signal_call(13, 10, group - 63*GROUP - 8, 0) != -14 ||
        signal_call(13, 10, 0, group + GROUP - 8) != -14) return 33;
    if (signal_call(14, 0, group - 10*GROUP, group - 11*GROUP) ||
        *(volatile Word *)(group - 11*GROUP)) return 34;
    /* sigaltstack validates a writable range without writing into it.
     * A subsequent query must report the exact installed address and size. */
    Word alt[] = {group - 16*GROUP - 2048, 0, 4096};
    Word *after = (Word *)(group - 18*GROUP);
    if (invoke(131, (long)alt, 0, 0) || invoke(131, 0, (long)after, 0) ||
        after[0] != alt[0] || after[1] || after[2] != alt[2] ||
        *(volatile Word *)alt[0] || *(volatile Word *)(alt[0] + 4088)) return 35;
    return 0;
}
#endif

#ifdef ALLOCATION_PROBE
/* Use the Linux x86-64 register contract directly. No helper file or
 * filesystem service is installed on the test disk. */
static long reserve(long fd, long flags, long start, long length) {
    register long len __asm__("r10") = length;
    long result;
    __asm__ volatile ("syscall" : "=a"(result)
                      : "a"(285L), "D"(fd), "S"(flags), "d"(start), "r"(len)
                      : "rcx", "r11", "memory");
    return result;
}

static int reservation(long fd) {
    unsigned long st[18];
    if (reserve(fd, 1, 1, 8192)) return 51;
    if (invoke(5, fd, (long)st, 0) || st[0] != 2 || st[6] || !st[7] ||
        st[8] * 512 < 8193 || st[8] * 512 >= 8193 + st[7]) return 52;
    unsigned long charge = st[8];
    if (reserve(fd, 0, 0, 1024)) return 53;
    if (invoke(5, fd, (long)st, 0) || st[6] != 1024 || st[8] != charge ||
        invoke(8, fd, 0, 1) != 0) return 54;
    return 0;
}

static int commit_prefix(long fd, unsigned long bytes) {
    unsigned long st[18];
    if (invoke(77, fd, bytes, 0) || invoke(5, fd, (long)st, 0) || st[6] != bytes ||
        !st[7] || st[8]*512 != st[7]) return 55;
    return 0;
}
#endif

#ifdef TIMESTAMP_PROBE
/* Linux x86-64 utimensat(fd, NULL, times, 0). The access instant
 * deliberately falls one nanosecond before the Unix epoch. */
static int stamp(long fd) {
    long times[4] = {-1, 999999999, 1720001234, 123456789};
    register long flags __asm__("r10") = 0;
    long result, st[18];
    __asm__ volatile ("syscall" : "=a"(result)
                      : "a"(280L), "D"(fd), "S"(0L), "d"((long)times), "r"(flags)
                      : "rcx", "r11", "memory");
    if (result) return 61;
    if (invoke(5, fd, (long)st, 0)) return 62;
    for (int i = 0; i < 4; i++)
        if (times[i] != st[9 + i]) return 63;
    return 0;
}
#endif

static int save(void) {
    static const char input[] = "deskseed";
    static const char output[] = "linresult";
    static const char prefix[] = "linux:";
#if defined(TIMESTAMP_PROBE) && defined(ALLOCATION_PROBE)
    static const char message[] = "linux reserved and verified timestamps\n";
#elif defined(TIMESTAMP_PROBE)
    static const char message[] = "linux verified timestamps\n";
#elif defined(ALLOCATION_PROBE)
    static const char message[] = "linux reserved and saved\n";
#else
    static const char message[] = "linux saved\n";
#endif
    enum { capacity = 64 };
#ifdef STACK_PROBE
    Word group = stack_group();
    if (!probe(group)) return 31;
    int error = signals(group);
    if (error) return error;
    char *bytes = (char *)(group - 12*GROUP - 1);
#else
    char bytes[capacity];
#endif
    long fd = invoke(2, (long)input, 0, 0);  /* open(O_RDONLY) */
    if (fd < 0) return 11;
    long n = invoke(0, fd, (long)bytes, capacity);
    if (n <= 0 || n == capacity) return 12;
    if (invoke(3, fd, 0, 0)) return 13;
#ifdef WIN_TAB_PROBE
    /* The terminal's Tab key requests completion. Supply an actual tab
     * through a regular file and the shell's quoted command substitution. */
    static const char text[] = "two\twords";
    fd = invoke(2, (long)"lintab", 1 | 64 | 128, 0600);
    if (fd < 0 || invoke(1, fd, (long)text, sizeof(text)-1) != sizeof(text)-1 ||
        invoke(3, fd, 0, 0)) return 43;
#endif
#ifdef WIN_TREE_PROBE
    if (n != 16 || invoke(83, (long)"prior", 0700, 0)) return 41;
    fd = invoke(2, (long)"prior/cache", 1 | 64 | 128, 0600);
    if (fd < 0 || invoke(1, fd, (long)bytes, n) != n || invoke(3, fd, 0, 0)) return 42;
#endif
    fd = invoke(2, (long)output, 1 | 64 | 128, 0600); /* O_WRONLY|O_CREAT|O_EXCL */
    if (fd < 0) return 14;
#ifdef ALLOCATION_PROBE
    int rc = reservation(fd);
    if (rc) return rc;
#endif
    if (invoke(1, fd, (long)prefix, sizeof(prefix)-1) != sizeof(prefix)-1) return 15;
    if (invoke(1, fd, (long)bytes, n) != n) return 16;
#ifdef ALLOCATION_PROBE
    rc = commit_prefix(fd, sizeof(prefix)-1 + n);
    if (rc) return rc;
#endif
#ifdef TIMESTAMP_PROBE
    int checked = stamp(fd);
    if (checked) return checked;
#endif
    if (invoke(74, fd, 0, 0)) return 17; /* fsync */
    if (invoke(3, fd, 0, 0)) return 18;
    return invoke(1, 1, (long)message, sizeof(message)-1) == sizeof(message)-1 ? 0 : 19;
}

void _start(void) {
    invoke(60, save(), 0, 0);  /* exit */
    __builtin_unreachable();
}

/* Static x86-64 Linux ABI, linked without libc. The build host only imports
 * this program. Orbita executes the resulting ORBIMG in a fresh user root. */
static long invoke(long nr, long a, long b, long c) {
    long result;
    __asm__ volatile ("syscall" : "=a"(result)
                      : "a"(nr), "D"(a), "S"(b), "d"(c)
                      : "rcx", "r11", "memory");
    return result;
}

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

static int save(void) {
    static const char input[] = "deskseed";
    static const char output[] = "linresult";
    static const char prefix[] = "linux:";
    static const char message[] = "linux saved\n";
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
    fd = invoke(2, (long)output, 1 | 64 | 128, 0600); /* O_WRONLY|O_CREAT|O_EXCL */
    if (fd < 0) return 14;
    if (invoke(1, fd, (long)prefix, sizeof(prefix)-1) != sizeof(prefix)-1) return 15;
    if (invoke(1, fd, (long)bytes, n) != n) return 16;
    if (invoke(74, fd, 0, 0)) return 17; /* fsync */
    if (invoke(3, fd, 0, 0)) return 18;
    return invoke(1, 1, (long)message, sizeof(message)-1) == sizeof(message)-1 ? 0 : 19;
}

void _start(void) {
    invoke(60, save(), 0, 0);  /* exit */
    __builtin_unreachable();
}

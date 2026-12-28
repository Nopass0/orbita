/* Static x86-64 Linux ABI, linked without libc. The build host only imports
 * this program. Orbita executes the resulting ORBIMG in a fresh user root. */
static long invoke(long nr, long a, long b, long c) {
    long result;
    __asm__ volatile ("syscall" : "=a"(result)
                      : "a"(nr), "D"(a), "S"(b), "d"(c)
                      : "rcx", "r11", "memory");
    return result;
}

static int save(void) {
    static const char input[] = "deskseed";
    static const char output[] = "linresult";
    static const char prefix[] = "linux:";
    static const char message[] = "linux saved\n";
    char bytes[64];
    long fd = invoke(2, (long)input, 0, 0);  /* open(O_RDONLY) */
    if (fd < 0) return 11;
    long n = invoke(0, fd, (long)bytes, sizeof(bytes));
    if (n <= 0 || n == sizeof(bytes)) return 12;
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

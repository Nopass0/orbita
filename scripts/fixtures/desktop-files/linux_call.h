/* Three-argument Linux x86-64 syscall for both desktop probes. */
static long invoke(long nr, long a, long b, long c) {
    long result;
    __asm__ volatile ("syscall" : "=a"(result)
                      : "a"(nr), "D"(a), "S"(b), "d"(c)
                      : "rcx", "r11", "memory");
    return result;
}

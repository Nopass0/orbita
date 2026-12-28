/* The ordinary Linux build may have an arbitrary coarse-clock tick.
 * --reference compares only properties shared with other kernels.
 * Always enter the kernel explicitly, even when libc supplies a vDSO. */
#define _GNU_SOURCE
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

static int sample(clockid_t clock, uint64_t *ns) {
    struct timespec t;
    if (syscall(SYS_clock_gettime, clock, &t) || t.tv_sec < 0 ||
        t.tv_nsec < 0 || t.tv_nsec >= 1000000000L) return 1;
    *ns = (uint64_t)t.tv_sec * UINT64_C(1000000000) + (uint64_t)t.tv_nsec;
    return 0;
}

int main(int argc, char **argv) {
    int host = argc == 2 && !strcmp(argv[1], "--reference");
    if (argc != 1 && !host) return 1;
    unsigned detailed = 0;
    uint64_t prev = 0, last_wall = 0;
    for (int i = 0; i < 2048; ++i) {
        uint64_t first, coarse, second, wall, after;
        struct timeval tv;
        if (sample(CLOCK_MONOTONIC, &first) || first < prev) return 2;
        if (sample(CLOCK_MONOTONIC_COARSE, &coarse)) return 3;
        if (sample(CLOCK_MONOTONIC, &second) || second < first) return 4;
        if (!host && (coarse % 1000000 || coarse < first - first % 1000000 ||
                      coarse > second)) return 5;
        if (sample(CLOCK_REALTIME, &wall) || wall < last_wall) return 6;
        if (syscall(SYS_gettimeofday, &tv, NULL) || tv.tv_sec < 0 ||
            tv.tv_usec < 0 || tv.tv_usec >= 1000000) return 7;
        if (sample(CLOCK_REALTIME, &after)) return 8;
        uint64_t us = (uint64_t)tv.tv_sec * UINT64_C(1000000) + (uint64_t)tv.tv_usec;
        if (us < wall / 1000 || us > after / 1000) return 9;
        if (first % 1000000) detailed |= 1;
        if (wall % 1000000) detailed |= 2;
        if (tv.tv_usec % 1000) detailed |= 4;
        prev = second;
        last_wall = after;
    }
    if (detailed != 7) return 10;
    if (host) {
        puts("host precise clock reference only");
        return 0;
    }
    /* Trigger both the refused short reply and the full dispatcher. */
    unsigned char *mem = mmap(NULL, 8192, PROT_READ | PROT_WRITE,
                              MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (mem == MAP_FAILED) return 11;
    memset(mem + 4088, 0xa7, 16);
    if (mprotect(mem + 4096, 4096, PROT_READ)) return 12;
    if (syscall(SYS_clock_gettime, CLOCK_MONOTONIC, mem + 4088) != -1 ||
        errno != EFAULT) return 13;
    for (unsigned i = 4088; i < 4104; ++i)
        if (mem[i] != 0xa7) return 14;
    if (munmap(mem, 8192)) return 15;
    puts("12288 precise clock queries, coarse tick and atomic writes verified");
    return 0;
}

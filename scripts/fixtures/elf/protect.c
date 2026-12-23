/* Run with TinyCC in the guest. The two middle pages straddle a PDE. */
#define _GNU_SOURCE
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <sys/mman.h>
#include <time.h>

enum { PAGE = 4096, BLOCK = 2 * 1024 * 1024, ROUNDS = 1250 };

static long long micros(void) {
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now)) return -1;
    return (long long)now.tv_sec * 1000000 + now.tv_nsec / 1000;
}

int main(void) {
    int flags = MAP_PRIVATE | MAP_ANONYMOUS;
    int rw = PROT_READ | PROT_WRITE;
    char *area = mmap(NULL, 2 * BLOCK, PROT_NONE, flags, -1, 0);
    if (area == MAP_FAILED) return 1;
    uintptr_t edge = ((uintptr_t)area + 2 * PAGE + BLOCK - 1) & ~(uintptr_t)(BLOCK - 1);
    char *pages = (char *)(edge - PAGE);
    volatile unsigned char *data = (volatile unsigned char *)pages;
    if (mprotect(pages - PAGE, 4 * PAGE, rw)) return 2;
    data[-1] = 17;
    data[2 * PAGE] = 23;
    long long start = micros();
    if (start < 0) return 3;
    for (unsigned i = 0; i < ROUNDS; ++i) {
        size_t length = (1 + (i & 1)) * PAGE;
        unsigned char n = (unsigned char)i;
        data[0] = n;
        data[PAGE] = n ^ 87;
        if (mprotect(pages, length, PROT_READ)) return 4;
        if (data[0] != n || data[PAGE] != (n ^ 87)) return 5;
        if (mprotect(pages, length, rw)) return 6;
    }
    long long elapsed = micros() - start;
    if (elapsed < 0) return 7;
    printf("mprotect transitions 2500 elapsed_us %lld\n", elapsed);

    if (mprotect(pages - PAGE, 4 * PAGE, PROT_NONE) ||
        mprotect(pages - PAGE, 4 * PAGE, rw)) return 8;
    if (data[-1] != 17 || data[2 * PAGE] != 23) return 9;
    if (munmap(pages + PAGE, PAGE)) return 10;
    if (mprotect(pages, 2 * PAGE, PROT_READ) != -1 || errno != ENOMEM) return 11;
    data[0] = 42;
    if (mmap(pages + PAGE, PAGE, rw, flags, -1, 0) != pages + PAGE) return 12;
    if (data[0] != 42 || data[PAGE] != 0 || data[2 * PAGE] != 23) return 13;
    if (munmap(area, 2 * BLOCK)) return 14;
    puts("mprotect boundary and hole verified");
    return 0;
}

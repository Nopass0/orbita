#define _DEFAULT_SOURCE 1

#include <limits.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

void *orb_test_memccpy(void *dst, const void *src, int value, size_t count);

/* Use valid separate mappings whose protected tails are not read or written. */
static int guarded_stop(void) {
    const long queried = sysconf(_SC_PAGESIZE);
    if (queried <= 0) return 0;
    const size_t page = (size_t)queried;
    unsigned char *from = mmap(NULL, 2 * page, PROT_READ | PROT_WRITE,
                               MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    unsigned char *to = mmap(NULL, 2 * page, PROT_READ | PROT_WRITE,
                             MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    int pass = 0;
    if (from != MAP_FAILED && to != MAP_FAILED &&
        mprotect(from + page, page, PROT_NONE) == 0 &&
        mprotect(to + page, page, PROT_NONE) == 0) {
        from[page - 1] = 0xfe;
        to[page - 2] = 0xa5;
        pass = orb_test_memccpy(to + page - 1, from + page - 1, 510, 64) == to + page &&
            to[page - 1] == 0xfe && to[page - 2] == 0xa5;
    }
    if (to != MAP_FAILED && munmap(to, 2 * page) != 0) pass = 0;
    if (from != MAP_FAILED && munmap(from, 2 * page) != 0) pass = 0;
    return pass;
}

int main(void) {
    unsigned char src[40], reference[38], actual[38];
    unsigned checks = 0;
    const int offsets[] = {0, 256, -256, INT_MIN, INT_MAX - 255};
    for (unsigned k = 0; k < 4; ++k) {
        for (unsigned i = 0; i < sizeof src; ++i)
            src[i] = (unsigned char)(i * (17 + 2 * k) + (47 * k));
        for (size_t len = 0; len <= 32; ++len) {
            for (int key = 0; key <= UCHAR_MAX; ++key) {
                for (unsigned off = 0; off < sizeof offsets / sizeof offsets[0]; ++off) {
                    const int delim = offsets[off] + key;
                    memset(reference, 0xa5, sizeof reference);
                    memset(actual, 0xa5, sizeof actual);
                    unsigned char *want = memccpy(reference + k, src + k, delim, len);
                    void *got = orb_test_memccpy(actual + k, src + k, delim, len);
                    if (got != (want ? actual + (want - reference) : NULL) ||
                        memcmp(reference, actual, sizeof actual) != 0) return 1;
                    ++checks;
                }
            }
        }
    }
    if (!guarded_stop()) return 2;
    printf("memccpy: %u host comparisons and protected-page stop\n", checks);
    return 0;
}

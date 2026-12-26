#define _DEFAULT_SOURCE 1
#include <assert.h>
#include <errno.h>
#include <stdio.h>
#include <string.h>

size_t orb_test_strlcpy(char *, const char *, size_t);
size_t orb_test_strlcat(char *, const char *, size_t);

int main(void) {
    const unsigned char alphabet[] = {'x', 0x80, 0xff};
    unsigned cases = 0;
    for (size_t n = 0, combinations = 1; n <= 5; n++, combinations *= 3) {
        for (size_t choice = 0; choice < combinations; choice++) {
            char src[6] = {0};
            for (size_t i = 0, rest = choice; i < n; i++, rest /= 3)
                src[i] = (char)alphabet[rest % 3];
            for (size_t cap = 0; cap <= 8; cap++) {
                char copy[10], expected[10];
                memset(copy, 0x55, sizeof copy);
                memset(expected, 0x55, sizeof expected);
                if (cap) {
                    size_t k = n < cap ? n : cap - 1;
                    memcpy(expected + 1, src, k);
                    expected[k + 1] = 0;
                }
                errno = EDOM;
                assert(orb_test_strlcpy(copy + 1, src, cap) == n && errno == EDOM);
                assert(memcmp(copy, expected, sizeof copy) == 0);
#ifdef ORBITA_COMPARE_HOST_STRL
                char libc_copy[10];
                memset(libc_copy, 0x55, sizeof libc_copy);
                assert(strlcpy(libc_copy + 1, src, cap) == n);
                assert(memcmp(copy, libc_copy, sizeof copy) == 0);
#endif
                ++cases;
                for (size_t used = 0; used <= cap; used++) {
                    char dst[10];
                    memset(dst, 0x77, sizeof dst);
                    if (used < cap) dst[used + 1] = 0;
                    memcpy(expected, dst, sizeof dst);
                    if (used < cap) {
                        size_t spare = cap - used - 1;
                        size_t k = n < spare ? n : spare;
                        memcpy(expected + used + 1, src, k);
                        expected[used + k + 1] = 0;
                    }
                    errno = EDOM;
                    assert(orb_test_strlcat(dst + 1, src, cap) == used + n && errno == EDOM);
                    assert(memcmp(dst, expected, sizeof dst) == 0);
#ifdef ORBITA_COMPARE_HOST_STRL
                    char libc_dst[10];
                    memset(libc_dst, 0x77, sizeof libc_dst);
                    if (used < cap) libc_dst[used + 1] = 0;
                    assert(strlcat(libc_dst + 1, src, cap) == used + n);
                    assert(memcmp(dst, libc_dst, sizeof dst) == 0);
#endif
                    ++cases;
                }
            }
        }
    }
    char full[] = {'x', 'y', 'z'};
    char single[] = {'x'};
    assert(orb_test_strlcat(full, "abc", sizeof full) == 6);
    assert(memcmp(full, "xyz", sizeof full) == 0);
    assert(orb_test_strlcpy(single, "abc", sizeof single) == 3 && single[0] == 0);
    assert(orb_test_strlcat(single + 1, "x", 0) == 1);
    assert(orb_test_strlcpy(single + 1, "x", 0) == 1);
    printf("strlcpy/strlcat: %u exact host comparisons and endpoint guards\n", cases);
}

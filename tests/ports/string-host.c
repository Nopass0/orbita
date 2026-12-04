#include <stdint.h>
#include <stdio.h>
#include <string.h>
void *orb_test_memcpy(void *, const void *, size_t);
void *orb_test_memmove(void *, const void *, size_t);
void *orb_test_memset(void *, int, size_t);
int orb_test_memcmp(const void *, const void *, size_t);
size_t orb_test_strlen(const char *);
int main(void) {
    unsigned char a[512], b[512], seed[512];
    char txt[257];
    unsigned checks = 0;
    for (size_t i = 0; i < sizeof seed; ++i) seed[i] = (unsigned char)(i * 59 + 3);
    for (size_t n = 0; n <= 256; ++n) {
        for (size_t from = 0; from < 16; ++from) {
            for (size_t to = 0; to < 16; ++to) {
                memcpy(a, seed, sizeof a); memcpy(b, seed, sizeof b);
                if (orb_test_memmove(a + to, a + from, n) != a + to) return 1;
                memmove(b + to, b + from, n);
                if (memcmp(a, b, sizeof a) != 0 || orb_test_memcmp(a, b, sizeof a) != 0) return 2;
                ++checks;
            }
        }
        memcpy(a, seed, sizeof a); memcpy(b, seed, sizeof b);
        if (orb_test_memset(a + 1, 0x155, n) != a + 1) return 3;
        memset(b + 1, 0x155, n);
        if (memcmp(a, b, sizeof a) != 0) return 4;
        if (orb_test_memcpy(a + 3, seed + 5, n) != a + 3) return 5;
        memcpy(b + 3, seed + 5, n);
        if (memcmp(a, b, sizeof a) != 0) return 6;
        memset(txt, 'x', n); txt[n] = 0;
        if (orb_test_strlen(txt) != n) return 7;
    }
    printf("%u overlapping/same-address move cases, 257 fill/copy/length cases\n", checks);
}

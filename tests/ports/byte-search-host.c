#define _GNU_SOURCE
#include <assert.h>
#include <errno.h>
#include <stdio.h>
#include <string.h>

void *orb_test_memrchr(const void *, int, size_t);
char *orb_test_strchrnul(const char *, int);
void *orb_test_memmem(const void *, size_t, const void *, size_t);
char *orb_test_strcasestr(const char *, const char *);

static void check_sequences(void) {
    const unsigned char alphabet[] = {0, 'A', 'a', 255};
    unsigned binary = 0, folded = 0;
    for (unsigned sample = 0; sample < 256; ++sample) {
        char hay[5];
        for (unsigned i = 0; i < 4; ++i)
            hay[i] = (char)alphabet[(sample >> (i * 2)) & 3];
        hay[4] = 0;
        for (unsigned pattern = 0; pattern < 16; ++pattern) {
            const char needle[] = {(char)alphabet[pattern & 3], (char)alphabet[pattern >> 2], 0};
            errno = EDOM;
            const char *got = orb_test_strcasestr(hay, needle);
            assert(errno == EDOM);
            assert(got == strcasestr(hay, needle));
            ++folded;
            for (size_t h = 0; h <= 4; ++h) {
                for (size_t n = 0; n <= 2; ++n) {
                    errno = EDOM;
                    const void *p = orb_test_memmem(hay + 4 - h, h, needle + 2 - n, n);
                    assert(errno == EDOM);
                    assert(p == memmem(hay + 4 - h, h, needle + 2 - n, n));
                    ++binary;
                }
            }
        }
    }

    const char text[] = "aaaaAbAaB";
    const char sequence[] = "aaab";
    assert(orb_test_strcasestr(text, sequence) == text + 2);
    const char embedded[] = {0, 1, 0, 1, 0};
    const char part[] = {0, 1, 0};
    assert(orb_test_memmem(embedded, sizeof embedded, part, sizeof part) == embedded);
    assert(orb_test_memmem(embedded, 2, part, sizeof part) == NULL);
    printf("memmem/strcasestr: %u bounded byte and %u fixed C-locale string comparisons\n", binary, folded);
}


int main(void) {
    check_sequences();
    const unsigned char alphabet[] = { 0, 1, 128, 255 };
    unsigned comparisons = 0;
    for (unsigned pattern = 0; pattern < 256; ++pattern) {
        unsigned char bytes[4];
        char text[5];
        for (unsigned i = 0; i < 4; ++i) {
            bytes[i] = alphabet[(pattern >> (2 * i)) & 3];
            text[i] = (char)bytes[i];
        }
        text[4] = 0;
        for (int byte = -256; byte < 512; byte += 17) {
            errno = EDOM;
            assert(orb_test_strchrnul(text, byte) == strchrnul(text, byte));
            assert(errno == EDOM);
            for (size_t len = 0; len <= sizeof bytes; ++len) {
                const unsigned char *end = bytes + sizeof bytes;
                assert(orb_test_memrchr(end - len, byte, len) == memrchr(end - len, byte, len));
                assert(errno == EDOM);
                ++comparisons;
            }
        }
    }
    assert(orb_test_memrchr(NULL, 0, 0) == NULL);
    printf("memrchr/strchrnul: %u exact range comparisons, signed values and NUL\n", comparisons);
    return 0;
}

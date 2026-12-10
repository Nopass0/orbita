#define _GNU_SOURCE
#include <assert.h>
#include <errno.h>
#include <stdio.h>
#include <string.h>

void *orb_test_memrchr(const void *, int, size_t);
char *orb_test_strchrnul(const char *, int);

int main(void) {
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

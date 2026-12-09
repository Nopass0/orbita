#include <assert.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>

void *orb_test_memset_explicit(void *dst, int value, size_t count);

int main(void) {
    const int values[] = {-513, -1, 0, 1, 127, 128, 255, 256, 511};
    unsigned char actual[257];
    unsigned char expected[sizeof actual];
    size_t checked = 0;
    for (size_t start = 0; start < 15; ++start) {
        for (size_t count = 0; count <= sizeof actual - start; ++count) {
            for (size_t v = 0; v < sizeof values / sizeof values[0]; ++v) {
                memset(actual, 0xA5, sizeof actual);
                memset(expected, 0xA5, sizeof expected);
                memset(expected + start, values[v], count);
                assert(orb_test_memset_explicit(actual + start, values[v], count)
                       == actual + start);
                assert(memcmp(actual, expected, sizeof actual) == 0);
                ++checked;
            }
        }
    }
    printf("memset_explicit: %zu valid ranges compared with host byte fills\n", checked);
    return 0;
}

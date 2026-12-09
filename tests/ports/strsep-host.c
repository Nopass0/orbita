#define _DEFAULT_SOURCE 1
#include <assert.h>
#include <errno.h>
#include <stdio.h>
#include <string.h>

char *orb_test_strsep(char **cursor, const char *separators);

int main(void) {
    const unsigned char alphabet[] = {'x', ':', ',', 0xff};
    const char *separators[] = {"", ":", ",", ",:", "\xff", ":\xff", "x"};
    unsigned int cases = 0;
    for (unsigned int length = 0, span = 1; length <= 5; ++length, span *= 4) {
        for (unsigned int input = 0; input < span; ++input) {
            for (size_t d = 0; d < sizeof separators / sizeof *separators; ++d) {
                char host[9] = {'L', 0, 0, 0, 0, 0, 0, 'R', 'S'};
                char candidate[sizeof host];
                unsigned int remaining = input;
                for (unsigned int i = 0; i < length; ++i, remaining /= 4)
                    host[i + 1] = (char)alphabet[remaining % 4];
                memcpy(candidate, host, sizeof host);
                char *a = host + 1, *b = candidate + 1;
                for (unsigned int step = 0; step <= length + 1; ++step) {
                    char *field_a = strsep(&a, separators[d]);
                    errno = EDOM;
                    char *field_b = orb_test_strsep(&b, separators[d]);
                    assert(errno == EDOM);
                    assert((field_a == NULL) == (field_b == NULL));
                    assert((a == NULL) == (b == NULL));
                    if (a) assert(a - host == b - candidate);
                    if (field_a) assert(field_a - host == field_b - candidate);
                    assert(memcmp(host, candidate, sizeof host) == 0);
                    if (!field_a) break;
                    assert(step <= length);
                }
                ++cases;
            }
        }
    }
    printf("strsep: %u host comparisons with exact cursor, delimiters, bytes and guards\n", cases);
}

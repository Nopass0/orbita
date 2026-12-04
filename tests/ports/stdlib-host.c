#include <assert.h>
#include <errno.h>
#include <stdlib.h>

extern long orb_test_strtol(const char *, char **, int);
extern unsigned long orb_test_strtoul(const char *, char **, int);
int *orb_errno_location(void);
#define orb_test_errno (*orb_errno_location())

int main(void) {
    const char *inputs[] = {"", " +", "0", "08", "0x", "0xFa.b",
        "  -33z", "18446744073709551615!", "18446744073709551616!",
        "-9223372036854775808!", "9223372036854775808!", "zzzzz"};
    const int bases[] = {0, 2, 8, 10, 16, 36};
    for (unsigned i = 0; i < sizeof inputs / sizeof *inputs; ++i) {
        for (unsigned j = 0; j < sizeof bases / sizeof *bases; ++j) {
            char *native_end;
            char *orb_end;
            const char *text = inputs[i];
            errno = orb_test_errno = 0;
            assert(strtol(text, &native_end, bases[j]) == orb_test_strtol(text, &orb_end, bases[j]));
            assert(native_end == orb_end && errno == orb_test_errno);
            errno = orb_test_errno = 0;
            assert(strtoul(text, &native_end, bases[j]) == orb_test_strtoul(text, &orb_end, bases[j]));
            assert(native_end == orb_end && errno == orb_test_errno);
        }
    }
}

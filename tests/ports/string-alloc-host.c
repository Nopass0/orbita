#define _GNU_SOURCE
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

char *orb_host_strdup(const char *source);
char *orb_host_strndup(const char *source, size_t limit);
int *orb_errno_location(void) { return &errno; }

static int deny_allocation;
static size_t requested;
static unsigned calls;
void *orb_host_alloc(size_t bytes) {
    requested = bytes;
    ++calls;
    return deny_allocation ? NULL : malloc(bytes);
}

/* Compare both visible bytes and the actual finite allocation request. */
static int matches(const char *source, size_t limit, int bounded, size_t length) {
    char *want = bounded ? strndup(source, limit) : strdup(source);
    unsigned before = calls;
    errno = EDOM;
    char *got = bounded ? orb_host_strndup(source, limit) : orb_host_strdup(source);
    int ok = want && got && got != source && errno == EDOM && calls == before + 1
        && requested == length + 1 && got[length] == 0 && memcmp(want, got, length + 1) == 0;
    free(want);
    free(got);
    return ok;
}

int main(void) {
    unsigned checked = 0;
    uint64_t seq = UINT64_C(22);
    for (size_t n = 0; n < 128; ++n) {
        char *source = malloc(n + 1);
        if (!source) return 1;
        for (size_t i = 0; i < n; ++i) {
            seq = seq * UINT64_C(6364136223846793005) + 1;
            source[i] = (char)(1 + ((seq >> 33) % 255));
        }
        source[n] = '\0';
        if (!matches(source, 0, 0, n) || !matches(source, SIZE_MAX, 1, n)) return 2;
        checked += 2;
        for (size_t cap = 0; cap <= n + 2; ++cap) {
            if (!matches(source, cap, 1, cap < n ? cap : n)) return 3;
            ++checked;
        }
        free(source);
        if (n == 0) continue;
        source = malloc(n); /* No terminator and ASan redzone starts at the bound. */
        if (!source) return 4;
        memset(source, 'x', n);
        if (!matches(source, n, 1, n)) return 5;
        ++checked;
        free(source);
    }
    deny_allocation = 1;
    errno = 0;
    if (orb_host_strdup("abc") || errno != ENOMEM || requested != 4) return 6;
    errno = 0;
    if (orb_host_strndup("abc", 0) || errno != ENOMEM || requested != 1) return 7;
    printf("C owned strings: %u host comparisons, exact sizes and ENOMEM\n", checked);
    return 0;
}

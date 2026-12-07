#ifndef ORBITA_TEST_STRING_ALLOC_PROBE_H
#define ORBITA_TEST_STRING_ALLOC_PROBE_H

#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

static int c_string_alloc_probe(void) {
    char original[] = {'A', (char)0xff, 'C', 0};
    const char bounded[] = {'X', 'Y'};
    errno = EDOM;
    char *copy = strdup(original);
    char *short_copy = strndup(bounded, sizeof bounded);
    char *empty = strndup(bounded, 0);
    char *oversize = strndup(original, SIZE_MAX);
    if (!copy || !short_copy || !empty || !oversize || errno != EDOM
        || copy == original || oversize == copy || memcmp(copy, original, sizeof original)
        || memcmp(short_copy, "XY", 3) || *empty || memcmp(oversize, original, sizeof original)) return 0;
    copy[0] = 'Z';
    if (original[0] != 'A' || oversize[0] != 'A') return 0;
    free(copy); free(short_copy); free(empty); free(oversize);

    /* The documented bounded app heap can be filled and then restored. */
    void *blocks[320];
    size_t used = 0;
    for (size_t request = 1024; request != 0; request = request == 1024 ? 1 : 0) {
        while (used < sizeof blocks / sizeof *blocks) {
            void *p = malloc(request);
            if (!p) break;
            blocks[used++] = p;
        }
    }
    int ok = used > 0 && used < sizeof blocks / sizeof *blocks;
    errno = 0;
    copy = strdup("q");
    ok = ok && !copy && errno == ENOMEM;
    free(copy);
    errno = 0;
    empty = strndup(bounded, 0);
    ok = ok && !empty && errno == ENOMEM;
    free(empty);
    while (used) free(blocks[--used]);
    errno = EDOM;
    copy = strdup("reclaimed");
    ok = ok && copy && strcmp(copy, "reclaimed") == 0 && errno == EDOM;
    free(copy);
    return ok;
}
#endif

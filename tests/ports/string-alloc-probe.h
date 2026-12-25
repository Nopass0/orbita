#ifndef ORBITA_TEST_STRING_ALLOC_PROBE_H
#define ORBITA_TEST_STRING_ALLOC_PROBE_H

#include <orbita.h>
#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

/* Exercise ENOMEM in these two fixtures without exhausting the machine.
 * Only page acquisition is withheld. All malloc, strdup and free calls
 * still go through the real SDK allocator. */
static int hold_heap_pages;
static unsigned denied_heap_requests;
#ifdef __cplusplus
extern "C" {
#endif
uintptr_t orb_heap_request_pages(size_t bytes);
uintptr_t orb_heap_grow(size_t bytes) {
    if (!hold_heap_pages) return orb_heap_request_pages(bytes);
    ++denied_heap_requests;
    return 0;
}
#ifdef __cplusplus
}
#endif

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

    /* Drain just the committed arena down to its smallest free chunks. */
    hold_heap_pages = 1;
    void *blocks[320];
    size_t used = 0;
    for (size_t request = 65536; request; request >>= 1) {
        while (used < sizeof blocks / sizeof *blocks) {
            void *p = malloc(request);
            if (!p) break;
            blocks[used++] = p;
        }
    }
    int ok = used > 0 && used < sizeof blocks / sizeof *blocks;
    denied_heap_requests = 0;
    errno = 0;
    copy = strdup("q");
    ok = ok && !copy && errno == ENOMEM && denied_heap_requests;
    free(copy);
    denied_heap_requests = 0;
    errno = 0;
    empty = strndup(bounded, 0);
    ok = ok && !empty && errno == ENOMEM && denied_heap_requests;
    free(empty);
    hold_heap_pages = 0;
    while (used) free(blocks[--used]);
    errno = EDOM;
    copy = strdup("reclaimed");
    ok = ok && copy && strcmp(copy, "reclaimed") == 0 && errno == EDOM;
    free(copy);

    /* The initial C arena is 256 KiB. Verify growth is available again. */
    const size_t span = 384 * 1024;
    errno = 0;
    unsigned char *large = (unsigned char *)malloc(span);
    /* Like FD operations, HEAP_GROW is unavailable on the legacy pass. */
    if (!large) return ok && errno == ENOMEM && !orb_fd_available();
    volatile unsigned char *check = large;
    check[0] = 37;
    check[span - 1] = 91;
    ok = ok && check[0] == 37 && check[span - 1] == 91;
    free(large);
    return ok;
}
#endif

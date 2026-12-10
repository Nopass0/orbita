#define _GNU_SOURCE
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "heap-requests-probe.h"

int main(void) {
    assert(c_heap_requests_probe());
    unsigned char *p = calloc(177, 3);
    assert(p);
    for (size_t i = 0; i < 531; ++i) assert(p[i] == 0);
    memset(p, 42, 531);
    void *aligned = aligned_alloc(4096, 8192);
    assert(aligned && ((uintptr_t)aligned % 4096) == 0);
    unsigned char *larger = realloc(p, 4096);
    assert(larger && larger != p);
    for (size_t i = 0; i < 531; ++i) assert(larger[i] == 42);
    assert(!realloc(larger, SIZE_MAX) && errno == ENOMEM && larger[530] == 42);
    assert(!calloc(SIZE_MAX, 2) && errno == ENOMEM);
    assert(!aligned_alloc(7, 14) && errno == EINVAL);
    free(aligned);
    free(larger);
    for (int i = 0; i < 500; ++i) {
        void *all = malloc(255 * 1024);
        assert(all);
        free(all);
    }
    free(NULL);
    return 0;
}

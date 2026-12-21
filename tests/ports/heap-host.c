#define _GNU_SOURCE
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "heap-requests-probe.h"

#ifdef ORBITA_HEAP_GROW_TEST
enum { MiB = 1024 * 1024, Step = 65536 };
_Alignas(4096) static unsigned char arena[11 * MiB];
static size_t committed, limit;

/* Supply disjoint initial and dynamic ranges. Limit stays zero until the
 * ordinary fixed-heap tests below have exercised all their error paths. */
uintptr_t orb_heap_grow(size_t bytes) {
    assert(bytes && !(bytes % 4096));
    if (bytes > limit - committed) return 0;
    uintptr_t start = (uintptr_t)arena + committed;
    committed += bytes;
    return start;
}

static void test_dynamic_heap(void) {
    limit = 10 * MiB + Step;
    unsigned char *p = malloc(8 * MiB);
    assert(p && committed == 8 * MiB + Step);
    uintptr_t original = (uintptr_t)p;
    free(p);

    /* Only two more MiB are available. Reuse the free suffix and expand
     * it, including the free remainder behind the live allocation. */
    p = malloc(9 * MiB);
    assert((uintptr_t)p == original && committed == 9 * MiB + Step);
    p[0] = 31;
    p[9 * MiB - 1] = 42;
    p = realloc(p, 10 * MiB);
    assert((uintptr_t)p == original && committed == limit);
    assert(p[0] == 31 && p[9 * MiB - 1] == 42);
    p = realloc(p, 10 * MiB + Step / 2);
    assert((uintptr_t)p == original && committed == limit);

    /* A single physical page suffices, even when the normal growth
     * quantum no longer fits. A failed realloc must leave data usable. */
    limit += 4096;
    p = realloc(p, 10 * MiB + Step);
    assert((uintptr_t)p == original && committed == limit);
    assert(!realloc(p, 11 * MiB) && errno == ENOMEM);
    assert(p[0] == 31 && p[9 * MiB - 1] == 42);

    /* An intervening non-allocator call owns a page. Neither the in-place
     * extension nor free-list coalescing may cross it. */
    limit = sizeof arena;
    unsigned char *gap = (unsigned char *)orb_heap_grow(4096);
    memset(gap, 0x5a, 4096);
    assert(!realloc(p, 10 * MiB + 2 * Step));
    assert(p[0] == 31 && p[9 * MiB - 1] == 42);
    free(p);
    assert(!malloc(10 * MiB + 2 * Step));
    for (size_t i = 0; i < 4096; ++i) assert(gap[i] == 0x5a);
}
#endif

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
#ifdef ORBITA_HEAP_GROW_TEST
    test_dynamic_heap();
#endif
    return 0;
}

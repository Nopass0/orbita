#define _GNU_SOURCE
#include <assert.h>
#include <errno.h>
#include <stddef.h>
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
    unsigned char *more = malloc(320 * 1024);
    assert(more && (uintptr_t)more > (uintptr_t)gap + 4096);
    more[0] = 57;
    more[320 * 1024 - 1] = 91;
    more = realloc(more, 512 * 1024);
    assert(more && more[0] == 57 && more[320 * 1024 - 1] == 91);
    free(more);
    assert(p[0] == 31 && p[9 * MiB - 1] == 42);
    free(p);
    assert(!malloc(10 * MiB + 2 * Step));
    for (size_t i = 0; i < 4096; ++i) assert(gap[i] == 0x5a);
}
#endif

/* Alternate small allocations and larger, differently aligned requests.
 * Every live byte must survive neighbouring splits and failed growth.
 * This is deterministic and works on either the fixed or dynamic ABI. */
static void test_fragmentation(void) {
    enum { N = 192 };
    struct allocation {
        unsigned char *p;
        size_t len;
        unsigned char value;
    } slots[N] = {{0}};
    uint32_t state = 1729;
    for (size_t step = 0; step < 12000; ++step) {
        state = state * 1664525u + 1013904223u;
        struct allocation *a = &slots[(state >> 16) % N];
        for (size_t i = 0; i < a->len; ++i) assert(a->p[i] == a->value);
        if (a->p && (state & 3u) == 0) {
            free(a->p);
            *a = (struct allocation){0};
            continue;
        }
        size_t len = 1 + ((state >> 4) & 4095u);
        unsigned char *p;
        if (!a->p && (step % 5) == 0) {
            void *aligned = NULL;
            size_t boundary = (size_t)16 << (step % 9);
            int rc = posix_memalign(&aligned, boundary, len);
            assert((!rc && aligned && !((uintptr_t)aligned % boundary)) ||
                   (rc == ENOMEM && !aligned));
            p = aligned;
        } else {
            p = realloc(a->p, len);
        }
        if (!p) {
            assert(a->p == NULL || errno == ENOMEM);
            for (size_t i = 0; i < a->len; ++i) assert(a->p[i] == a->value);
            continue;
        }
        assert((uintptr_t)p % _Alignof(max_align_t) == 0);
        for (size_t i = 0; i < a->len && i < len; ++i) assert(p[i] == a->value);
        *a = (struct allocation){p, len, (unsigned char)(state >> 24)};
        memset(p, a->value, len);
    }
    for (size_t n = 0; n < N; ++n) {
        for (size_t i = 0; i < slots[n].len; ++i) assert(slots[n].p[i] == slots[n].value);
        free(slots[n].p);
    }
    /* Shrinking a large live block must release its suffix immediately. */
    void *large = malloc(240 * 1024);
    assert(large);
    uintptr_t before = (uintptr_t)large;
    large = realloc(large, 16);
    assert((uintptr_t)large == before);
    void *rest = malloc(250 * 1024);
    assert(rest);
    free(rest);
    free(large);
}

int main(void) {
    assert(c_heap_requests_probe());
    test_fragmentation();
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

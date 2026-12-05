#ifndef ORBITA_TEST_SORT_PROBE_H
#define ORBITA_TEST_SORT_PROBE_H

#include <limits.h>
#include <stdint.h>
#include <stdlib.h>

typedef struct {
    unsigned char order;
    unsigned char token;
    unsigned char check;
} SortProbe;

static int sort_probe_cmp(const void *a, const void *b) {
    const SortProbe *first = (const SortProbe *)a;
    const SortProbe *second = (const SortProbe *)b;
    return first->order < second->order ? INT_MIN :
        first->order > second->order ? INT_MAX : 0;
}

static int sort_probe(void) {
    SortProbe values[] = {
        {5, 0, 17}, {0, 1, 18}, {5, 2, 19}, {2, 3, 20}, {255, 4, 21},
    };
    const unsigned char expected[] = {0, 2, 5, 5, 255};
    const SortProbe key = {5, 0, 0};
    const SortProbe absent = {3, 0, 0};
    unsigned seen = 0;
    qsort(values, sizeof values / sizeof values[0], sizeof values[0], sort_probe_cmp);
    for (size_t i = 0; i < sizeof expected; ++i) {
        if (values[i].order != expected[i] || values[i].token >= 5 ||
            values[i].check != values[i].token + 17 || (seen & (1u << values[i].token))) {
            return 0;
        }
        seen |= 1u << values[i].token;
    }
    const SortProbe *found = (const SortProbe *)bsearch(&key, values, 5, sizeof values[0], sort_probe_cmp);
    return seen == 31 && (found == &values[2] || found == &values[3]) &&
        bsearch(&absent, values, 5, sizeof values[0], sort_probe_cmp) == NULL;
}

#endif

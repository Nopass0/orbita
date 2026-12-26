#include "stdlib.h"
#include <stdint.h>

typedef int (*Compare)(const void *, const void *);

/* Swap only the object bytes; the comparator always sees the original
 * element alignment inside the array, even for an unusual object width. */
static void swap_bytes(unsigned char *a, unsigned char *b, size_t width) {
    for (size_t i = 0; i < width; ++i) {
        const unsigned char saved = a[i];
        a[i] = b[i];
        b[i] = saved;
    }
}

/* Restore the max-heap below root. An index below end / 2 has a child;
 * that bound also makes 2 * root + 1 safe. end is an exclusive index. */
static void sift(unsigned char *base, size_t root, size_t end,
                 size_t width, Compare compare) {
    while (root < end / 2) {
        size_t child = 2 * root + 1;
        if (child + 1 < end &&
            compare(base + child * width, base + (child + 1) * width) < 0) {
            ++child;
        }
        if (compare(base + root * width, base + child * width) >= 0) {
            break;
        }
        swap_bytes(base + root * width, base + child * width, width);
        root = child;
    }
}

void qsort(void *base, size_t count, size_t size, Compare compare) {
    if (count < 2 || size == 0 || count > SIZE_MAX / size || !base || !compare) {
        return;
    }
    unsigned char *bytes = base;
    for (size_t i = count / 2; i != 0; --i) {
        sift(bytes, i - 1, count, size, compare);
    }
    for (size_t end = count; end > 1; --end) {
        swap_bytes(bytes, bytes + (end - 1) * size, size);
        sift(bytes, 0, end - 1, size, compare);
    }
}

void *bsearch(const void *key, const void *base, size_t count, size_t size,
              Compare compare) {
    if (count == 0 || size == 0 || count > SIZE_MAX / size ||
        !key || !base || !compare) {
        return NULL;
    }
    const unsigned char *bytes = base;
    size_t start = 0;
    size_t end = count;
    while (start < end) {
        const size_t middle = start + (end - start) / 2;
        const unsigned char *item = bytes + middle * size;
        const int order = compare(key, item);
        if (order < 0) {
            end = middle;
        } else if (order > 0) {
            start = middle + 1;
        } else {
            return (void *)item;
        }
    }
    return NULL;
}

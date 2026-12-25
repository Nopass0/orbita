#ifndef ORBITA_HEAP_REQUESTS_PROBE_H
#define ORBITA_HEAP_REQUESTS_PROBE_H
#include <stdint.h>
#include <errno.h>
#include <stdlib.h>

static int c_heap_requests_probe(void) {
    int saved = errno;
    unsigned char *p = (unsigned char *)reallocarray(NULL, 3, 7);
    if (!p) return 0;
    for (size_t i = 0; i < 21; ++i) p[i] = (unsigned char)(i + 1);
    volatile size_t huge = SIZE_MAX;
    errno = EDOM;
    if (reallocarray(p, huge, 2) != NULL || errno != ENOMEM || p[20] != 21) return 0;

    unsigned char *grown = (unsigned char *)reallocarray(p, 2048, 2);
    if (!grown) return 0;
    for (size_t i = 0; i < 21; ++i) if (grown[i] != i + 1) return 0;
    if (reallocarray(grown, 1, huge) != NULL || errno != ENOMEM || grown[0] != 1) return 0;

    errno = EDOM;
    void *aligned = grown;
    if (posix_memalign(&aligned, 3, 65) != EINVAL || aligned != grown || errno != EDOM) return 0;
    if (posix_memalign(&aligned, 4096, huge) != ENOMEM || aligned != grown || errno != EDOM) return 0;
    if (posix_memalign(&aligned, 4096, 65) != 0 || !aligned || aligned == grown ||
        (uintptr_t)aligned % 4096 != 0 || errno != EDOM) return 0;
    ((unsigned char *)aligned)[64] = 99;
    free(aligned);
    free(grown);
    errno = saved;
    return 1;
}
#endif

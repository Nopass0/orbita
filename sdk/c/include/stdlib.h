#ifndef ORBITA_FREESTANDING_STDLIB_H
#define ORBITA_FREESTANDING_STDLIB_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* C-locale integer conversions for base 0 or 2..36. Overflow consumes the
 * full digit run, saturates the result and sets errno to ERANGE. Orbita
 * reports EINVAL for an unsupported base. */
long strtol(const char *input, char **end, int base);
unsigned long strtoul(const char *input, char **end, int base);
long long strtoll(const char *input, char **end, int base);
unsigned long long strtoull(const char *input, char **end, int base);

/* Sort count writable objects of size bytes using a negative/zero/positive
 * comparator. Equal objects may change order. Does not allocate or set errno. */
void qsort(void *base, size_t count, size_t size,
           int (*compare)(const void *, const void *));

/* Search a sorted array with compare(key, element). Returns a matching
 * object or NULL. Where keys are equal, the match is unspecified. */
void *bsearch(const void *key, const void *base, size_t count, size_t size,
              int (*compare)(const void *, const void *));

#ifdef __cplusplus
}
#endif

#endif

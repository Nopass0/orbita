#ifndef ORBITA_FREESTANDING_STDLIB_H
#define ORBITA_FREESTANDING_STDLIB_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

void *malloc(size_t size);
void *calloc(size_t count, size_t size);
void *realloc(void *ptr, size_t size);
void *aligned_alloc(size_t alignment, size_t size);
void free(void *ptr);

/* C-locale integer conversions for base 0 or 2..36. Overflow consumes the
 * full digit run, saturates the result and sets errno to ERANGE. Orbita
 * reports EINVAL for an unsupported base. */
long strtol(const char *input, char **end, int base);
unsigned long strtoul(const char *input, char **end, int base);
long long strtoll(const char *input, char **end, int base);
unsigned long long strtoull(const char *input, char **end, int base);

/* Parse an initial signed decimal integer from a readable NUL-terminated
 * string, ignoring C-locale leading whitespace and stopping at the first
 * non-digit after an optional sign. No digits returns zero. Orbita saturates
 * at the result type's bounds and sets ERANGE if out of range; portable
 * callers needing error detection should use strtol or strtoll. */
int atoi(const char *input);
long atol(const char *input);
long long atoll(const char *input);

/* Absolute value of a signed integer. The minimum value of each type is
 * outside the contract because its positive counterpart is unrepresentable. */
int abs(int value);
long labs(long value);
long long llabs(long long value);

typedef struct { int quot, rem; } div_t;
typedef struct { long quot, rem; } ldiv_t;
typedef struct { long long quot, rem; } lldiv_t;

/* Quotient truncates toward zero; a nonzero remainder has the numerator's
 * sign. Requires a nonzero denominator and a representable quotient. */
div_t div(int numerator, int denominator);
ldiv_t ldiv(long numerator, long denominator);
lldiv_t lldiv(long long numerator, long long denominator);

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

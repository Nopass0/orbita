#ifndef ORBITA_FREESTANDING_STDLIB_H
#define ORBITA_FREESTANDING_STDLIB_H

#include <stddef.h>

/* The deterministic rand output can use all nonnegative 32-bit int values. */
#define RAND_MAX 2147483647

/* Orbita's sole, stateless C locale encodes each character as one byte. */
#define MB_CUR_MAX ((size_t)1)

#ifdef __cplusplus
extern "C" {
#endif

/* Register a non-NULL callback for normal C/C++ termination. Returns zero
 * on success, nonzero on rejection without changing the registered list.
 * At least 32 callbacks fit; the current runtime is single-threaded. */
int atexit(void (*callback)(void));
/* exit runs pending callbacks in reverse registration order; _Exit skips
 * them. Neither returns. A package entry-point return drains callbacks
 * before reporting its result. Non-C launch paths and kernel faults do not. */
#ifdef __cplusplus
[[noreturn]] void exit(int status);
[[noreturn]] void _Exit(int status);
[[noreturn]] void quick_exit(int status);
[[noreturn]] void abort(void);
#else
_Noreturn void exit(int status);
_Noreturn void _Exit(int status);
_Noreturn void quick_exit(int status);
_Noreturn void abort(void);
#endif

/* Register callbacks for quick_exit. Returns zero on success, nonzero when
 * the callback is NULL or the bounded table is full. quick_exit runs them in
 * reverse order and does not run atexit callbacks. abort runs neither. */
int at_quick_exit(void (*callback)(void));

/* Value in the calling process's environment, or NULL if absent. */
char *getenv(const char *name);
/* Process-local changes. Serialize mutations with all environment reads. */
int setenv(const char *name, const char *value, int overwrite);
int unsetenv(const char *name);
void *malloc(size_t size);
void *calloc(size_t count, size_t size);
void *realloc(void *ptr, size_t size);
/* Resize count * size bytes with an overflow check. On overflow or
 * exhaustion return NULL, set ENOMEM and leave ptr's allocation intact.
 * A zero product follows this SDK's realloc(ptr, 0) policy. */
void *reallocarray(void *ptr, size_t count, size_t size);
void *aligned_alloc(size_t alignment, size_t size);
/* Return 0 and store a free-compatible pointer for power-of-two
 * alignment divisible by sizeof(void *). Size need not be a multiple.
 * On failure return EINVAL or ENOMEM and leave *out unchanged.
 * This function never changes errno. */
int posix_memalign(void **out, size_t alignment, size_t size);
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

/* C-locale floating-point conversions. The longest prefix of the input
 * matching [space][sign](digits[.digits]|.digits)[e[sign]digits] (or a 0x
 * hexadecimal form with an optional p exponent) is converted, rounded once
 * to nearest with ties to even. Case-insensitive "inf"/"nan" spellings, no locale
 * switching. end receives the first unconsumed byte; with no conversion it
 * equals input and the result is +0.0. Overflow returns +/-HUGE_VAL and
 * sets ERANGE; a nonzero value rounding to a subnormal or zero sets ERANGE;
 * a successful normal conversion leaves errno unchanged. NULL input returns
 * 0.0, sets EINVAL and stores NULL in *end when end is non-NULL.
 * atof is strtod(input, NULL). */
double strtod(const char *input, char **end);
float strtof(const char *input, char **end);
long double strtold(const char *input, char **end);
double atof(const char *input);

/* Stateless ASCII in the fixed C locale. NULL src queries shift-state
 * dependence and returns 0. Otherwise return 0 for NUL, 1 for printable
 * or control ASCII, and -1 if no byte is available or it is invalid.
 * mbtowc writes the result only on success and when dst is non-NULL. */
int mblen(const char *src, size_t count);
int mbtowc(wchar_t *dst, const char *src, size_t count);
/* NULL dst returns 0 (no shift state). Otherwise write one byte including
 * NUL; return 1 on success or -1 without writing for an invalid value. */
int wctomb(char *dst, wchar_t value);

/* Convert a readable terminated sequence into a non-overlapping dst.
 * count limits destination elements (wide) or bytes (narrow), including NUL.
 * A NULL dst measures the required length without the terminator and ignores
 * count. For non-NULL dst, zero count neither reads nor writes. Return the
 * number converted excluding NUL, or (size_t)-1 on invalid input. */
size_t mbstowcs(wchar_t *dst, const char *src, size_t count);
size_t wcstombs(char *dst, const wchar_t *src, size_t count);

/* Deterministic, process-local, single-threaded pseudorandom sequence.
 * rand returns 0..RAND_MAX inclusive; before srand the seed is 1.
 * srand restarts the sequence for this unsigned seed. Neither sets errno.
 * Do not use this sequence for secrets, tokens or cryptography. */
int rand(void);
void srand(unsigned int seed);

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

/* Resolve path components and symbolic links against the VFS. The result
 * is absolute and every component must exist. resolved_path may be NULL to
 * allocate a buffer (free with free), otherwise it must hold PATH_MAX bytes.
 * Errors: EINVAL for NULL path, ENOENT for a missing component or dangling
 * link, ELOOP after 40 links, ENAMETOOLONG past 4096 bytes, ENOTDIR when a
 * trailing slash names a non-directory, ENOMEM for allocation failure. */
char *realpath(const char *path, char *resolved_path);

#ifdef __cplusplus
}
#endif

#endif

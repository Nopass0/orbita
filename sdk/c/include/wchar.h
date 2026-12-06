#ifndef ORBITA_FREESTANDING_WCHAR_H
#define ORBITA_FREESTANDING_WCHAR_H

#include <stddef.h>

/* Partial ISO C header for the Orbita freestanding toolchain. */
typedef __WINT_TYPE__ wint_t;
#define WEOF ((wint_t)-1)

#ifdef __cplusplus
extern "C" {
#endif

/* Stateless single-byte conversions in Orbita's fixed ASCII C locale.
 * btowc rejects EOF and non-ASCII input bytes; wctob rejects WEOF and
 * wide values not representable as one byte, returning EOF in that case. */
wint_t btowc(int byte);
int wctob(wint_t value);

/* Wide string operations use wchar_t values, not encoded bytes or locale
 * collation. Readable input must reach its terminating zero unless the
 * supplied count ends comparison earlier. */
size_t wcslen(const wchar_t *s);
int wcscmp(const wchar_t *a, const wchar_t *b);
int wcsncmp(const wchar_t *a, const wchar_t *b, size_t count);
size_t wcsspn(const wchar_t *s, const wchar_t *accept);
size_t wcscspn(const wchar_t *s, const wchar_t *reject);

#ifdef __cplusplus
}
#endif
#endif

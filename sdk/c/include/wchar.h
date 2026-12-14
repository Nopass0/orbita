#ifndef ORBITA_FREESTANDING_WCHAR_H
#define ORBITA_FREESTANDING_WCHAR_H

#include <stddef.h>
#include <stdarg.h>

/* Partial ISO C header for the Orbita freestanding toolchain. */
typedef __WINT_TYPE__ wint_t;
/* Orbita-specific state representation. Initialize with {0} (C) or {}
 * (C++). No partial character is retained in the ASCII C locale. */
typedef struct __orbita_mbstate { unsigned int __orbita_state; } mbstate_t;
#define WEOF ((wint_t)-1)

#ifdef __cplusplus
extern "C" {
#endif

/* Stateless single-byte conversions in Orbita's fixed ASCII C locale.
 * btowc rejects EOF and non-ASCII input bytes; wctob rejects WEOF and
 * wide values not representable as one byte, returning EOF in that case. */
wint_t btowc(int byte);
int wctob(wint_t value);

/* Restartable single-character conversions in the fixed ASCII C locale.
 * mbsinit accepts NULL and zero-initialized state. The conversions do not
 * retain pending bytes and accept NULL state without mutable global state.
 * mbrtowc/mbrlen return 0 on NUL, 1 on other ASCII, (size_t)-2 for
 * zero available bytes, and (size_t)-1 with EILSEQ on invalid input.
 * NULL src overrides count and resets without writing dst.
 * wcrtomb writes one byte on success; NULL dst resets, ignoring value.
 * Successful and incomplete calls preserve errno. */
int mbsinit(const mbstate_t *state);
size_t mbrlen(const char *src, size_t count, mbstate_t *state);
size_t mbrtowc(wchar_t *dst, const char *src, size_t count, mbstate_t *state);
size_t wcrtomb(char *dst, wchar_t value, mbstate_t *state);

/* Restartable strings in the same ASCII locale. src points to a cursor
 * into a NUL-terminated source; destination and source must not overlap.
 * Count is capacity in destination elements. The return excludes NUL.
 * On writing, *src becomes the next unread element, NULL after writing
 * NUL, or the invalid element on (size_t)-1/EILSEQ. An encoding error
 * leaves any already-written prefix intact. NULL dst ignores count and
 * leaves *src unchanged, including on error. Success preserves errno.
 * State may be NULL or initialized; ASCII has no pending bytes. */
size_t mbsrtowcs(wchar_t *dst, const char **src, size_t count, mbstate_t *state);
size_t wcsrtombs(char *dst, const wchar_t **src, size_t count, mbstate_t *state);

/* Parse fixed C-locale integers from wide code units. Base is 0 or 2..36.
 * Non-ASCII is not treated as a digit or space. end receives the first
 * unconsumed position (or input when no digits are found). Range errors
 * consume the whole digit run, saturate and set ERANGE. */
long wcstol(const wchar_t *input, wchar_t **end, int base);
unsigned long wcstoul(const wchar_t *input, wchar_t **end, int base);
long long wcstoll(const wchar_t *input, wchar_t **end, int base);
unsigned long long wcstoull(const wchar_t *input, wchar_t **end, int base);

struct tm;
/* C-locale calendar formatting, measured in wide characters including space for NUL. */
size_t wcsftime(wchar_t *out, size_t size, const wchar_t *format, const struct tm *date);

/* Floating conversions in the C locale, including hexadecimal, infinity and NaN. */
float wcstof(const wchar_t *input, wchar_t **end);
double wcstod(const wchar_t *input, wchar_t **end);
long double wcstold(const wchar_t *input, wchar_t **end);

/* Wide string operations use wchar_t values, not encoded bytes or locale
 * collation. Readable input must reach its terminating zero unless the
 * supplied count ends comparison earlier. */
size_t wcslen(const wchar_t *s);
size_t wcsnlen(const wchar_t *s, size_t limit);
wchar_t *wcsdup(const wchar_t *s);
/* Return the first NUL written, or dst + count for a truncated copy. */
wchar_t *wcpcpy(wchar_t *dst, const wchar_t *src);
wchar_t *wcpncpy(wchar_t *dst, const wchar_t *src, size_t count);
int wcscmp(const wchar_t *a, const wchar_t *b);
int wcsncmp(const wchar_t *a, const wchar_t *b, size_t count);
/* Fixed C-locale wide collation follows wcscmp ordering. */
int wcscoll(const wchar_t *left, const wchar_t *right);
/* Identity key in the fixed C locale. Returns the required length in
 * wchar_t elements excluding NUL. When count is zero, dst may be NULL.
 * If count is at most that length, leaves dst unchanged; otherwise
 * writes the complete key including NUL. Source and destination must
 * not overlap. Does not encode UTF-8 or perform language collation. */
size_t wcsxfrm(wchar_t *dst, const wchar_t *src, size_t count);
size_t wcsspn(const wchar_t *s, const wchar_t *accept);
size_t wcscspn(const wchar_t *s, const wchar_t *reject);

/* Split a writable, zero-terminated wide string without allocating.
 * Pass s to start or NULL to continue using the same caller-owned
 * cursor. Separators may change per call. Leading separators are skipped;
 * only the delimiter ending a token is overwritten by zero. Returns a
 * pointer into s, or NULL when exhausted. Use a separate cursor for
 * each sequence. This operates on wchar_t values, not UTF-8 bytes. */
wchar_t *wcstok(wchar_t *s, const wchar_t *separators, wchar_t **cursor);

/* Compare up to count elements, including zeros. Return ordering by
 * wchar_t value, not byte order; each input must hold count elements. */
int wmemcmp(const wchar_t *a, const wchar_t *b, size_t count);
/* Copy a terminated string including zero, or exactly count elements
 * with zero padding and no promised terminator when truncated. The
 * destination must be large enough and must not overlap the source. */
wchar_t *wcscpy(wchar_t *dst, const wchar_t *src);
wchar_t *wcsncpy(wchar_t *dst, const wchar_t *src, size_t count);

/* Append to a terminated destination and write the final zero.
 * wcsncat copies at most count source elements; count is not capacity.
 * The source and destination must not overlap. */
wchar_t *wcscat(wchar_t *dst, const wchar_t *src);
wchar_t *wcsncat(wchar_t *dst, const wchar_t *src, size_t count);

/* Copy, move or fill exactly count elements, including embedded zeros.
 * Only wmemmove permits overlap. These functions return dst. */
wchar_t *wmemcpy(wchar_t *dst, const wchar_t *src, size_t count);
wchar_t *wmemmove(wchar_t *dst, const wchar_t *src, size_t count);
wchar_t *wmemset(wchar_t *dst, wchar_t value, size_t count);

/* Wide character I/O on the byte streams declared by <stdio.h>. The struct
 * is named directly so this header does not have to define FILE. In the
 * fixed ASCII locale one wide character is one byte. WEOF reports EOF,
 * an encoding error or a stream error. fgetws stops after a newline or
 * capacity - 1 characters and always terminates on success. fputws writes
 * no terminator. fwide reports the existing byte orientation and ignores
 * a requested change. */
struct orb_c_file;
wint_t fgetwc(struct orb_c_file *stream);
wint_t fputwc(wchar_t value, struct orb_c_file *stream);
wint_t ungetwc(wint_t value, struct orb_c_file *stream);
wchar_t *fgetws(wchar_t *out, int capacity, struct orb_c_file *stream);
int fputws(const wchar_t *text, struct orb_c_file *stream);
wint_t getwc(struct orb_c_file *stream);
wint_t putwc(wchar_t value, struct orb_c_file *stream);
wint_t getwchar(void);
wint_t putwchar(wchar_t value);
int fwide(struct orb_c_file *stream, int mode);

/* Wide formatted output over the same bounded subset as snprintf: integer
 * conversions, wide %c/%s fields, flags, width, precision and %n. swprintf
 * writes at most capacity wide characters including the final NUL and
 * returns -1 when the result is truncated. wprintf/fwprintf encode through
 * the fixed C locale onto the stream. Binary64 %f/%e/%g and their uppercase variants are supported.
 * Hexadecimal floating fields, long double, %p and positional arguments
 * are not supported (ENOTSUP). */
int swprintf(wchar_t *buffer, size_t capacity, const wchar_t *format, ...);
int vswprintf(wchar_t *buffer, size_t capacity, const wchar_t *format, va_list args);
int wprintf(const wchar_t *format, ...);
int vwprintf(const wchar_t *format, va_list args);
int fwprintf(struct orb_c_file *stream, const wchar_t *format, ...);
int vfwprintf(struct orb_c_file *stream, const wchar_t *format, va_list args);



#ifdef __cplusplus
}
/* Bind const-preserving overloads to the same freestanding C symbols. */
extern "C++" {
wchar_t *wcschr(wchar_t *s, wchar_t value) __asm__("wcschr");
const wchar_t *wcschr(const wchar_t *s, wchar_t value) __asm__("wcschr");
wchar_t *wcsrchr(wchar_t *s, wchar_t value) __asm__("wcsrchr");
const wchar_t *wcsrchr(const wchar_t *s, wchar_t value) __asm__("wcsrchr");
wchar_t *wcspbrk(wchar_t *s, const wchar_t *accept) __asm__("wcspbrk");
const wchar_t *wcspbrk(const wchar_t *s, const wchar_t *accept) __asm__("wcspbrk");
wchar_t *wcsstr(wchar_t *s, const wchar_t *needle) __asm__("wcsstr");
const wchar_t *wcsstr(const wchar_t *s, const wchar_t *needle) __asm__("wcsstr");
wchar_t *wmemchr(wchar_t *s, wchar_t value, size_t count) __asm__("wmemchr");
const wchar_t *wmemchr(const wchar_t *s, wchar_t value, size_t count) __asm__("wmemchr");
}
#else
/* Searches return a pointer into the original input on a match or NULL.
 * wcschr/wcsrchr can find the terminating zero; wcspbrk excludes it.
 * An empty wcsstr needle matches at the start of the haystack. */
wchar_t *wcschr(const wchar_t *s, wchar_t value);
wchar_t *wcsrchr(const wchar_t *s, wchar_t value);
wchar_t *wcspbrk(const wchar_t *s, const wchar_t *accept);
wchar_t *wcsstr(const wchar_t *s, const wchar_t *needle);
/* Scan at most count readable elements without treating zero as a sentinel. */
wchar_t *wmemchr(const wchar_t *s, wchar_t value, size_t count);
#endif
#endif

#include "errno.h"
#include "stdint.h"
#include "stdlib.h"
#include "wchar.h"

/* Decode one byte from Orbita's stateless ASCII C locale. */
static int decode_byte(const char *src, size_t count) {
    if (count == 0) return -1;
    unsigned int byte = (unsigned char)*src;
    if (byte <= 0x7f) return (int)byte;
    errno = EILSEQ;
    return -1;
}

int mblen(const char *src, size_t count) {
    if (src == NULL) return 0;
    int byte = decode_byte(src, count);
    return byte > 0 ? 1 : byte;
}

int mbtowc(wchar_t *dst, const char *src, size_t count) {
    if (src == NULL) return 0;
    int byte = decode_byte(src, count);
    if (byte < 0) return -1;
    if (dst != NULL) *dst = (wchar_t)byte;
    return byte != 0;
}

/* An unsigned conversion rejects negative values as well as values > 127. */
static int encode_wide(wchar_t value) {
    uintmax_t code = (uintmax_t)value;
    if (code <= UINTMAX_C(0x7f)) return (int)code;
    errno = EILSEQ;
    return -1;
}

int wctomb(char *dst, wchar_t value) {
    if (dst == NULL) return 0;
    int byte = encode_wide(value);
    if (byte < 0) return -1;
    *dst = (char)byte;
    return 1;
}

size_t mbsrtowcs(wchar_t *dst, const char **src, size_t count, mbstate_t *state) {
    (void)state;
    const char *next = *src;
    size_t done = 0;
    while (dst == NULL || done < count) {
        int byte = decode_byte(next, 1);
        if (byte < 0) {
            if (dst != NULL) *src = next;
            return (size_t)-1;
        }
        if (dst != NULL) dst[done] = (wchar_t)byte;
        if (byte == 0) {
            if (dst != NULL) *src = NULL;
            return done;
        }
        ++next;
        ++done;
    }
    *src = next;
    return done;
}

size_t wcsrtombs(char *dst, const wchar_t **src, size_t count, mbstate_t *state) {
    (void)state;
    const wchar_t *next = *src;
    size_t done = 0;
    while (dst == NULL || done < count) {
        int byte = encode_wide(*next);
        if (byte < 0) {
            if (dst != NULL) *src = next;
            return (size_t)-1;
        }
        if (dst != NULL) dst[done] = (char)byte;
        if (byte == 0) {
            if (dst != NULL) *src = NULL;
            return done;
        }
        ++next;
        ++done;
    }
    *src = next;
    return done;
}

size_t mbstowcs(wchar_t *dst, const char *src, size_t count) {
    return mbsrtowcs(dst, &src, count, NULL);
}

size_t wcstombs(char *dst, const wchar_t *src, size_t count) {
    return wcsrtombs(dst, &src, count, NULL);
}

int mbsinit(const mbstate_t *state) {
    return state == NULL || state->__orbita_state == 0;
}

size_t mbrtowc(wchar_t *dst, const char *src, size_t count, mbstate_t *state) {
    /* ASCII cannot consume a prefix and leave a pending character.
     * Keep the caller's state initial even after an invalid byte. */
    (void)state;
    if (src == NULL) return 0;
    if (count == 0) return (size_t)-2;
    int byte = decode_byte(src, count);
    if (byte < 0) return (size_t)-1;
    if (dst != NULL) *dst = (wchar_t)byte;
    return byte != 0;
}

size_t mbrlen(const char *src, size_t count, mbstate_t *state) {
    return mbrtowc(NULL, src, count, state);
}

size_t wcrtomb(char *dst, wchar_t value, mbstate_t *state) {
    (void)state;
    if (dst == NULL) return 1;
    int byte = encode_wide(value);
    if (byte < 0) return (size_t)-1;
    *dst = (char)byte;
    return 1;
}

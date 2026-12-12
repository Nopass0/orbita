#ifndef ORBITA_FREESTANDING_UCHAR_H
#define ORBITA_FREESTANDING_UCHAR_H

/* C11 UTF-16/UTF-32 character conversions. Orbita's fixed C locale encodes
 * one byte per character, so the 16/32-bit forms carry the same values. */
#include <stddef.h>
#include <stdint.h>
#include <wchar.h>

#ifndef __cplusplus
typedef uint_least16_t char16_t;
typedef uint_least32_t char32_t;
#endif

#ifdef __cplusplus
extern "C" {
#endif

/* Same return contract as mbrtowc: 0 for NUL, the byte count, (size_t)-2 for
 * an incomplete character, or (size_t)-1 with EILSEQ for invalid input.
 * A NULL input resets the state and returns zero. */
size_t mbrtoc16(char16_t *out, const char *input, size_t count, mbstate_t *state);
size_t mbrtoc32(char32_t *out, const char *input, size_t count, mbstate_t *state);
/* Encode one 16/32-bit value. Returns the byte count or (size_t)-1 on a value
 * outside the fixed ASCII locale. */
size_t c16rtomb(char *out, char16_t value, mbstate_t *state);
size_t c32rtomb(char *out, char32_t value, mbstate_t *state);

#ifdef __cplusplus
}
#endif

#endif

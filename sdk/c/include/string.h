#ifndef ORBITA_FREESTANDING_STRING_H
#define ORBITA_FREESTANDING_STRING_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Copy count bytes between valid, non-overlapping ranges; return dst. */
void *memcpy(void *dst, const void *src, size_t count);
/* Copy count bytes between valid ranges, including overlap; return dst. */
void *memmove(void *dst, const void *src, size_t count);
/* Fill count writable bytes with (unsigned char)value; return dst. */
void *memset(void *dst, int value, size_t count);
/* Compare count readable bytes as unsigned; return a signed ordering or zero. */
int memcmp(const void *left, const void *right, size_t count);
/* Count bytes before the NUL in a readable terminated string. */
size_t strlen(const char *text);

#ifdef __cplusplus
}
#endif

#endif

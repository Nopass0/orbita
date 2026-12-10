#ifndef ORBITA_FREESTANDING_STRINGS_H
#define ORBITA_FREESTANDING_STRINGS_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Compare unsigned bytes after folding A–Z to a–z in the fixed C locale.
 * Return negative, zero, or positive. High bytes retain their ordering.
 * strcasecmp requires readable NUL-terminated strings. strncasecmp
 * examines at most limit bytes and stops earlier at a difference or NUL.
 * A zero limit reads neither buffer. Neither call modifies errno or allocates. */
int strcasecmp(const char *left, const char *right);
int strncasecmp(const char *left, const char *right, size_t limit);

#ifdef __cplusplus
}
#endif

#endif

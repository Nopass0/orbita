#include <stdint.h>
#include "string.h"

/* Ordinary C caller-owned memory contracts apply. This is a userspace
 * library, not a validator for untrusted pointers or an OS syscall. */
void *memcpy(void *dst, const void *src, size_t count) {
    unsigned char *to = dst;
    const unsigned char *from = src;
    for (size_t i = 0; i < count; ++i) {
        to[i] = from[i];
    }
    return dst;
}

void *memmove(void *dst, const void *src, size_t count) {
    unsigned char *to = dst;
    const unsigned char *from = src;
    if (count == 0 || dst == src) {
        return dst;
    }
    /* The x86-64 Orbita ABI uses a flat address space. Compare uintptr_t
     * values, not C pointer ordering across unrelated objects. Subtract
     * only after checking the order to avoid wrapping at the top. */
    const uintptr_t d = (uintptr_t)dst;
    const uintptr_t s = (uintptr_t)src;
    if (d > s && d - s < count) {
        for (size_t i = count; i != 0; --i) {
            to[i - 1] = from[i - 1];
        }
    } else {
        for (size_t i = 0; i < count; ++i) {
            to[i] = from[i];
        }
    }
    return dst;
}

void *memset(void *dst, int value, size_t count) {
    unsigned char *to = dst;
    for (size_t i = 0; i < count; ++i) {
        to[i] = (unsigned char)value;
    }
    return dst;
}

int memcmp(const void *left, const void *right, size_t count) {
    const unsigned char *a = left;
    const unsigned char *b = right;
    for (size_t i = 0; i < count; ++i) {
        if (a[i] != b[i]) {
            return (int)a[i] - (int)b[i];
        }
    }
    return 0;
}

size_t strlen(const char *text) {
    size_t n = 0;
    while (text[n] != '\0') {
        ++n;
    }
    return n;
}

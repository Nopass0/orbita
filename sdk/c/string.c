#include <stdint.h>
#include "string.h"
#include "strings.h"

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

void *memccpy(void *dst, const void *src, int value, size_t count) {
    unsigned char *to = dst;
    const unsigned char *from = src;
    const unsigned char delimiter = (unsigned char)value;
    for (size_t i = 0; i < count; ++i) {
        const unsigned char byte = from[i];
        to[i] = byte;
        if (byte == delimiter) return to + i + 1;
    }
    return NULL;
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

void *memset_explicit(void *dst, int value, size_t count) {
    /* Each byte store is observable even if no later C expression reads
     * the bytes. Do not forward to ordinary memset, including under LTO. */
    volatile unsigned char *to = dst;
    const unsigned char byte = (unsigned char)value;
    for (size_t i = 0; i < count; ++i) {
        to[i] = byte;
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

size_t strnlen(const char *text, size_t limit) {
    size_t n = 0;
    while (n < limit && text[n] != '\0') ++n;
    return n;
}

void *memchr(const void *buf, int value, size_t count) {
    const unsigned char *bytes = buf;
    for (size_t i = 0; i < count; ++i) {
        if (bytes[i] == (unsigned char)value) return (void *)(bytes + i);
    }
    return NULL;
}

void *memrchr(const void *buf, int value, size_t count) {
    const unsigned char *bytes = buf;
    const unsigned char target = (unsigned char)value;
    while (count != 0) {
        --count;
        if (bytes[count] == target) return (void *)(bytes + count);
    }
    return NULL;
}

void *memmem(const void *haystack, size_t haystack_size, const void *needle, size_t needle_size) {
    if (needle_size == 0) return (void *)haystack;
    if (needle_size > haystack_size) return NULL;
    const unsigned char *bytes = haystack;
    const unsigned char *pattern = needle;
    const size_t last_start = haystack_size - needle_size;
    const size_t last_byte = needle_size - 1;
    const unsigned char first = pattern[0];
    const unsigned char last = pattern[last_byte];
    for (size_t at = 0; at <= last_start; ++at) {
        if (bytes[at] == first && bytes[at + last_byte] == last &&
            (needle_size <= 2 || memcmp(bytes + at + 1, pattern + 1, needle_size - 2) == 0)) {
            return (void *)(bytes + at);
        }
    }
    return NULL;
}

int strcmp(const char *left, const char *right) {
    const unsigned char *a = (const unsigned char *)left;
    const unsigned char *b = (const unsigned char *)right;
    while (*a == *b && *a != 0) { ++a; ++b; }
    return (int)*a - (int)*b;
}

int strncmp(const char *left, const char *right, size_t count) {
    const unsigned char *a = (const unsigned char *)left;
    const unsigned char *b = (const unsigned char *)right;
    for (size_t i = 0; i < count; ++i) {
        if (a[i] != b[i]) return (int)a[i] - (int)b[i];
        if (a[i] == 0) break;
    }
    return 0;
}

/* The SDK's fixed C locale never folds a byte outside ASCII A–Z. */
static unsigned char ascii_lower(unsigned char byte) {
    return byte >= (unsigned char)'A' && byte <= (unsigned char)'Z'
        ? (unsigned char)(byte + ('a' - 'A')) : byte;
}

int strncasecmp(const char *left, const char *right, size_t limit) {
    for (size_t i = 0; i < limit; ++i) {
        unsigned char a = ascii_lower((unsigned char)left[i]);
        unsigned char b = ascii_lower((unsigned char)right[i]);
        if (a != b) return (int)a - (int)b;
        if (!a) return 0;
    }
    return 0;
}

int strcasecmp(const char *left, const char *right) {
    return strncasecmp(left, right, SIZE_MAX);
}

char *strchr(const char *text, int value) {
    const char target = (char)value;
    for (;; ++text) {
        if (*text == target) return (char *)text;
        if (*text == '\0') return NULL;
    }
}

char *strchrnul(const char *text, int value) {
    const unsigned char target = (unsigned char)value;
    const unsigned char *bytes = (const unsigned char *)text;
    while (*bytes != 0 && *bytes != target) ++bytes;
    return (char *)bytes;
}

char *strrchr(const char *text, int value) {
    const char target = (char)value;
    const char *last = NULL;
    for (;; ++text) {
        if (*text == target) last = text;
        if (*text == '\0') return (char *)last;
    }
}

size_t strspn(const char *text, const char *accept) {
    size_t n = 0;
    while (text[n] != '\0' && strchr(accept, text[n]) != NULL) ++n;
    return n;
}

size_t strcspn(const char *text, const char *reject) {
    size_t n = 0;
    while (text[n] != '\0' && strchr(reject, text[n]) == NULL) ++n;
    return n;
}

char *strpbrk(const char *text, const char *accept) {
    const char *match = text + strcspn(text, accept);
    return *match != '\0' ? (char *)match : NULL;
}

char *strstr(const char *text, const char *needle) {
    const size_t count = strlen(needle);
    if (count == 0) return (char *)text;
    for (; *text != '\0'; ++text) {
        if (*text == *needle && strncmp(text, needle, count) == 0) return (char *)text;
    }
    return NULL;
}

char *strcasestr(const char *text, const char *needle) {
    const size_t count = strlen(needle);
    if (count == 0) return (char *)text;
    const unsigned char first = ascii_lower((unsigned char)*needle);
    for (; *text != '\0'; ++text) {
        if (ascii_lower((unsigned char)*text) == first &&
            strncasecmp(text, needle, count) == 0) return (char *)text;
    }
    return NULL;
}

char *stpcpy(char *dst, const char *src) {
    while (*src != '\0') *dst++ = *src++;
    *dst = '\0';
    return dst;
}

char *strcpy(char *dst, const char *src) {
    (void)stpcpy(dst, src);
    return dst;
}

char *stpncpy(char *dst, const char *src, size_t count) {
    size_t i = 0;
    while (i < count && src[i] != '\0') {
        dst[i] = src[i];
        ++i;
    }
    if (i < count) memset(dst + i, 0, count - i);
    return dst + i;
}

char *strncpy(char *dst, const char *src, size_t count) {
    (void)stpncpy(dst, src, count);
    return dst;
}

char *strcat(char *dst, const char *src) {
    strcpy(dst + strlen(dst), src);
    return dst;
}

char *strncat(char *dst, const char *src, size_t count) {
    char *out = dst + strlen(dst);
    size_t i = 0;
    while (i < count && src[i] != '\0') {
        out[i] = src[i];
        ++i;
    }
    out[i] = '\0';
    return dst;
}

size_t strlcpy(char *dst, const char *src, size_t capacity) {
    size_t length = strlen(src);
    if (capacity != 0) {
        size_t written = length < capacity - 1 ? length : capacity - 1;
        memcpy(dst, src, written);
        dst[written] = '\0';
    }
    return length;
}

size_t strlcat(char *dst, const char *src, size_t capacity) {
    size_t used = capacity == 0 ? 0 : strnlen(dst, capacity);
    if (used == capacity) return used + strlen(src);
    return used + strlcpy(dst + used, src, capacity - used);
}

/* The freestanding SDK uses the C locale, whose collation is byte order. */
int strcoll(const char *left, const char *right) {
    return strcmp(left, right);
}

size_t strxfrm(char *dst, const char *src, size_t count) {
    const size_t length = strlen(src);
    /* When the key cannot fit, C11 makes the output unspecified. Leave it
     * untouched. This also permits a null destination for a zero-size query. */
    if (length < count) memcpy(dst, src, length + 1);
    return length;
}

char *strtok_r(char *input, const char *separators, char **cursor) {
    /* The first call need not initialize or read the saved pointer. */
    char *next = input ? input : *cursor;
    if (!next) return NULL;
    char *token = next + strspn(next, separators);
    if (!*token) {
        *cursor = NULL;
        return NULL;
    }
    char *end = token + strcspn(token, separators);
    if (*end) {
        *end = '\0';
        *cursor = end + 1;
    } else {
        *cursor = NULL;
    }
    return token;
}

char *strsep(char **cursor, const char *separators) {
    char *field = *cursor;
    if (field == NULL) return NULL;
    char *end = field + strcspn(field, separators);
    if (*end == '\0') {
        *cursor = NULL;
    } else {
        *end = '\0';
        *cursor = end + 1;
    }
    return field;
}

/* A single continuation is private to this loaded C application. */
char *strtok(char *input, const char *separators) {
    static char *next;
    return strtok_r(input, separators, &next);
}

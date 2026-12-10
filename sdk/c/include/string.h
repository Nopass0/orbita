#ifndef ORBITA_FREESTANDING_STRING_H
#define ORBITA_FREESTANDING_STRING_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Copy count bytes between valid, non-overlapping ranges; return dst. */
void *memcpy(void *dst, const void *src, size_t count);
/* Copy at most count bytes through the first (unsigned char)value,
 * including that byte. Return the next destination byte on a match
 * or NULL otherwise. Source and destination ranges must not overlap. */
void *memccpy(void *dst, const void *src, int value, size_t count);
/* Copy count bytes between valid ranges, including overlap; return dst. */
void *memmove(void *dst, const void *src, size_t count);
/* Fill count writable bytes with (unsigned char)value; return dst. */
void *memset(void *dst, int value, size_t count);
/* C23: write count bytes even when they are not subsequently read.
 * Returns dst. The caller supplies a valid writable range. This affects
 * only that range, not other copies, registers, or persistent storage. */
void *memset_explicit(void *dst, int value, size_t count);
/* Compare count readable bytes as unsigned; return a signed ordering or zero. */
int memcmp(const void *left, const void *right, size_t count);
/* Count bytes before the NUL in a readable terminated string. */
size_t strlen(const char *text);
/* Count bytes before the first NUL, never reading at or beyond limit.
 * Return limit if no NUL occurs in that range. Zero limit reads nothing.
 * Bytes actually examined must be readable; no allocation or errno changes. */
size_t strnlen(const char *text, size_t limit);
/* Allocate independent, writable NUL-terminated copies, released by free.
 * strdup reads a readable terminated string; strndup reads no more than
 * limit bytes (stops at NUL earlier). A zero limit reads nothing and
 * still allocates the empty string. On allocation failure return NULL
 * with ENOMEM. Successful calls leave errno unchanged. */
char *strdup(const char *source);
char *strndup(const char *source, size_t limit);

/* Copy src including its NUL. dst must hold strlen(src) + 1 bytes. */
char *strcpy(char *dst, const char *src);
/* Write exactly count bytes, padding with NUL if src ends early.
 * If src has no NUL in count bytes, dst is not terminated. */
char *strncpy(char *dst, const char *src, size_t count);
/* Copy through the source NUL and return its location in dst. As for
 * strcpy, ranges do not overlap and dst has strlen(src) + 1 bytes. */
char *stpcpy(char *dst, const char *src);
/* Write exactly count bytes like strncpy. Return the first destination
 * NUL, or dst + count if no NUL was copied. Zero reads and writes nothing
 * and returns dst. Neither function allocates or changes errno. */
char *stpncpy(char *dst, const char *src, size_t count);
/* Append src including its NUL. dst must already be terminated and
 * have room for both strings and the final NUL. */
char *strcat(char *dst, const char *src);
/* Append at most count non-NUL bytes of src, then write one NUL.
 * count is a source limit, not the capacity of dst. All four functions
 * return dst and require non-overlapping readable/writable ranges. */
char *strncat(char *dst, const char *src, size_t count);

/* Size-bounded copy/append. Capacity includes the terminating NUL.
 * src must be NUL-terminated and must not overlap dst.
 * strlcpy returns strlen(src); strlcat returns strnlen(dst, capacity)
 * before the append plus strlen(src). A result >= capacity indicates
 * truncation. A zero capacity never accesses dst; strlcat does not
 * write if there is no NUL within the supplied capacity. */
size_t strlcpy(char *dst, const char *src, size_t capacity);
size_t strlcat(char *dst, const char *src, size_t capacity);
/* In the SDK's fixed C locale, collation follows unsigned byte order. */
int strcoll(const char *left, const char *right);
/* Return key length excluding NUL. A complete key is written only when
 * it fits in count bytes, including its NUL. With count == 0, dst may
 * be NULL; src must be readable and NUL-terminated. No overlapping ranges. */
size_t strxfrm(char *dst, const char *src, size_t count);

/* Returns a pointer to static C-locale text. Do not modify its bytes. */
char *strerror(int error);

/* Compare terminated strings as unsigned bytes, at most count for strncmp. */
int strcmp(const char *left, const char *right);
int strncmp(const char *left, const char *right, size_t count);
/* Count the initial bytes present in accept / absent from reject. */
size_t strspn(const char *text, const char *accept);
size_t strcspn(const char *text, const char *reject);
/* Split a writable NUL-terminated byte string in place. Pass NULL to
 * continue; a new input replaces the one active sequence. Separators
 * may change on each call. Returned tokens point into the original
 * buffer, which must stay alive until the sequence ends. No empty tokens,
 * allocation, reentrancy or thread safety. Input and separators must
 * not overlap. This is not Unicode or CSV parsing. */
char *strtok(char *input, const char *separators);
/* Reentrant POSIX-style byte tokenizer. Write continuation to *cursor;
 * supply separate writable cursor and input storage per sequence. Start with
 * a non-NULL input (the prior cursor value is ignored), then pass NULL with
 * the same cursor. Separators may vary. Tokens alias the input and must not
 * outlive it; no empty tokens, allocation or errno changes. Return NULL when
 * exhausted. Cursor storage, input and separators must be disjoint. */
char *strtok_r(char *input, const char *separators, char **cursor);

/* BSD byte-string extension: split writable *cursor, keeping empty fields.
 * cursor and separators must be valid; the delimiter string must not overlap
 * the mutable input. A null *cursor returns NULL without action. The delimiter
 * is replaced with NUL and *cursor advances, or becomes NULL at the final NUL.
 * An empty separator string returns the entire remaining string. */
char *strsep(char **cursor, const char *separators);

#ifdef __cplusplus
}
/* The supported freestanding GCC/Clang frontends use the same C ABI
 * symbols. Const-preserving overloads do not require the C++ runtime. */
extern "C++" {
void *memchr(void *buf, int value, size_t count) __asm__("memchr");
const void *memchr(const void *buf, int value, size_t count) __asm__("memchr");
void *memrchr(void *buf, int value, size_t count) __asm__("memrchr");
const void *memrchr(const void *buf, int value, size_t count) __asm__("memrchr");
char *strchrnul(char *text, int value) __asm__("strchrnul");
const char *strchrnul(const char *text, int value) __asm__("strchrnul");
char *strchr(char *text, int value) __asm__("strchr");
const char *strchr(const char *text, int value) __asm__("strchr");
char *strrchr(char *text, int value) __asm__("strrchr");
const char *strrchr(const char *text, int value) __asm__("strrchr");
char *strpbrk(char *text, const char *accept) __asm__("strpbrk");
const char *strpbrk(const char *text, const char *accept) __asm__("strpbrk");
char *strstr(char *text, const char *needle) __asm__("strstr");
const char *strstr(const char *text, const char *needle) __asm__("strstr");
/* GNU extensions: first binary/case-insensitive match or NULL; an empty
 * needle matches the starting address. Only ASCII A–Z are folded. */
void *memmem(void *haystack, size_t haystack_size, const void *needle, size_t needle_size) __asm__("memmem");
const void *memmem(const void *haystack, size_t haystack_size, const void *needle, size_t needle_size) __asm__("memmem");
char *strcasestr(char *text, const char *needle) __asm__("strcasestr");
const char *strcasestr(const char *text, const char *needle) __asm__("strcasestr");
}
#else
/* Searches return the matching address, or NULL. memchr reads at most count.
 * GNU extensions: memrchr returns the last matching byte in count bytes;
 * a zero count reads nothing. strchrnul finds the first matching byte or
 * the terminating NUL. Both interpret value as an unsigned byte. */
void *memchr(const void *buf, int value, size_t count);
void *memrchr(const void *buf, int value, size_t count);
char *strchrnul(const char *text, int value);
char *strchr(const char *text, int value);
char *strrchr(const char *text, int value);
char *strpbrk(const char *text, const char *accept);
char *strstr(const char *text, const char *needle);
/* GNU extensions: first binary/case-insensitive match or NULL; an empty
 * needle matches the starting address. memmem counts bytes including NUL;
 * strcasestr uses the fixed ASCII C locale and stops at string NUL. */
void *memmem(const void *haystack, size_t haystack_size, const void *needle, size_t needle_size);
char *strcasestr(const char *text, const char *needle);
#endif

#endif

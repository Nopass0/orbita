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
/* Returns a pointer to static C-locale text. Do not modify its bytes. */
char *strerror(int error);

/* Compare terminated strings as unsigned bytes, at most count for strncmp. */
int strcmp(const char *left, const char *right);
int strncmp(const char *left, const char *right, size_t count);
/* Count the initial bytes present in accept / absent from reject. */
size_t strspn(const char *text, const char *accept);
size_t strcspn(const char *text, const char *reject);

#ifdef __cplusplus
}
/* The supported freestanding GCC/Clang frontends use the same C ABI
 * symbols. Const-preserving overloads do not require the C++ runtime. */
extern "C++" {
void *memchr(void *buf, int value, size_t count) __asm__("memchr");
const void *memchr(const void *buf, int value, size_t count) __asm__("memchr");
char *strchr(char *text, int value) __asm__("strchr");
const char *strchr(const char *text, int value) __asm__("strchr");
char *strrchr(char *text, int value) __asm__("strrchr");
const char *strrchr(const char *text, int value) __asm__("strrchr");
char *strpbrk(char *text, const char *accept) __asm__("strpbrk");
const char *strpbrk(const char *text, const char *accept) __asm__("strpbrk");
char *strstr(char *text, const char *needle) __asm__("strstr");
const char *strstr(const char *text, const char *needle) __asm__("strstr");
}
#else
/* Searches return the matching address, or NULL. memchr reads at most count. */
void *memchr(const void *buf, int value, size_t count);
char *strchr(const char *text, int value);
char *strrchr(const char *text, int value);
char *strpbrk(const char *text, const char *accept);
char *strstr(const char *text, const char *needle);
#endif

#endif

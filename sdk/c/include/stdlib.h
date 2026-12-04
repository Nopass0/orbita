#ifndef ORBITA_STDLIB_H
#define ORBITA_STDLIB_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

void *malloc(size_t size);
void *calloc(size_t count, size_t size);
void *realloc(void *ptr, size_t size);
void *aligned_alloc(size_t alignment, size_t size);
void free(void *ptr);

long strtol(const char *text, char **endptr, int base);
unsigned long strtoul(const char *text, char **endptr, int base);

#ifdef __cplusplus
}
#endif

#endif

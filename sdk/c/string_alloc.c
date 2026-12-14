#include <wchar.h>
#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

/* Return an owned copy of exactly length readable bytes followed by NUL. */
static char *copy_bytes(const char *source, size_t length) {
    if (length == SIZE_MAX) {
        errno = ENOMEM;
        return NULL;
    }
    char *copy = malloc(length + 1);
    if (!copy) {
        errno = ENOMEM;
        return NULL;
    }
    if (length != 0) memcpy(copy, source, length);
    copy[length] = '\0';
    return copy;
}

char *strdup(const char *source) {
    return copy_bytes(source, strlen(source));
}

char *strndup(const char *source, size_t limit) {
    size_t length = 0;
    while (length < limit && source[length] != '\0') ++length;
    return copy_bytes(source, length);
}

wchar_t *wcsdup(const wchar_t *s) {
    size_t n = 0;
    while (s[n]) ++n;
    if (n >= SIZE_MAX / sizeof *s) { errno = ENOMEM; return NULL; }
    wchar_t *copy = malloc((n + 1) * sizeof *s);
    if (!copy) { errno = ENOMEM; return NULL; }
    return memcpy(copy, s, (n + 1) * sizeof *s);
}

#include "stdint.h"
#include "stdio.h"
#include "wchar.h"

wint_t btowc(int byte) {
    if (byte == EOF) return WEOF;
    unsigned int value = (unsigned char)byte;
    return value <= 0x7f ? (wint_t)value : WEOF;
}

int wctob(wint_t value) {
    return (uintmax_t)value <= UINTMAX_C(0x7f) ? (int)value : EOF;
}

size_t wcslen(const wchar_t *s) {
    size_t n = 0;
    while (s[n] != 0) ++n;
    return n;
}

int wcscmp(const wchar_t *a, const wchar_t *b) {
    while (*a == *b) {
        if (*a == 0) return 0;
        ++a;
        ++b;
    }
    return *a < *b ? -1 : 1;
}

int wcsncmp(const wchar_t *a, const wchar_t *b, size_t count) {
    while (count != 0) {
        if (*a != *b) return *a < *b ? -1 : 1;
        if (*a == 0) return 0;
        ++a;
        ++b;
        --count;
    }
    return 0;
}

/* The terminator itself is not in the membership set. */
static int contains(const wchar_t *set, wchar_t value) {
    for (; *set != 0; ++set) {
        if (*set == value) return 1;
    }
    return 0;
}

size_t wcsspn(const wchar_t *s, const wchar_t *accept) {
    size_t n = 0;
    while (s[n] != 0 && contains(accept, s[n])) ++n;
    return n;
}

size_t wcscspn(const wchar_t *s, const wchar_t *reject) {
    size_t n = 0;
    while (s[n] != 0 && !contains(reject, s[n])) ++n;
    return n;
}

wchar_t *wcschr(const wchar_t *s, wchar_t value) {
    for (;; ++s) {
        if (*s == value) return (wchar_t *)s;
        if (*s == 0) return NULL;
    }
}

wchar_t *wcsrchr(const wchar_t *s, wchar_t value) {
    const wchar_t *last = NULL;
    for (;; ++s) {
        if (*s == value) last = s;
        if (*s == 0) return (wchar_t *)last;
    }
}

wchar_t *wcspbrk(const wchar_t *s, const wchar_t *accept) {
    if (*accept == 0) return NULL;
    while (*s != 0) {
        if (contains(accept, *s)) return (wchar_t *)s;
        ++s;
    }
    return NULL;
}

wchar_t *wcsstr(const wchar_t *s, const wchar_t *needle) {
    if (*needle == 0) return (wchar_t *)s;
    while ((s = wcschr(s, *needle)) != NULL) {
        const wchar_t *hay = s + 1;
        const wchar_t *sub = needle + 1;
        while (*sub != 0 && *hay == *sub) {
            ++hay;
            ++sub;
        }
        if (*sub == 0) return (wchar_t *)s;
        ++s;
    }
    return NULL;
}

wchar_t *wmemchr(const wchar_t *s, wchar_t value, size_t count) {
    for (size_t i = 0; i < count; ++i) {
        if (s[i] == value) return (wchar_t *)(s + i);
    }
    return NULL;
}

int wmemcmp(const wchar_t *a, const wchar_t *b, size_t count) {
    for (size_t i = 0; i < count; ++i) {
        if (a[i] != b[i]) return a[i] < b[i] ? -1 : 1;
    }
    return 0;
}

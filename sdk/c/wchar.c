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

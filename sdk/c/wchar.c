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

int wcscoll(const wchar_t *left, const wchar_t *right) {
    return wcscmp(left, right);
}

size_t wcsxfrm(wchar_t *dst, const wchar_t *src, size_t count) {
    size_t len = wcslen(src);
    if (len < count) wmemcpy(dst, src, len + 1);
    return len;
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

wchar_t *wcstok(wchar_t *s, const wchar_t *separators, wchar_t **cursor) {
    wchar_t *token = s != NULL ? s : *cursor;
    if (token == NULL) return NULL;

    token += wcsspn(token, separators);
    if (*token == 0) {
        *cursor = NULL;
        return NULL;
    }

    wchar_t *end = token + wcscspn(token, separators);
    if (*end != 0) {
        *end = 0;
        *cursor = end + 1;
    } else {
        *cursor = NULL;
    }
    return token;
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

wchar_t *wcscpy(wchar_t *dst, const wchar_t *src) {
    wchar_t *next = dst;
    while ((*next = *src) != 0) {
        ++next;
        ++src;
    }
    return dst;
}

wchar_t *wcsncpy(wchar_t *dst, const wchar_t *src, size_t count) {
    size_t i = 0;
    while (i < count && src[i] != 0) {
        dst[i] = src[i];
        ++i;
    }
    while (i < count) dst[i++] = 0;
    return dst;
}

wchar_t *wcscat(wchar_t *dst, const wchar_t *src) {
    wcscpy(dst + wcslen(dst), src);
    return dst;
}

wchar_t *wcsncat(wchar_t *dst, const wchar_t *src, size_t count) {
    wchar_t *tail = dst + wcslen(dst);
    size_t i = 0;
    while (i < count && src[i] != 0) {
        tail[i] = src[i];
        ++i;
    }
    tail[i] = 0;
    return dst;
}

wchar_t *wmemcpy(wchar_t *dst, const wchar_t *src, size_t count) {
    for (size_t i = 0; i < count; ++i) dst[i] = src[i];
    return dst;
}

wchar_t *wmemmove(wchar_t *dst, const wchar_t *src, size_t count) {
    if (count == 0 || dst == src) return dst;
    /* Orbita's flat x86-64 addresses have numeric order. Avoid relational
     * comparison of pointers into distinct arrays and count * sizeof. */
    if ((uintptr_t)dst < (uintptr_t)src) {
        for (size_t i = 0; i < count; ++i) dst[i] = src[i];
    } else {
        while (count != 0) {
            --count;
            dst[count] = src[count];
        }
    }
    return dst;
}

wchar_t *wmemset(wchar_t *dst, wchar_t value, size_t count) {
    for (size_t i = 0; i < count; ++i) dst[i] = value;
    return dst;
}

size_t wcsnlen(const wchar_t *s, size_t limit) {
    size_t n = 0;
    while (n < limit && s[n]) ++n;
    return n;
}

wchar_t *wcpcpy(wchar_t *dst, const wchar_t *src) {
    while ((*dst = *src++) != 0) ++dst;
    return dst;
}

wchar_t *wcpncpy(wchar_t *dst, const wchar_t *src, size_t count) {
    const size_t n = wcsnlen(src, count);
    wmemcpy(dst, src, n);
    wmemset(dst + n, 0, count - n);
    return dst + n;
}

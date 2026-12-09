#define _POSIX_C_SOURCE 200809L
#include <stdint.h>
#include <locale.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
void *orb_test_memcpy(void *, const void *, size_t);
void *orb_test_memmove(void *, const void *, size_t);
void *orb_test_memset(void *, int, size_t);
int orb_test_memcmp(const void *, const void *, size_t);
size_t orb_test_strlen(const char *);
size_t orb_test_strnlen(const char *, size_t);
char *orb_test_stpcpy(char *, const char *);
char *orb_test_stpncpy(char *, const char *, size_t);
void *orb_test_memchr(const void *, int, size_t);
int orb_test_strcmp(const char *, const char *);
int orb_test_strncmp(const char *, const char *, size_t);
int orb_test_strcasecmp(const char *, const char *);
int orb_test_strncasecmp(const char *, const char *, size_t);
char *orb_test_strchr(const char *, int);
char *orb_test_strrchr(const char *, int);
size_t orb_test_strspn(const char *, const char *);
size_t orb_test_strcspn(const char *, const char *);
char *orb_test_strtok(char *, const char *);
char *orb_test_strtok_r(char *, const char *, char **);
char *orb_test_strpbrk(const char *, const char *);
char *orb_test_strstr(const char *, const char *);

char *orb_test_strcpy(char *, const char *);
char *orb_test_strncpy(char *, const char *, size_t);
char *orb_test_strcat(char *, const char *);
char *orb_test_strncat(char *, const char *, size_t);

/* The source allocation ends exactly at its terminator or raw byte limit. */
static unsigned compare_copy_concat(void) {
    unsigned cases = 0;
    for (size_t length = 0; length <= 32; ++length) {
        char *src = malloc(length + 1);
        char *raw = malloc(length ? length : 1);
        if (!src || !raw) abort();
        for (size_t i = 0; i < length; ++i) raw[i] = src[i] = (char)(0x80 + (i * 7 % 128));
        src[length] = 0;
        for (size_t prefix = 0; prefix <= 8; ++prefix) {
            for (size_t n = 0; n <= 35; ++n) {
                char a[48], b[48];
                memset(a, '#', sizeof a);
                memset(b, '#', sizeof b);
                const char *input = n <= length && prefix % 2 ? raw : src;
                if (orb_test_strncpy(a + 1, input, n) != a + 1 ||
                    strncpy(b + 1, input, n) != b + 1 || memcmp(a, b, sizeof a)) abort();
                memset(a + 1, 'p', prefix); a[1 + prefix] = 0;
                memset(b + 1, 'p', prefix); b[1 + prefix] = 0;
                if (orb_test_strncat(a + 1, input, n) != a + 1 ||
                    strncat(b + 1, input, n) != b + 1 || memcmp(a, b, sizeof a)) abort();
                cases += 2;
            }
            char a[48], b[48];
            memset(a, '#', sizeof a);
            memset(b, '#', sizeof b);
            if (orb_test_strcpy(a + 1, src) != a + 1 ||
                strcpy(b + 1, src) != b + 1 || memcmp(a, b, sizeof a)) abort();
            memset(a + 1, 'p', prefix); a[1 + prefix] = 0;
            memset(b + 1, 'p', prefix); b[1 + prefix] = 0;
            if (orb_test_strcat(a + 1, src) != a + 1 ||
                strcat(b + 1, src) != b + 1 || memcmp(a, b, sizeof a)) abort();
            cases += 2;
        }
        free(raw);
        free(src);
    }
    return cases;
}
static int sign(int n) { return (n > 0) - (n < 0); }

int orb_test_strcoll(const char *, const char *);
size_t orb_test_strxfrm(char *, const char *, size_t);

static unsigned compare_collation(void) {
    unsigned cases = 0;
    if (!setlocale(LC_COLLATE, "C")) abort();
    for (unsigned x = 0; x <= 255; ++x) {
        const char a[] = {(char)x, 'b', 0};
        for (unsigned y = 0; y <= 255; ++y) {
            const char b[] = {(char)y, 'a', 0};
            if (sign(orb_test_strcoll(a,b)) != sign(strcoll(a,b))) abort();
            ++cases;
        }
        const size_t length = strxfrm(NULL, a, 0);
        if (orb_test_strxfrm(NULL, a, 0) != length) abort();
        for (size_t cap = 0; cap <= 4; ++cap) {
            char got[8], expected[8];
            memset(got, '#', sizeof got);
            memset(expected, '#', sizeof expected);
            if (orb_test_strxfrm(got+1, a, cap) != length ||
                strxfrm(expected+1, a, cap) != length) abort();
            if (length < cap) {
                if (memcmp(got+1, expected+1, length+1) || got[length+2] != '#') abort();
            } else if (memcmp(got, "########", sizeof got)) abort();
            if (got[0] != '#' || got[5] != '#') abort();
            ++cases;
        }
    }
    return cases;
}

static unsigned compare_tokenize(void) {
    static const char alphabet[] = {'a', 'b', ',', (char)0xe9};
    static const char high[] = {(char)0xe9, '\0'};
    static const char *const separators[] = {"", ",", "a", "b,", high, "ab,", "aab"};
    unsigned sequences = 0;
    /* Compare all byte and guard changes, not merely token spellings. */
    for (size_t n = 0; n <= 5; ++n) {
        for (unsigned word = 0; word < (1u << (2u * n)); ++word) {
            for (size_t shift = 0; shift < sizeof separators / sizeof *separators; ++shift) {
                char ours[9], reference[9];
                memset(ours, 0x72, sizeof ours);
                for (size_t i = 0; i < n; ++i)
                    ours[i + 1] = alphabet[(word >> (2u * i)) & 3u];
                ours[n + 1] = 0;
                memcpy(reference, ours, sizeof ours);
                for (size_t step = 0; step < n + 3; ++step) {
                    const char *sep = separators[(shift + step) % (sizeof separators / sizeof *separators)];
                    char *a = orb_test_strtok(step ? NULL : ours + 1, sep);
                    char *b = strtok(step ? NULL : reference + 1, sep);
                    if ((a == NULL) != (b == NULL) ||
                        (a && (a - ours != b - reference || strcmp(a, b))) ||
                        memcmp(ours, reference, sizeof ours))
                        abort();
                }
                ++sequences;
            }
        }
    }
    return sequences;
}

static unsigned compare_reentrant_tokens(void) {
    static const char alphabet[] = {'a', 'b', ',', (char)0xe9};
    static const char *const separators[] = {"", ",", "a", "b,", "\xe9", "ab,", "aab"};
    const size_t seps = sizeof separators / sizeof *separators;
    unsigned calls = 0;
    for (size_t n = 0; n <= 5; ++n) {
        for (unsigned word = 0; word < (1u << (2u * n)); ++word) {
            for (size_t shift = 0; shift < seps; ++shift) {
                char a[2][8], b[2][8];
                char *ac[2] = {NULL, NULL}, *bc[2] = {NULL, NULL};
                memset(a, '#', sizeof a);
                for (size_t j = 0; j < n; ++j) {
                    const unsigned ch = (word >> (2u * j)) & 3u;
                    a[0][j+1] = alphabet[ch];
                    a[1][j+1] = alphabet[(ch + 1u) & 3u];
                }
                a[0][n+1] = a[1][n+1] = 0;
                memcpy(b, a, sizeof a);
                for (size_t step = 0; step < n + 3; ++step) {
                    for (size_t row = 0; row < 2; ++row) {
                        const char *sep = separators[(shift + step + row) % seps];
                        char *got = orb_test_strtok_r(step ? NULL : a[row]+1, sep, &ac[row]);
                        char *want = strtok_r(step ? NULL : b[row]+1, sep, &bc[row]);
                        if ((got != NULL) != (want != NULL) ||
                            (got && (got - a[row] != want - b[row] || strcmp(got, want))) ||
                            memcmp(a, b, sizeof a)) abort();
                        ++calls;
                    }
                }
            }
        }
    }
    return calls;
}

/* Exercise allocations ending at the byte limit or the first terminator. */
static unsigned compare_bounded_length(void) {
    unsigned cases = 0;
    for (size_t n = 0; n <= 256; ++n) {
        char *raw = malloc(n ? n : 1);
        char *str = malloc(n + 1);
        if (!raw || !str) abort();
        memset(raw, 0xe9, n);
        memset(str, 0xa7, n);
        str[n] = 0;
        for (size_t limit = 0; limit <= n; ++limit) {
            if (orb_test_strnlen(raw, limit) != strnlen(raw, limit) ||
                orb_test_strnlen(str, limit) != strnlen(str, limit)) abort();
            cases += 2;
        }
        if (orb_test_strnlen(str, n + 32) != strnlen(str, n + 32)) abort();
        ++cases;
        free(str);
        free(raw);
    }
    return cases;
}

static int order_sign(int value) {
    return (value > 0) - (value < 0);
}

static unsigned compare_c_locale_case(void) {
    unsigned cases = 0;
    if (!setlocale(LC_CTYPE, "C")) abort();
    for (unsigned i = 0; i < 256; ++i) {
        for (unsigned j = 0; j < 256; ++j) {
            const char a[] = {'A', (char)i, 0};
            const char b[] = {'a', (char)j, 0};
            if (order_sign(orb_test_strcasecmp(a, b)) != order_sign(strcasecmp(a, b))) abort();
            ++cases;
            for (size_t n = 0; n <= sizeof a + 2; ++n) {
                if (order_sign(orb_test_strncasecmp(a, b, n)) != order_sign(strncasecmp(a, b, n))) abort();
                ++cases;
            }
        }
    }
    for (size_t n = 1; n <= 128; ++n) {
        char *a = malloc(n), *b = malloc(n);
        if (!a || !b) abort();
        memset(a, 'A', n);
        memset(b, 'a', n);
        if (orb_test_strncasecmp(a, b, n) != 0 || strncasecmp(a, b, n) != 0) abort();
        ++cases;
        free(a);
        free(b);
    }
    return cases;
}

static unsigned compare_copy_end(void) {
    unsigned cases = 0;
    for (size_t length = 0; length <= 64; ++length) {
        char src[65];
        for (size_t i = 0; i < length; ++i) src[i] = (char)(160 + i);
        src[length] = '\0';
        char a[72], b[72];
        memset(a, 0x7f, sizeof a);
        memset(b, 0x7f, sizeof b);
        if (orb_test_stpcpy(a + 1, src) - a != stpcpy(b + 1, src) - b ||
            memcmp(a, b, sizeof a) != 0) abort();
        ++cases;
        for (size_t count = 0; count <= 68; ++count) {
            memset(a, 0x7f, sizeof a);
            memset(b, 0x7f, sizeof b);
            if (orb_test_stpncpy(a + 1, src, count) - a != stpncpy(b + 1, src, count) - b ||
                memcmp(a, b, sizeof a) != 0) abort();
            ++cases;
        }
    }
    return cases;
}

int main(void) {
    printf("%u copy-end and sentinel fixtures\n", compare_copy_end());
    printf("%u C-locale case comparison fixtures\n", compare_c_locale_case());
    printf("%u bounded length comparisons\n", compare_bounded_length());
    printf("%u interleaved strtok_r differential calls\n", compare_reentrant_tokens());
    unsigned char a[512], b[512], seed[512];
    char txt[257];
    unsigned checks = 0;
    for (size_t i = 0; i < sizeof seed; ++i) seed[i] = (unsigned char)(i * 59 + 3);
    for (size_t n = 0; n <= 256; ++n) {
        for (size_t from = 0; from < 16; ++from) {
            for (size_t to = 0; to < 16; ++to) {
                memcpy(a, seed, sizeof a); memcpy(b, seed, sizeof b);
                if (orb_test_memmove(a + to, a + from, n) != a + to) return 1;
                memmove(b + to, b + from, n);
                if (memcmp(a, b, sizeof a) != 0 || orb_test_memcmp(a, b, sizeof a) != 0) return 2;
                ++checks;
            }
        }
        memcpy(a, seed, sizeof a); memcpy(b, seed, sizeof b);
        if (orb_test_memset(a + 1, 0x155, n) != a + 1) return 3;
        memset(b + 1, 0x155, n);
        if (memcmp(a, b, sizeof a) != 0) return 4;
        if (orb_test_memcpy(a + 3, seed + 5, n) != a + 3) return 5;
        memcpy(b + 3, seed + 5, n);
        if (memcmp(a, b, sizeof a) != 0) return 6;
        memset(txt, 'x', n); txt[n] = 0;
        if (orb_test_strlen(txt) != n) return 7;
    }
    printf("%u overlapping/same-address move cases, 257 fill/copy/length cases\n", checks);
    static const unsigned char alphabet[] = {'a', 'a', 'b', 0x80, 0xff, 'c', 'd'};
    unsigned searches = 0, pairs = 0, bounded = 0;
    for (size_t n = 0; n < 36; ++n) {
        for (size_t i = 0; i < n; ++i) a[i] = alphabet[(i * 3 + n) % sizeof alphabet];
        a[n] = 0;
        const char *left = (const char *)a;
        for (int c = -8; c <= 511; ++c) {
            if (orb_test_memchr(a, c, n) != memchr(a, c, n) ||
                orb_test_memchr(a, c, n + 1) != memchr(a, c, n + 1) ||
                orb_test_strchr(left, c) != strchr(left, c) ||
                orb_test_strrchr(left, c) != strrchr(left, c)) return 8;
            ++searches;
        }
        for (size_t m = 0; m < 36; ++m) {
            for (size_t i = 0; i < m; ++i) b[i] = alphabet[(i * 3 + m + (n != m)) % sizeof alphabet];
            b[m] = 0;
            const char *right = (const char *)b;
            if (sign(orb_test_strcmp(left, right)) != sign(strcmp(left, right)) ||
                orb_test_strspn(left, right) != strspn(left, right) ||
                orb_test_strcspn(left, right) != strcspn(left, right) ||
                orb_test_strpbrk(left, right) != strpbrk(left, right) ||
                orb_test_strstr(left, right) != strstr(left, right) ||
                orb_test_strstr(left, left + n / 2) != strstr(left, left + n / 2)) return 9;
            ++pairs;
            for (size_t k = 0; k <= 40; ++k) {
                if (sign(orb_test_strncmp(left, right, k)) != sign(strncmp(left, right, k))) return 10;
                ++bounded;
            }
        }
    }
    printf("%u byte searches, %u string pairs, %u bounded comparisons\n", searches, pairs, bounded);
    printf("%u C-locale collation and transform checks\n", compare_collation());
    printf("%u C strtok guarded sequences with varying separators\n", compare_tokenize());
    printf("%u copy/concat checks, including exact source bounds and destination guards\n", compare_copy_concat());
}

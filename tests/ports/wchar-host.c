#include <assert.h>
#include <limits.h>
#include <locale.h>
#include <stdio.h>
#include <string.h>
#include <stdint.h>
#include <wchar.h>

wint_t orb_test_btowc(int byte);
int orb_test_wctob(wint_t value);
size_t orb_test_wcslen(const wchar_t *s);
int orb_test_wcscmp(const wchar_t *a, const wchar_t *b);
int orb_test_wcsncmp(const wchar_t *a, const wchar_t *b, size_t count);
size_t orb_test_wcsspn(const wchar_t *s, const wchar_t *accept);
size_t orb_test_wcscspn(const wchar_t *s, const wchar_t *reject);

wchar_t *orb_test_wcschr(const wchar_t *s, wchar_t value);
wchar_t *orb_test_wcsrchr(const wchar_t *s, wchar_t value);
wchar_t *orb_test_wcspbrk(const wchar_t *s, const wchar_t *accept);
wchar_t *orb_test_wcsstr(const wchar_t *s, const wchar_t *needle);
wchar_t *orb_test_wmemchr(const wchar_t *s, wchar_t value, size_t count);
int orb_test_wmemcmp(const wchar_t *a, const wchar_t *b, size_t count);

wchar_t *orb_test_wcscpy(wchar_t *dst, const wchar_t *src);
wchar_t *orb_test_wcsncpy(wchar_t *dst, const wchar_t *src, size_t count);
wchar_t *orb_test_wcscat(wchar_t *dst, const wchar_t *src);
wchar_t *orb_test_wcsncat(wchar_t *dst, const wchar_t *src, size_t count);
wchar_t *orb_test_wmemcpy(wchar_t *dst, const wchar_t *src, size_t count);
wchar_t *orb_test_wmemmove(wchar_t *dst, const wchar_t *src, size_t count);
wchar_t *orb_test_wmemset(wchar_t *dst, wchar_t value, size_t count);

enum { ARRAY_LEN = 24 };
static void reset(wchar_t *a, wchar_t *b) {
    for (size_t i = 0; i < ARRAY_LEN; ++i) {
        a[i] = b[i] = i % 5 == 1 ? 0 : (wchar_t)(0x400 + i * 37);
    }
}

/* Compare destination pointer and full buffers, including untouched guards. */
#define COMPARE_SDK(sdk, host) do { \
    assert((sdk) == (host) - ref + got); \
    assert(memcmp(got, ref, sizeof got) == 0); \
    ++checks; \
} while (0)

static size_t write_checks(void) {
    const wchar_t texts[][6] = {L"", L"a", L"\u03bbz", {L'a', 0, L'q'}, {WCHAR_MIN, WCHAR_MAX, L'b', 0}};
    const wchar_t raw[4] = {WCHAR_MIN, 0, 0x44f, WCHAR_MAX};
    const wchar_t full[2] = {0x3bb, 0x44f};
    const wchar_t fill[] = {0, 0x44f, WCHAR_MIN, WCHAR_MAX};
    wchar_t got[ARRAY_LEN], ref[ARRAY_LEN];
    size_t checks = 0;
    for (size_t i = 0; i < sizeof texts / sizeof texts[0]; ++i) {
        const wchar_t *src = texts[i];
        reset(got, ref);
        COMPARE_SDK(orb_test_wcscpy(got + 1, src), wcscpy(ref + 1, src));
        for (size_t j = 0; j < sizeof texts / sizeof texts[0]; ++j) {
            reset(got, ref);
            wcscpy(got + 1, texts[j]);
            wcscpy(ref + 1, texts[j]);
            COMPARE_SDK(orb_test_wcscat(got + 1, src), wcscat(ref + 1, src));
            for (size_t n = 0; n <= 8; ++n) {
                reset(got, ref);
                wcscpy(got + 1, texts[j]);
                wcscpy(ref + 1, texts[j]);
                COMPARE_SDK(orb_test_wcsncat(got + 1, src, n), wcsncat(ref + 1, src, n));
            }
        }
        for (size_t n = 0; n <= 8; ++n) {
            reset(got, ref);
            COMPARE_SDK(orb_test_wcsncpy(got + 1, src, n), wcsncpy(ref + 1, src, n));
        }
    }
    for (size_t n = 0; n <= 4; ++n) {
        reset(got, ref);
        COMPARE_SDK(orb_test_wmemcpy(got + 6, raw, n), wmemcpy(ref + 6, raw, n));
        reset(got, ref);
        COMPARE_SDK(orb_test_wmemmove(got + 6, raw, n), wmemmove(ref + 6, raw, n));
        for (size_t j = 0; j < sizeof fill / sizeof fill[0]; ++j) {
            reset(got, ref);
            COMPARE_SDK(orb_test_wmemset(got + 6, fill[j], n), wmemset(ref + 6, fill[j], n));
        }
    }
    for (size_t from = 1; from <= 8; ++from) {
        for (size_t to = 1; to <= 8; ++to) {
            for (size_t n = 0; n <= 14; ++n) {
                reset(got, ref);
                COMPARE_SDK(orb_test_wmemmove(got + to, got + from, n),
                            wmemmove(ref + to, ref + from, n));
            }
        }
    }
    /* An exactly sized, non-terminated source exposes overreads in ASan. */
    reset(got, ref);
    COMPARE_SDK(orb_test_wcsncpy(got + 1, full, 2), wcsncpy(ref + 1, full, 2));
    reset(got, ref);
    got[2] = ref[2] = 0;
    COMPARE_SDK(orb_test_wcsncat(got + 1, full, 2), wcsncat(ref + 1, full, 2));
    wchar_t exact[2];
    assert(orb_test_wcsncpy(exact, full, 2) == exact);
    assert(exact[0] == full[0] && exact[1] == full[1]);
    return checks + 1;
}
#undef COMPARE_SDK

static int sign(int n) { return (n > 0) - (n < 0); }

int orb_test_wcscoll(const wchar_t *, const wchar_t *);
size_t orb_test_wcsxfrm(wchar_t *, const wchar_t *, size_t);

static size_t collation_checks(void) {
    static const wchar_t letters[] = { L'A', L'a', L'z', 0x300, 0x3bb, 0x44f, 0x4e2d, 0x1f642 };
    enum { STRINGS = 64, MAX_LENGTH = 12 };
    wchar_t corpus[STRINGS][MAX_LENGTH + 1], keys[STRINGS][MAX_LENGTH + 1];
    size_t checks = 0;
    for (size_t i = 0; i < STRINGS; ++i) {
        size_t len = i % (MAX_LENGTH + 1);
        for (size_t j = 0; j < len; ++j) {
            corpus[i][j] = letters[(i * 11 + j * 5 + (i >> 3)) % 8];
        }
        corpus[i][len] = 0;
        assert(orb_test_wcsxfrm(NULL, corpus[i], 0) == wcsxfrm(NULL, corpus[i], 0));
        ++checks;
        for (size_t cap = 0; cap <= MAX_LENGTH + 2; ++cap) {
            wchar_t got[ARRAY_LEN], ref[ARRAY_LEN], guard[ARRAY_LEN];
            reset(got, guard);
            reset(ref, guard);
            assert(orb_test_wcsxfrm(got + 1, corpus[i], cap) == wcsxfrm(ref + 1, corpus[i], cap));
            if (cap > len) {
                assert(memcmp(got, ref, sizeof got) == 0);
            } else {
                /* Insufficient destinations have no portable contents; check
                 * Orbita's stronger guarantee without examining host output. */
                assert(memcmp(got, guard, sizeof got) == 0);
            }
            ++checks;
        }
        assert(orb_test_wcsxfrm(keys[i], corpus[i], MAX_LENGTH + 1) == len);
        assert(wcscmp(keys[i], corpus[i]) == 0);
    }
    for (size_t i = 0; i < STRINGS; ++i) {
        for (size_t j = 0; j < STRINGS; ++j) {
            int result = sign(orb_test_wcscoll(corpus[i], corpus[j]));
            assert(result == sign(wcscoll(corpus[i], corpus[j])));
            assert(result == sign(wcscmp(keys[i], keys[j])));
            ++checks;
        }
    }
    return checks;
}

wchar_t *orb_test_wcstok(wchar_t *, const wchar_t *, wchar_t **);

/* Use a new delimiter set on each call and switch buffers every time.
 * Compare public results and edited buffers, not the private cursor value. */
static size_t tokenize_checks(void) {
    static const wchar_t symbols[] = {L'a', L'b', L';', 0x3bb, 0x44f, 0x1f642};
    static const wchar_t separators[][5] = {
        L"", L";", L"ab", L"\u03bb\u044f", L";\U0001f642", L"b;\u03bb",
    };
    enum { CASES = 1024, LENGTH = 16, NUM_SETS = sizeof separators / sizeof separators[0] };
    uint32_t random = UINT32_C(0x159c832f);
    size_t comparisons = 0;
    for (size_t n = 0; n < CASES; ++n) {
        wchar_t got[2][LENGTH + 3];
        wchar_t ref[2][LENGTH + 3];
        wchar_t *sdk_cursor[2], *host_cursor[2];
        for (size_t slot = 0; slot < 2; ++slot) {
            size_t len = (n + slot * 5) % (LENGTH + 1);
            for (size_t j = 0; j < LENGTH + 3; ++j) {
                random = random * UINT32_C(1664525) + UINT32_C(1013904223);
                got[slot][j] = ref[slot][j] = j == len + 1 ? 0 :
                    j == 0 || j > len + 1 ? 0x5a5a : symbols[(random >> 24) % 6];
            }
        }
        for (size_t call = 0; call < LENGTH + 2; ++call) {
            for (size_t slot = 0; slot < 2; ++slot) {
                const wchar_t *sep = separators[(n + slot + call) % NUM_SETS];
                wchar_t *a = orb_test_wcstok(call == 0 ? got[slot] + 1 : NULL, sep, &sdk_cursor[slot]);
                wchar_t *b = wcstok(call == 0 ? ref[slot] + 1 : NULL, sep, &host_cursor[slot]);
                if (b == NULL) {
                    assert(a == NULL);
                } else {
                    assert(a == got[slot] + (b - ref[slot]));
                    assert(wcscmp(a, b) == 0);
                }
                assert(memcmp(got, ref, sizeof got) == 0);
                ++comparisons;
            }
        }
    }
    return comparisons;
}

int main(void) {
    assert(setlocale(LC_ALL, "C"));
    size_t collation = collation_checks();
    assert(collation == 5120);
    printf("wchar C-locale collation: %zu host comparisons and exact key guards\n", collation);
    assert(orb_test_btowc(EOF) == WEOF);
    assert(orb_test_wctob(WEOF) == EOF);
    for (int i = 0; i <= UCHAR_MAX; ++i) {
        assert(orb_test_btowc(i) == btowc(i));
        assert(orb_test_wctob((wint_t)i) == wctob((wint_t)i));
    }
    /* C11 evaluates unsigned-char conversion except for EOF. */
    assert(orb_test_btowc(256 + 'x') == (wint_t)L'x');
    assert(orb_test_wctob((wint_t)0x1f33f) == EOF);
    static const wchar_t values[] = {0, L'a', L'b', L'c', 0x3bb, 0x44f, WCHAR_MIN, WCHAR_MAX};
    static const wchar_t specimens[][8] = {
        L"", L"abc", L"ab", L"abba", L"aaaa", L"aabaaab", L"aaab", L"\u03bbab", L"\u044f",
        {L'a', 0, L'b', 0}, {WCHAR_MIN, 0}, {WCHAR_MAX, 0},
        {L'a', WCHAR_MAX, L'b', 0}, {L'a', WCHAR_MIN, L'b', 0},
    };
    size_t n = sizeof specimens / sizeof specimens[0];
    size_t checks = 2 * (UCHAR_MAX + 1);
    for (size_t a = 0; a < n; ++a) {
        const wchar_t *x = specimens[a];
        assert(orb_test_wcslen(x) == wcslen(x)); ++checks;
        for (size_t v = 0; v < sizeof values / sizeof values[0]; ++v) {
            assert(orb_test_wcschr(x, values[v]) == wcschr(x, values[v]));
            assert(orb_test_wcsrchr(x, values[v]) == wcsrchr(x, values[v]));
            checks += 2;
            for (size_t count = 0; count <= 8; ++count) {
                assert(orb_test_wmemchr(x, values[v], count) == wmemchr(x, values[v], count));
                ++checks;
            }
        }
        for (size_t b = 0; b < n; ++b) {
            const wchar_t *y = specimens[b];
            assert(sign(orb_test_wcscmp(x, y)) == sign(wcscmp(x, y)));
            assert(orb_test_wcsspn(x, y) == wcsspn(x, y));
            assert(orb_test_wcscspn(x, y) == wcscspn(x, y));
            assert(orb_test_wcspbrk(x, y) == wcspbrk(x, y));
            assert(orb_test_wcsstr(x, y) == wcsstr(x, y));
            checks += 5;
            for (size_t count = 0; count <= 8; ++count) {
                assert(sign(orb_test_wcsncmp(x, y, count)) == sign(wcsncmp(x, y, count)));
                assert(sign(orb_test_wmemcmp(x, y, count)) == sign(wmemcmp(x, y, count)));
                checks += 2;
            }
        }
    }
    /* No terminating zero is needed for exactly count equal elements. */
    const wchar_t x[2] = {L'a', L'b'}, y[2] = {L'a', L'b'};
    assert(orb_test_wcsncmp(x, y, 2) == 0);
    assert(orb_test_wmemchr(x, L'b', 1) == NULL);
    assert(orb_test_wmemchr(x, L'b', 2) == x + 1);
    assert(orb_test_wmemcmp(x, y, 2) == 0);
    const wchar_t z[] = {0, L'b'}, w[] = {0, L'c'};
    assert(orb_test_wmemcmp(z, w, 2) < 0);
    assert(orb_test_wmemchr(z, L'b', 2) == z + 1);
    printf("wchar: %zu host comparisons, ASCII boundaries and bounded input\n", checks);
    printf("wchar write: %zu host buffer/return comparisons and guards\n", write_checks());
    printf("wcstok: %zu host token positions and exact buffer comparisons\n", tokenize_checks());
    return 0;
}

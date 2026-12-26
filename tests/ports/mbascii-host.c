#include <assert.h>
#include <errno.h>
#include <wchar.h>
#include <locale.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int orb_test_mblen(const char *, size_t);
int orb_test_mbtowc(wchar_t *, const char *, size_t);
int orb_test_wctomb(char *, wchar_t);
size_t orb_test_mbstowcs(wchar_t *, const char *, size_t);
size_t orb_test_wcstombs(char *, const wchar_t *, size_t);

/* Do not alias the host mbstate_t to the SDK type. */
struct __orbita_mbstate { unsigned int __orbita_state; };
int orb_test_mbsinit(const struct __orbita_mbstate *);
size_t orb_test_mbrtowc(wchar_t *, const char *, size_t, struct __orbita_mbstate *);
size_t orb_test_mbrlen(const char *, size_t, struct __orbita_mbstate *);
size_t orb_test_wcrtomb(char *, wchar_t, struct __orbita_mbstate *);
size_t orb_test_mbsrtowcs(wchar_t *, const char **, size_t, struct __orbita_mbstate *);
size_t orb_test_wcsrtombs(char *, const wchar_t **, size_t, struct __orbita_mbstate *);
int *orb_errno_location(void);

static size_t restartable_strings(void) {
    size_t cases = 0;
    for (size_t len = 0; len <= 32; ++len) {
        for (size_t bad = 0; bad <= len + 1; ++bad) {
            char bytes[33];
            wchar_t wide[33];
            for (size_t i = 0; i <= len; ++i) {
                bytes[i] = i == len ? 0 : (char)(1 + (len * 17 + i * 23) % 127);
                wide[i] = (unsigned char)bytes[i];
            }
            if (bad < len) { bytes[bad] = (char)0x80; wide[bad] = (wchar_t)0x100; }
            for (size_t cap = 0; cap <= len + 2; ++cap) {
                for (int query = 0; query <= 1; ++query) {
                    const char *a = bytes, *b = bytes;
                    const wchar_t *c = wide, *d = wide;
                    wchar_t wa[36], wb[36];
                    char ca[36], cb[36];
                    for (size_t i = 0; i < 36; ++i) { wa[i] = wb[i] = L'#'; ca[i] = cb[i] = '#'; }
                    struct __orbita_mbstate os = {0};
                    mbstate_t hs = {0};
                    *orb_errno_location() = errno = EDOM;
                    assert(orb_test_mbsrtowcs(query ? NULL : wa + 1, &a, cap, &os) ==
                           mbsrtowcs(query ? NULL : wb + 1, &b, cap, &hs));
                    assert(a == b && memcmp(wa, wb, sizeof wa) == 0 && *orb_errno_location() == errno);
                    hs = (mbstate_t){0};
                    *orb_errno_location() = errno = EDOM;
                    assert(orb_test_wcsrtombs(query ? NULL : ca + 1, &c, cap, &os) ==
                           wcsrtombs(query ? NULL : cb + 1, &d, cap, &hs));
                    assert(c == d && memcmp(ca, cb, sizeof ca) == 0 && *orb_errno_location() == errno);
                    assert(orb_test_mbsinit(&os));
                    cases += 2;
                }
            }
        }
    }
    printf("wchar ASCII restartable strings: %zu exact host comparisons (cursor, errno, output guards)\n", cases);
    return cases;
}

static size_t restartable(void) {
    struct __orbita_mbstate o = {0};
    mbstate_t h = {0};
    size_t cases = 0;
    assert(orb_test_mbsinit(&o) && orb_test_mbsinit(NULL));
    for (unsigned b = 0; b < 256; ++b) {
        char src = (char)b;
        for (size_t n = 0; n < 2; ++n) {
            wchar_t a = L'#', z = a;
            *orb_errno_location() = errno = EDOM;
            assert(orb_test_mbrtowc(&a, &src, n, &o) == mbrtowc(&z, &src, n, &h));
            assert(a == z && *orb_errno_location() == errno);
            h = (mbstate_t){0};
            *orb_errno_location() = errno = EDOM;
            assert(orb_test_mbrlen(&src, n, &o) == mbrlen(&src, n, &h));
            assert(*orb_errno_location() == errno);
            h = (mbstate_t){0};
            assert(orb_test_mbsinit(&o));
            cases += 2;
        }
    }
    for (int i = -1; i < 1024; ++i) {
        char a = '#', z = a;
        *orb_errno_location() = errno = EDOM;
        assert(orb_test_wcrtomb(&a, (wchar_t)i, &o) == wcrtomb(&z, (wchar_t)i, &h));
        assert(a == z && *orb_errno_location() == errno);
        h = (mbstate_t){0};
        assert(orb_test_mbsinit(&o));
        ++cases;
    }
    wchar_t guarded = L'#';
    assert(orb_test_mbrtowc(&guarded, NULL, 0, NULL) == 0 && guarded == L'#');
    assert(orb_test_mbrlen(NULL, 0, NULL) == 0);
    assert(orb_test_wcrtomb(NULL, (wchar_t)-1, NULL) == 1);
    printf("wchar ASCII restartable: %zu host comparisons and exact output/errno guards\n", cases);
    return cases;
}

int main(void) {
    assert(setlocale(LC_CTYPE, "C") != NULL);
    assert(restartable() == 2049);
    assert(restartable_strings() == 57112);
    size_t cases = 0;
    for (unsigned b = 0; b != 256; ++b) {
        char src[] = { (char)b, 0 };
        wchar_t a = L'#', z = a;
        assert(orb_test_mblen(src, 1) == mblen(src, 1));
        assert(orb_test_mbtowc(&a, src, 1) == mbtowc(&z, src, 1));
        assert(a == z);
        cases += 2;
    }
    for (int i = -1; i < 1024; ++i) {
        wchar_t v = (wchar_t)i;
        char a = '#', z = a;
        assert(orb_test_wctomb(&a, v) == wctomb(&z, v));
        assert(a == z);
        ++cases;
    }
    for (size_t seed = 0; seed < 256; ++seed) {
        char src[33];
        wchar_t wide[33];
        size_t len = seed % 33;
        for (size_t i = 0; i < len; ++i) {
            src[i] = (char)(1 + (seed + i * 19) % 127);
            wide[i] = (wchar_t)(unsigned char)src[i];
        }
        src[len] = 0;
        wide[len] = 0;
        for (size_t cap = 0; cap <= len + 1; ++cap) {
            wchar_t a[35], z[35];
            char c[35], d[35];
            for (size_t j = 0; j < 35; ++j) { a[j] = z[j] = L'#'; c[j] = d[j] = '#'; }
            assert(orb_test_mbstowcs(a + 1, src, cap) == mbstowcs(z + 1, src, cap));
            assert(memcmp(a, z, sizeof a) == 0);
            assert(orb_test_wcstombs(c + 1, wide, cap) == wcstombs(d + 1, wide, cap));
            assert(memcmp(c, d, sizeof c) == 0);
            cases += 2;
        }
        assert(orb_test_mbstowcs(NULL, src, 0) == mbstowcs(NULL, src, 0));
        assert(orb_test_wcstombs(NULL, wide, 0) == wcstombs(NULL, wide, 0));
        cases += 2;
    }
    printf("stdlib fixed-C-locale wide conversion: %zu host comparisons and exact output guards\n", cases);
}

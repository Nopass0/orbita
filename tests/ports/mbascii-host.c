#include <assert.h>
#include <locale.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int orb_test_mblen(const char *, size_t);
int orb_test_mbtowc(wchar_t *, const char *, size_t);
int orb_test_wctomb(char *, wchar_t);
size_t orb_test_mbstowcs(wchar_t *, const char *, size_t);
size_t orb_test_wcstombs(char *, const wchar_t *, size_t);

int main(void) {
    assert(setlocale(LC_CTYPE, "C") != NULL);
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

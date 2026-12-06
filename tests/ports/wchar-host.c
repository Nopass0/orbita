#include <assert.h>
#include <limits.h>
#include <locale.h>
#include <stdio.h>
#include <stdint.h>
#include <wchar.h>

wint_t orb_test_btowc(int byte);
int orb_test_wctob(wint_t value);
size_t orb_test_wcslen(const wchar_t *s);
int orb_test_wcscmp(const wchar_t *a, const wchar_t *b);
int orb_test_wcsncmp(const wchar_t *a, const wchar_t *b, size_t count);
size_t orb_test_wcsspn(const wchar_t *s, const wchar_t *accept);
size_t orb_test_wcscspn(const wchar_t *s, const wchar_t *reject);

static int sign(int n) { return (n > 0) - (n < 0); }

int main(void) {
    assert(setlocale(LC_ALL, "C"));
    assert(orb_test_btowc(EOF) == WEOF);
    assert(orb_test_wctob(WEOF) == EOF);
    for (int i = 0; i <= UCHAR_MAX; ++i) {
        assert(orb_test_btowc(i) == btowc(i));
        assert(orb_test_wctob((wint_t)i) == wctob((wint_t)i));
    }
    /* C11 evaluates unsigned-char conversion except for EOF. */
    assert(orb_test_btowc(256 + 'x') == (wint_t)L'x');
    assert(orb_test_wctob((wint_t)0x1f33f) == EOF);
    static const wchar_t specimens[][8] = {
        L"", L"abc", L"ab", L"abba", L"aaaa", L"\u03bbab", L"\u044f",
        {L'a', 0, L'b', 0}, {WCHAR_MIN, 0}, {WCHAR_MAX, 0},
        {L'a', WCHAR_MAX, L'b', 0}, {L'a', WCHAR_MIN, L'b', 0},
    };
    size_t n = sizeof specimens / sizeof specimens[0];
    size_t checks = 2 * (UCHAR_MAX + 1);
    for (size_t a = 0; a < n; ++a) {
        const wchar_t *x = specimens[a];
        assert(orb_test_wcslen(x) == wcslen(x)); ++checks;
        for (size_t b = 0; b < n; ++b) {
            const wchar_t *y = specimens[b];
            assert(sign(orb_test_wcscmp(x, y)) == sign(wcscmp(x, y)));
            assert(orb_test_wcsspn(x, y) == wcsspn(x, y));
            assert(orb_test_wcscspn(x, y) == wcscspn(x, y));
            checks += 3;
            for (size_t count = 0; count <= 8; ++count) {
                assert(sign(orb_test_wcsncmp(x, y, count)) == sign(wcsncmp(x, y, count)));
                ++checks;
            }
        }
    }
    /* No terminating zero is needed for exactly count equal elements. */
    const wchar_t x[2] = {L'a', L'b'}, y[2] = {L'a', L'b'};
    assert(orb_test_wcsncmp(x, y, 2) == 0);
    printf("wchar: %zu host comparisons, ASCII boundaries and bounded input\n", checks);
    return 0;
}

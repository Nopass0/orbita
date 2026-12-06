#include <assert.h>
#include <errno.h>
#include <locale.h>
#include <stdio.h>
#include <wchar.h>
#include <wctype.h>

int orb_test_iswalnum(wint_t);
int orb_test_iswalpha(wint_t);
int orb_test_iswblank(wint_t);
int orb_test_iswcntrl(wint_t);
int orb_test_iswdigit(wint_t);
int orb_test_iswgraph(wint_t);
int orb_test_iswlower(wint_t);
int orb_test_iswprint(wint_t);
int orb_test_iswpunct(wint_t);
int orb_test_iswspace(wint_t);
int orb_test_iswupper(wint_t);
int orb_test_iswxdigit(wint_t);
wint_t orb_test_towlower(wint_t);
wint_t orb_test_towupper(wint_t);

/* The SDK tokens are unsigned; host descriptors may be pointer-sized.
 * Compare behavior, never the numeric encoding. */
unsigned orb_test_wctype(const char *);
int orb_test_iswctype(wint_t, unsigned);
unsigned orb_test_wctrans(const char *);
wint_t orb_test_towctrans(wint_t, unsigned);

static const char *const classes[] = {
    "alnum", "alpha", "blank", "cntrl", "digit", "graph",
    "lower", "print", "punct", "space", "upper", "xdigit",
};

static unsigned check_descriptors(wint_t wc) {
    unsigned count = 0;
    for (size_t i = 0; i < sizeof classes / sizeof classes[0]; ++i) {
        const wctype_t ref = wctype(classes[i]);
        assert(ref != 0);
        const int expected = iswctype(wc, ref) != 0;
        errno = ERANGE;
        const unsigned sdk = orb_test_wctype(classes[i]);
        assert(sdk != 0 && orb_test_iswctype(wc, sdk) == expected);
        assert(errno == ERANGE);
        ++count;
    }
    const char *const transforms[] = { "tolower", "toupper" };
    for (size_t i = 0; i < sizeof transforms / sizeof transforms[0]; ++i) {
        const wctrans_t ref = wctrans(transforms[i]);
        assert(ref != 0);
        const wint_t expected = towctrans(wc, ref);
        errno = ERANGE;
        const unsigned sdk = orb_test_wctrans(transforms[i]);
        assert(sdk != 0 && orb_test_towctrans(wc, sdk) == expected);
        assert(errno == ERANGE);
        ++count;
    }
    return count;
}

static unsigned check(wint_t wc) {
    static const struct {
        int (*sdk)(wint_t);
        int (*host)(wint_t);
    } checks[] = {
        { orb_test_iswalnum, iswalnum }, { orb_test_iswalpha, iswalpha },
        { orb_test_iswblank, iswblank }, { orb_test_iswcntrl, iswcntrl },
        { orb_test_iswdigit, iswdigit }, { orb_test_iswgraph, iswgraph },
        { orb_test_iswlower, iswlower }, { orb_test_iswprint, iswprint },
        { orb_test_iswpunct, iswpunct }, { orb_test_iswspace, iswspace },
        { orb_test_iswupper, iswupper }, { orb_test_iswxdigit, iswxdigit },
    };
    for (size_t i = 0; i < sizeof checks / sizeof checks[0]; ++i) {
        const int expected = checks[i].host(wc) != 0;
        errno = ERANGE;
        assert(checks[i].sdk(wc) == expected);
        assert(errno == ERANGE);
    }
    const wint_t lower = towlower(wc);
    const wint_t upper = towupper(wc);
    errno = ERANGE;
    assert(orb_test_towlower(wc) == lower);
    assert(orb_test_towupper(wc) == upper);
    assert(errno == ERANGE);
    return (unsigned)(sizeof checks / sizeof checks[0]) + 2;
}

int main(void) {
    assert(setlocale(LC_CTYPE, "C"));
    unsigned total = 0, descriptors = 0;
    for (wint_t wc = 0; wc <= 0xff; ++wc) {
        total += check(wc);
        descriptors += check_descriptors(wc);
    }
    const wint_t edges[] = { WEOF, 0x141u, 0x410u, 0x661u, 0x3000u, 0x1000041u };
    for (size_t i = 0; i < sizeof edges / sizeof edges[0]; ++i) {
        total += check(edges[i]);
        descriptors += check_descriptors(edges[i]);
    }
    errno = ERANGE;
    const char *const invalid[] = { "", "Alpha", "alph", "alpha ", "TOUPPER", "lowercase", "digit\xff" };
    for (size_t i = 0; i < sizeof invalid / sizeof invalid[0]; ++i) {
        assert(orb_test_wctype(invalid[i]) == 0);
        assert(orb_test_wctrans(invalid[i]) == 0);
    }
    assert(orb_test_wctype(NULL) == 0 && orb_test_wctrans(NULL) == 0);
    assert(!orb_test_iswctype(L'Z', 0u) && orb_test_towctrans(L'Z', 0u) == L'Z');
    assert(!orb_test_iswctype(L'Z', ~0u) && orb_test_towctrans(WEOF, ~0u) == WEOF);
    assert(!orb_test_iswctype(L'Z', orb_test_wctrans("tolower")));
    assert(orb_test_towctrans(L'Z', orb_test_wctype("upper")) == L'Z');
    assert(errno == ERANGE);
    printf("wctype: %u fixed C-locale host comparisons and errno guards\n", total);
    printf("wctype descriptors: %u host comparisons, invalid token/name and errno guards\n", descriptors);
    return 0;
}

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
    unsigned total = 0;
    for (wint_t wc = 0; wc <= 0xff; ++wc) total += check(wc);
    const wint_t edges[] = { WEOF, 0x141u, 0x410u, 0x661u, 0x3000u, 0x1000041u };
    for (size_t i = 0; i < sizeof edges / sizeof edges[0]; ++i) total += check(edges[i]);
    printf("wctype: %u fixed C-locale host comparisons and errno guards\n", total);
    return 0;
}

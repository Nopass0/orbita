#ifndef ORBITA_TEST_WCTYPE_PROBE_H
#define ORBITA_TEST_WCTYPE_PROBE_H

#include <wctype.h>
#include <errno.h>

static int wctype_probe(void) {
    static int (*const classifiers[])(wint_t) = {
        iswalnum, iswalpha, iswblank, iswcntrl, iswdigit, iswgraph,
        iswlower, iswprint, iswpunct, iswspace, iswupper, iswxdigit,
    };
    static const wint_t rejected[] = { WEOF, 0x80u, 0x141u, 0x410u, 0x661u, 0x3000u, 0x1000041u };
    const int saved_errno = errno;
    errno = ERANGE;
    for (size_t i = 0; i < sizeof rejected / sizeof rejected[0]; ++i) {
        for (size_t j = 0; j < sizeof classifiers / sizeof classifiers[0]; ++j)
            if (classifiers[j](rejected[i])) return 0;
        if (towlower(rejected[i]) != rejected[i] || towupper(rejected[i]) != rejected[i]) return 0;
    }
    const int ok = iswalnum(L'0') && iswalnum(L'Z') && !iswalnum(L'_')
        && iswalpha(L'Q') && !iswalpha(L'1') && iswblank(L'\t') && !iswblank(L'\n')
        && iswcntrl(L'\0') && iswcntrl(0x7fu) && !iswcntrl(L' ')
        && iswdigit(L'9') && !iswdigit(L'A') && iswgraph(L'!') && !iswgraph(L' ')
        && iswlower(L'z') && !iswlower(L'Z') && iswprint(L' ') && !iswprint(L'\r')
        && iswpunct(L'_') && !iswpunct(L'A') && iswspace(L'\n') && !iswspace(L'x')
        && iswupper(L'A') && !iswupper(L'a') && iswxdigit(L'F') && !iswxdigit(L'G')
        && towlower(L'Z') == L'z' && towupper(L'a') == L'A' && towlower(L'_') == L'_'
        && errno == ERANGE;
    errno = saved_errno;
    return ok;
}

static int wctype_descriptor_probe(void) {
    const int saved_errno = errno;
    errno = ERANGE;
    const wctype_t alpha = wctype("alpha"), digit = wctype("digit"), space = wctype("space");
    const wctrans_t lower = wctrans("tolower"), upper = wctrans("toupper");
    const int ok = alpha && digit && space && lower && upper
        && iswctype(L'Z', alpha) && !iswctype(L'1', alpha) && !iswctype(0x141u, alpha)
        && iswctype(L'9', digit) && !iswctype(WEOF, digit) && iswctype(L'\t', space)
        && !wctype("Alpha") && !wctype("alpha ") && !wctrans("TOLOWER") && !wctrans("lower")
        && towctrans(L'Z', lower) == L'z' && towctrans(L'b', upper) == L'B'
        && towctrans(0x141u, lower) == 0x141u && towctrans(WEOF, upper) == WEOF
        && !iswctype(L'Z', 0) && towctrans(L'Z', 0) == L'Z' && errno == ERANGE;
    errno = saved_errno;
    return ok;
}

#endif

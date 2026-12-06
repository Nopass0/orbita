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

#endif

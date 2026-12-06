#ifndef ORBITA_FREESTANDING_WCTYPE_H
#define ORBITA_FREESTANDING_WCTYPE_H

#include <wchar.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Partial ISO C <wctype.h> in Orbita's fixed ASCII C locale.
 * Pass a wchar_t value converted to wint_t, or WEOF. Classification
 * returns nonzero on a match and zero for WEOF or a non-ASCII value.
 * Example: iswblank(L'\t') is true, but iswblank(L'\n') is false. */
int iswalnum(wint_t wc);
int iswalpha(wint_t wc);
int iswblank(wint_t wc);
int iswcntrl(wint_t wc);
int iswdigit(wint_t wc);
int iswgraph(wint_t wc);
int iswlower(wint_t wc);
int iswprint(wint_t wc);
int iswpunct(wint_t wc);
int iswspace(wint_t wc);
int iswupper(wint_t wc);
int iswxdigit(wint_t wc);

/* Map ASCII letters only; otherwise return the original wide value
 * (including WEOF), not a narrowed byte. Example: towlower(L'Z') == L'z'. */
wint_t towlower(wint_t wc);
wint_t towupper(wint_t wc);

#ifdef __cplusplus
}
#endif

#endif

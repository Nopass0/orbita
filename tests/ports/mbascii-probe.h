#ifndef ORBITA_MBASCII_PROBE_H
#define ORBITA_MBASCII_PROBE_H

#include <errno.h>
#include <stdlib.h>
#include <wchar.h>

static int mbascii_probe(void) {
    const char invalid[] = { 'A', (char)0x80, 0 };
    const wchar_t invalid_w[] = { L'A', (wchar_t)0x100, 0 };
    wchar_t w = L'#';
    char c = '#';
    errno = EDOM;
    if (MB_CUR_MAX != 1 || mblen(NULL, 0) != 0 ||
        mbtowc(&w, NULL, 0) != 0 || w != L'#' || wctomb(NULL, (wchar_t)0x100) != 0) return 0;
    if (mblen("", 1) != 0 || mblen("A", 0) != -1 ||
        mbtowc(&w, "A", 0) != -1 || w != L'#' || errno != EDOM) return 0;
    if (mbtowc(&w, "A", 1) != 1 || w != L'A' || mbtowc(&w, "", 1) != 0 || w != 0 ||
        wctomb(&c, L'Z') != 1 || c != 'Z' || wctomb(&c, 0) != 1 || c != 0 ||
        mblen(invalid + 1, 1) != -1 || errno != EILSEQ ||
        mbtowc(&w, invalid + 1, 1) != -1 || w != 0) return 0;
    c = '#';
    if (wctomb(&c, (wchar_t)-1) != -1 || c != '#' || errno != EILSEQ) return 0;

    wchar_t wide[] = { L'#', L'#', L'#', L'#' };
    char narrow[] = { '#', '#', '#', '#' };
    if (mbstowcs(wide, "Ab", 2) != 2 || wide[0] != L'A' || wide[1] != L'b' || wide[2] != L'#' ||
        mbstowcs(wide, "Ab", 3) != 2 || wide[2] != 0 || wide[3] != L'#' ||
        wcstombs(narrow, L"Ab", 0) != 0 || narrow[0] != '#' ||
        wcstombs(narrow, L"Ab", 3) != 2 || narrow[2] != 0 || narrow[3] != '#' ||
        mbstowcs(NULL, "Ab", 0) != 2 || wcstombs(NULL, L"Ab", 0) != 2) return 0;

    wide[1] = L'#';
    narrow[1] = '#';
    if (mbstowcs(wide, invalid, 1) != 1 || wcstombs(narrow, invalid_w, 1) != 1 ||
        wide[1] != L'#' || narrow[1] != '#' ||
        mbstowcs(wide, invalid, 4) != (size_t)-1 || wide[1] != L'#' || errno != EILSEQ ||
        wcstombs(narrow, invalid_w, 4) != (size_t)-1 || narrow[1] != '#' || errno != EILSEQ) return 0;
    return 1;
}


static int restartable_probe(void) {
#ifdef __cplusplus
    mbstate_t state = {};
#else
    mbstate_t state = {0};
#endif
    const char bad[] = { (char)0xc2, (char)0xa3, 0 };
    wchar_t w = L'#';
    char out[] = {'#', '#'};
    errno = EDOM;
    if (!mbsinit(NULL) || !mbsinit(&state) ||
        mbrtowc(&w, "Q", 0, &state) != (size_t)-2 || w != L'#' ||
        mbrlen(bad, 0, NULL) != (size_t)-2 ||
        mbrtowc(&w, NULL, 0, &state) != 0 || w != L'#' ||
        wcrtomb(NULL, (wchar_t)-1, NULL) != 1 || errno != EDOM) return 0;
    if (mbrlen("A", 1, NULL) != 1 || mbrlen("", 1, &state) != 0 ||
        mbrtowc(&w, bad, 2, &state) != (size_t)-1 || w != L'#' ||
        errno != EILSEQ || !mbsinit(&state)) return 0;
    errno = EDOM;
    if (mbrtowc(&w, "Q", 1, &state) != 1 || w != L'Q' ||
        mbrtowc(&w, "", 1, NULL) != 0 || w != 0 ||
        wcrtomb(out, 0, &state) != 1 || out[0] != 0 ||
        wcrtomb(out, L'A', NULL) != 1 || out[0] != 'A' ||
        out[1] != '#' || errno != EDOM ||
        wcrtomb(out, (wchar_t)0x100, &state) != (size_t)-1 ||
        out[0] != 'A' || errno != EILSEQ || !mbsinit(&state)) return 0;
    return 1;
}

static int restartable_strings_probe(void) {
#ifdef __cplusplus
    mbstate_t state = {};
#else
    mbstate_t state = {0};
#endif
    const char in[] = "Ab";
    const wchar_t win[] = L"Ab";
    const char bad[] = {'Q', (char)0x80, 0};
    const wchar_t wbad[] = {L'Q', (wchar_t)0x100, 0};
    const char *src = in;
    const wchar_t *wsrc = win;
    wchar_t wide[] = {L'#', L'#', L'#', L'#'};
    char bytes[] = {'#', '#', '#', '#'};
    errno = EDOM;
    if (mbsrtowcs(NULL, &src, 0, &state) != 2 || src != in ||
        wcsrtombs(NULL, &wsrc, 0, NULL) != 2 || wsrc != win ||
        mbsrtowcs(wide, &src, 0, NULL) != 0 || src != in || wide[0] != L'#' ||
        wcsrtombs(bytes, &wsrc, 0, &state) != 0 || wsrc != win || bytes[0] != '#') return 0;
    if (mbsrtowcs(wide, &src, 1, &state) != 1 || src != in + 1 || wide[1] != L'#' ||
        wcsrtombs(bytes, &wsrc, 1, &state) != 1 || wsrc != win + 1 || bytes[1] != '#') return 0;
    if (mbsrtowcs(wide + 1, &src, 1, &state) != 1 || src != in + 2 || wide[2] != L'#' ||
        wcsrtombs(bytes + 1, &wsrc, 1, &state) != 1 || wsrc != win + 2 || bytes[2] != '#') return 0;
    if (mbsrtowcs(wide + 2, &src, 1, &state) != 0 || src != NULL || wide[2] != 0 ||
        wcsrtombs(bytes + 2, &wsrc, 1, NULL) != 0 || wsrc != NULL || bytes[2] != 0 ||
        wide[0] != L'A' || wide[1] != L'b' || wide[3] != L'#' ||
        bytes[0] != 'A' || bytes[1] != 'b' || bytes[3] != '#' || errno != EDOM) return 0;
    src = bad;
    wsrc = wbad;
    if (mbsrtowcs(NULL, &src, 0, NULL) != (size_t)-1 || src != bad || errno != EILSEQ) return 0;
    errno = EDOM;
    if (wcsrtombs(NULL, &wsrc, 0, &state) != (size_t)-1 || wsrc != wbad || errno != EILSEQ) return 0;
    errno = EDOM;
    if (mbsrtowcs(wide, &src, 4, &state) != (size_t)-1 || src != bad + 1 ||
        wide[0] != L'Q' || wide[1] != L'b' || errno != EILSEQ) return 0;
    errno = EDOM;
    return wcsrtombs(bytes, &wsrc, 4, &state) == (size_t)-1 && wsrc == wbad + 1 &&
           bytes[0] == 'Q' && bytes[1] == 'b' && errno == EILSEQ && mbsinit(&state);
}

#endif

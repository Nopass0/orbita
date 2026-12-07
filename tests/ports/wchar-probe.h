#ifndef ORBITA_PORT_WCHAR_PROBE_H
#define ORBITA_PORT_WCHAR_PROBE_H

#include <stdio.h>
#include <wchar.h>

#ifdef __cplusplus
// Verify that the public C++ header has distinct const and writable overloads.
template <typename Left, typename Right> struct WcharSame { enum { value = 0 }; };
template <typename Type> struct WcharSame<Type, Type> { enum { value = 1 }; };
#define ORBITA_WCHAR_TYPE(expr, type) static_assert(WcharSame<decltype(expr), type>::value, #expr)
ORBITA_WCHAR_TYPE(wcschr((const wchar_t *)0, 0), const wchar_t *);
ORBITA_WCHAR_TYPE(wcschr((wchar_t *)0, 0), wchar_t *);
ORBITA_WCHAR_TYPE(wcsrchr((const wchar_t *)0, 0), const wchar_t *);
ORBITA_WCHAR_TYPE(wcsrchr((wchar_t *)0, 0), wchar_t *);
ORBITA_WCHAR_TYPE(wcspbrk((const wchar_t *)0, L""), const wchar_t *);
ORBITA_WCHAR_TYPE(wcspbrk((wchar_t *)0, L""), wchar_t *);
ORBITA_WCHAR_TYPE(wcsstr((const wchar_t *)0, L""), const wchar_t *);
ORBITA_WCHAR_TYPE(wcsstr((wchar_t *)0, L""), wchar_t *);
ORBITA_WCHAR_TYPE(wmemchr((const wchar_t *)0, 0, 0), const wchar_t *);
ORBITA_WCHAR_TYPE(wmemchr((wchar_t *)0, 0, 0), wchar_t *);
#undef ORBITA_WCHAR_TYPE
#endif

static int wchar_probe(void) {
    const wchar_t sample[] = {L'a', (wchar_t)0x3bb, L'b', 0};
    const wchar_t accept[] = {L'a', (wchar_t)0x3bb, 0};
    const wchar_t bound_a[] = {L'a', L'b'}, bound_b[] = {L'a', L'c'};
    wchar_t mutable_text[] = L"aabaaab";
    const wchar_t raw_a[] = {0, 0x3bb}, raw_b[] = {0, 0x44f};
    wchar_t *found = wcsstr(mutable_text, L"aaab");
    if (found != mutable_text + 3) return 0;
    *found = L'Z';
    return wcschr(sample, 0) == sample + 3
        && wcsrchr(mutable_text, L'b') == mutable_text + 6
        && wcspbrk(sample, L"\u03bb") == sample + 1
        && wcsstr(sample, L"") == sample && wcsstr(sample, L"abc") == NULL
        && wmemchr(raw_a, 0x3bb, 1) == NULL && wmemchr(raw_a, 0x3bb, 2) == raw_a + 1
        && wmemcmp(raw_a, raw_b, 1) == 0 && wmemcmp(raw_a, raw_b, 2) < 0
        && mutable_text[3] == L'Z'
        && btowc(EOF) == WEOF && btowc(0x80) == WEOF && btowc('a') == (wint_t)L'a'
        && wctob((wint_t)0x3bb) == EOF && wctob(0) == 0
        && wcslen(sample) == 3 && wcscmp(sample, accept) > 0
        && wcsncmp(bound_a, bound_b, 1) == 0 && wcsncmp(bound_a, bound_b, 2) < 0
        && wcsspn(sample, accept) == 2 && wcscspn(sample, L"b") == 2;
}

/* Prove destination return, exact writes, and both overlap directions. */
static int wchar_write_probe(void) {
    const wchar_t raw[] = {0x3bb, 0, 0x44f};
    const wchar_t unterm[] = {0x3bb, 0x44f};
    wchar_t dst[9];
    wchar_t moved[] = {1, 0x3bb, 0, 0x44f, 5, 6};
    if (wmemset(dst, 77, 9) != dst || wmemset(dst + 1, 2, 0) != dst + 1) return 0;
    if (wcscpy(dst + 1, L"\u03bb") != dst + 1 || dst[1] != 0x3bb || dst[2] != 0 || dst[3] != 77) return 0;
    if (wcscat(dst + 1, L"!") != dst + 1 || dst[2] != L'!' || dst[3] != 0) return 0;
    if (wcsncat(dst + 1, unterm, 2) != dst + 1 || dst[3] != 0x3bb
        || dst[4] != 0x44f || dst[5] != 0 || dst[6] != 77) return 0;
    if (wcsncpy(dst + 1, L"A", 4) != dst + 1 || dst[1] != L'A' || dst[2] != 0
        || dst[3] != 0 || dst[4] != 0) return 0;
    if (wmemset(dst + 3, 99, 1) != dst + 3 || wcsncpy(dst + 1, unterm, 2) != dst + 1
        || dst[1] != 0x3bb || dst[2] != 0x44f || dst[3] != 99) return 0;
    if (wmemcpy(dst + 4, raw, 3) != dst + 4 || dst[4] != 0x3bb || dst[5] != 0
        || dst[6] != 0x44f || dst[7] != 77 || dst[0] != 77) return 0;
    if (wmemmove(moved + 2, moved + 1, 3) != moved + 2 || moved[2] != 0x3bb
        || moved[3] != 0 || moved[4] != 0x44f || moved[5] != 6) return 0;
    return wmemmove(moved, moved + 2, 3) == moved && moved[0] == 0x3bb
        && moved[1] == 0 && moved[2] == 0x44f && moved[3] == 0 && moved[4] == 0x44f && moved[5] == 6;
}
static int wchar_collation_probe(void) {
    const wchar_t a[] = {L'A', (wchar_t)0x3bb, 0};
    const wchar_t b[] = {L'A', (wchar_t)0x44f, 0};
    wchar_t front[] = {L'#', L'#', L'#', L'#', L'#'};
    wchar_t back[] = {L'#', L'#', L'#', L'#', L'#'};
    if (wcscoll(a, b) >= 0 || wcscoll(b, a) <= 0 || wcscoll(a, a) != 0 ||
        wcscoll(L"", a) >= 0 || wcscoll(L"A", L"a") >= 0 ||
        wcsxfrm(NULL, a, 0) != 2 || wcsxfrm(NULL, L"", 0) != 0) return 0;
    if (wcsxfrm(front + 1, a, 2) != 2 ||
        front[0] != L'#' || front[1] != L'#' || front[2] != L'#' ||
        front[3] != L'#' || front[4] != L'#') return 0;
    if (wcsxfrm(front + 1, a, 3) != 2 || wcsxfrm(back + 1, b, 3) != 2 ||
        wcscmp(front + 1, a) != 0 || wcscmp(back + 1, b) != 0 ||
        wcscmp(front + 1, back + 1) >= 0 ||
        front[0] != L'#' || front[4] != L'#' ||
        back[0] != L'#' || back[4] != L'#') return 0;
    return wcsxfrm(front + 1, L"", 1) == 0 && front[1] == 0 &&
           front[2] == (wchar_t)0x3bb;
}

static int wchar_token_probe(void) {
    wchar_t left[] = L"#;\u03bb;;;\u044fx,\u4e2d!";
    wchar_t right[] = L"/one//two";
    wchar_t *a, *b;
    if (wcstok(left + 1, L";", &a) != left + 2 || left[3] != 0 ||
        wcstok(right, L"/", &b) != right + 1 || right[4] != 0 ||
        wcstok(NULL, L",", &a) != left + 4 || left[4] != L';' ||
        left[5] != L';' || left[8] != 0 ||
        wcstok(NULL, L"/", &b) != right + 6 ||
        wcstok(NULL, L"!", &a) != left + 9 || left[10] != 0 ||
        wcstok(NULL, L";", &a) != NULL ||
        wcstok(NULL, L"/", &b) != NULL ||
        left[0] != L'#' || left[1] != L';' || right[0] != L'/') return 0;

    wchar_t empty[] = L"";
    wchar_t only[] = L"\u03bb\u03bb";
    return wcstok(empty, L";", &a) == NULL &&
           wcstok(only, L"\u03bb", &a) == NULL &&
           wcstok(only, L"", &a) == only &&
           wcstok(NULL, L"", &a) == NULL &&
           only[0] == 0x3bb && only[1] == 0x3bb;
}

#endif

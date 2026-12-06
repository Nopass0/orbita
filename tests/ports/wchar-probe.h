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
#endif

#ifndef ORBITA_PORT_WCHAR_PROBE_H
#define ORBITA_PORT_WCHAR_PROBE_H

#include <stdio.h>
#include <wchar.h>

static int wchar_probe(void) {
    const wchar_t sample[] = {L'a', (wchar_t)0x3bb, L'b', 0};
    const wchar_t accept[] = {L'a', (wchar_t)0x3bb, 0};
    const wchar_t bound_a[] = {L'a', L'b'}, bound_b[] = {L'a', L'c'};
    return btowc(EOF) == WEOF && btowc(0x80) == WEOF && btowc('a') == (wint_t)L'a'
        && wctob((wint_t)0x3bb) == EOF && wctob(0) == 0
        && wcslen(sample) == 3 && wcscmp(sample, accept) > 0
        && wcsncmp(bound_a, bound_b, 1) == 0 && wcsncmp(bound_a, bound_b, 2) < 0
        && wcsspn(sample, accept) == 2 && wcscspn(sample, L"b") == 2;
}
#endif

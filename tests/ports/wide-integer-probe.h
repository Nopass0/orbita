#ifndef ORBITA_WIDE_INTEGER_PROBE_H
#define ORBITA_WIDE_INTEGER_PROBE_H

#include <errno.h>
#include <inttypes.h>
#include <limits.h>
#include <wchar.h>

/* Exercise the six exported C symbols from both C11 and C++17 packages. */
static int wide_integer_probe(void) {
    wchar_t *end = 0;
    const wchar_t narrow_stop[] = {L'1', (wchar_t)0x0131, L'2', 0};
    const wchar_t non_ascii_space[] = {(wchar_t)0x00a0, L'3', 0};
    const wchar_t incomplete[] = L"0x!";
    errno = EDOM;
    if (wcstol(L" \t-0x2a!", &end, 0) != -42 || *end != L'!' ||
        wcstol(narrow_stop, &end, 10) != 1 || end != narrow_stop + 1 ||
        wcstoul(non_ascii_space, &end, 10) != 0 || end != non_ascii_space ||
        wcstoll(incomplete, &end, 0) != 0 || end != incomplete + 1 ||
        wcstoul(L"-1", 0, 10) != ULONG_MAX ||
        wcstoll(L"-9223372036854775808!", &end, 10) != LLONG_MIN ||
        *end != L'!' || wcstoimax(L"z", 0, 36) != 35 || errno != EDOM) return 0;

    if (wcstoull(L"18446744073709551616001?", &end, 10) != ULLONG_MAX ||
        *end != L'?' || errno != ERANGE) return 0;
    errno = EDOM;
    if (wcstoimax(L"-922337203685477580900!", &end, 10) != INTMAX_MIN ||
        *end != L'!' || errno != ERANGE) return 0;
    errno = EDOM;
    if (wcstoumax(L"18446744073709551615?", &end, 10) != UINTMAX_MAX ||
        *end != L'?' || errno != EDOM) return 0;
    if (wcstoumax(incomplete, &end, 37) != 0 || end != incomplete || errno != EINVAL) return 0;
    return 1;
}
#endif

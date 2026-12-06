#ifndef ORBITA_PORTS_C_LOCALE_PROBE_H
#define ORBITA_PORTS_C_LOCALE_PROBE_H
#include <string.h>

static int c_locale_collation_probe(void) {
    const char low[] = {(char)0x7f, 0};
    const char high[] = {(char)0x80, 'A', 0};
    char output[6] = {'a', 'b', 'c', 'd', 'e', 'f'};
    if (strcoll("same", "same") || strcoll(low, high) >= 0 ||
        strcoll(high, low) <= 0 || strcoll("k", "kk") >= 0) return 0;
    if (strxfrm(NULL, high, 0) != 2 || strxfrm(output + 1, high, 2) != 2 ||
        memcmp(output, "abcdef", sizeof output)) return 0;
    if (strxfrm(output + 1, high, 3) != 2 || memcmp(output + 1, high, 3) ||
        output[0] != 'a' || output[4] != 'e' || output[5] != 'f') return 0;
    return strxfrm(output + 2, "", 1) == 0 && output[2] == 0 &&
        output[1] == high[0] && output[4] == 'e';
}
#endif

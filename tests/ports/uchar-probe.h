#ifndef ORBITA_UCHAR_PROBE_H
#define ORBITA_UCHAR_PROBE_H
#include <errno.h>
#include <uchar.h>
#include <wchar.h>

/* Exercise the 16/32-bit conversions in the fixed ASCII locale. */
static int uchar_probe(void) {
    mbstate_t state = {0};
    char16_t c16 = 0;
    char32_t c32 = 0;
    char out[8] = {0};
    if (mbrtoc16(&c16, "A", 1, &state) != 1 || c16 != 'A') return 0;
    if (mbrtoc32(&c32, "B", 1, &state) != 1 || c32 != 'B') return 0;
    if (mbrtoc16(&c16, "", 1, &state) != 0 || c16 != 0) return 0;
    if (mbrtoc32(&c32, "A", 0, &state) != (size_t)-2) return 0;
    errno = 0;
    if (mbrtoc16(&c16, "\x80", 1, &state) != (size_t)-1 || errno != EILSEQ) return 0;
    if (c16rtomb(out, 'Z', &state) != 1 || out[0] != 'Z') return 0;
    if (c32rtomb(out, 0x40, &state) != 1 || out[0] != '@') return 0;
    errno = 0;
    if (c32rtomb(out, 0x100, &state) != (size_t)-1 || errno != EILSEQ) return 0;
    return 1;
}
#endif

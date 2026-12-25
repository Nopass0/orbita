#ifndef ORBITA_MEMCCPY_PROBE_H
#define ORBITA_MEMCCPY_PROBE_H

#include <string.h>

/* The same C-linkage call and byte/pointer cases are exercised by both guests. */
static int orb_memccpy_probe(void) {
    static const unsigned char src[] = {0x80, 0xff, 0, 0xff, 0x31};
    unsigned char dest[7];
    memset(dest, 0xa5, sizeof dest);
    if (memccpy(dest + 1, src, -1, sizeof src) != dest + 3 ||
        dest[0] != 0xa5 || dest[1] != 0x80 || dest[2] != 0xff ||
        dest[3] != 0xa5 || dest[6] != 0xa5) return 0;
    memset(dest, 0xa5, sizeof dest);
    if (memccpy(dest, src, 256, sizeof src) != dest + 3 ||
        memcmp(dest, src, 3) != 0 || dest[3] != 0xa5) return 0;
    memset(dest, 0xa5, sizeof dest);
    if (memccpy(dest, src, 0xff, 0) != NULL || dest[0] != 0xa5) return 0;
    if (memccpy(dest, src, 0, 2) != NULL ||
        memcmp(dest, src, 2) != 0 || dest[2] != 0xa5) return 0;
    if (memccpy(dest + 2, src, 0x31, sizeof src) != dest + sizeof dest ||
        memcmp(dest + 2, src, sizeof src) != 0) return 0;
    return 1;
}

#endif

#ifndef ORBITA_MEMSET_EXPLICIT_PROBE_H
#define ORBITA_MEMSET_EXPLICIT_PROBE_H

#include <string.h>

static int orb_memset_explicit_probe(void) {
    unsigned char data[] = {0xa5, 7, 8, 9, 0x5a};
    if (memset_explicit(data + 1, -1, 3) != data + 1 ||
        data[0] != 0xa5 || data[1] != 0xff || data[2] != 0xff ||
        data[3] != 0xff || data[4] != 0x5a) return 0;
    if (memset_explicit(data + 2, 0x100, 0) != data + 2 ||
        data[2] != 0xff) return 0;
    return memset_explicit(data + 1, 0x100, 3) == data + 1 &&
        data[0] == 0xa5 && data[1] == 0 && data[2] == 0 &&
        data[3] == 0 && data[4] == 0x5a;
}

#endif

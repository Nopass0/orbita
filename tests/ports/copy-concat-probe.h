#ifndef ORBITA_PORTS_COPY_CONCAT_PROBE_H
#define ORBITA_PORTS_COPY_CONCAT_PROBE_H
#include <string.h>

/* Shared C11/C++17 fixture: exact bytes, bounds and original destination. */
static int orb_test_copy_concat(void) {
    static const char raw[] = {(char)0x80, (char)0xff, 'b'};
    static const char terminated[] = {(char)0x80, 'x', 0};
    static const char copied[] = {'#', (char)0x80, 'x', 0, '#', '#', '#', '#'};
    static const char padded[] = {'#', (char)0x80, 'x', 0, 0, 0, '#', '#'};
    static const char truncated[] = {'#', (char)0x80, (char)0xff, 'b', '#', '#', '#', '#'};
    static const char appended[] = {'#', 'p', (char)0x80, 'x', 0, '#', '#', '#'};
    static const char limited[] = {'#', 'p', (char)0x80, (char)0xff, 'b', 0, '#', '#'};
    char guarded[8];
    char *dst = guarded + 1;
    memset(guarded, '#', sizeof guarded);
    if (strcpy(dst, terminated) != dst || memcmp(guarded, copied, sizeof guarded)) return 0;
    memset(guarded, '#', sizeof guarded);
    if (strncpy(dst, raw, 0) != dst || dst[0] != '#' ||
        strncpy(dst, terminated, 5) != dst || memcmp(guarded, padded, sizeof guarded)) return 0;
    memset(guarded, '#', sizeof guarded);
    if (strncpy(dst, raw, sizeof raw) != dst || memcmp(guarded, truncated, sizeof guarded)) return 0;
    memset(guarded, '#', sizeof guarded);
    dst[0] = 'p';
    dst[1] = 0;
    if (strcat(dst, terminated) != dst || memcmp(guarded, appended, sizeof guarded)) return 0;
    memset(guarded, '#', sizeof guarded);
    dst[0] = 'p';
    dst[1] = 0;
    if (strncat(dst, raw, 0) != dst || dst[1] != 0 || dst[2] != '#' ||
        strncat(dst, raw, sizeof raw) != dst || memcmp(guarded, limited, sizeof guarded)) return 0;
    return 1;
}
#endif

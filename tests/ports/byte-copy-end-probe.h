#ifndef ORBITA_TEST_BYTE_COPY_END_H
#define ORBITA_TEST_BYTE_COPY_END_H

static int c_byte_copy_end_probe(void) {
    char dst[] = {'L', '?', '?', '?', '?', 'R'};
    const char short_src[] = {(char)0xe9, '\0'};
    const char exact_src[] = {'a', 'b', 'c'};
    if (stpncpy(dst + 1, exact_src, 0) != dst + 1 || dst[1] != '?') return 0;
    if (stpcpy(dst + 1, short_src) != dst + 2 ||
        (unsigned char)dst[1] != 0xe9 || dst[2] != '\0' || dst[3] != '?') return 0;
    if (stpncpy(dst + 1, short_src, 4) != dst + 2 ||
        (unsigned char)dst[1] != 0xe9 || dst[2] || dst[3] || dst[4]) return 0;
    dst[4] = '?';
    if (stpncpy(dst + 1, exact_src, 3) != dst + 4 ||
        dst[1] != 'a' || dst[2] != 'b' || dst[3] != 'c' || dst[4] != '?') return 0;
    return dst[0] == 'L' && dst[5] == 'R';
}

#endif

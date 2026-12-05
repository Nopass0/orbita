#ifndef ORBITA_STDIO_TEST_PROBE_H
#define ORBITA_STDIO_TEST_PROBE_H

#include <stdio.h>
#include <errno.h>
#include <string.h>
#include "orbita.h"

/* Run before the descriptor-limit scenario, which intentionally leaves slots open. */
static int orb_test_stream_probe(const char *path, size_t path_len, const char *marker) {
    const unsigned char expected[] = {0x00, 0xff, 0x17, 0x61, 0x80};
    unsigned char actual[sizeof expected + 1] = {0x42};
    if (orb_fs_write(path, path_len, expected, sizeof expected) != ORB_FS_OK) return 70;
    if (fopen(path, "wb") != NULL || errno != ENOTSUP) return 71;
    if (fopen("/home/stdio-fixture-absent", "r") != NULL || errno != ENOENT) return 72;
    errno = EDOM;
    FILE *a = fopen(path, "r");
    FILE *b = fopen(path, "rb");
    if (a == NULL || b == NULL || errno != EDOM || fgetc(a) != 0 ||
        fgetc(a) != 255 || fgetc(b) != 0 || ferror(a)) return 73;
    actual[sizeof expected] = 0x42;
    if (fread(actual, 2, 3, a) != 1 || !feof(a) || ferror(a) ||
        memcmp(actual, expected + 2, 3) != 0 || actual[3] != 0 ||
        actual[sizeof expected] != 0x42 || errno != EDOM) return 74;
    clearerr(a);
    if (feof(a) || ferror(a) || fgetc(a) != EOF || !feof(a) || errno != EDOM) return 75;
    if (fread(NULL, 1, 0, b) != 0 || ferror(b) || feof(b)) return 76;
    if (fread(actual, 2, SIZE_MAX, b) != 0 || !ferror(b) || feof(b) ||
        errno != ERANGE) return 77;
    clearerr(b);
    if (ferror(b) || feof(b) || errno != ERANGE ||
        fread(actual, 4, 1, b) != 1 || feof(b) ||
        memcmp(actual, expected + 1, 4) != 0 || fgetc(b) != EOF || !feof(b)) return 78;
    if (fclose(a) != 0 || fclose(b) != 0 || errno != ERANGE) return 79;

    FILE *many[16];
    for (size_t i = 0; i < 16; ++i) {
        many[i] = fopen(path, "r");
        if (many[i] == NULL) return 80;
    }
    if (fopen(path, "rb") != NULL || errno != EMFILE) return 81;
    for (size_t i = 0; i < 16; ++i) {
        if (fclose(many[i]) != 0) return 82;
    }
    return orb_stdout_ascii(marker, strlen(marker)) == 0 ? 0 : 83;
}
#endif

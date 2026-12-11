#ifndef ORBITA_WCHAR_IO_PROBE_H
#define ORBITA_WCHAR_IO_PROBE_H
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>
#include "orbita.h"

/* Exercise wide character I/O over the real byte streams. */
static int wchar_io_probe(void) {
    if (putwchar(L'w') != L'w' || getwchar() != WEOF) return 0;
    if (fwide(stdout, 1) > 0) return 0;
    if (!orb_fd_available()) return 1;
    const char path[] = "/home/c-sdk-wide.txt";
    const char body[] = "abc\n";
    if (orb_fs_write(path, sizeof path - 1, body, sizeof body - 1) != ORB_FS_OK) return 0;
    FILE *file = fopen(path, "r");
    if (!file) return 0;
    if (fgetwc(file) != L'a' || ungetwc(L'a', file) != L'a' || fgetwc(file) != L'a') {
        fclose(file);
        return 0;
    }
    wchar_t line[8];
    if (!fgetws(line, 8, file) || wcscmp(line, L"bc\n")
        || fgetwc(file) != WEOF || !feof(file)) {
        fclose(file);
        return 0;
    }
    fclose(file);
    file = fopen(path, "w");
    if (!file) return 0;
    if (fputwc(L'x', file) == WEOF || fputws(L"yz\n", file) == WEOF) {
        fclose(file);
        return 0;
    }
    fclose(file);
    char readback[8] = {0};
    if (orb_fs_read_into(path, sizeof path - 1, readback, sizeof readback) != 4
        || strcmp(readback, "xyz\n")) return 0;
    return 1;
}
#endif

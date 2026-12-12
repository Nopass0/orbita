#ifndef ORBITA_WCHAR_FORMAT_PROBE_H
#define ORBITA_WCHAR_FORMAT_PROBE_H
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>
#include "orbita.h"

/* Exercise wide formatted buffer output and stream output. */
static int wchar_format_probe(void) {
    wchar_t text[64];
    int tail = -1;
    if (swprintf(text, 64, L"%d|%ls|%#x|%5.2ls|%lc", -42, L"wide", 42u, L"abcdef", L'Z') < 0
        || wcscmp(text, L"-42|wide|0x2a|   ab|Z")) return 0;
    if (swprintf(text, 64, L"%lld|%hhd", -1234567890123LL, 300) < 0
        || wcscmp(text, L"-1234567890123|44")) return 0;
    if (swprintf(text, 8, L"%d", 12345678) != -1 || wcscmp(text, L"1234567")) return 0;
    if (swprintf(NULL, 0, L"%d", 1) != -1) return 0;
    if (swprintf(text, 64, L"hello%n", &tail) != 5 || tail != 5) return 0;
    errno = 0;
    if (swprintf(text, 64, L"%.2f|%.1E|%.3g", 2.125, 2.5, -0.125) != 19
        || wcscmp(text, L"2.12|2.5E+00|-0.125")) return 0;
    wchar_t padded[96];
    if (swprintf(padded, 96, L"%090d", 12) != 90 || padded[87] != L'0'
        || padded[88] != L'1' || padded[89] != L'2') return 0;
    if (!orb_fd_available()) return 1;
    {
        const char path[] = "/home/c-sdk-wprintf.txt";
        FILE *file = fopen(path, "w");
        if (!file) return 0;
        if (fwprintf(file, L"%d/%ls", 7, L"wide") != 6) {
            fclose(file);
            return 0;
        }
        fclose(file);
        char readback[16] = {0};
        if (orb_fs_read_into(path, sizeof path - 1, readback, sizeof readback) != 6
            || strcmp(readback, "7/wide")) return 0;
    }
    if (wprintf(L"c-sdk wprintf: %ls %d\n", L"console", 9) != 25) return 0;
    return 1;
}
#endif

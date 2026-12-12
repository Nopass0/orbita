#ifndef ORBITA_SCANF_PROBE_H
#define ORBITA_SCANF_PROBE_H
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>
#include "orbita.h"

/* Exercise the scanf subset from strings and a real read stream.
 * Returns zero on success or the number of the first failing group. */
static int scanf_probe(void) {
    int number = 0, second = 0, tail = -1;
    unsigned hex = 0;
    char text[16];
    if (sscanf("  -42 0x2a word", "%d %x %15s", &number, &hex, text) != 3
        || number != -42 || hex != 42 || strcmp(text, "word")) return 1;
    if (sscanf("7,rest", "%d%n", &second, &tail) != 1 || second != 7 || tail != 1) return 2;
    if (sscanf("abc", "%d", &number) != 0) return 3;
    if (sscanf("", "%d", &number) != EOF) return 4;
    memset(text, '@', sizeof text);
    if (sscanf("abc 09", "%[a-z] %[0-9]", text, text + 8) != 2
        || strcmp(text, "abc") || strcmp(text + 8, "09")) return 5;
    {
        wchar_t wide[8] = {0};
        if (sscanf("wide", "%7ls", wide) != 1 || wcscmp(wide, L"wide")) return 6;
    }
    {
        float narrow = 0;
        double number = 0;
        if (sscanf("1.5 -2.25e3", "%f %lf", &narrow, &number) != 2
            || narrow != 1.5f || number != -2250.0) return 10;
        if (sscanf("0x1.8p1", "%lf", &number) != 1 || number != 3.0) return 11;
    }
    if (!orb_fd_available()) return 0;
    {
        const char path[] = "/home/c-sdk-scanf.txt";
        const char body[] = "11 22 hello\n";
        if (orb_fs_write(path, sizeof path - 1, body, sizeof body - 1) != ORB_FS_OK) return 7;
        FILE *file = fopen(path, "r");
        if (!file) return 8;
        int first = 0, next = 0;
        char word[8];
        const int got = fscanf(file, "%d %d %7s", &first, &next, word);
        const int rest = fgetc(file);
        fclose(file);
        if (got != 3 || first != 11 || next != 22 || strcmp(word, "hello") || rest != '\n') return 9;
    }
    return 0;
}
#endif

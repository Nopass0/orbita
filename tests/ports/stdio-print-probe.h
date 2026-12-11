#ifndef ORBITA_STDIO_PRINT_PROBE_H
#define ORBITA_STDIO_PRINT_PROBE_H
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include "orbita.h"

/* Exercise console output, buffer formatting and fprintf on a real stream.
 * Each failure has its own nonzero code; zero means every check passed. */
static int stdio_print_probe(void) {
    char buffer[64];
    memset(buffer, '@', sizeof buffer);
    if (sprintf(buffer, "%d|%s|%#x", -7, "ok", 42u) != 10
        || strcmp(buffer, "-7|ok|0x2a")) return 1;
    if (snprintf(buffer, 4, "%s", "abcdef") != 6 || strcmp(buffer, "abc")) return 2;
    const char expected[] = "c-sdk printf: 42 console 0x2a\n";
    if (printf("c-sdk printf: %d %s %#x\n", 42, "console", 42u) != (int)sizeof expected - 1) return 3;
    if (puts("c-sdk puts: line") != 0) return 4;
    if (getchar() != EOF) return 5;
    errno = ENOENT;
    perror("c-sdk perror");
    if (errno != ENOENT) return 6;
    if (fflush(stdout) != 0 || fflush(NULL) != 0) return 7;
    if (orb_fd_write_available()) {
        const char path[] = "/home/c-sdk-printf.bin";
        FILE *file = fopen(path, "w");
        if (!file) return 8;
        if (fprintf(file, "%d/%s/%c", 5, "file", 'z') != 8) {
            fclose(file);
            return 9;
        }
        if (fclose(file) != 0) return 10;
        char readback[16] = {0};
        if (orb_fs_read_into(path, sizeof path - 1, readback, sizeof readback) != 8
            || strcmp(readback, "5/file/z")) return 11;
    }
    return 0;
}
#endif

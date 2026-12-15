#include <orbita.h>
#include <stdio.h>
#include <string.h>

static int save(const char *path, const void *buffer, size_t count)
{
    return orb_fs_write(path, strlen(path), buffer, count);
}

int orb_app_main(void)
{
    char argv[64] = {0};
    const uint64_t n = orb_process_start(0, argv, sizeof argv);
    if (n >= sizeof argv || n < 2) return 21;
    const char *mode = argv + strlen(argv) + 1;
    if (mode >= argv + n) return 22;
    char line[4] = {0};
    if (strcmp(mode, "interactive") == 0) {
        puts("ORB_C_STDIO_TTY_READY");
        if (fgets(line, sizeof line, stdin) != line || strcmp(line, "q\n") ||
            feof(stdin) || ferror(stdin)) return 23;
        if (save("/home/c-tty.bin", line, 2) != 0) return 24;
        puts("ORB_C_STDIO_STREAM_PASS:interactive");
        return 0;
    }
    if (strcmp(mode, "empty") == 0) {
        if (fgets(line, sizeof line, stdin) != NULL || !feof(stdin) || ferror(stdin))
            return 25;
        if (save("/home/c-empty.bin", line, 0) != 0) return 26;
        puts("ORB_C_STDIO_STREAM_PASS:empty");
        return 0;
    }
    if (strcmp(mode, "binary")) return 27;
    unsigned char bytes[8];
    memset(bytes, 0x55, sizeof bytes);
    if (fgets(line, sizeof line, stdin) != line || strcmp(line, "x\n") ||
        feof(stdin) || ferror(stdin) || ungetc('!', stdin) != '!') return 28;
    const unsigned char expected[] = {'!', 0, 0x80, 0xff};
    if (fread(bytes, 1, sizeof bytes, stdin) != sizeof expected ||
        memcmp(bytes, expected, sizeof expected) ||
        bytes[4] != 0x55 || !feof(stdin) || ferror(stdin) || fgetc(stdin) != EOF) return 29;
    if (save("/home/c-mixed.bin", bytes, sizeof expected) != 0) return 30;
    puts("ORB_C_STDIO_STREAM_PASS:binary");
    return 0;
}

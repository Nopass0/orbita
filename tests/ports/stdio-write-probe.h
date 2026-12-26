#ifndef ORBITA_PORT_STDIO_WRITE_PROBE
#define ORBITA_PORT_STDIO_WRITE_PROBE
#include "errno.h"
#include "orbita.h"
#include "stdio.h"
#include "string.h"

/* Shared by the separately loaded C11 and C++17 guest packages. */
static int orb_test_stream_write(const char *path, const char *message) {
    const unsigned char expected[] = {0x41, 0xff, 0, 0x0a, 0x02, 'E', 'N', 'D'};
    unsigned char got[sizeof expected];
    fpos_t state = {0};
    errno = EDOM;
    FILE *f = fopen(path, "wb");
    if (!f || ftell(f) != 0 || fwrite(expected, 2, 2, f) != 2 ||
        fputc(258, f) != 2 || fputs("END", f) != 0 || ftell(f) != (long)sizeof expected ||
        fgetpos(f, &state) != 0 || state.orbita_offset != (int64_t)sizeof expected ||
        errno != EDOM || ferror(f) || feof(f)) return 89;
    if (fseek(f, 0, SEEK_SET) != -1 || errno != ENOTSUP ||
        ftell(f) != (long)sizeof expected || fgetc(f) != EOF ||
        errno != EBADF || !ferror(f) || fclose(f) != 0) return 90;
    f = fopen(path, "rb");
    if (!f || fread(got, 1, sizeof got, f) != sizeof got ||
        memcmp(got, expected, sizeof got) != 0 || fgetc(f) != EOF ||
        !feof(f) || ferror(f) || fclose(f) != 0) return 91;
    f = fopen(path, "w");
    if (!f || ftell(f) != 0 || fclose(f) != 0) return 92;
    f = fopen(path, "r");
    if (!f || fgetc(f) != EOF || !feof(f) || ferror(f) || fclose(f) != 0) return 93;
    if (fopen("/no-such-sdk-parent/c.bin", "w") != NULL || errno != ENOENT) return 94;
    return orb_stdout_ascii(message, strlen(message)) == 0 ? 0 : 95;
}
#endif

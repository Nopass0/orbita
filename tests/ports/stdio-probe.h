#ifndef ORBITA_STDIO_TEST_PROBE_H
#define ORBITA_STDIO_TEST_PROBE_H

#include <stdio.h>
#include <errno.h>
#include <limits.h>
#include <string.h>
#include "orbita.h"

/* Run before the descriptor-limit scenario, which intentionally leaves slots open. */
static int orb_test_stream_probe(const char *path, size_t path_len, const char *marker) {
    const unsigned char expected[] = {0x00, 0xff, 0x17, 0x61, 0x80};
    unsigned char actual[sizeof expected + 1] = {0x42};
    if (orb_fs_write(path, path_len, expected, sizeof expected) != ORB_FS_OK) return 70;
    if (fopen(path, "a+") != NULL || errno != ENOTSUP) return 71;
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
/* Exercise append-or-create through actual stdio and native descriptors.
 * Different filenames keep the independently executed C and C++ cases separate. */
static int orb_test_stream_append(const char *path, const char *marker) {
    if (!orb_fd_append_create_available()) return 141;
    if (fopen("/home/no-append-test-dir/file", "ab") != NULL || errno != ENOENT) return 142;
    if (fopen(path, "rb") != NULL || errno != ENOENT) return 143;

    FILE *first = fopen(path, "ab");
    if (first == NULL || ftell(first) != 0L || fputc(0x80, first) != 0x80) return 144;
    FILE *second = fopen(path, "a");
    if (second == NULL || ftell(second) != 1L || ftell(first) != 1L) return 145;
    const unsigned char tail[] = {0x00, 0xff};
    if (fwrite(tail, 1, sizeof tail, second) != sizeof tail ||
        ftell(second) != 3L || ftell(first) != 1L) return 146;
    if (fputs("Z", first) == EOF || ftell(first) != 4L || ftell(second) != 3L) return 147;
    fpos_t saved;
    if (fgetpos(first, &saved) != 0 || fseek(first, 0, SEEK_SET) == 0 ||
        errno != ENOTSUP || ftell(first) != 4L || fclose(first) != 0 ||
        fclose(second) != 0) return 148;

    FILE *reader = fopen(path, "rb");
    const unsigned char expected[] = {0x80, 0x00, 0xff, 'Z'};
    unsigned char actual[sizeof expected];
    if (reader == NULL || fread(actual, 1, sizeof actual, reader) != sizeof actual ||
        memcmp(actual, expected, sizeof expected) != 0 ||
        fgetc(reader) != EOF || !feof(reader) || fclose(reader) != 0) return 149;
    const int64_t rd = orb_fd_open_read(path, strlen(path));
    if (rd <= 0 || orb_fd_write_position((uint64_t)rd) != -ORB_FS_BAD_DESCRIPTOR ||
        orb_fd_close((uint64_t)rd) != 0 ||
        orb_fd_write_position((uint64_t)rd) != -ORB_FS_BAD_DESCRIPTOR) return 150;
    return orb_stdout_ascii(marker, strlen(marker)) == 0 ? 0 : 151;
}

/* The filesystem is shared by the two FILEs but pushback and cursors are not. */
static int orb_test_stream_lines(const char *path, size_t path_len, const char *marker) {
    const unsigned char source[] = {'A', '\r', '\n', 'B', 0, 255, '\n', 'C'};
    if (orb_fs_write(path, path_len, source, sizeof source) != ORB_FS_OK) return 84;
    FILE *a = fopen(path, "r");
    FILE *b = fopen(path, "rb");
    if (a == NULL || b == NULL) return 85;
    unsigned char line[9] = {99, 99, 99, 99, 99, 99, 99, 99, 99};
    char *out = (char *)line;
    errno = EDOM;
    if (fgets(out, 1, a) != out || line[0] != 0 || line[1] != 99 || errno != EDOM ||
        fgets(out, 3, a) != out || memcmp(line, source, 2) != 0 || line[2] != 0 ||
        line[3] != 99 || feof(a)) return 86;
    if (fgets(out, sizeof line, a) != out || line[0] != '\n' || line[1] != 0 ||
        fgetc(b) != 'A') return 87;
    if (ungetc(0x1fe, a) != 254 || ungetc('X', a) != EOF || ferror(a) ||
        fread(line, 2, 2, a) != 2 || line[0] != 254 ||
        memcmp(line + 1, source + 3, 3) != 0 || fgetc(b) != '\r') return 88;
    if (fgets(out, sizeof line, a) != out || line[0] != '\n' || line[1] != 0 ||
        feof(a) || fgets(out, sizeof line, a) != out || line[0] != 'C' ||
        line[1] != 0 || !feof(a) || ferror(a)) return 89;
    line[0] = 99;
    if (fgets(out, sizeof line, a) != NULL || line[0] != 99 ||
        ungetc(EOF, a) != EOF || !feof(a) || ungetc('Q', a) != 'Q' || feof(a) ||
        fgetc(a) != 'Q' || fgetc(a) != EOF || !feof(a) ||
        ferror(a) || ferror(b) || errno != EDOM) return 90;
    if (fread(line, 1, sizeof source - 2, b) != sizeof source - 2 ||
        memcmp(line, source + 2, sizeof source - 2) != 0 ||
        fclose(a) != 0 || fclose(b) != 0) return 91;
    return orb_stdout_ascii(marker, strlen(marker)) == 0 ? 0 : 92;
}
/* A real line crossing multiple refill boundaries, followed by a binary byte. */
static int orb_test_stream_long_line(const char *path, size_t path_len, const char *marker) {
    static unsigned char source[4097], bytes[4098];
    for (size_t i = 0; i < 4095; ++i) source[i] = (unsigned char)('a' + i % 23);
    source[511] = 0;
    source[4095] = '\n';
    source[4096] = 223;
    if (orb_fs_write(path, path_len, source, sizeof source) != ORB_FS_OK) return 93;
    FILE *f = fopen(path, "rb");
    if (f == NULL) return 94;
    bytes[4097] = 123;
    if (fgets((char *)bytes, 4097, f) != (char *)bytes || bytes[4096] != 0 ||
        bytes[4097] != 123 || memcmp(bytes, source, 4096) != 0 || feof(f) || ferror(f)) return 95;
    if (ungetc('Z', f) != 'Z' || fread(bytes, 1, 2, f) != 2 ||
        bytes[0] != 'Z' || bytes[1] != source[4096] || feof(f) || ferror(f)) return 96;
    if (fgetc(f) != EOF || !feof(f) || ferror(f) || fclose(f) != 0) return 97;
    f = fopen(path, "rb");
    if (f == NULL || fread(bytes, 1, sizeof source, f) != sizeof source ||
        memcmp(bytes, source, sizeof source) != 0 || fclose(f) != 0) return 98;
    return orb_stdout_ascii(marker, strlen(marker)) == 0 ? 0 : 99;
}
/* Cursor checks use real read-ahead, pushback and independent ring-3 tokens. */
static int orb_test_stream_seek(const char *path, const char *marker) {
    const unsigned char source[] = {'A', '\r', '\n', 'B', 0, 255, '\n', 'C'};
    if (orb_fs_write(path, strlen(path), source, sizeof source) != ORB_FS_OK) return 110;
    FILE *a = fopen(path, "rb");
    FILE *b = fopen(path, "r");
    if (!a || !b || ungetc('Q', a) != 'Q' || ftell(a) != -1L || errno != EINVAL ||
        fseek(a, 0, SEEK_CUR) != -1 || fgetc(a) != 'Q' || ftell(a) != 0L) return 111;
    unsigned char bytes[sizeof source] = {0};
    if (!fgets((char *)bytes, sizeof bytes, a) || memcmp(bytes, source, 3) || ftell(a) != 3L ||
        ungetc('X', a) != 'X' || ftell(a) != 2L ||
        fseek(a, -3, SEEK_CUR) != -1 || fseek(a, 0, 4) != -1 ||
        errno != EINVAL || ftell(a) != 2L || fgetc(a) != 'X' || ftell(a) != 3L) return 112;
    if (fseek(a, 2, SEEK_CUR) != 0 || ftell(a) != 5L || fgetc(a) != 255 ||
        ungetc('Z', a) != 'Z' || fseek(a, -1, SEEK_END) != 0 ||
        ftell(a) != 7L || fgetc(a) != 'C' || fgetc(a) != EOF || !feof(a)) return 113;
    if (fseek(a, LONG_MIN, SEEK_SET) != -1 || !feof(a) ||
        fseek(a, LONG_MAX, SEEK_SET) != 0 || ftell(a) != LONG_MAX || feof(a) ||
        fseek(a, 1, SEEK_CUR) != -1 || ftell(a) != LONG_MAX ||
        fseek(a, 4, SEEK_SET) != 0 || ftell(a) != 4L || fgetc(a) != 0) return 114;
    if (ftell(b) != 0L || fread(bytes, 1, sizeof bytes, b) != sizeof bytes ||
        memcmp(bytes, source, sizeof bytes) || fclose(a) || fclose(b)) return 115;
    return orb_stdout_ascii(marker, strlen(marker)) == 0 ? 0 : 116;
}

/* Save and restore the logical cursor across streams of the same test file. */
static int orb_test_stream_position(const char *path, const char *marker) {
    const unsigned char source[] = {'A', '\r', '\n', 'B', 0, 255, '\n', 'C'};
    if (orb_fs_write(path, strlen(path), source, sizeof source) != ORB_FS_OK) return 117;
    FILE *a = fopen(path, "rb");
    FILE *b = fopen(path, "r");
    if (!a || !b) return 118;
    fpos_t saved = {17};
    if (ungetc('Q', a) != 'Q' || fgetpos(a, &saved) != -1 || errno != EINVAL ||
        saved.orbita_offset != 17 || fgetc(a) != 'Q' || ftell(a) != 0) return 119;
    unsigned char bytes[sizeof source] = {0};
    if (!fgets((char *)bytes, sizeof bytes, a) || memcmp(bytes, source, 3) ||
        ungetc('Z', a) != 'Z' || fgetpos(a, &saved) || ftell(a) != 2) return 120;
    if (fseek(b, 0, SEEK_END) || fgetc(b) != EOF || !feof(b) ||
        fsetpos(b, &saved) || feof(b) || ftell(b) != 2 || fgetc(b) != '\n' ||
        fgetc(a) != 'Z') return 121;
    const fpos_t invalid = {-1};
    if (ungetc('T', a) != 'T' || fsetpos(a, &invalid) != -1 ||
        errno != EINVAL || fgetc(a) != 'T') return 122;
    errno = EDOM;
    rewind(a);
    if (errno != EDOM || ferror(a) || feof(a) ||
        fread(bytes, 1, sizeof bytes, a) != sizeof bytes ||
        memcmp(bytes, source, sizeof bytes) || fclose(a) || fclose(b)) return 123;
    return orb_stdout_ascii(marker, strlen(marker)) == 0 ? 0 : 124;
}

#endif

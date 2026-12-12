#ifndef ORBITA_TEST_PATH_STDIO_PROBE_H
#define ORBITA_TEST_PATH_STDIO_PROBE_H

#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include "orbita.h"

/* Isolated C/C++ fixture under /home; never points at real guest data. */
static int path_stdio_probe(const char *source, const char *dest, const char *tag) {
    static const unsigned char expected[] = {0x61, 0x00, 0x83, 0x0d};
    static const unsigned char old[] = {0x01, 0x02};
    unsigned char actual[sizeof expected] = {0};
    const size_t source_length = strlen(source), dest_length = strlen(dest);
    if (orb_fs_write(source, source_length, expected, sizeof expected) != ORB_FS_OK ||
        orb_fs_write(dest, dest_length, old, sizeof old) != ORB_FS_OK) return 140;
    if (rename(source, dest) != -1 || errno != EIO ||
        orb_fs_read_into(dest, dest_length, actual, sizeof actual) != (int64_t)sizeof old ||
        memcmp(actual, old, sizeof old) != 0 ||
        orb_fs_read_into(source, source_length, actual, sizeof actual) != (int64_t)sizeof actual ||
        memcmp(actual, expected, sizeof actual) != 0) return 141;
    errno = EDOM;
    if (remove(dest) != 0 || rename(source, dest) != 0 || errno != EDOM) return 142;
    struct stat info;
    if (stat(source, &info) != -1 || errno != ENOENT ||
        orb_fs_read_into(dest, dest_length, actual, sizeof actual) != (int64_t)sizeof actual ||
        memcmp(actual, expected, sizeof actual) != 0 ||
        rename(source, dest) != -1 || errno != ENOENT) return 143;
    errno = EDOM;
    if (remove(dest) != 0 || errno != EDOM ||
        stat(dest, &info) != -1 || errno != ENOENT ||
        remove(dest) != -1 || errno != EIO) return 144;
    return orb_stdout_ascii(tag, strlen(tag)) == 0 ? 0 : 145;
}
#endif

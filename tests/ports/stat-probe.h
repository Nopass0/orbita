#ifndef ORBITA_TEST_STAT_PROBE_H
#define ORBITA_TEST_STAT_PROBE_H

#include <errno.h>
#include <string.h>
#include <sys/stat.h>
#include "orbita.h"

/* Check the same adapter and payload in both native guest languages. */
static int stat_probe(const char *path, const char *tag) {
    static const char absent[] = "/home/stat-absent-fixture";
    static const unsigned char expected[] = {0xab, 0, 0xfe, 0x12};
    unsigned char actual[sizeof expected] = {0};
    struct stat info;
    const size_t length = strlen(path);
    if (orb_fs_write(path, length, expected, sizeof expected) != ORB_FS_OK) return 135;
    errno = EDOM;
    if (stat(path, &info) != 0 || !S_ISREG(info.st_mode) || info.st_size != (int64_t)sizeof expected ||
        errno != EDOM || chmod(path, 0640U) != 0 || errno != EDOM ||
        stat(path, &info) != 0 || info.st_mode != (S_IFREG | 0640U) ||
        info.st_size != (int64_t)sizeof expected || errno != EDOM) return 136;
    if (orb_fs_read_into(path, length, actual, sizeof actual) != (int64_t)sizeof actual ||
        memcmp(actual, expected, sizeof actual) != 0 ||
        stat("/home", &info) != 0 || !S_ISDIR(info.st_mode) || info.st_size != 0) return 137;
    const mode_t saved_mode = info.st_mode;
    if (stat(absent, &info) != -1 || errno != ENOENT ||
        info.st_mode != saved_mode || info.st_size != 0 ||
        chmod(absent, 0600U) != -1 || errno != ENOENT ||
        chmod(path, S_IFDIR | 0600U) != -1 || errno != EINVAL ||
        stat(path, &info) != 0 || info.st_mode != (S_IFREG | 0640U)) return 138;
    return orb_stdout_ascii(tag, strlen(tag)) == 0 ? 0 : 139;
}

#endif

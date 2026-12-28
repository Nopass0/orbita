/* Guest-only read-only descriptor snapshots. No process outside this
 * invocation is inspected. All names and positions come from real fds. */
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static int snapshot(int fd, unsigned long long ino, unsigned long long pos, unsigned flags) {
    char expected[128], actual[128];
    int len = snprintf(expected, sizeof(expected),
                       "pos:\t%llu\nflags:\t0%o\nino:\t%llu\n", pos, flags, ino);
    if (len <= 0 || (size_t)len >= sizeof(expected)) return 0;
    ssize_t first = read(fd, actual, 3);
    ssize_t rest = read(fd, actual + 3, sizeof(actual) - 3);
    return first == 3 && rest == len - 3 && !memcmp(actual, expected, (size_t)len) &&
           read(fd, actual, 1) == 0;
}

int main(void) {
    static const char proof[] =
        "fdinfo pos flags ino, numeric entries, read-only snapshot after close\n";
    static const char name[] = "/tmp/orb-fdinfo-probe";
    int source = open(name, O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
    if (source < 0) return 10;
    int alias = dup(source);
    if (alias < 0 || write(alias, "test", 4) != 4) return 11;
    struct stat file, current, item;
    if (fstat(source, &file) || fcntl(source, F_GETFD) != FD_CLOEXEC ||
        fcntl(alias, F_GETFD) != 0) return 12;
    DIR *dir = opendir("/proc/self/fdinfo");
    if (!dir || fstat(dirfd(dir), &current) || !S_ISDIR(current.st_mode) ||
        (current.st_mode & 0777) != 0500) return 13;
    char key[24], copy[24];
    if (snprintf(key, sizeof(key), "%d", source) <= 0 ||
        snprintf(copy, sizeof(copy), "%d", alias) <= 0) return 14;
    int old = openat(dirfd(dir), key, O_RDONLY | O_CLOEXEC);
    int flags = fcntl(source, F_GETFL);
    if (old < 0 || flags < 0 || fstat(old, &item) || !S_ISREG(item.st_mode) ||
        (item.st_mode & 0777) != 0400 || item.st_size != 0) return 15;
    int found = 0;
    struct dirent *entry;
    while ((entry = readdir(dir))) {
        if (!strcmp(entry->d_name, key)) {
            if (entry->d_type != DT_REG || entry->d_ino != item.st_ino) return 16;
            ++found;
        }
    }
    if (found != 1) return 17;
    if (openat(dirfd(dir), key, O_WRONLY) != -1 || errno != EACCES) return 18;
    if (lseek(alias, 1, SEEK_SET) != 1 || fcntl(alias, F_SETFL, O_NONBLOCK)) return 19;
    int second = openat(dirfd(dir), copy, O_RDONLY);
    int changed = fcntl(alias, F_GETFL);
    if (second < 0 || changed < 0 || !(changed & O_NONBLOCK) ||
        !snapshot(second, file.st_ino, 1, (unsigned)changed)) return 20;
    if (close(source) || openat(dirfd(dir), key, O_RDONLY) != -1 || errno != ENOENT) return 21;
    if (close(alias) || unlink(name)) return 22;
    if (!snapshot(old, file.st_ino, 4, (unsigned)flags | O_CLOEXEC)) return 23;
    if (close(second) || close(old) || closedir(dir)) return 24;
    return write(STDOUT_FILENO, proof, sizeof(proof) - 1) == (ssize_t)sizeof(proof) - 1 ? 0 : 25;
}

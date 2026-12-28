/* Three separate Orbita foreground commands. The shell creates a fresh key
 * and checks disk bytes between commands, including before any rename. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/vfs.h>
#include <unistd.h>

static const char note[] = "snote", draft[] = "sdraft", retry[] = "sretry";
enum { KEY = 16, PREFIX = 6, SIZE = PREFIX + KEY + 1 };
static char key[KEY + 1];

static int content(int fd, const char *prefix) {
    char bytes[SIZE + 1];
    return pread(fd, bytes, sizeof(bytes), 0) == SIZE &&
           !memcmp(bytes, prefix, PREFIX) &&
           !memcmp(bytes + PREFIX, key, KEY) && bytes[SIZE - 1] == '\n';
}

static int file_is(int home, const char *name, const char *prefix) {
    int fd = openat(home, name, O_RDONLY | O_CLOEXEC);
    return fd >= 0 && content(fd, prefix) && !close(fd);
}

static int create(int home, const char *name, const char *prefix) {
    int fd = openat(home, name, O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
    return fd >= 0 && write(fd, prefix, PREFIX) == PREFIX &&
           write(fd, key, KEY) == KEY && write(fd, "\n", 1) == 1 &&
           content(fd, prefix) && !fsync(fd) && !close(fd);
}

static int make(int home) {
    if (!create(home, note, "prior:")) return 20;
    if (!create(home, draft, "draft:")) return 21;
    if (!create(home, retry, "retry:")) return 22;
    return 0;
}

static int publish(int home, int second) {
    const int failure = second ? 60 : 30;
    const char *source = second ? retry : draft;
    const char *previous = second ? "saved:" : "prior:";
    const char *before = second ? "retry:" : "draft:";
    const char *after = second ? "final:" : "saved:";
    struct stat incoming, old, published, missing;
    int writer = openat(home, source, O_RDWR | O_CLOEXEC);
    if (writer < 0 || !content(writer, before) || fstat(writer, &incoming)) return failure;
    if (!file_is(home, note, previous) || fstatat(home, note, &old, 0) ||
        incoming.st_dev != old.st_dev || incoming.st_ino == old.st_ino) return failure + 1;
    if (renameat2(home, source, home, note, RENAME_NOREPLACE) != -1 ||
        errno != EEXIST) return failure + 2;

    int held = -1;
    if (second == 1) {
        int reader = openat(home, note, O_RDONLY | O_CLOEXEC);
        if (reader < 0) return failure + 3;
        int held = dup(reader);
        if (held < 0 || close(reader)) return failure + 4;
        if (rename(source, note) != -1 || errno != EBUSY) return failure + 5;
        if (unlinkat(home, note, 0) != -1 || errno != EBUSY) return failure + 6;
        if (!content(held, previous) || !file_is(home, note, previous) ||
            !content(writer, before) || !file_is(home, source, before)) return failure + 7;
        if (close(held)) return failure + 8;
    }
    if (second == 2) {
        int reader = openat(home, note, O_RDWR | O_CLOEXEC);
        if (reader < 0 || (held = dup(reader)) < 0 || close(reader)) return 80;
    }
    /* Keep writer open as the name changes. Never unlink the target first. */
    if (second ? rename(source, note) : renameat(home, source, home, note)) return failure + 9;
    if (fstatat(home, source, &missing, 0) != -1 || errno != ENOENT) return failure + 10;
    if (fstatat(home, note, &published, 0) || published.st_dev != incoming.st_dev ||
        published.st_ino != incoming.st_ino || published.st_size != SIZE ||
        (published.st_mode & 0777) != 0600 || !file_is(home, note, before)) return failure + 11;
    if (second == 2) {
        struct stat retired;
        if (published.st_nlink != 1 || fstat(held, &retired) || retired.st_nlink ||
            retired.st_dev != old.st_dev || retired.st_ino != old.st_ino ||
            !content(held, previous)) return 81;
        if (pwrite(held, "stale:", PREFIX, 0) != PREFIX ||
            !content(held, "stale:") || fsync(held) ||
            !file_is(home, note, before) || close(held)) return 82;
    }
    if (pwrite(writer, after, PREFIX, 0) != PREFIX || fsync(writer) ||
        !content(writer, after) || close(writer)) return failure + 12;
    if (!file_is(home, note, after)) return failure + 13;
    return 0;
}

/* A second use of the spelling must never inherit an old descriptor,
 * its permissions, its file contents or a stale lock after unlink. */
static int removed(int home) {
    static const char name[] = "sround";
    struct stat linked, orphan, replacement;
    if (!create(home, name, "first:")) return 90;
    int old = openat(home, name, O_RDWR | O_CLOEXEC);
    if (old < 0 || fstat(old, &linked) || linked.st_nlink != 1) return 91;
    int held = dup(old);
    if (held < 0 || close(old) || unlinkat(home, name, 0)) return 92;
    if (fstat(held, &orphan) || orphan.st_nlink != 0 || linked.st_ino != orphan.st_ino ||
        linked.st_dev != orphan.st_dev || !content(held, "first:")) return 93;
    if (fstatat(home, name, &replacement, 0) != -1 || errno != ENOENT) return 94;
    if (!create(home, name, "fresh:") || fstatat(home, name, &replacement, 0) ||
        replacement.st_nlink != 1 || replacement.st_ino == linked.st_ino) return 95;
    char path[64], target[1024];
    int n = snprintf(path, sizeof(path), "/proc/self/fd/%d", held);
    if (n < 1 || (size_t)n >= sizeof(path)) return 96;
    ssize_t len = readlink(path, target, sizeof(target));
    static const char suffix[] = "/sround (deleted)";
    if (len < (ssize_t)(sizeof(suffix) - 1) ||
        memcmp(target + len - (sizeof(suffix) - 1), suffix, sizeof(suffix) - 1)) return 97;
    if (fchmod(held, 0400) || lseek(held, 5, SEEK_SET) != 5) return 98;
    int again = open(path, O_RDONLY | O_CLOEXEC);
    if (again < 0 || lseek(again, 0, SEEK_CUR) != 0 || !content(again, "first:") ||
        fstat(again, &orphan) || orphan.st_nlink || orphan.st_ino != linked.st_ino) return 99;
    if (open(path, O_WRONLY | O_CLOEXEC) != -1 || errno != EACCES) return 100;
    if (pwrite(held, "ghost:", PREFIX, 0) != PREFIX || fsync(held) ||
        !content(again, "ghost:") || !file_is(home, name, "fresh:")) return 101;
    if (close(held) || !content(again, "ghost:") || close(again)) return 102;
    if (fstatat(home, name, &replacement, 0) || (replacement.st_mode & 0777) != 0600 ||
        !file_is(home, name, "fresh:")) return 103;
    return 0;
}

int main(int argc, char **argv) {
    if (argc != 2) return 10;
    char cwd[128];
    if (!getcwd(cwd, sizeof(cwd)) || strcmp(cwd, "/home/user")) return 11;
    int home = open(".", O_DIRECTORY | O_RDONLY | O_CLOEXEC);
    struct statfs volume;
    if (home < 0 || fstatfs(home, &volume) || volume.f_type != 0x4f524246) return 12;
    int fd = openat(home, "savekey", O_RDONLY | O_CLOEXEC);
    if (fd < 0 || read(fd, key, sizeof(key)) != KEY || close(fd) ||
        strspn(key, "0123456789abcdef") != KEY) return 13;
    const char *report;
    int status;
    if (!strcmp(argv[1], "make")) {
        status = make(home);
        report = "Created document and two drafts\n";
    } else if (!strcmp(argv[1], "edit")) {
        status = publish(home, 0);
        report = "Replaced closed file and saved through open fd\n";
    } else if (!strcmp(argv[1], "busy")) {
        status = publish(home, 1);
        report = "EBUSY on rename and unlink, retry saved after close\n";
    } else if (!strcmp(argv[1], "live")) {
        status = publish(home, 2);
        if (!status) status = removed(home);
        report = "Replaced live file, nlink=0, reopened old fd and kept fresh bytes\n";
    } else {
        return 14;
    }
    if (status) return status;
    if (close(home)) return 15;
    return write(STDOUT_FILENO, report, strlen(report)) == (ssize_t)strlen(report) ? 0 : 16;
}

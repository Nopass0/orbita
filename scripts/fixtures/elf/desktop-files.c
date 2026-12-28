/* Native home round trip. Run on a fresh Orbita desktop with a shell-
 * created deskseedN. Files are left in place for independent disk checks. */
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <signal.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/vfs.h>
#include <sys/wait.h>
#include <unistd.h>

static int listed(int home, const char *name) {
    int fd = openat(home, ".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    if (fd < 0) return 0;
    DIR *dir = fdopendir(fd);
    if (!dir) return 0;
    int found = 0;
    for (;;) {
        errno = 0;
        struct dirent *entry = readdir(dir);
        if (!entry) {
            if (errno) return 0;
            break;
        }
        if (!strcmp(entry->d_name, name)) {
            if (entry->d_type != DT_REG && entry->d_type != DT_UNKNOWN) return 0;
            ++found;
        }
    }
    return !closedir(dir) && found == 1;
}

/* Verify that data already written to the desktop survives the writer's
 * death. The only intentional fault is on a child's own read-only page. */
static int writer_exit(const char *dest, const char *body, const char *expected) {
    unsigned char *page = mmap(NULL, 4096, PROT_READ | PROT_WRITE,
                               MAP_ANONYMOUS | MAP_PRIVATE, -1, 0);
    if (page == MAP_FAILED) return 40;
    volatile unsigned char *cell = page;
    *cell = 23;
    pid_t pid = fork();
    if (pid < 0) return 41;
    if (!pid) {
        int fd = open(dest, O_CREAT | O_EXCL | O_WRONLY, 0600);
        if (fd < 0 || write(fd, "saved:", 6) != 6 ||
            write(fd, body, strlen(body)) != (ssize_t)strlen(body) ||
            write(fd, "\n", 1) != 1) _exit(42);
        if (fchmod(fd, 0400) || fsync(fd)) _exit(43);
        if (mprotect(page, 4096, PROT_READ)) _exit(44);
        *cell = 99;
        _exit(45);
    }
    int status = 0;
    if (waitpid(pid, &status, 0) != pid || !WIFSIGNALED(status) ||
        WTERMSIG(status) != SIGSEGV || *cell != 23 || munmap(page, 4096)) return 46;
    if (open(dest, O_WRONLY | O_TRUNC) >= 0 || errno != EACCES) return 47;
    int fd = open(dest, O_RDONLY);
    char result[64];
    struct statfs vol, same;
    if (fd < 0 || read(fd, result, sizeof(result)) != (ssize_t)strlen(expected) ||
        memcmp(result, expected, strlen(expected))) return 48;
    if (fstatfs(fd, &vol) || statfs(".", &same) || vol.f_type != 0x4f524246 ||
        vol.f_type != same.f_type || !vol.f_blocks || vol.f_bfree > vol.f_blocks) return 49;
    if (close(fd) || chmod(dest, 0600)) return 50;
    static const char ok[] = "writer SIGSEGV, desktop file and permissions preserved\n";
    return write(STDOUT_FILENO, ok, sizeof(ok) - 1) == (ssize_t)sizeof(ok) - 1 ? 0 : 51;
}

int main(int argc, char **argv) {
    int child = argc == 3 && !strcmp(argv[2], "child");
    if ((!child && argc != 2) || !*argv[1] || strlen(argv[1]) > 8 ||
        strspn(argv[1], "0123456789") != strlen(argv[1])) return 10;
    char seed[32], dest[32], body[32], expected[64], buf[128], cwd[128];
    snprintf(seed, sizeof(seed), "deskseed%s", argv[1]);
    snprintf(dest, sizeof(dest), "deskfile%s", argv[1]);
    snprintf(body, sizeof(body), "fromshell%s", argv[1]);
    snprintf(expected, sizeof(expected), "saved:%s\n", body);
    const ssize_t count = (ssize_t)strlen(body);
    const ssize_t end = count + 6;

    if (!getcwd(cwd, sizeof(cwd)) || strcmp(cwd, "/home/user")) return 11;
    const char *mount = getenv("HOME");
    if (!mount || strcmp(mount, cwd)) return 12;
    int home = open(".", O_DIRECTORY | O_RDONLY | O_CLOEXEC);
    if (home < 0) return 13;
    int input = open(seed, O_RDONLY);
    if (input < 0) return 14;
    if (read(input, buf, sizeof(buf)) != count || memcmp(buf, body, count)) return 15;
    if (read(input, buf, 1) != 0 || close(input)) return 16;
    /* The guest package disk contains hello.orbimg, but the home handle
     * must not grant access to the native system package directory. */
    if (openat(home, "../../pkg/hello.orbimg", O_RDONLY) >= 0 ||
        (errno != ENOENT && errno != EACCES && errno != EPERM)) return 17;

    if (child) return writer_exit(dest, body, expected);
    if (chdir("/tmp")) return 18;
    int fd = openat(home, dest, O_CREAT | O_EXCL | O_RDWR | O_CLOEXEC, 0600);
    if (fd < 0) return 20;
    if (write(fd, "draft:", 6) != 6 || write(fd, buf, count) != count) return 21;
    if (pwrite(fd, "saved:", 6, 0) != 6 || lseek(fd, 0, SEEK_CUR) != end) return 22;
    if (ftruncate(fd, end + 3)) return 23;
    memset(buf, 0x55, sizeof(buf));
    if (pread(fd, buf, 3, end) != 3 || memcmp(buf, "\0\0\0", 3) ||
        lseek(fd, 0, SEEK_CUR) != end) return 24;
    if (ftruncate(fd, end)) return 25;
    int other = dup(fd);
    if (other < 0 || lseek(other, 0, SEEK_SET) != 0) return 26;
    if (read(fd, buf, 6) != 6 || memcmp(buf, "saved:", 6)) return 27;
    if (read(other, buf, count) != count || memcmp(buf, body, count) ||
        lseek(fd, 0, SEEK_CUR) != end || close(other)) return 28;
    if (openat(home, dest, O_CREAT | O_EXCL | O_WRONLY, 0600) >= 0 ||
        errno != EEXIST) return 29;

    int tail = openat(home, dest, O_WRONLY | O_APPEND);
    if (tail < 0 || lseek(tail, 0, SEEK_SET) != 0 || write(tail, "\n", 1) != 1) return 30;
    if (fsync(tail) || close(tail)) return 31;
    if (pread(fd, buf, sizeof(buf), 0) != end + 1 || memcmp(buf, expected, end + 1)) return 32;
    struct stat by_fd, by_name, by_path;
    if (fstat(fd, &by_fd) || !S_ISREG(by_fd.st_mode) || by_fd.st_size != end + 1 ||
        (by_fd.st_mode & 0777) != 0600 || close(fd)) return 33;
    if (fstatat(home, dest, &by_name, 0) || by_name.st_size != end + 1 ||
        by_name.st_ino != by_fd.st_ino) return 34;
    if (!listed(home, dest)) return 35;
    if (fchdir(home) || close(home) || !getcwd(cwd, sizeof(cwd)) ||
        strcmp(cwd, mount)) return 36;
    if (stat(dest, &by_path) || by_path.st_ino != by_fd.st_ino ||
        by_path.st_size != end + 1) return 37;
    int final = open(dest, O_RDONLY);
    if (final < 0 || read(final, buf, sizeof(buf)) != end + 1 ||
        memcmp(buf, expected, end + 1) || close(final)) return 38;
    static const char done[] = "home file verified, cursor shared, append visible, package denied\n";
    return write(STDOUT_FILENO, done, sizeof(done) - 1) == (ssize_t)sizeof(done) - 1 ? 0 : 39;
}

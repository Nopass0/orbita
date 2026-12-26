/* Exercise process-local cwd normalisation and the POSIX directory helpers
 * against a small in-memory tree. */
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "fcntl.h"
#include "orbita.h"
#include "path_internal.h"
#include "stdio.h"
#include "sys/stat.h"
#include "unistd.h"

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

/* The unistd unit carries descriptor adapters; unused here but linked. */
int64_t orb_fd_read(uint64_t token, void *out, size_t capacity) {
    (void)token; (void)out; (void)capacity; return 0;
}
int64_t orb_fd_write(uint64_t token, const void *data, size_t capacity) {
    (void)token; (void)data; (void)capacity; return 0;
}
int orb_fd_close(uint64_t token) { (void)token; return 0; }
int orb_socket_fd_info(uint64_t fd, uint64_t *token, int *udp) {
    (void)fd; (void)token; (void)udp;
    return 0;
}
int orb_posix_socket_close_fd(int descriptor) {
    (void)descriptor;
    return -ORB_FS_BAD_DESCRIPTOR;
}
void thrd_yield(void) {}
uint64_t orb_socket_deadline(int fd, int sending) {
    (void)fd; (void)sending; return 0;
}
int64_t orb_posix_tcp_prepare(int fd, int dontwait) {
    (void)fd; (void)dontwait;
    return 0;
}
int orb_posix_nonblocking(uint64_t token) { (void)token; return 0; }
int orb_socket6_is_fd(int fd) { (void)fd; return 0; }
int64_t orb_socket6_read(int fd, void *buffer, size_t count, uint32_t peek) {
    (void)fd; (void)buffer; (void)count; (void)peek;
    return -ORB_FS_BAD_DESCRIPTOR;
}
int64_t orb_socket6_write(int fd, const void *buffer, size_t count) {
    (void)fd; (void)buffer; (void)count;
    return -ORB_FS_BAD_DESCRIPTOR;
}
int orb_socket6_close(int fd) { (void)fd; return -1; }
int orb_socket_close_fd(uint64_t token) { (void)token; return -ORB_FS_BAD_DESCRIPTOR; }
int64_t orb_park_network(uint64_t deadline) {
    (void)deadline; return -ORB_FS_UNSUPPORTED;
}
int64_t orb_socket_poll(uint64_t token) { (void)token; return -ORB_FS_BAD_DESCRIPTOR; }
int64_t orb_socket_read(uint64_t token, void *data, size_t length, uint32_t peek) {
    (void)token; (void)data; (void)length; (void)peek;
    return -ORB_FS_BAD_DESCRIPTOR;
}
int64_t orb_socket_send(uint64_t token, const void *data, size_t length) {
    (void)token; (void)data; (void)length;
    return -ORB_FS_BAD_DESCRIPTOR;
}
int64_t orb_socket_udp_recv(uint64_t token, void *data, size_t length, void *source) {
    (void)token; (void)data; (void)length; (void)source;
    return -ORB_FS_BAD_DESCRIPTOR;
}
int64_t orb_socket_udp_send(uint64_t token, const void *data, size_t length,
                            const void *destination) {
    (void)token; (void)data; (void)length; (void)destination;
    return -ORB_FS_BAD_DESCRIPTOR;
}
int64_t orb_fd_seek(uint64_t token, int64_t offset, unsigned origin) {
    (void)token; (void)offset; (void)origin; return 0;
}
uint32_t orb_process_id(void) { return 1; }
uint32_t orb_process_uid(void) { return 0; }
uint32_t orb_process_gid(void) { return 0; }
static uint32_t host_credentials[6];
int64_t orb_process_credentials(uint32_t out[6]) {
    for (int i = 0; i < 6; ++i) out[i] = host_credentials[i];
    return 0;
}
int64_t orb_process_setresuid(uint32_t real, uint32_t effective, uint32_t saved) {
    (void)real; (void)effective; (void)saved;
    return 0;
}
int64_t orb_process_setresgid(uint32_t real, uint32_t effective, uint32_t saved) {
    (void)real; (void)effective; (void)saved;
    return 0;
}
int64_t orb_process_set_identity(uint32_t uid, uint32_t gid) {
    (void)uid; (void)gid;
    return 0;
}
uint64_t orb_std_millis(void) { return 0; }

static const char start_directory[] = "/home/user";
uint64_t orb_process_start(uint64_t section, void *out, uint64_t capacity) {
    assert(section == 2);
    if (out == NULL) return sizeof start_directory;
    if (capacity < sizeof start_directory) return UINT64_MAX;
    memcpy(out, start_directory, sizeof start_directory);
    return sizeof start_directory;
}

static const char *const directories[] = {
    "/", "/home", "/home/user", "/home/user/dir", "/tmp"
};
static const char *const files[] = {
    "/home/user/file.txt", "/tmp/file"
};

static char last_path[256];
static char link_target[128];
static char last_link[128];

static int path_equals(const void *path, size_t length, const char *literal) {
    const size_t literal_length = strlen(literal);
    return length == literal_length && !memcmp(path, literal, length);
}

static int path_kind(const char *path, size_t length) {
    char buffer[256];
    if (length >= sizeof buffer) return -1;
    memcpy(buffer, path, length);
    buffer[length] = '\0';
    for (size_t i = 0; i < sizeof directories / sizeof *directories; ++i)
        if (!strcmp(buffer, directories[i])) return 1;
    for (size_t i = 0; i < sizeof files / sizeof *files; ++i)
        if (!strcmp(buffer, files[i])) return 0;
    return -1;
}

static void remember(const char *path, size_t length, int kind);
int64_t orb_std_symlink(const void *target, size_t target_len,
                        const void *link, size_t link_len) {
    assert(target_len < sizeof link_target && link_len < sizeof last_link);
    memcpy(link_target, target, target_len);
    link_target[target_len] = '\0';
    memcpy(last_link, link, link_len);
    last_link[link_len] = '\0';
    return 0;
}
int64_t orb_std_readlink(const void *path, size_t length, void *out, size_t capacity) {
    if (strcmp(path, "/home/user/link") != 0 || link_target[0] == '\0')
        return -ORB_FS_INVALID_ARGUMENT;
    const size_t needed = strlen(link_target);
    if (out == NULL) return capacity == 0 ? (int64_t)needed : -ORB_FS_INVALID_ARGUMENT;
    if (capacity < needed) return -ORB_FS_BUFFER_TOO_SMALL;
    memcpy(out, link_target, needed);
    (void)length;
    return (int64_t)needed;
}
int64_t orb_std_link(const void *old_path, size_t old_length,
                     const void *new_path, size_t new_length) {
    remember(old_path, old_length, 7);
    assert(new_length < sizeof last_path);
    memcpy(last_path + sizeof last_path - new_length - 1, new_path, new_length);
    last_path[sizeof last_path - 1] = '\0';
    return 0;
}

int64_t orb_std_truncate(const void *path, size_t length, uint64_t size) {
    remember(path, length, 5);
    assert(size == 3 || size == 1);
    return 0;
}
int64_t orb_std_fsync(const void *path, size_t length) {
    remember(path, length, 6);
    return 0;
}
static uint64_t last_fd_truncate;
int64_t orb_fd_truncate(uint64_t token, uint64_t size) {
    last_fd_truncate = token;
    assert(size == 2);
    return 0;
}
int64_t orb_fd_fsync(uint64_t token) { return token == last_fd_truncate ? 0 : -ORB_FS_BAD_DESCRIPTOR; }
int64_t orb_fd_stat(uint64_t token, struct orb_stat *out) {
    if (token != last_fd_truncate || out == NULL) return -ORB_FS_BAD_DESCRIPTOR;
    *out = (struct orb_stat){.size = 2, .kind = 0, .mode = 0644};
    return 0;
}
int64_t orb_fd_chmod(uint64_t token, uint32_t mode) {
    return token == last_fd_truncate && mode == 0600 ? 0 : -ORB_FS_BAD_DESCRIPTOR;
}

int64_t orb_std_stat(const void *path, size_t length, struct orb_stat *out) {
    if (path_equals(path, length, "/home/user/perm")) {
        *out = (struct orb_stat){.size = 7, .kind = 0, .mode = 0600,
                                 .uid = 1000, .gid = 1000};
        return 0;
    }
    /* Following a dangling symlink fails with NOT_FOUND. */
    if (path_equals(path, length, "/home/user/dangling"))
        return -ORB_FS_NOT_FOUND;
    /* Following a live symlink reports the metadata of its target file. */
    if (path_equals(path, length, "/home/user/link") && link_target[0] != '\0') {
        *out = (struct orb_stat){.size = 7, .kind = 0, .mode = 0755};
        return 0;
    }
    const int kind = path_kind(path, length);
    if (kind < 0) return -ORB_FS_NOT_FOUND;
    *out = (struct orb_stat){.size = kind ? 0 : 7, .kind = (uint32_t)kind, .mode = 0755};
    return 0;
}

static int last_kind;
static uint32_t last_owner;
static uint32_t last_group;
static int last_lchown;
static char last_owner_path[256];
static int last_lstat;
static char last_lstat_path[256];

static void remember_lstat_path(const void *path, size_t length) {
    assert(length < sizeof last_lstat_path);
    memcpy(last_lstat_path, path, length);
    last_lstat_path[length] = '\0';
}

int64_t orb_std_lstat(const void *path, size_t length, struct orb_stat *out) {
    if (path_equals(path, length, "/home/user/link") && link_target[0] != '\0') {
        last_lstat = 1;
        remember_lstat_path(path, length);
        *out = (struct orb_stat){.size = strlen(link_target), .kind = 2, .mode = 0777,
                                 .uid = 21, .gid = 22};
        return 0;
    }
    if (path_equals(path, length, "/home/user/dangling")) {
        last_lstat = 1;
        remember_lstat_path(path, length);
        *out = (struct orb_stat){.size = sizeof("/home/user/missing") - 1, .kind = 2,
                                 .mode = 0777, .uid = 21, .gid = 22};
        return 0;
    }
    const int kind = path_kind(path, length);
    if (kind < 0) return -ORB_FS_NOT_FOUND;
    last_lstat = 1;
    remember_lstat_path(path, length);
    *out = (struct orb_stat){.size = kind ? 0 : 7, .kind = (uint32_t)kind, .mode = 0755};
    return 0;
}

static void remember_owner_path(const void *path, size_t length) {
    assert(length < sizeof last_owner_path);
    memcpy(last_owner_path, path, length);
    last_owner_path[length] = '\0';
}

int64_t orb_std_chown(const void *path, size_t length, uint32_t owner, uint32_t group) {
    if (path_kind(path, length) < 0) return -ORB_FS_NOT_FOUND;
    last_lchown = 0;
    remember_owner_path(path, length);
    last_owner = owner;
    last_group = group;
    return 0;
}

int64_t orb_std_lchown(const void *path, size_t length, uint32_t owner, uint32_t group) {
    static const char missing[] = "/home/user/missing.lnk";
    if (length == sizeof missing - 1 && !memcmp(path, missing, length))
        return -ORB_FS_NOT_FOUND;
    last_lchown = 1;
    remember_owner_path(path, length);
    last_owner = owner;
    last_group = group;
    return 0;
}

int64_t orb_fd_chown(uint64_t token, uint32_t owner, uint32_t group) {
    last_lchown = 0;
    last_owner = owner;
    last_group = group;
    return token == last_fd_truncate ? 0 : -ORB_FS_BAD_DESCRIPTOR;
}

static void remember(const char *path, size_t length, int kind) {
    assert(length < sizeof last_path);
    memcpy(last_path, path, length);
    last_path[length] = '\0';
    last_kind = kind;
}

int64_t orb_std_mkdir(const void *path, size_t length) {
    remember(path, length, 1);
    return 0;
}

int64_t orb_std_chmod(const void *path, size_t length, uint32_t mode) {
    remember(path, length, 2);
    assert(mode == 0700 || mode == 0600);
    return 0;
}

int orb_std_delete(const void *path, size_t length) {
    remember(path, length, 3);
    if (length == strlen("/home/user/link") && !memcmp(path, "/home/user/link", length))
        link_target[0] = '\0';
    return 0;
}

int64_t orb_std_rename(const void *old_path, size_t old_length,
                       const void *new_path, size_t new_length) {
    remember(old_path, old_length, 4);
    assert(new_length < sizeof last_path);
    memcpy(last_path + sizeof last_path - new_length - 1, new_path, new_length);
    last_path[sizeof last_path - 1] = '\0';
    return 0;
}

static void expect_absolute(const char *input, const char *want) {
    char out[ORB_PATH_MAX];
    assert(orb_path_absolute(input, out, sizeof out) == 0);
    if (strcmp(out, want)) {
        __builtin_printf("absolute %s: got %s, expected %s\n", input, out, want);
        assert(0);
    }
}

int main(void) {
    char buffer[128];
    assert(!strcmp(getcwd(buffer, sizeof buffer), "/home/user"));
    char *allocated = getcwd(NULL, 0);
    assert(allocated && !strcmp(allocated, "/home/user"));
    free(allocated);
    char small[4];
    error_slot = 0;
    assert(getcwd(small, sizeof small) == NULL && error_slot == ERANGE);

    expect_absolute("dir", "/home/user/dir");
    expect_absolute("./dir/", "/home/user/dir");
    expect_absolute("../home/./user/file.txt", "/home/home/user/file.txt");
    expect_absolute("/x//y/../z/", "/x/z");
    expect_absolute("/..", "/");
    expect_absolute("../../..", "/");

    assert(chdir("dir") == 0 && !strcmp(getcwd(buffer, sizeof buffer), "/home/user/dir"));
    assert(chdir("..") == 0 && !strcmp(getcwd(buffer, sizeof buffer), "/home/user"));
    assert(chdir("/tmp") == 0 && !strcmp(getcwd(buffer, sizeof buffer), "/tmp"));
    error_slot = 0;
    assert(chdir("missing") == -1 && error_slot == ENOENT);
    error_slot = 0;
    assert(chdir("/home/user/file.txt") == -1 && error_slot == ENOTDIR);
    assert(chdir("/home/user") == 0);

    struct stat info;
    assert(stat("file.txt", &info) == 0 && S_ISREG(info.st_mode)
           && info.st_size == 7 && (info.st_mode & 0777) == 0755);
    assert(stat("dir", &info) == 0 && S_ISDIR(info.st_mode));

    assert(mkdir("new", 0700) == 0 && !strcmp(last_path, "/home/user/new")
           && last_kind == 2);
    error_slot = 0;
    assert(mkdir("file.txt", 0700) == -1 && error_slot == EEXIST);

    assert(unlink("file.txt") == 0 && !strcmp(last_path, "/home/user/file.txt"));
    error_slot = 0;
    assert(unlink("dir") == -1 && error_slot == EISDIR);
    error_slot = 0;
    assert(rmdir("file.txt") == -1 && error_slot == ENOTDIR);
    assert(rmdir("dir") == 0 && !strcmp(last_path, "/home/user/dir"));
    assert(remove("file.txt") == 0);

    assert(rename("file.txt", "other.txt") == 0);
    assert(!strcmp(last_path + sizeof last_path - strlen("/home/user/other.txt") - 1,
                   "/home/user/other.txt"));

    assert(chmod("file.txt", 0600) == 0 && last_kind == 2);
    assert(access("file.txt", F_OK) == 0);

    char long_path[ORB_PATH_MAX + 8];
    memset(long_path, 'a', sizeof long_path - 1);
    long_path[sizeof long_path - 1] = '\0';
    error_slot = 0;
    char out[ORB_PATH_MAX];
    assert(orb_path_absolute(long_path, out, sizeof out) == -1
           && error_slot == ENAMETOOLONG);

    char target[64];
    assert(symlink("/home/user/file.txt", "link") == 0);
    assert(!strcmp(last_link, "/home/user/link"));
    assert(!strcmp(link_target, "/home/user/file.txt"));
    assert(readlink("link", target, sizeof target) == 19);
    assert(!memcmp(target, "/home/user/file.txt", 19));
    assert(truncate("file.txt", 3) == 0 && last_kind == 5
           && !strcmp(last_path, "/home/user/file.txt"));
    assert(ftruncate(9, 2) == 0 && last_fd_truncate == 9);
    assert(fsync(9) == 0 && fdatasync(9) == 0);
    struct stat token_info;
    assert(fstat(9, &token_info) == 0 && S_ISREG(token_info.st_mode)
           && token_info.st_size == 2 && (token_info.st_mode & 0777) == 0644);
    assert(fchmod(9, 0600) == 0);

    struct stat at_info;
    assert(fstatat(AT_FDCWD, "file.txt", &at_info, 0) == 0 && S_ISREG(at_info.st_mode));
    error_slot = 0;
    assert(fstatat(4, "file.txt", &at_info, 0) == -1 && error_slot == EBADF);
    assert(fstatat(AT_FDCWD, "file.txt", &at_info, AT_SYMLINK_NOFOLLOW) == 0
           && S_ISREG(at_info.st_mode));
    assert(lstat("file.txt", &at_info) == 0 && S_ISREG(at_info.st_mode)
           && last_lstat == 1 && !strcmp(last_lstat_path, "/home/user/file.txt"));

    struct stat link_info;
    assert(lstat("link", &link_info) == 0 && S_ISLNK(link_info.st_mode)
           && link_info.st_size == (off_t)strlen(link_target)
           && (link_info.st_mode & 0777) == 0777
           && link_info.st_uid == 21 && link_info.st_gid == 22
           && last_lstat == 1 && !strcmp(last_lstat_path, "/home/user/link"));
    assert(stat("link", &at_info) == 0 && S_ISREG(at_info.st_mode)
           && at_info.st_size == 7 && (at_info.st_mode & 0777) == 0755);
    assert(fstatat(AT_FDCWD, "link", &at_info, AT_SYMLINK_NOFOLLOW) == 0
           && S_ISLNK(at_info.st_mode));
    assert(fstatat(AT_FDCWD, "link", &at_info, 0) == 0
           && S_ISREG(at_info.st_mode));

    struct stat dangling_info;
    assert(lstat("dangling", &dangling_info) == 0 && S_ISLNK(dangling_info.st_mode)
           && dangling_info.st_size == 18
           && dangling_info.st_uid == 21 && dangling_info.st_gid == 22);
    error_slot = 0;
    assert(stat("dangling", &at_info) == -1 && error_slot == ENOENT);
    assert(fstatat(AT_FDCWD, "dangling", &at_info, AT_SYMLINK_NOFOLLOW) == 0
           && S_ISLNK(at_info.st_mode));
    error_slot = 0;
    assert(fstatat(AT_FDCWD, "dangling", &at_info, 0) == -1 && error_slot == ENOENT);

    assert(faccessat(AT_FDCWD, "dangling", F_OK, AT_SYMLINK_NOFOLLOW) == 0);
    error_slot = 0;
    assert(faccessat(AT_FDCWD, "dangling", F_OK, 0) == -1 && error_slot == ENOENT);
    assert(faccessat(AT_FDCWD, "dangling", F_OK, AT_EACCESS | AT_SYMLINK_NOFOLLOW) == 0);
    error_slot = 0;
    assert(faccessat(AT_FDCWD, "missing", F_OK, AT_SYMLINK_NOFOLLOW) == -1
           && error_slot == ENOENT);
    error_slot = 0;
    assert(faccessat(AT_FDCWD, "dangling", F_OK, 0x4000) == -1 && error_slot == EINVAL);
    error_slot = 0;
    assert(faccessat(AT_FDCWD, "dangling", 0x40, AT_SYMLINK_NOFOLLOW) == -1
           && error_slot == EINVAL);
    error_slot = 0;
    assert(faccessat(4, "dangling", F_OK, AT_SYMLINK_NOFOLLOW) == -1
           && error_slot == EBADF);

    assert(mkdirat(AT_FDCWD, "newdir", 0700) == 0);
    assert(unlinkat(AT_FDCWD, "file.txt", 0) == 0);
    assert(unlinkat(AT_FDCWD, "dir", AT_REMOVEDIR) == 0);
    error_slot = 0;
    assert(unlinkat(AT_FDCWD, "file.txt", 0x4000) == -1 && error_slot == EINVAL);
    assert(renameat(AT_FDCWD, "file.txt", AT_FDCWD, "other.txt") == 0);
    assert(faccessat(AT_FDCWD, "file.txt", F_OK, 0) == 0);
    assert(unlink("link") == 0 && link_target[0] == '\0');
    assert(symlinkat("/home/user/file.txt", AT_FDCWD, "link") == 0);
    assert(readlinkat(AT_FDCWD, "link", target, sizeof target) == 19);
    assert(link("file.txt", "hard") == 0 && last_kind == 7);
    assert(linkat(AT_FDCWD, "file.txt", AT_FDCWD, "hard2", 0) == 0);
    error_slot = 0;
    assert(linkat(AT_FDCWD, "file.txt", AT_FDCWD, "hard3", AT_SYMLINK_FOLLOW) == -1
           && error_slot == ENOTSUP);
    assert(fchmodat(AT_FDCWD, "file.txt", 0600, 0) == 0);
    assert(fchownat(AT_FDCWD, "file.txt", 123, 456, 0) == 0
           && last_owner == 123 && last_group == 456);
    assert(fchownat(AT_FDCWD, "file.txt", 1, 2, AT_SYMLINK_NOFOLLOW) == 0
           && last_lchown == 1 && last_owner == 1 && last_group == 2
           && !strcmp(last_owner_path, "/home/user/file.txt"));
    assert(fchownat(AT_FDCWD, "file.txt", 3, 4, 0) == 0
           && last_lchown == 0 && last_owner == 3 && last_group == 4
           && !strcmp(last_owner_path, "/home/user/file.txt"));
    assert(chown("file.txt", 5, 6) == 0 && last_lchown == 0
           && last_owner == 5 && last_group == 6
           && !strcmp(last_owner_path, "/home/user/file.txt"));
    assert(lchown("link", 7, 8) == 0 && last_lchown == 1
           && last_owner == 7 && last_group == 8
           && !strcmp(last_owner_path, "/home/user/link"));
    error_slot = 0;
    assert(fchownat(AT_FDCWD, "missing.lnk", 1, 2, AT_SYMLINK_NOFOLLOW) == -1
           && error_slot == ENOENT);
    error_slot = 0;
    assert(lchown(NULL, 1, 2) == -1 && error_slot == EINVAL);
    error_slot = 0;
    assert(lchown("", 1, 2) == -1 && error_slot == ENOENT);
    error_slot = 0;
    assert(fchownat(AT_FDCWD, "file.txt", 1, 2, 0x2000) == -1 && error_slot == EINVAL);
    error_slot = 0;
    assert(fchownat(4, "file.txt", 1, 2, 0) == -1 && error_slot == EBADF);
    error_slot = 0;
    assert(fchownat(AT_FDCWD, "missing.txt", 1, 2, 0) == -1 && error_slot == ENOENT);
    error_slot = 0;
    assert(fchownat(AT_FDCWD, "", 1, 2, 0) == -1 && error_slot == ENOENT);
    assert(fchownat((int)last_fd_truncate, "", 9, 8, AT_EMPTY_PATH) == 0
           && last_owner == 9 && last_group == 8);

    error_slot = 0;
    assert(fstatat(AT_FDCWD, "", &at_info, 0) == -1 && error_slot == ENOENT);
    assert(fstatat((int)last_fd_truncate, "", &at_info, AT_EMPTY_PATH) == 0
           && S_ISREG(at_info.st_mode) && at_info.st_size == 2
           && (at_info.st_mode & 0777) == 0644);
    assert(fstatat((int)last_fd_truncate, "", &at_info,
                   AT_EMPTY_PATH | AT_SYMLINK_NOFOLLOW) == 0
           && S_ISREG(at_info.st_mode));
    error_slot = 0;
    assert(fstatat((int)last_fd_truncate, NULL, &at_info, AT_EMPTY_PATH) == -1
           && error_slot == EINVAL);
    error_slot = 0;
    assert(fstatat(26, "", &at_info, AT_EMPTY_PATH) == -1 && error_slot == EBADF);
    error_slot = 0;
    assert(fstatat(AT_FDCWD, "file.txt", &at_info, 0x8000) == -1
           && error_slot == EINVAL);
    assert(fchmodat((int)last_fd_truncate, "", 0600, AT_EMPTY_PATH) == 0);
    error_slot = 0;
    assert(fchmodat((int)last_fd_truncate, "", 0600, 0) == -1
           && error_slot == ENOENT);
    error_slot = 0;
    assert(fchmodat(AT_FDCWD, "", 0600, AT_EMPTY_PATH) == -1
           && error_slot == EBADF);
    error_slot = 0;
    assert(fchmodat((int)last_fd_truncate, NULL, 0600, AT_EMPTY_PATH) == -1
           && error_slot == EINVAL);
    error_slot = 0;
    assert(fchmodat((int)last_fd_truncate, "file.txt", 0600, AT_EMPTY_PATH) == -1
           && error_slot == EBADF);
    error_slot = 0;
    assert(fchmodat(AT_FDCWD, "file.txt", 0600, 0x8000) == -1
           && error_slot == EINVAL);

    /* faccessat checks mode/ACL with real ids by default and effective ids
     * with AT_EACCESS. orb_acl_get falls back to mode bits in this host. */
    host_credentials[0] = 1000;
    host_credentials[1] = 1000;
    host_credentials[2] = 0;
    host_credentials[3] = 0;
    assert(access("perm", R_OK) == 0);
    assert(faccessat(AT_FDCWD, "perm", R_OK, 0) == 0);
    assert(faccessat(AT_FDCWD, "perm", R_OK, AT_EACCESS) == 0);
    assert(faccessat(AT_FDCWD, "perm", W_OK, AT_EACCESS) == 0);
    error_slot = 0;
    assert(faccessat(AT_FDCWD, "perm", X_OK, AT_EACCESS) == -1
           && error_slot == EACCES);
    host_credentials[0] = 2000;
    host_credentials[1] = 2000;
    error_slot = 0;
    assert(faccessat(AT_FDCWD, "perm", R_OK, AT_EACCESS) == -1
           && error_slot == EACCES);
    assert(faccessat(AT_FDCWD, "perm", F_OK, AT_EACCESS) == 0);
    host_credentials[2] = 2000;
    host_credentials[3] = 2000;
    assert(faccessat(AT_FDCWD, "dangling", R_OK, AT_SYMLINK_NOFOLLOW) == 0);
    error_slot = 0;
    assert(access("", F_OK) == -1 && error_slot == ENOENT);
    for (int i = 0; i < 6; ++i) host_credentials[i] = 0;
    return 0;
}

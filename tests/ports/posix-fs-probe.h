#ifndef ORBITA_POSIX_FS_PROBE_H
#define ORBITA_POSIX_FS_PROBE_H
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <sys/select.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <sys/wait.h>
#include <sys/acl.h>
#include <sys/capability.h>
#include <sys/prctl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <arpa/inet.h>
#include <assert.h>
#include <fnmatch.h>
#include <glob.h>
#include <inttypes.h>
#include <langinfo.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include <threads.h>

static int posix_delayed_write(void *context) {
    const int fd = *(int *)context;
    thrd_yield();
    if (send(fd, "Q", 1, 0) != 1) return 1;
    thrd_yield();
    return write(fd, "RS", 2) == 2 ? 0 : 2;
}

static void *pthread_probe_worker(void *context) {
    int *counter = (int *)context;
    for (int i = 0; i < 1000; ++i) ++*counter;
    return context;
}

static pthread_once_t pthread_probe_once = PTHREAD_ONCE_INIT;
static int pthread_probe_once_count;

static void pthread_probe_initializer(void) {
    ++pthread_probe_once_count;
}

static int pthread_cancel_started;
static int pthread_cancel_cleanups;
static int pthread_cancel_disabled_ready;
static int pthread_cancel_release;
static pthread_mutex_t pthread_cond_mutex = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t pthread_cond_probe = PTHREAD_COND_INITIALIZER;
static int pthread_cond_waiting;
static int pthread_cond_result = -1;

static void pthread_cleanup_counter(void *argument) {
    ++*(int *)argument;
}

static void *pthread_cancel_worker(void *argument) {
    pthread_cleanup_push(pthread_cleanup_counter, argument);
    ++pthread_cancel_started;
    for (;;) {
        pthread_testcancel();
        thrd_yield();
    }
    pthread_cleanup_pop(0);
    return NULL;
}

static void *pthread_cancel_disabled_worker(void *argument) {
    pthread_cleanup_push(pthread_cleanup_counter, argument);
    int old_state = 0;
    if (pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, &old_state) != 0
        || old_state != PTHREAD_CANCEL_ENABLE) return (void *)1;
    ++pthread_cancel_disabled_ready;
    while (!pthread_cancel_release) thrd_yield();
    if (pthread_setcancelstate(PTHREAD_CANCEL_ENABLE, NULL) != 0) return (void *)2;
    pthread_testcancel();
    pthread_cleanup_pop(0);
    return NULL;
}

static void *pthread_cond_worker(void *argument) {
    (void)argument;
    pthread_mutex_lock(&pthread_cond_mutex);
    pthread_cond_waiting = 1;
    struct timespec deadline;
    clock_gettime(CLOCK_REALTIME, &deadline);
    deadline.tv_sec += 5;
    const int result = pthread_cond_timedwait(&pthread_cond_probe,
                                              &pthread_cond_mutex, &deadline);
    pthread_mutex_unlock(&pthread_cond_mutex);
    pthread_cond_result = result;
    return NULL;
}

static int pipe_probe_fd;
static int pipe_probe_read;
static char pipe_probe_data[8];

static void *pipe_probe_reader(void *argument) {
    (void)argument;
    pipe_probe_read = (int)read(pipe_probe_fd, pipe_probe_data, 4);
    return NULL;
}

static size_t build_wait_launch(unsigned char *packet, size_t capacity) {
    static const char name[] = "wait-child";
    static const char environment[] = "PWD=/\0";
    static const char cwd[] = "/";
    const size_t argv_length = sizeof name;
    const size_t env_length = sizeof environment - 1;
    const size_t total = 12 + argv_length + env_length + 1;
    if (total > capacity) return 0;
    packet[0] = (unsigned char)(argv_length & 0xff);
    packet[1] = (unsigned char)((argv_length >> 8) & 0xff);
    packet[2] = (unsigned char)((argv_length >> 16) & 0xff);
    packet[3] = (unsigned char)((argv_length >> 24) & 0xff);
    packet[4] = (unsigned char)(env_length & 0xff);
    packet[5] = (unsigned char)((env_length >> 8) & 0xff);
    packet[6] = (unsigned char)((env_length >> 16) & 0xff);
    packet[7] = (unsigned char)((env_length >> 24) & 0xff);
    packet[8] = 2;
    packet[9] = 2;
    packet[10] = 1;
    packet[11] = 0;
    memcpy(packet + 12, name, argv_length);
    memcpy(packet + 12 + argv_length, environment, env_length);
    memcpy(packet + 12 + argv_length + env_length, cwd, 1);
    return total;
}

static int signal_probe_counter;
static int signal_probe_last;
static int signal_probe_alarms;
static int signal_probe_wait_ready;
static int signal_probe_wait_signo;

static void signal_probe_alarm_handler(int signo) {
    (void)signo;
    ++signal_probe_alarms;
}

static void *signal_probe_waiter(void *argument) {
    (void)argument;
    sigset_t set;
    sigemptyset(&set);
    sigaddset(&set, SIGUSR2);
    sigprocmask(SIG_BLOCK, &set, NULL);
    ++signal_probe_wait_ready;
    int signo = 0;
    if (sigwait(&set, &signo) != 0) return (void *)1;
    signal_probe_wait_signo = signo;
    return NULL;
}

static void signal_probe_handler(int signo) {
    ++signal_probe_counter;
    signal_probe_last = signo;
}

/* Verify symbolic links, file resizing/flushing and *at adapters in the
 * guest. Returns zero or a group number. */
static int posix_fs_probe(void) {
#ifndef NDEBUG
    volatile int assert_guard = 1;
    assert(assert_guard == 1);
#endif
    static const char target[] = "/home/posix-target.bin";
    static const char symlink_path[] = "/home/posix-link";
    static const char payload[] = "abcdef";
    if (orb_fs_write(target, sizeof target - 1, payload, sizeof payload - 1) != ORB_FS_OK)
        return 1;
    unlink(symlink_path);
    if (symlink("posix-target.bin", symlink_path) != 0) return 2;
    char readback[64];
    ssize_t length = readlink(symlink_path, readback, sizeof readback);
    if (length != 16 || memcmp(readback, "posix-target.bin", 16) != 0) return 3;
    if (readlink(target, readback, sizeof readback) != -1 || errno != EINVAL) return 4;

    if (truncate(symlink_path, 3) != 0) return 5;
    /* Legacy ring 0 has path operations but no descriptor capabilities. */
    if (!orb_fd_available()) return 0;
    FILE *file = fopen(target, "rb");
    if (!file) return 6;
    char bytes[8] = {0};
    size_t got = fread(bytes, 1, sizeof bytes, file);
    fclose(file);
    if (got != 3 || memcmp(bytes, "abc", 3) != 0) return 7;
    if (truncate(symlink_path, 5) != 0) return 8;
    file = fopen(symlink_path, "rb");
    if (!file) return 9;
    memset(bytes, 0xff, sizeof bytes);
    got = fread(bytes, 1, sizeof bytes, file);
    fclose(file);
    if (got != 5 || memcmp(bytes, "abc\0\0", 5) != 0) return 10;

    const int64_t write_token = orb_fd_create(target, sizeof target - 1);
    if (write_token <= 0) return 11;
    if (ftruncate((int)write_token, 2) != 0) return 12;
    if (fsync((int)write_token) != 0 || fdatasync((int)write_token) != 0) return 13;
    struct stat token_info;
    if (fstat((int)write_token, &token_info) != 0 || token_info.st_size != 2
        || !S_ISREG(token_info.st_mode)) return 13;
    if (fchmod((int)write_token, 0600) != 0) return 13;
    if (close((int)write_token) != 0) return 14;
    const int64_t read_token = orb_fd_open_read(target, sizeof target - 1);
    if (read_token <= 0) return 15;
    if (ftruncate((int)read_token, 1) != -1 || errno != EBADF) return 16;
    close((int)read_token);

    struct stat info;
    if (fstatat(AT_FDCWD, target, &info, 0) != 0 || !S_ISREG(info.st_mode)) return 17;
    errno = 0;
    if (fstatat(4, target, &info, 0) != -1 || errno != EBADF) return 18;
    const int64_t empty_token = orb_fd_open_read(target, sizeof target - 1);
    if (empty_token <= 0) return 17;
    errno = 0;
    if (fstatat(AT_FDCWD, "", &info, 0) != -1 || errno != ENOENT) return 18;
    if (fstatat((int)empty_token, "", &info, AT_EMPTY_PATH) != 0
        || !S_ISREG(info.st_mode)) return 18;
    errno = 0;
    if (fstatat((int)empty_token, NULL, &info, AT_EMPTY_PATH) != -1
        || errno != EINVAL) return 18;
    errno = 0;
    if (fstatat(0, "", &info, AT_EMPTY_PATH) != -1 || errno != EBADF)
        return 18;
    errno = 0;
    if (fstatat(AT_FDCWD, target, &info, 0x8000) != -1 || errno != EINVAL)
        return 18;
    if (fchmodat((int)empty_token, "", 0600, AT_EMPTY_PATH) != 0) return 18;
    errno = 0;
    if (fchmodat((int)empty_token, "", 0600, 0) != -1 || errno != ENOENT)
        return 18;
    errno = 0;
    if (fchmodat(0, "", 0600, AT_EMPTY_PATH) != -1 || errno != EBADF)
        return 18;
    errno = 0;
    if (fchmodat(AT_FDCWD, target, 0600, 0x8000) != -1 || errno != EINVAL)
        return 18;
    if (fchmodat(AT_FDCWD, target, 0600, 0) != 0) return 18;
    errno = 0;
    if (fchmodat(AT_FDCWD, target, 0600, AT_SYMLINK_NOFOLLOW) != -1
        || errno != ENOTSUP) return 18;
    if (close((int)empty_token) != 0) return 18;
    if (fstatat(AT_FDCWD, target, &info, AT_SYMLINK_NOFOLLOW) != 0
        || !S_ISREG(info.st_mode)) return 19;
    if (lstat(symlink_path, &info) != 0 || !S_ISLNK(info.st_mode)) return 19;
    if (info.st_size != (off_t)(sizeof "posix-target.bin" - 1)) return 19;
    if (fstatat(AT_FDCWD, symlink_path, &info, AT_SYMLINK_NOFOLLOW) != 0
        || !S_ISLNK(info.st_mode)) return 19;
    if (info.st_size != (off_t)(sizeof "posix-target.bin" - 1)) return 19;
    if (fstatat(AT_FDCWD, symlink_path, &info, 0) != 0
        || !S_ISREG(info.st_mode)) return 19;
    if (faccessat(AT_FDCWD, target, F_OK, 0) != 0) return 20;
    if (mkdirat(AT_FDCWD, "/home/posix-at-dir", 0700) != 0) return 21;
    if (unlinkat(AT_FDCWD, "/home/posix-at-dir", AT_REMOVEDIR) != 0) return 22;
    if (renameat(AT_FDCWD, target, AT_FDCWD, "/home/posix-renamed.bin") != 0) return 23;
    unlink(symlink_path);
    if (symlinkat("posix-renamed.bin", AT_FDCWD, symlink_path) != 0) return 24;
    if (readlinkat(AT_FDCWD, symlink_path, readback, sizeof readback) != 17) return 25;
    if (unlink(symlink_path) != 0 || unlink("/home/posix-renamed.bin") != 0) return 26;

    static const char dangling_link[] = "/home/posix-dangling";
    static const char dangling_missing[] = "/home/posix-dangling-missing";
    unlink(dangling_link);
    if (symlink("posix-missing-target", dangling_link) != 0) return 224;
    if (lstat(dangling_link, &info) != 0 || !S_ISLNK(info.st_mode)) return 224;
    errno = 0;
    if (stat(dangling_link, &info) != -1 || errno != ENOENT) return 224;
    if (fstatat(AT_FDCWD, dangling_link, &info, AT_SYMLINK_NOFOLLOW) != 0
        || !S_ISLNK(info.st_mode)) return 224;
    errno = 0;
    if (fstatat(AT_FDCWD, dangling_link, &info, 0) != -1 || errno != ENOENT)
        return 224;
    if (faccessat(AT_FDCWD, dangling_link, F_OK, AT_SYMLINK_NOFOLLOW) != 0)
        return 224;
    errno = 0;
    if (faccessat(AT_FDCWD, dangling_link, F_OK, 0) != -1 || errno != ENOENT)
        return 224;
    if (faccessat(AT_FDCWD, dangling_link, F_OK,
                  AT_EACCESS | AT_SYMLINK_NOFOLLOW) != 0) return 224;
    errno = 0;
    if (faccessat(AT_FDCWD, dangling_link, F_OK, 0x8000) != -1
        || errno != EINVAL) return 224;
    errno = 0;
    if (faccessat(AT_FDCWD, dangling_link, 0x40, AT_SYMLINK_NOFOLLOW) != -1
        || errno != EINVAL) return 224;
    errno = 0;
    if (faccessat(AT_FDCWD, dangling_missing, F_OK, AT_SYMLINK_NOFOLLOW) != -1
        || errno != ENOENT) return 224;
    errno = 0;
    if (faccessat(4, dangling_link, F_OK, 0) != -1 || errno != EBADF)
        return 224;
    unlink(dangling_link);

    static const char opened_path[] = "/home/posix-open.bin";
    int descriptor = open(opened_path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (descriptor <= 0) return 27;
    if (write(descriptor, "xy", 2) != 2) return 27;
    if ((fcntl(descriptor, F_GETFL) & O_ACCMODE) != O_WRONLY) return 28;
    if (fcntl(descriptor, F_SETFD, FD_CLOEXEC) != 0
        || fcntl(descriptor, F_GETFD) != FD_CLOEXEC) return 28;
    struct pollfd ready = {.fd = descriptor, .events = POLLIN | POLLOUT, .revents = 0};
    if (poll(&ready, 1, 0) != 1
        || (ready.revents & (POLLIN | POLLOUT)) != (POLLIN | POLLOUT)) return 29;
    if (close(descriptor) != 0) return 29;
    descriptor = openat(AT_FDCWD, opened_path, O_RDONLY);
    if (descriptor <= 0) return 30;
    char first[2] = {0};
    if (read(descriptor, first, sizeof first) != 2 || memcmp(first, "xy", 2) != 0)
        return 30;
    if (close(descriptor) != 0 || unlink(opened_path) != 0) return 30;

    descriptor = open(opened_path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (descriptor <= 0 || write(descriptor, "AB", 2) != 2) return 31;
    if (close(descriptor) != 0) return 31;
    descriptor = open(opened_path, O_RDWR);
    if (descriptor <= 0) return 31;
    if (write(descriptor, "CD", 2) != 2 || lseek(descriptor, 0, SEEK_SET) != 0) return 31;
    char both[2] = {0};
    if (read(descriptor, both, 2) != 2 || memcmp(both, "CD", 2) != 0) return 31;
    if (close(descriptor) != 0) return 31;

    descriptor = open(opened_path, O_RDWR);
    if (descriptor <= 0) return 42;
    const int duplicate = fcntl(descriptor, F_DUPFD, 0);
    if (duplicate <= 0 || duplicate == descriptor || fcntl(duplicate, F_GETFD) != 0)
        return 42;
    if (lseek(descriptor, 0, SEEK_SET) != 0) return 42;
    char shared = 0;
    if (read(duplicate, &shared, 1) != 1 || shared != 'C') return 42;
    if (read(descriptor, &shared, 1) != 1 || shared != 'D') return 42;
    const int cloexec = fcntl(descriptor, F_DUPFD_CLOEXEC, 0);
    if (cloexec <= 0 || fcntl(cloexec, F_GETFD) != FD_CLOEXEC) return 42;
    if (fchown(descriptor, 77, 88) != 0) return 42;
    struct stat owner_info;
    if (fstat(descriptor, &owner_info) != 0
        || owner_info.st_uid != 77 || owner_info.st_gid != 88) return 42;
    if (close(duplicate) != 0 || close(cloexec) != 0 || close(descriptor) != 0)
        return 42;
    if (unlink(opened_path) != 0) return 42;

    static const char hard_source[] = "/home/posix-hard-src";
    static const char hard_target[] = "/home/posix-hard-dst";
    descriptor = open(hard_source, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (descriptor <= 0 || write(descriptor, "Q", 1) != 1 || close(descriptor) != 0)
        return 32;
    unlink(hard_target);
    if (link(hard_source, hard_target) != 0) return 32;
    descriptor = open(hard_target, O_WRONLY);
    if (descriptor <= 0 || write(descriptor, "R", 1) != 1 || close(descriptor) != 0)
        return 32;
    descriptor = open(hard_source, O_RDONLY);
    char linked = 0;
    if (descriptor <= 0 || read(descriptor, &linked, 1) != 1 || linked != 'R')
        return 32;
    close(descriptor);
    if (unlink(hard_source) != 0) return 32;
    descriptor = open(hard_target, O_RDONLY);
    if (descriptor <= 0 || close(descriptor) != 0) return 32;
    if (unlink(hard_target) != 0) return 32;

    unlink(opened_path);
    if (linkat(AT_FDCWD, opened_path, AT_FDCWD, "/home/posix-linkat", 0) != -1
        || errno != ENOENT) return 36;
    descriptor = open(opened_path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (descriptor <= 0 || close(descriptor) != 0) return 37;
    if (linkat(AT_FDCWD, opened_path, AT_FDCWD, "/home/posix-linkat", 0) != 0) return 38;
    if (unlink(opened_path) != 0 || unlink("/home/posix-linkat") != 0) return 39;
    if (fchmodat(AT_FDCWD, "/home", 0755, 0) != 0) return 40;
    if (fchownat(AT_FDCWD, "/home", 1234, 5678, 0) != 0) return 41;
    struct stat owned;
    if (stat("/home", &owned) != 0 || owned.st_uid != 1234 || owned.st_gid != 5678)
        return 41;
    if (fchownat(AT_FDCWD, "/home", (uid_t)-1, 4321, 0) != 0) return 41;
    if (stat("/home", &owned) != 0 || owned.st_uid != 1234 || owned.st_gid != 4321)
        return 41;
    static const char chown_target[] = "/home/posix-chown-target";
    static const char chown_link[] = "/home/posix-chown-link";
    static const char chown_link_text[] = "posix-chown-target";
    unlink(chown_link);
    unlink(chown_target);
    if (orb_fs_write(chown_target, sizeof chown_target - 1, "x", 1) != ORB_FS_OK)
        return 223;
    if (symlink(chown_link_text, chown_link) != 0) return 223;
    if (fchownat(AT_FDCWD, "/home/posix-chown-target", 111, 222, 0) != 0)
        return 223;
    if (fchownat(AT_FDCWD, "/home/posix-chown-link", 333, 444,
                 AT_SYMLINK_NOFOLLOW) != 0) return 223;
    if (stat("/home/posix-chown-link", &owned) != 0
        || owned.st_uid != 111 || owned.st_gid != 222) return 223;
    if (lchown("/home/posix-chown-link", 555, 666) != 0) return 223;
    if (stat("/home/posix-chown-link", &owned) != 0
        || owned.st_uid != 111 || owned.st_gid != 222) return 223;
    if (chown("/home/posix-chown-target", 777, 888) != 0) return 223;
    if (stat("/home/posix-chown-link", &owned) != 0
        || owned.st_uid != 777 || owned.st_gid != 888) return 223;
    errno = 0;
    if (lchown(NULL, 1, 2) != -1 || errno != EINVAL) return 223;
    errno = 0;
    if (fchownat(AT_FDCWD, "/home/posix-chown-link", 1, 2, 0x8000) != -1
        || errno != EINVAL) return 223;
    errno = 0;
    if (fchownat(AT_FDCWD, "/home/posix-chown-missing", 1, 2,
                 AT_SYMLINK_NOFOLLOW) != -1 || errno != ENOENT) return 223;
    if (unlink(chown_link) != 0 || unlink(chown_target) != 0) return 223;
    errno = 0;
    if (fchownat(AT_FDCWD, "/home/posix-chown-link", 1, 2,
                 AT_SYMLINK_NOFOLLOW) != -1 || errno != ENOENT) return 223;

    /* Socket descriptors use the high fd range, so poll/close/read/write work
     * through the same POSIX calls as regular files. */
    const int64_t udp = orb_socket_udp_bind(0x7f000001u, 48000);
    if (udp <= 0) return 43;
    if (orb_socket_udp_connect(udp, 0x7f000001u, 48000) != 0) return 43;
    struct pollfd socket_ready = {.fd = (int)udp, .events = POLLOUT, .revents = 0};
    if (poll(&socket_ready, 1, 0) != 1 || (socket_ready.revents & POLLOUT) == 0)
        return 43;
    if (write((int)udp, "P", 1) != 1) return 43;
    struct timeval zero_timeout = {0, 0};
    if (select(0, NULL, NULL, NULL, &zero_timeout) != 0) return 58;
    fd_set udp_write;
    FD_ZERO(&udp_write);
    FD_SET((int)udp, &udp_write);
    if (select((int)udp + 1, NULL, &udp_write, NULL, &zero_timeout) != 1
        || !FD_ISSET((int)udp, &udp_write)) return 58;
    int selectable = 0;
    for (int attempt = 0; attempt < 64 && !selectable; ++attempt) {
        fd_set udp_read;
        FD_ZERO(&udp_read);
        FD_SET((int)udp, &udp_read);
        if (select((int)udp + 1, &udp_read, NULL, NULL, &zero_timeout) == 1
            && FD_ISSET((int)udp, &udp_read)) selectable = 1;
    }
    if (!selectable) return 58;
    int readable = 0;
    for (int attempt = 0; attempt < 64 && !readable; ++attempt) {
        socket_ready.events = POLLIN;
        socket_ready.revents = 0;
        if (poll(&socket_ready, 1, 0) == 1 && (socket_ready.revents & POLLIN) != 0)
            readable = 1;
    }
    if (!readable) return 45;
    char received = 0;
    if (read((int)udp, &received, 1) != 1) return 46;
    if (received != 'P') return 47;
    if (close((int)udp) != 0) return 48;
    socket_ready.fd = (int)udp;
    socket_ready.events = POLLIN;
    socket_ready.revents = 0;
    if (poll(&socket_ready, 1, 0) != 1 || socket_ready.revents != POLLNVAL)
        return 49;

    const int64_t listener = orb_socket_listen(0x7f000001u, 48001);
    if (listener <= 0) return 50;
    const int64_t client = orb_socket_connect(0x7f000001u, 48001);
    if (client <= 0) return 50;
    int64_t child = 0;
    for (int attempt = 0; attempt < 64 && child <= 0; ++attempt) {
        struct pollfd listener_ready = {.fd = (int)listener, .events = POLLIN,
                                        .revents = 0};
        if (poll(&listener_ready, 1, 0) == 1 && (listener_ready.revents & POLLIN) != 0)
            child = orb_socket_accept(listener);
    }
    if (child <= 0) return 51;
    fd_set client_write;
    FD_ZERO(&client_write);
    FD_SET((int)client, &client_write);
    if (select((int)client + 1, NULL, &client_write, NULL, &zero_timeout) != 1
        || !FD_ISSET((int)client, &client_write)) return 58;
    if (write((int)client, "T", 1) != 1) return 52;
    int tcp_readable = 0;
    for (int attempt = 0; attempt < 64 && !tcp_readable; ++attempt) {
        fd_set child_read;
        FD_ZERO(&child_read);
        FD_SET((int)child, &child_read);
        if (select((int)child + 1, &child_read, NULL, NULL, &zero_timeout) == 1
            && FD_ISSET((int)child, &child_read)) tcp_readable = 1;
    }
    if (!tcp_readable) return 53;
    char tcp_byte = 0;
    if (read((int)child, &tcp_byte, 1) != 1 || tcp_byte != 'T') return 54;
    if (close((int)client) != 0) return 55;
    if (close((int)child) != 0) return 56;
    if (close((int)listener) != 0) return 57;

    /* POSIX socket facade: socket/bind/connect/listen/accept + sockaddr_in. */
    int posix_listener = socket(AF_INET, SOCK_STREAM, 0);
    if (posix_listener < 0) return 59;
    int hop_limit = 17;
    if (setsockopt(posix_listener, IPPROTO_IP, IP_TTL, &hop_limit, sizeof hop_limit)) return 86;
    int reuse_address = 1;
    if (setsockopt(posix_listener, SOL_SOCKET, SO_REUSEADDR, &reuse_address,
                   sizeof reuse_address) != 0) return 59;
    int reuse_readback = 0;
    socklen_t option_length = sizeof reuse_readback;
    if (getsockopt(posix_listener, SOL_SOCKET, SO_REUSEADDR, &reuse_readback,
                   &option_length) != 0
        || reuse_readback != 1 || option_length != sizeof reuse_readback)
        return 59;
    int socket_error = -1;
    option_length = sizeof socket_error;
    if (getsockopt(posix_listener, SOL_SOCKET, SO_ERROR, &socket_error,
                   &option_length) != 0
        || socket_error != 0 || option_length != sizeof socket_error)
        return 59;
    struct sockaddr_in posix_address;
    memset(&posix_address, 0, sizeof posix_address);
    posix_address.sin_family = AF_INET;
    posix_address.sin_port = htons(48003);
    posix_address.sin_addr.s_addr = inet_addr("127.0.0.1");
    if (bind(posix_listener, (struct sockaddr *)&posix_address,
             sizeof posix_address) != 0) return 59;
    if (listen(posix_listener, 4) != 0) return 59;
    if (fcntl(posix_listener, F_SETFL, O_NONBLOCK) != 0) return 76;
    errno = 0;
    if (accept(posix_listener, NULL, NULL) != -1 || errno != EAGAIN) return 76;
    if (fcntl(posix_listener, F_SETFL, 0) != 0) return 76;
    struct sockaddr_in local_name;
    socklen_t local_length = sizeof local_name;
    if (getsockname(posix_listener, (struct sockaddr *)&local_name,
                    &local_length) != 0
        || local_name.sin_family != AF_INET
        || ntohs(local_name.sin_port) != 48003) return 59;
    int posix_client = socket(AF_INET, SOCK_STREAM, 0);
    if (posix_client < 0) return 60;
    if (connect(posix_client, (struct sockaddr *)&posix_address,
                sizeof posix_address) != 0) return 60;
    int posix_child = -1;
    for (int attempt = 0; attempt < 64 && posix_child < 0; ++attempt) {
        struct pollfd listener_ready = {.fd = posix_listener, .events = POLLIN,
                                        .revents = 0};
        if (poll(&listener_ready, 1, 0) == 1
            && (listener_ready.revents & POLLIN) != 0) {
            struct sockaddr_in peer_name;
            socklen_t peer_length = sizeof peer_name;
            posix_child = accept(posix_listener, (struct sockaddr *)&peer_name,
                                 &peer_length);
            if (posix_child >= 0
                && (peer_name.sin_family != AF_INET
                    || ntohs(peer_name.sin_port) == 0)) return 61;
        }
    }
    if (posix_child < 0) return 61;
    socklen_t option_size = sizeof(int);
    int option_value = 0;
    if (getsockopt(posix_child, IPPROTO_IP, IP_TTL, &option_value, &option_size)
        || option_value != 17
        || getsockopt(posix_listener, SOL_SOCKET, SO_ACCEPTCONN, &option_value, &option_size)
        || option_value != 1
        || getsockopt(posix_child, SOL_SOCKET, SO_TYPE, &option_value, &option_size)
        || option_value != SOCK_STREAM
        || getsockopt(posix_child, SOL_SOCKET, SO_DOMAIN, &option_value, &option_size)
        || option_value != AF_INET
        || getsockopt(posix_child, SOL_SOCKET, SO_PROTOCOL, &option_value, &option_size)
        || option_value != IPPROTO_TCP) return 87;
    int old_flags = fcntl(posix_child, F_GETFL);
    if (old_flags != O_RDWR || fcntl(posix_child, F_SETFL, old_flags | O_NONBLOCK) != 0)
        return 75;
    if ((fcntl(posix_child, F_GETFL) & O_NONBLOCK) == 0) return 75;
    char posix_byte = 0;
    errno = 0;
    if (read(posix_child, &posix_byte, 1) != -1 || errno != EAGAIN)
        return 75;
    if (fcntl(posix_child, F_SETFL, 0) != 0) return 75;
    if (read(posix_child, NULL, 0) != 0) return 75;
    if (recv(posix_child, &posix_byte, 1, MSG_DONTWAIT) != -1 || errno != EAGAIN)
        return 76;
    char snapshot[514], original[514];
    int probe_setting = 1;
    if (setsockopt(posix_client, IPPROTO_TCP, TCP_KEEPIDLE, &probe_setting, sizeof(int))
        || setsockopt(posix_client, IPPROTO_TCP, TCP_KEEPINTVL, &probe_setting, sizeof(int))
        || setsockopt(posix_client, IPPROTO_TCP, TCP_KEEPCNT, &probe_setting, sizeof(int))
        || setsockopt(posix_client, SOL_SOCKET, SO_KEEPALIVE, &probe_setting, sizeof(int))
        || getsockopt(posix_client, SOL_SOCKET, SO_KEEPALIVE, &option_value, &option_size)
        || option_value != 1) return 90;
    /* Cross two probe deadlines without introducing application data. */
    struct pollfd idle_stream = { posix_client, POLLIN, 0 };
    if (poll(&idle_stream, 1, 2100) != 0) return 91;
    int window = 3;
    if (setsockopt(posix_client, IPPROTO_TCP, TCP_NODELAY, &probe_setting, sizeof(int))
        || getsockopt(posix_client, IPPROTO_TCP, TCP_NODELAY, &option_value, &option_size)
        || option_value != 1
        || setsockopt(posix_child, SOL_SOCKET, SO_RCVBUF, &window, sizeof window)
        || send(posix_client, "more", 4, 0) != 3
        || send(posix_client, "e", 1, MSG_DONTWAIT) != -1 || errno != EAGAIN
        || recv(posix_child, snapshot, 3, MSG_WAITALL) != 3 || memcmp(snapshot, "mor", 3)
        || send(posix_client, "e", 1, 0) != 1
        || recv(posix_child, snapshot, 1, 0) != 1 || snapshot[0] != 'e') return 95;
    window = 8192;
    if (setsockopt(posix_child, SOL_SOCKET, SO_RCVBUF, &window, sizeof window)) return 96;
    struct linger graceful = { 1, 1 };
    if (setsockopt(posix_child, SOL_SOCKET, SO_LINGER, &graceful, sizeof graceful)) return 97;
    int send_limit = 2;
    if (setsockopt(posix_client, SOL_SOCKET, SO_SNDBUF, &send_limit, sizeof send_limit)
        || send(posix_client, "buf", 3, 0) != 2
        || recv(posix_child, snapshot, 2, MSG_WAITALL) != 2 || memcmp(snapshot, "bu", 2)) return 88;
    send_limit = 65535;
    if (setsockopt(posix_client, SOL_SOCKET, SO_SNDBUF, &send_limit, sizeof send_limit)) return 89;
    memset(original, 'x', sizeof original);
    original[512] = 'y';
    original[513] = 'z';
    if (send(posix_client, original, 512, 0) != 512
        || recv(posix_child, snapshot, 514, MSG_WAITALL | MSG_PEEK | MSG_DONTWAIT) != 512
        || send(posix_client, original + 512, 2, 0) != 2
        || recv(posix_child, snapshot, 514, MSG_WAITALL | MSG_PEEK) != 514
        || memcmp(snapshot, original, 514) != 0
        || recv(posix_child, snapshot, 514, MSG_WAITALL) != 514
        || memcmp(snapshot, original, 514) != 0) return 79;
    struct pollfd priority = { posix_child, POLLPRI, 0 };
    if (send(posix_client, "ab!", 3, MSG_OOB) != 3
        || poll(&priority, 1, 0) != 1 || priority.revents != POLLPRI
        || recv(posix_child, snapshot, 3, MSG_OOB | MSG_PEEK) != 1 || snapshot[0] != '!'
        || recv(posix_child, snapshot, 3, MSG_OOB) != 1 || snapshot[0] != '!'
        || poll(&priority, 1, 0) != 0
        || recv(posix_child, snapshot, 3, 0) != 2 || memcmp(snapshot, "ab", 2)) return 80;
    if (send(posix_client, ".", 1, 0) != 1
        || recv(posix_child, snapshot, 1, 0) != 1 || snapshot[0] != '.') return 81;
    int inline_mode = 1;
    if (setsockopt(posix_child, SOL_SOCKET, SO_OOBINLINE, &inline_mode, sizeof inline_mode)
        || send(posix_client, "?", 1, MSG_OOB) != 1
        || recv(posix_child, snapshot, 1, MSG_OOB) != -1 || errno != EINVAL
        || recv(posix_child, snapshot, 1, 0) != 1 || snapshot[0] != '?') return 82;
    struct timeval timeout_recv = { 0, 2000 };
    if (setsockopt(posix_child, SOL_SOCKET, SO_RCVTIMEO, &timeout_recv, sizeof timeout_recv)
        || recv(posix_child, snapshot, 1, 0) != -1 || errno != EAGAIN
        || send(posix_client, "s", 1, 0) != 1
        || recv(posix_child, snapshot, 2, MSG_PEEK | MSG_WAITALL) != 1 || snapshot[0] != 's'
        || recv(posix_child, snapshot, 2, MSG_WAITALL) != 1 || snapshot[0] != 's') return 84;
    timeout_recv.tv_usec = 0;
    if (setsockopt(posix_child, SOL_SOCKET, SO_RCVTIMEO, &timeout_recv, sizeof timeout_recv)) return 85;
    thrd_t writer;
    if (thrd_create(&writer, posix_delayed_write, &posix_client) != thrd_success)
        return 62;
    const ssize_t first_count = read(posix_child, &posix_byte, 1);
    int writer_result = -1;
    if (thrd_join(writer, &writer_result) != thrd_success || writer_result != 0)
        return 62;
    if (first_count != 1 || posix_byte != 'Q') return 64;
    if (send(posix_client, "T", 1, 0) != 1) return 76;
    if (shutdown(posix_client, SHUT_WR) != 0) return 65;
    char tail[4];
    if (recv(posix_child, tail, sizeof tail, MSG_WAITALL | MSG_PEEK) != 3
        || memcmp(tail, "RST", 3) != 0) return 83;
    if (recv(posix_child, tail, sizeof tail, MSG_WAITALL) != 3
        || memcmp(tail, "RST", 3) != 0) return 77;
    int abort_client = socket(AF_INET, SOCK_STREAM, 0);
    if (abort_client < 0 || connect(abort_client, (struct sockaddr *)&posix_address, sizeof posix_address))
        return 98;
    int abort_peer = accept(posix_listener, NULL, NULL);
    struct linger immediate_reset = { 1, 0 };
    if (abort_peer < 0
        || setsockopt(abort_client, SOL_SOCKET, SO_LINGER, &immediate_reset, sizeof immediate_reset)
        || close(abort_client) || recv(abort_peer, snapshot, 1, MSG_DONTWAIT) != -1
        || errno != ECONNRESET || close(abort_peer)) return 99;
    if (fcntl(posix_listener, F_SETFL, O_NONBLOCK) != 0) return 78;
    if (close(posix_child) != 0 || close(posix_client) != 0
        || close(posix_listener) != 0) return 66;

    int posix_udp = socket(AF_INET, SOCK_DGRAM, 0);
    if (posix_udp < 0) return 67;
    if (fcntl(posix_udp, F_GETFL) != O_RDWR) return 78;
    struct sockaddr_in posix_udp_address;
    memset(&posix_udp_address, 0, sizeof posix_udp_address);
    posix_udp_address.sin_family = AF_INET;
    posix_udp_address.sin_port = htons(48002);
    posix_udp_address.sin_addr.s_addr = inet_addr("127.0.0.1");
    if (bind(posix_udp, (struct sockaddr *)&posix_udp_address,
             sizeof posix_udp_address) != 0) return 67;
    if (fcntl(posix_udp, F_SETFL, O_NONBLOCK) != 0) return 75;
    errno = 0;
    char nonblocking_byte = 0;
    if (read(posix_udp, &nonblocking_byte, 1) != -1 || errno != EAGAIN)
        return 75;
    if (fcntl(posix_udp, F_SETFL, 0) != 0) return 75;
    if (sendto(posix_udp, "S", 1, 0,
               (struct sockaddr *)&posix_udp_address,
               sizeof posix_udp_address) != 1) return 70;
    int udp_packet_ready = 0;
    for (int attempt = 0; attempt < 64 && !udp_packet_ready; ++attempt) {
        struct pollfd udp_ready = {.fd = posix_udp, .events = POLLIN,
                                   .revents = 0};
        if (poll(&udp_ready, 1, 0) == 1
            && (udp_ready.revents & POLLIN) != 0) udp_packet_ready = 1;
    }
    if (!udp_packet_ready) return 71;
    struct sockaddr_in source;
    socklen_t source_length = sizeof source;
    char udp_byte = 0;
    if (recvfrom(posix_udp, &udp_byte, 1, 0, (struct sockaddr *)&source,
                 &source_length) != 1 || udp_byte != 'S') return 72;
    if (source.sin_family != AF_INET || ntohs(source.sin_port) != 48002
        || strcmp(inet_ntoa(source.sin_addr), "127.0.0.1") != 0) return 72;
    if (sendto(posix_udp, "P", 1, 0,
               (struct sockaddr *)&posix_udp_address,
               sizeof posix_udp_address) != 1) return 73;
    udp_packet_ready = 0;
    for (int attempt = 0; attempt < 64 && !udp_packet_ready; ++attempt) {
        struct pollfd udp_ready = {.fd = posix_udp, .events = POLLIN,
                                   .revents = 0};
        if (poll(&udp_ready, 1, 0) == 1
            && (udp_ready.revents & POLLIN) != 0) udp_packet_ready = 1;
    }
    if (!udp_packet_ready) return 74;
    if (recvfrom(posix_udp, &udp_byte, 1, MSG_PEEK, NULL, NULL) != 1
        || udp_byte != 'P') return 74;
    if (recvfrom(posix_udp, &udp_byte, 1, 0, NULL, NULL) != 1
        || udp_byte != 'P') return 74;
    if (connect(posix_udp, (struct sockaddr *)&posix_udp_address,
                sizeof posix_udp_address) != 0) return 67;
    if (send(posix_udp, "R", 1, 0) != 1) return 67;
    int posix_udp_ready = 0;
    for (int attempt = 0; attempt < 64 && !posix_udp_ready; ++attempt) {
        struct pollfd udp_ready = {.fd = posix_udp, .events = POLLIN,
                                   .revents = 0};
        if (poll(&udp_ready, 1, 0) == 1
            && (udp_ready.revents & POLLIN) != 0) posix_udp_ready = 1;
    }
    if (!posix_udp_ready) return 68;
    if (recv(posix_udp, &udp_byte, 1, 0) != 1 || udp_byte != 'R') return 68;
    if (close(posix_udp) != 0) return 69;
    /* The WHPX runner supplies a delayed UDP peer. Other profiles may
     * omit the peer and consequently do not emit this additional marker. */
    int irq_fd = socket(AF_INET, SOCK_DGRAM, 0);
    struct sockaddr_in local_irq = posix_udp_address;
    local_irq.sin_addr.s_addr = INADDR_ANY;
    local_irq.sin_port = htons(48003);
    struct sockaddr_in remote_irq = local_irq;
    remote_irq.sin_addr.s_addr = inet_addr("10.0.2.2");
    remote_irq.sin_port = htons(47322);
    struct timeval irq_timeout = { 2, 0 };
    if (irq_fd < 0 || bind(irq_fd, (struct sockaddr *)&local_irq, sizeof local_irq)
        || setsockopt(irq_fd, SOL_SOCKET, SO_RCVTIMEO, &irq_timeout, sizeof irq_timeout)) return 92;
    if (sendto(irq_fd, "orbita-rx", 9, 0, (struct sockaddr *)&remote_irq, sizeof remote_irq) == 9
        && recv(irq_fd, snapshot, 16, 0) == 9 && !memcmp(snapshot, "irq-awake", 9)) {
        static const char woke[] = "posix sockets: delayed UDP reply received";
        if (orb_stdout_ascii(woke, sizeof woke - 1)) return 93;
    }
    if (close(irq_fd)) return 94;
    static const char marker[] = "posix sockets: blocking read, EAGAIN, MSG_OOB and MSG_WAITALL+PEEK passed";
    if (orb_stdout_ascii(marker, sizeof marker - 1) != 0) return 79;

    /* IPv6 TCP loopback through AF_INET6 and sockaddr_in6. */
    int listener6 = socket(AF_INET6, SOCK_STREAM, 0);
    if (listener6 < 0) return 110;
    struct in6_addr loopback6 = IN6ADDR_LOOPBACK_INIT;
    unsigned char parsed6[16];
    char text6[64];
    if (inet_pton(AF_INET6, "::1", parsed6) != 1
        || memcmp(parsed6, loopback6.s6_addr, 16) != 0) return 125;
    if (inet_ntop(AF_INET6, parsed6, text6, sizeof text6) == NULL
        || strcmp(text6, "::1") != 0) return 125;
    struct sockaddr_in6 address6;
    memset(&address6, 0, sizeof address6);
    address6.sin6_family = AF_INET6;
    address6.sin6_port = htons(48004);
    memcpy(address6.sin6_addr.s6_addr, parsed6, 16);
    int reuse6 = 1;
    if (setsockopt(listener6, SOL_SOCKET, SO_REUSEADDR, &reuse6,
                   sizeof reuse6) != 0) return 126;
    int option6 = 0;
    socklen_t option6_length = sizeof option6;
    if (getsockopt(listener6, SOL_SOCKET, SO_DOMAIN, &option6,
                   &option6_length) != 0 || option6 != AF_INET6) return 126;
    option6_length = sizeof option6;
    if (getsockopt(listener6, SOL_SOCKET, SO_TYPE, &option6,
                   &option6_length) != 0 || option6 != SOCK_STREAM) return 126;
    option6_length = sizeof option6;
    if (getsockopt(listener6, SOL_SOCKET, SO_PROTOCOL, &option6,
                   &option6_length) != 0 || option6 != IPPROTO_TCP) return 126;
    option6_length = sizeof option6;
    if (getsockopt(listener6, SOL_SOCKET, SO_REUSEADDR, &option6,
                   &option6_length) != 0 || option6 != 1) return 126;
    struct timeval recv6 = {1, 250000};
    if (setsockopt(listener6, SOL_SOCKET, SO_RCVTIMEO, &recv6,
                   sizeof recv6) != 0) return 126;
    struct timeval read6;
    socklen_t read6_length = sizeof read6;
    if (getsockopt(listener6, SOL_SOCKET, SO_RCVTIMEO, &read6,
                   &read6_length) != 0
        || read6.tv_sec != 1 || read6.tv_usec != 250000) return 126;
    if (bind(listener6, (struct sockaddr *)&address6, sizeof address6) != 0
        || listen(listener6, 4) != 0) return 111;
    struct sockaddr_in6 local6;
    socklen_t local6_length = sizeof local6;
    if (getsockname(listener6, (struct sockaddr *)&local6, &local6_length) != 0
        || local6.sin6_family != AF_INET6 || ntohs(local6.sin6_port) != 48004)
        return 111;
    int client6 = socket(AF_INET6, SOCK_STREAM, 0);
    if (client6 < 0 || connect(client6, (struct sockaddr *)&address6,
                               sizeof address6) != 0) return 112;
    int accepted6 = -1;
    for (int attempt = 0; attempt < 64 && accepted6 < 0; ++attempt) {
        struct pollfd ready6 = {.fd = listener6, .events = POLLIN, .revents = 0};
        if (poll(&ready6, 1, 0) == 1 && (ready6.revents & POLLIN) != 0) {
            struct sockaddr_in6 peer6;
            socklen_t peer6_length = sizeof peer6;
            accepted6 = accept(listener6, (struct sockaddr *)&peer6,
                               &peer6_length);
            if (accepted6 >= 0 && ntohs(peer6.sin6_port) == 0) return 113;
        }
    }
    if (accepted6 < 0) return 113;
    if (write(client6, "6", 1) != 1) return 114;
    int ready6 = 0;
    for (int attempt = 0; attempt < 64 && !ready6; ++attempt) {
        struct pollfd child6 = {.fd = accepted6, .events = POLLIN, .revents = 0};
        if (poll(&child6, 1, 0) == 1 && (child6.revents & POLLIN) != 0)
            ready6 = 1;
    }
    if (!ready6) return 115;
    char byte6 = 0;
    if (read(accepted6, &byte6, 1) != 1 || byte6 != '6') return 116;
    if (shutdown(client6, SHUT_WR) != 0) return 117;
    if (close(accepted6) != 0 || close(client6) != 0 || close(listener6) != 0)
        return 118;

    int datagram6 = socket(AF_INET6, SOCK_DGRAM, 0);
    if (datagram6 < 0) return 119;
    struct sockaddr_in6 udp6_address;
    memset(&udp6_address, 0, sizeof udp6_address);
    udp6_address.sin6_family = AF_INET6;
    udp6_address.sin6_port = htons(48005);
    udp6_address.sin6_addr = loopback6;
    if (bind(datagram6, (struct sockaddr *)&udp6_address,
             sizeof udp6_address) != 0) return 120;
    if (sendto(datagram6, "V", 1, 0, (struct sockaddr *)&udp6_address,
               sizeof udp6_address) != 1) return 120;
    int udp6_ready = 0;
    for (int attempt = 0; attempt < 64 && !udp6_ready; ++attempt) {
        struct pollfd ready6 = {.fd = datagram6, .events = POLLIN, .revents = 0};
        if (poll(&ready6, 1, 0) == 1 && (ready6.revents & POLLIN) != 0)
            udp6_ready = 1;
    }
    if (!udp6_ready) return 121;
    struct sockaddr_in6 source6;
    socklen_t source6_length = sizeof source6;
    char udp6_byte = 0;
    if (recvfrom(datagram6, &udp6_byte, 1, 0,
                 (struct sockaddr *)&source6, &source6_length) != 1
        || udp6_byte != 'V') return 122;
    if (source6.sin6_family != AF_INET6 || ntohs(source6.sin6_port) != 48005)
        return 122;
    if (connect(datagram6, (struct sockaddr *)&udp6_address,
                sizeof udp6_address) != 0) return 123;
    if (send(datagram6, "W", 1, 0) != 1) return 123;
    udp6_ready = 0;
    for (int attempt = 0; attempt < 64 && !udp6_ready; ++attempt) {
        struct pollfd ready6 = {.fd = datagram6, .events = POLLIN, .revents = 0};
        if (poll(&ready6, 1, 0) == 1 && (ready6.revents & POLLIN) != 0)
            udp6_ready = 1;
    }
    if (!udp6_ready) return 124;
    if (recv(datagram6, &udp6_byte, 1, 0) != 1 || udp6_byte != 'W')
        return 124;
    if (close(datagram6) != 0) return 125;

    /* Permission bits and effective identity. The autorun fixture is root. */
    if (getuid() != 0 || getgid() != 0) return 95;
    unlink("/home/perm-own");
    unlink("/home/perm-root");
    unlink("/home/perm-group");
    unlink("/home/perm-private/file");
    rmdir("/home/perm-private");
    unlink("/home/perm-home/file");
    rmdir("/home/perm-home");
    unlink("/home/perm-rootdir/file");
    unlink("/home/perm-rootdir/new");
    rmdir("/home/perm-rootdir");

    descriptor = open("/home/perm-own", O_WRONLY | O_CREAT | O_TRUNC, 0400);
    if (descriptor <= 0 || close(descriptor) != 0) return 95;
    if (fchownat(AT_FDCWD, "/home/perm-own", 1234, 1234, 0) != 0
        || fchmodat(AT_FDCWD, "/home/perm-own", 0400, 0) != 0) return 95;
    descriptor = open("/home/perm-root", O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (descriptor <= 0 || close(descriptor) != 0) return 95;
    if (fchmodat(AT_FDCWD, "/home/perm-root", 0600, 0) != 0) return 95;
    descriptor = open("/home/perm-group", O_WRONLY | O_CREAT | O_TRUNC, 0640);
    if (descriptor <= 0 || close(descriptor) != 0) return 95;
    if (fchownat(AT_FDCWD, "/home/perm-group", 0, 1234, 0) != 0
        || fchmodat(AT_FDCWD, "/home/perm-group", 0640, 0) != 0) return 95;
    if (mkdir("/home/perm-private", 0700) != 0
        || fchmodat(AT_FDCWD, "/home/perm-private", 0700, 0) != 0) return 96;
    descriptor = open("/home/perm-private/file", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (descriptor <= 0 || close(descriptor) != 0) return 96;
    if (mkdir("/home/perm-home", 0700) != 0
        || fchmodat(AT_FDCWD, "/home/perm-home", 0700, 0) != 0) return 96;
    if (fchownat(AT_FDCWD, "/home/perm-home", 1234, 1234, 0) != 0) return 96;
    descriptor = open("/home/perm-home/file", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (descriptor <= 0 || close(descriptor) != 0) return 96;
    if (fchownat(AT_FDCWD, "/home/perm-home/file", 1234, 1234, 0) != 0
        || fchmodat(AT_FDCWD, "/home/perm-home/file", 0644, 0) != 0) return 96;
    if (mkdir("/home/perm-rootdir", 0755) != 0
        || fchmodat(AT_FDCWD, "/home/perm-rootdir", 0755, 0) != 0) return 97;
    descriptor = open("/home/perm-rootdir/file", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (descriptor <= 0 || close(descriptor) != 0) return 97;
    unlink("/home/perm-link-abs");
    unlink("/home/perm-link-rel");
    unlink("/home/perm-link-dir");
    unlink("/home/perm-link-home");
    if (symlink("/home/perm-root", "/home/perm-link-abs") != 0
        || symlink("perm-root", "/home/perm-link-rel") != 0
        || symlink("/home/perm-private", "/home/perm-link-dir") != 0
        || symlink("/home/perm-home/file", "/home/perm-link-home") != 0)
        return 97;

    if (setegid(1234) != 0 || seteuid(1234) != 0) return 98;
    if (geteuid() != 1234 || getegid() != 1234) return 98;
    descriptor = open("/home/perm-own", O_RDONLY);
    if (descriptor <= 0) return 99;
    close(descriptor);
    errno = 0;
    if (open("/home/perm-own", O_WRONLY) != -1 || errno != EACCES) return 100;
    errno = 0;
    if (open("/home/perm-root", O_RDONLY) != -1 || errno != EACCES) return 101;
    errno = 0;
    if (open("/home/perm-private/file", O_RDONLY) != -1
        || errno != EACCES) return 102;
    descriptor = open("/home/perm-home/file", O_RDONLY);
    if (descriptor <= 0) return 103;
    close(descriptor);
    descriptor = open("/home/perm-group", O_RDONLY);
    if (descriptor <= 0) return 104;
    close(descriptor);
    errno = 0;
    if (open("/home/perm-group", O_WRONLY) != -1 || errno != EACCES) return 104;
    errno = 0;
    if (open("/home/perm-rootdir/new", O_WRONLY | O_CREAT | O_TRUNC, 0644) != -1
        || errno != EACCES) return 105;
    errno = 0;
    if (mkdir("/home/perm-rootdir/sub", 0700) != -1 || errno != EACCES)
        return 105;
    errno = 0;
    if (unlink("/home/perm-rootdir/file") != -1 || errno != EACCES) return 106;
    errno = 0;
    if (chmod("/home/perm-root", 0777) != -1 || errno != EACCES) return 107;
    errno = 0;
    if (fchownat(AT_FDCWD, "/home/perm-root", 0, 0, 0) != -1
        || errno != EACCES) return 108;
    errno = 0;
    if (open("/home/perm-link-abs", O_RDONLY) != -1 || errno != EACCES)
        return 130;
    errno = 0;
    if (open("/home/perm-link-rel", O_RDONLY) != -1 || errno != EACCES)
        return 130;
    errno = 0;
    if (open("/home/perm-link-dir/file", O_RDONLY) != -1
        || errno != EACCES) return 131;
    descriptor = open("/home/perm-link-home", O_RDONLY);
    if (descriptor <= 0) return 132;
    close(descriptor);

    /* access uses real ids; AT_EACCESS uses effective ids. */
    if (access("/home/perm-root", R_OK) != 0) return 225;
    if (faccessat(AT_FDCWD, "/home/perm-root", R_OK, 0) != 0) return 225;
    errno = 0;
    if (faccessat(AT_FDCWD, "/home/perm-root", R_OK, AT_EACCESS) != -1
        || errno != EACCES) return 225;
    if (faccessat(AT_FDCWD, "/home/perm-own", R_OK, AT_EACCESS) != 0)
        return 225;
    errno = 0;
    if (faccessat(AT_FDCWD, "/home/perm-own", W_OK, AT_EACCESS) != -1
        || errno != EACCES) return 225;
    errno = 0;
    if (faccessat(AT_FDCWD, "/home/perm-own", X_OK, AT_EACCESS) != -1
        || errno != EACCES) return 225;
    if (faccessat(AT_FDCWD, "/home/perm-group", R_OK, AT_EACCESS) != 0)
        return 225;
    errno = 0;
    if (faccessat(AT_FDCWD, "/home/perm-group", W_OK, AT_EACCESS) != -1
        || errno != EACCES) return 225;
    if (access("/home/perm-group", R_OK) != 0) return 225;
    errno = 0;
    if (access("", F_OK) != -1 || errno != ENOENT) return 225;

    if (seteuid(0) != 0 || setegid(0) != 0) return 109;
    if (geteuid() != 0 || getegid() != 0) return 109;
    unlink("/home/perm-own");
    unlink("/home/perm-root");
    unlink("/home/perm-group");
    unlink("/home/perm-private/file");
    rmdir("/home/perm-private");
    unlink("/home/perm-home/file");
    rmdir("/home/perm-home");
    unlink("/home/perm-rootdir/file");
    rmdir("/home/perm-rootdir");
    unlink("/home/perm-link-abs");
    unlink("/home/perm-link-rel");
    unlink("/home/perm-link-dir");
    unlink("/home/perm-link-home");

    unlink("/home/acl-file");
    descriptor = open("/home/acl-file", O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (descriptor <= 0 || close(descriptor) != 0) return 133;
    acl_t acl = acl_init(5);
    acl_entry_t entry;
    if (acl == NULL) return 133;
    if (acl_create_entry(&acl, &entry) != 0
        || acl_set_tag_type(entry, ACL_USER_OBJ) != 0) return 134;
    acl_permset_t permset;
    if (acl_get_permset(entry, &permset) != 0
        || acl_add_perm(permset, ACL_READ) != 0
        || acl_add_perm(permset, ACL_WRITE) != 0) return 134;
    if (acl_create_entry(&acl, &entry) != 0
        || acl_set_tag_type(entry, ACL_USER) != 0) return 134;
    const uint32_t named_uid = 1234;
    if (acl_set_qualifier(entry, &named_uid) != 0
        || acl_get_permset(entry, &permset) != 0
        || acl_add_perm(permset, ACL_READ) != 0) return 134;
    if (acl_create_entry(&acl, &entry) != 0
        || acl_set_tag_type(entry, ACL_GROUP_OBJ) != 0) return 134;
    if (acl_create_entry(&acl, &entry) != 0
        || acl_set_tag_type(entry, ACL_MASK) != 0
        || acl_get_permset(entry, &permset) != 0
        || acl_add_perm(permset, ACL_READ) != 0) return 134;
    if (acl_create_entry(&acl, &entry) != 0
        || acl_set_tag_type(entry, ACL_OTHER) != 0) return 134;
    if (acl_set_file("/home/acl-file", ACL_TYPE_ACCESS, acl) != 0)
        return 135;
    acl_free(acl);
    acl = acl_get_file("/home/acl-file", ACL_TYPE_ACCESS);
    if (acl == NULL) return 135;
    int acl_entries = 0;
    while (acl_get_entry(acl, acl_entries == 0 ? ACL_FIRST_ENTRY
                                               : ACL_NEXT_ENTRY, &entry) == 1)
        ++acl_entries;
    if (acl_entries != 5) return 135;
    acl_free(acl);

    if (setegid(1234) != 0 || seteuid(1234) != 0) return 136;
    descriptor = open("/home/acl-file", O_RDONLY);
    if (descriptor <= 0) return 137;
    close(descriptor);
    errno = 0;
    if (open("/home/acl-file", O_WRONLY) != -1 || errno != EACCES)
        return 137;
    errno = 0;
    if (faccessat(AT_FDCWD, "/home/acl-file", W_OK, AT_EACCESS) != -1
        || errno != EACCES) return 137;
    errno = 0;
    if (faccessat(AT_FDCWD, "/home/acl-file", X_OK, AT_EACCESS) != -1
        || errno != EACCES) return 137;
    if (faccessat(AT_FDCWD, "/home/acl-file", R_OK, AT_EACCESS) != 0)
        return 137;
    if (access("/home/acl-file", R_OK) != 0) return 137;
    if (seteuid(0) != 0 || setegid(0) != 0) return 138;
    acl_t empty = acl_init(3);
    if (empty == NULL) return 139;
    acl_entry_t base_entry;
    acl_permset_t base_perms;
    if (acl_create_entry(&empty, &base_entry) != 0
        || acl_set_tag_type(base_entry, ACL_USER_OBJ) != 0
        || acl_get_permset(base_entry, &base_perms) != 0
        || acl_add_perm(base_perms, ACL_READ) != 0
        || acl_add_perm(base_perms, ACL_WRITE) != 0) return 139;
    if (acl_create_entry(&empty, &base_entry) != 0
        || acl_set_tag_type(base_entry, ACL_GROUP_OBJ) != 0) return 139;
    if (acl_create_entry(&empty, &base_entry) != 0
        || acl_set_tag_type(base_entry, ACL_OTHER) != 0) return 139;
    if (acl_set_file("/home/acl-file", ACL_TYPE_ACCESS, empty) != 0)
        return 139;
    acl_free(empty);
    if (setegid(1234) != 0 || seteuid(1234) != 0) return 140;
    errno = 0;
    if (open("/home/acl-file", O_RDONLY) != -1 || errno != EACCES)
        return 140;
    if (seteuid(0) != 0 || setegid(0) != 0) return 140;
    unlink("/home/acl-file");

    unlink("/home/acl-dir/inherited");
    rmdir("/home/acl-dir");
    if (mkdir("/home/acl-dir", 0755) != 0
        || fchmodat(AT_FDCWD, "/home/acl-dir", 0755, 0) != 0) return 144;
    acl_t default_acl = acl_init(5);
    if (default_acl == NULL) return 144;
    acl_entry_t default_entry;
    if (acl_create_entry(&default_acl, &default_entry) != 0
        || acl_set_tag_type(default_entry, ACL_USER_OBJ) != 0) return 144;
    acl_permset_t default_perms;
    if (acl_get_permset(default_entry, &default_perms) != 0
        || acl_add_perm(default_perms, ACL_READ) != 0
        || acl_add_perm(default_perms, ACL_WRITE) != 0
        || acl_add_perm(default_perms, ACL_EXECUTE) != 0) return 144;
    if (acl_create_entry(&default_acl, &default_entry) != 0
        || acl_set_tag_type(default_entry, ACL_USER) != 0) return 144;
    const uint32_t default_uid = 1234;
    if (acl_set_qualifier(default_entry, &default_uid) != 0
        || acl_get_permset(default_entry, &default_perms) != 0
        || acl_add_perm(default_perms, ACL_READ) != 0
        || acl_add_perm(default_perms, ACL_EXECUTE) != 0) return 144;
    if (acl_create_entry(&default_acl, &default_entry) != 0
        || acl_set_tag_type(default_entry, ACL_GROUP_OBJ) != 0) return 144;
    if (acl_create_entry(&default_acl, &default_entry) != 0
        || acl_set_tag_type(default_entry, ACL_MASK) != 0
        || acl_get_permset(default_entry, &default_perms) != 0
        || acl_add_perm(default_perms, ACL_READ) != 0
        || acl_add_perm(default_perms, ACL_EXECUTE) != 0) return 144;
    if (acl_create_entry(&default_acl, &default_entry) != 0
        || acl_set_tag_type(default_entry, ACL_OTHER) != 0) return 144;
    if (acl_set_file("/home/acl-dir", ACL_TYPE_DEFAULT, default_acl) != 0)
        return 145;
    acl_free(default_acl);
    descriptor = open("/home/acl-dir/inherited", O_WRONLY | O_CREAT | O_TRUNC, 0640);
    if (descriptor <= 0 || close(descriptor) != 0) return 145;
    default_acl = acl_get_file("/home/acl-dir", ACL_TYPE_DEFAULT);
    if (default_acl == NULL) return 145;
    int default_entries = 0;
    while (acl_get_entry(default_acl, default_entries == 0 ? ACL_FIRST_ENTRY
                                                           : ACL_NEXT_ENTRY,
                         &default_entry) == 1)
        ++default_entries;
    if (default_entries != 5) return 145;
    acl_free(default_acl);

    if (setegid(1234) != 0 || seteuid(1234) != 0) return 146;
    descriptor = open("/home/acl-dir/inherited", O_RDONLY);
    if (descriptor <= 0) return 147;
    close(descriptor);
    errno = 0;
    if (open("/home/acl-dir/inherited", O_WRONLY) != -1 || errno != EACCES)
        return 147;
    if (seteuid(0) != 0 || setegid(0) != 0) return 148;
    unlink("/home/acl-dir/inherited");
    rmdir("/home/acl-dir");

    unlink("/home/cap-file");
    descriptor = open("/home/cap-file", O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (descriptor <= 0 || close(descriptor) != 0) return 149;
    cap_t capabilities = cap_get_file("/home/cap-file");
    if (capabilities == NULL) return 149;
    cap_flag_value_t cap_value = CAP_SET;
    if (cap_get_flag(capabilities, CAP_DAC_OVERRIDE, CAP_EFFECTIVE,
                     &cap_value) != 0 || cap_value != CAP_CLEAR) return 150;
    const cap_value_t added_caps[] = {CAP_NET_RAW, CAP_DAC_OVERRIDE};
    if (cap_set_flag(capabilities, CAP_PERMITTED, 2, added_caps, CAP_SET) != 0
        || cap_set_flag(capabilities, CAP_EFFECTIVE, 2, added_caps, CAP_SET) != 0
        || cap_set_flag(capabilities, CAP_INHERITABLE, 1, added_caps, CAP_SET) != 0
        || cap_set_file("/home/cap-file", capabilities) != 0) return 150;
    cap_free(capabilities);
    capabilities = cap_get_file("/home/cap-file");
    if (capabilities == NULL) return 150;
    if (cap_get_flag(capabilities, CAP_DAC_OVERRIDE, CAP_PERMITTED,
                     &cap_value) != 0 || cap_value != CAP_SET) return 151;
    if (cap_get_flag(capabilities, CAP_NET_RAW, CAP_INHERITABLE,
                     &cap_value) != 0 || cap_value != CAP_SET) return 151;
    if (cap_get_flag(capabilities, CAP_DAC_OVERRIDE, CAP_EFFECTIVE,
                     &cap_value) != 0 || cap_value != CAP_SET) return 151;
    if (cap_set_flag(capabilities, CAP_PERMITTED, 2, added_caps, CAP_CLEAR) != 0
        || cap_clear(capabilities) != 0
        || cap_set_file("/home/cap-file", capabilities) != 0) return 151;
    cap_free(capabilities);
    capabilities = cap_get_file("/home/cap-file");
    if (capabilities == NULL || capabilities->permitted != 0
        || capabilities->effective != 0 || capabilities->inheritable != 0)
        return 151;
    cap_free(capabilities);
    if (setegid(1234) != 0 || seteuid(1234) != 0) return 152;
    errno = 0;
    if (cap_get_file("/home/cap-file") != NULL || errno != EACCES) return 152;
    if (seteuid(0) != 0 || setegid(0) != 0) return 152;
    unlink("/home/cap-file");

    char numeric[64];
    const uint64_t numeric_value = UINT64_C(0xfedcba9876543210);
    if (snprintf(numeric, sizeof numeric, "%" PRIx64, numeric_value) != 16
        || strcmp(numeric, "fedcba9876543210") != 0) return 169;
    uint64_t numeric_parsed = 0;
    if (sscanf(numeric, "%" SCNx64, &numeric_parsed) != 1
        || numeric_parsed != numeric_value) return 169;
    int32_t signed_value = 0;
    if (sscanf("-2147483648", "%" SCNd32, &signed_value) != 1
        || signed_value != INT32_MIN) return 169;
    if (snprintf(numeric, sizeof numeric, "%" PRIu8, (unsigned)200) != 3
        || strcmp(numeric, "200") != 0) return 169;

    {
        char program[] = "probe";
        char grouped[] = "-ab";
        char with_arg[] = "-c";
        char argument[] = "value";
        char operand[] = "operand";
        char *getopt_argv[] = {program, grouped, with_arg, argument, operand, 0};
        optind = 1;
        opterr = 0;
        optarg = 0;
        if (getopt(5, getopt_argv, "abc:") != 'a') return 170;
        if (getopt(5, getopt_argv, "abc:") != 'b') return 170;
        if (getopt(5, getopt_argv, "abc:") != 'c') return 170;
        if (optarg == NULL || strcmp(optarg, "value") != 0) return 170;
        if (getopt(5, getopt_argv, "abc:") != -1) return 170;
        static const struct option long_options[] = {
            {"output", required_argument, 0, 'o'},
            {0, 0, 0, 0},
        };
        char long_program[] = "probe";
        char long_argument[] = "--output=file";
        char *long_argv[] = {long_program, long_argument, 0};
        optind = 1;
        optarg = 0;
        if (getopt_long(2, long_argv, "", long_options, 0) != 'o') return 170;
        if (optarg == NULL || strcmp(optarg, "file") != 0) return 170;
    }

    if (fnmatch("src/*.c", "src/main.c", FNM_PATHNAME) != 0) return 171;
    if (fnmatch("src/*.c", "src/sub/main.c", FNM_PATHNAME) != FNM_NOMATCH) return 171;
    if (fnmatch("*", ".hidden", FNM_PERIOD) != FNM_NOMATCH) return 171;
    if (fnmatch("[[:digit:]]", "5", 0) != 0) return 171;
    if (fnmatch("[!a-c]x", "dx", 0) != 0) return 171;

    if (sysconf(_SC_PAGESIZE) != 4096) return 172;
    if (sysconf(_SC_NPROCESSORS_ONLN) < 1) return 172;
    if (getpagesize() != 4096 || pathconf("/", _PC_PATH_MAX) != 4096) return 172;
    {
        struct timeval wall;
        if (gettimeofday(&wall, NULL) != 0 || wall.tv_sec <= 0) return 172;
    }

    unlink("/home/realpath-link");
    unlink("/home/realpath-file");
    descriptor = open("/home/realpath-file", O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (descriptor <= 0 || close(descriptor) != 0) return 173;
    if (symlink("realpath-file", "/home/realpath-link") != 0) return 173;
    {
        char resolved[4096];
        if (realpath("/home/./../home/realpath-link", resolved) == NULL) return 173;
        if (strcmp(resolved, "/home/realpath-file") != 0) return 173;
        char *heap = realpath("/home/realpath-link", NULL);
        if (heap == NULL || strcmp(heap, "/home/realpath-file") != 0) return 173;
        free(heap);
        errno = 0;
        if (realpath("/home/realpath-missing", resolved) != NULL
            || errno != ENOENT) return 173;
    }
    unlink("/home/realpath-link");
    unlink("/home/realpath-file");

    unlink("/home/cap-dac");
    descriptor = open("/home/cap-dac", O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (descriptor <= 0 || close(descriptor) != 0) return 153;
    if (fchownat(AT_FDCWD, "/home/cap-dac", 0, 0, 0) != 0
        || fchmodat(AT_FDCWD, "/home/cap-dac", 0600, 0) != 0) return 153;
    cap_t process_caps = cap_get_proc();
    if (process_caps == NULL) return 153;
    const cap_value_t dac_cap[] = {CAP_DAC_OVERRIDE};
    if (cap_set_flag(process_caps, CAP_PERMITTED, 1, dac_cap, CAP_SET) != 0
        || cap_set_flag(process_caps, CAP_EFFECTIVE, 1, dac_cap, CAP_SET) != 0
        || cap_set_proc(process_caps) != 0) return 153;
    cap_free(process_caps);
    if (setegid(1234) != 0 || seteuid(1234) != 0) return 154;
    descriptor = open("/home/cap-dac", O_RDWR);
    if (descriptor <= 0) return 154;
    close(descriptor);
    if (seteuid(0) != 0 || setegid(0) != 0) return 155;
    process_caps = cap_get_proc();
    if (process_caps == NULL || cap_clear(process_caps) != 0
        || cap_set_proc(process_caps) != 0) return 155;
    cap_free(process_caps);
    process_caps = cap_get_proc();
    cap_free(process_caps);
    if (setegid(1234) != 0 || seteuid(1234) != 0) return 155;
    errno = 0;
    if (open("/home/cap-dac", O_RDONLY) != -1 || errno != EACCES)
        return 156;
    if (seteuid(0) != 0 || setegid(0) != 0) return 156;
    unlink("/home/cap-dac");

    {
        /* Bounding/ambient capability sets through libcap, prctl and capget/capset. */
        const cap_value_t net_raw[] = {CAP_NET_RAW};
        if (cap_get_bound(CAP_NET_RAW) != 1
            || prctl(PR_CAPBSET_READ, CAP_NET_RAW, 0, 0, 0) != 1) return 207;
        cap_t sets = cap_get_proc();
        if (sets == NULL
            || cap_set_flag(sets, CAP_PERMITTED, 1, net_raw, CAP_SET) != 0
            || cap_set_flag(sets, CAP_EFFECTIVE, 1, net_raw, CAP_SET) != 0
            || cap_set_flag(sets, CAP_INHERITABLE, 1, net_raw, CAP_SET) != 0
            || cap_set_proc(sets) != 0) return 208;
        cap_free(sets);
        if (cap_set_ambient(CAP_NET_RAW, CAP_SET) != 0
            || cap_get_ambient(CAP_NET_RAW) != 1
            || prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_IS_SET, CAP_NET_RAW, 0, 0) != 1)
            return 209;
        if (cap_set_ambient(CAP_NET_RAW, CAP_CLEAR) != 0
            || cap_get_ambient(CAP_NET_RAW) != 0) return 210;
        if (prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_RAISE, CAP_NET_RAW, 0, 0) != 0
            || cap_get_ambient(CAP_NET_RAW) != 1
            || prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_LOWER, CAP_NET_RAW, 0, 0) != 0
            || cap_get_ambient(CAP_NET_RAW) != 0) return 211;
        if (cap_set_ambient(CAP_NET_RAW, CAP_SET) != 0
            || prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_CLEAR_ALL, 0, 0, 0) != 0
            || cap_get_ambient(CAP_NET_RAW) != 0) return 211;
        struct __user_cap_header_struct header;
        struct __user_cap_data_struct data[2];
        memset(&header, 0, sizeof header);
        memset(data, 0, sizeof data);
        header.version = _LINUX_CAPABILITY_VERSION_3;
        header.pid = 0;
        if (capget(&header, data) != 0) return 212;
        if ((data[0].permitted & (1u << CAP_NET_RAW)) == 0
            || (data[0].effective & (1u << CAP_NET_RAW)) == 0
            || (data[0].inheritable & (1u << CAP_NET_RAW)) == 0) return 212;
        data[0].effective &= ~(1u << CAP_NET_RAW);
        if (capset(&header, data) != 0) return 213;
        sets = cap_get_proc();
        cap_flag_value_t effective = CAP_SET;
        if (sets == NULL
            || cap_get_flag(sets, CAP_NET_RAW, CAP_EFFECTIVE, &effective) != 0
            || effective != CAP_CLEAR) return 213;
        cap_free(sets);
        header.version = 1;
        errno = 0;
        if (capget(&header, data) != -1 || errno != EINVAL
            || header.version != _LINUX_CAPABILITY_VERSION_3) return 214;
        header.version = _LINUX_CAPABILITY_VERSION_3;
        header.pid = 99999;
        errno = 0;
        if (capget(&header, data) != -1 || errno != ESRCH) return 214;
        header.pid = 0;
        data[0].effective |= (1u << CAP_NET_RAW);
        if (capset(&header, data) != 0) return 215;
        if (cap_set_ambient(CAP_NET_RAW, CAP_SET) != 0) return 215;
        if (cap_drop_bound(CAP_NET_RAW) != 0
            || cap_get_bound(CAP_NET_RAW) != 0
            || prctl(PR_CAPBSET_READ, CAP_NET_RAW, 0, 0, 0) != 0) return 216;
        if (cap_get_ambient(CAP_NET_RAW) != 0) return 216;
        errno = 0;
        if (cap_set_ambient(CAP_NET_RAW, CAP_SET) != -1 || errno != EPERM)
            return 217;
        if (prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_CLEAR_ALL, 1, 0, 0) != -1
            || errno != EINVAL) return 217;
        if (prctl(PR_CAPBSET_DROP, CAP_SETFCAP, 0, 0, 0) != 0
            || cap_get_bound(CAP_SETFCAP) != 0) return 217;
        errno = 0;
        if (cap_get_bound(64) != -1 || errno != EINVAL
            || prctl(PR_CAPBSET_READ, 64, 0, 0, 0) != -1 || errno != EINVAL
            || prctl(9999, 0, 0, 0, 0) != -1 || errno != EINVAL) return 218;
        sets = cap_get_proc();
        if (sets == NULL || cap_clear(sets) != 0 || cap_set_proc(sets) != 0)
            return 218;
        cap_free(sets);
    }

    unsigned char link6[16];
    if (orb_ipv6_link_local(link6) != 1) return 141;
    if (link6[0] != 0xfe || (link6[1] & 0xc0) != 0x80) return 141;
    int udp6 = socket(AF_INET6, SOCK_DGRAM, 0);
    if (udp6 < 0) return 142;
    struct sockaddr_in6 link_sock;
    memset(&link_sock, 0, sizeof link_sock);
    link_sock.sin6_family = AF_INET6;
    link_sock.sin6_port = htons(49010);
    memcpy(link_sock.sin6_addr.s6_addr, link6, 16);
    if (bind(udp6, (struct sockaddr *)&link_sock, sizeof link_sock) != 0)
        return 142;
    struct sockaddr_in6 neighbor_sock = link_sock;
    neighbor_sock.sin6_port = htons(49011);
    neighbor_sock.sin6_addr.s6_addr[15] ^= 0x01;
    if (sendto(udp6, "N", 1, 0, (struct sockaddr *)&neighbor_sock,
               sizeof neighbor_sock) != 1) return 143;
    if (close(udp6) != 0) return 143;
    if (orb_ipv6_router_solicit() != 1) return 157;
    unsigned char global6[16];
    const int64_t global_result = orb_ipv6_global(global6);
    if (global_result < 0 || global_result > 1) return 158;
    int wan6 = socket(AF_INET6, SOCK_DGRAM, 0);
    if (wan6 < 0) return 158;
    link_sock.sin6_port = htons(49012);
    if (bind(wan6, (struct sockaddr *)&link_sock, sizeof link_sock) != 0)
        return 158;
    struct sockaddr_in6 wan_destination;
    memset(&wan_destination, 0, sizeof wan_destination);
    wan_destination.sin6_family = AF_INET6;
    wan_destination.sin6_port = htons(49013);
    wan_destination.sin6_addr.s6_addr[0] = 0x20;
    wan_destination.sin6_addr.s6_addr[1] = 0x01;
    wan_destination.sin6_addr.s6_addr[2] = 0x0d;
    wan_destination.sin6_addr.s6_addr[3] = 0xb8;
    wan_destination.sin6_addr.s6_addr[15] = 0x42;
    if (sendto(wan6, "G", 1, 0, (struct sockaddr *)&wan_destination,
               sizeof wan_destination) != 1) return 159;
    if (close(wan6) != 0) return 159;

    int multicast6 = socket(AF_INET6, SOCK_DGRAM, 0);
    if (multicast6 < 0) return 165;
    link_sock.sin6_port = htons(49014);
    if (bind(multicast6, (struct sockaddr *)&link_sock, sizeof link_sock) != 0)
        return 165;
    struct ipv6_mreq membership;
    memset(&membership, 0, sizeof membership);
    membership.ipv6mr_multiaddr.s6_addr[0] = 0xff;
    membership.ipv6mr_multiaddr.s6_addr[1] = 0x02;
    membership.ipv6mr_multiaddr.s6_addr[14] = 0x12;
    membership.ipv6mr_multiaddr.s6_addr[15] = 0x34;
    if (setsockopt(multicast6, IPPROTO_IPV6, IPV6_JOIN_GROUP,
                   &membership, sizeof membership) != 0) return 166;
    struct sockaddr_in6 multicast_address;
    memset(&multicast_address, 0, sizeof multicast_address);
    multicast_address.sin6_family = AF_INET6;
    multicast_address.sin6_port = htons(49014);
    multicast_address.sin6_addr = membership.ipv6mr_multiaddr;
    if (sendto(multicast6, "M", 1, 0, (struct sockaddr *)&multicast_address,
               sizeof multicast_address) != 1) return 166;
    int multicast_ready = 0;
    for (int attempt = 0; attempt < 64 && !multicast_ready; ++attempt) {
        struct pollfd ready6 = {.fd = multicast6, .events = POLLIN, .revents = 0};
        if (poll(&ready6, 1, 0) == 1 && (ready6.revents & POLLIN) != 0)
            multicast_ready = 1;
    }
    if (!multicast_ready) return 167;
    char multicast_byte = 0;
    if (recv(multicast6, &multicast_byte, 1, 0) != 1
        || multicast_byte != 'M') return 167;
    if (setsockopt(multicast6, IPPROTO_IPV6, IPV6_LEAVE_GROUP,
                   &membership, sizeof membership) != 0) return 168;
    if (close(multicast6) != 0) return 168;

    uid_t real_uid = 9, effective_uid = 9, saved_uid = 9;
    gid_t real_gid = 9, effective_gid = 9, saved_gid = 9;
    if (getresuid(&real_uid, &effective_uid, &saved_uid) != 0
        || real_uid != 0 || effective_uid != 0 || saved_uid != 0) return 160;
    if (getresgid(&real_gid, &effective_gid, &saved_gid) != 0
        || real_gid != 0 || effective_gid != 0 || saved_gid != 0) return 160;
    if (setresuid(0, 1234, 0) != 0 || getuid() != 0 || geteuid() != 1234)
        return 161;
    if (seteuid(0) != 0 || geteuid() != 0) return 161;
    if (setresgid(0, 1234, 0) != 0 || getgid() != 0 || getegid() != 1234)
        return 162;
    if (setegid(0) != 0 || getegid() != 0) return 162;
    if (setresuid(0, 1234, 0) != 0 || setresgid(0, 1234, 0) != 0) return 163;
    errno = 0;
    const int uid_denied = setresuid(2000, 2000, 2000);
    if (uid_denied != -1 || errno != EPERM) return 163;
    errno = 0;
    const int gid_denied = setresgid(2000, 2000, 2000);
    if (gid_denied != -1 || errno != EPERM) return 163;
    if (seteuid(0) != 0 || setegid(0) != 0) return 164;
    if (getresuid(&real_uid, &effective_uid, &saved_uid) != 0
        || effective_uid != 0
        || getresgid(&real_gid, &effective_gid, &saved_gid) != 0
        || effective_gid != 0) return 164;

    {
        struct tm parsed;
        memset(&parsed, 0, sizeof parsed);
        if (strptime("2024-02-29 23:59:58", "%Y-%m-%d %H:%M:%S",
                     &parsed) == NULL) return 174;
        if (parsed.tm_year != 124 || parsed.tm_mon != 1 || parsed.tm_mday != 29
            || parsed.tm_hour != 23 || parsed.tm_min != 59
            || parsed.tm_sec != 58 || parsed.tm_yday != 59
            || parsed.tm_wday != 4) return 174;
    }

    unlink("/home/glob-a.txt");
    unlink("/home/glob-b.dat");
    descriptor = open("/home/glob-a.txt", O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (descriptor <= 0 || close(descriptor) != 0) return 175;
    descriptor = open("/home/glob-b.dat", O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (descriptor <= 0 || close(descriptor) != 0) return 175;
    {
        glob_t matches;
        memset(&matches, 0, sizeof matches);
        if (glob("/home/glob-*.txt", 0, NULL, &matches) != 0
            || matches.gl_pathc != 1
            || strcmp(matches.gl_pathv[0], "/home/glob-a.txt") != 0) return 175;
        globfree(&matches);
        memset(&matches, 0, sizeof matches);
        if (glob("/home/glob-*", GLOB_NOSORT, NULL, &matches) != 0
            || matches.gl_pathc != 2) return 175;
        globfree(&matches);
    }
    unlink("/home/glob-a.txt");
    unlink("/home/glob-b.dat");

    {
        int counter = 0;
        pthread_t worker;
        void *joined = NULL;
        if (pthread_once(&pthread_probe_once, pthread_probe_initializer) != 0
            || pthread_probe_once_count != 1) return 176;
        if (pthread_once(&pthread_probe_once, pthread_probe_initializer) != 0
            || pthread_probe_once_count != 1) return 176;
        if (pthread_create(&worker, NULL, pthread_probe_worker, &counter) != 0)
            return 176;
        if (pthread_join(worker, &joined) != 0 || joined != &counter) return 176;
        if (counter != 1000) return 176;
        if (!pthread_equal(pthread_self(), pthread_self())) return 176;
        pthread_mutex_t mutex = PTHREAD_MUTEX_INITIALIZER;
        if (pthread_mutex_lock(&mutex) != 0) return 176;
        if (pthread_mutex_trylock(&mutex) != EBUSY) return 176;
        if (pthread_mutex_unlock(&mutex) != 0) return 176;
        pthread_mutex_destroy(&mutex);
        pthread_cond_t condition = PTHREAD_COND_INITIALIZER;
        if (pthread_cond_init(&condition, NULL) != 0
            || pthread_cond_signal(&condition) != 0
            || pthread_cond_destroy(&condition) != 0) return 176;
        pthread_key_t key;
        if (pthread_key_create(&key, NULL) != 0) return 176;
        if (pthread_setspecific(key, &counter) != 0
            || pthread_getspecific(key) != &counter) return 176;
        pthread_key_delete(key);
    }

    if (strcmp(nl_langinfo(CODESET), "ANSI_X3.4-1968") != 0) return 177;
    if (strcmp(nl_langinfo(D_T_FMT), "%a %b %e %H:%M:%S %Y") != 0) return 177;
    if (strcmp(nl_langinfo(DAY_1), "Sunday") != 0) return 177;
    if (strcmp(nl_langinfo(ABMON_2), "Feb") != 0) return 177;
    if (nl_langinfo(RADIXCHAR)[0] == '\0' || nl_langinfo(THOUSEP)[0] != '\0')
        return 177;

    {
        struct addrinfo hints;
        struct addrinfo *list = NULL;
        static const char resolver_line[] =
            "nameserver 10.0.2.2:5399\n"
            "search lab.test\n"
            "options ndots:1\n";
        mkdir("/etc", 0755);
        if (orb_fs_write("/etc/resolv.conf", sizeof "/etc/resolv.conf" - 1,
                         resolver_line, sizeof resolver_line - 1) != ORB_FS_OK)
            return 178;
        memset(&hints, 0, sizeof hints);
        hints.ai_family = AF_INET;
        hints.ai_socktype = SOCK_STREAM;
        if (getaddrinfo("127.0.0.1", "47321", &hints, &list) != 0
            || list == NULL) return 178;
        const struct sockaddr_in *address = (const struct sockaddr_in *)list->ai_addr;
        if (address->sin_family != AF_INET || ntohs(address->sin_port) != 47321)
            return 178;
        freeaddrinfo(list);
        list = NULL;
        if (getaddrinfo("orbita.test", "80", &hints, &list) != 0
            || list == NULL) return 178;
        address = (const struct sockaddr_in *)list->ai_addr;
        char numeric[32];
        if (inet_ntop(AF_INET, &address->sin_addr, numeric, sizeof numeric) == NULL
            || strcmp(numeric, "10.0.2.2") != 0) return 178;
        freeaddrinfo(list);
        list = NULL;
        memset(&hints, 0, sizeof hints);
        hints.ai_family = AF_INET6;
        hints.ai_socktype = SOCK_STREAM;
        if (getaddrinfo("orbita.test", "80", &hints, &list) != 0 || list == NULL)
            return 198;
        {
            const struct sockaddr_in6 *answer6 =
                (const struct sockaddr_in6 *)list->ai_addr;
            if (answer6->sin6_family != AF_INET6 || ntohs(answer6->sin6_port) != 80
                || answer6->sin6_addr.s6_addr[0] != 0x20
                || answer6->sin6_addr.s6_addr[15] != 2) return 198;
        }
        freeaddrinfo(list);
        list = NULL;
        memset(&hints, 0, sizeof hints);
        hints.ai_family = AF_INET;
        hints.ai_socktype = SOCK_STREAM;
        if (getaddrinfo("orbita", "80", &hints, &list) != 0 || list == NULL)
            return 199;
        address = (const struct sockaddr_in *)list->ai_addr;
        if (inet_ntop(AF_INET, &address->sin_addr, numeric, sizeof numeric) == NULL
            || strcmp(numeric, "10.0.2.7") != 0) return 199;
        freeaddrinfo(list);
        list = NULL;
        memset(&hints, 0, sizeof hints);
        hints.ai_family = AF_INET6;
        hints.ai_socktype = SOCK_DGRAM;
        if (getaddrinfo("orbita", "80", &hints, &list) != 0 || list == NULL)
            return 199;
        {
            const struct sockaddr_in6 *search6 =
                (const struct sockaddr_in6 *)list->ai_addr;
            if (search6->sin6_addr.s6_addr[0] != 0x20
                || search6->sin6_addr.s6_addr[15] != 7) return 199;
        }
        freeaddrinfo(list);
        list = NULL;
        memset(&hints, 0, sizeof hints);
        hints.ai_family = AF_INET;
        hints.ai_socktype = SOCK_STREAM;
        if (getaddrinfo("absolute", "80", &hints, &list) != 0 || list == NULL)
            return 200;
        address = (const struct sockaddr_in *)list->ai_addr;
        if (inet_ntop(AF_INET, &address->sin_addr, numeric, sizeof numeric) == NULL
            || strcmp(numeric, "10.0.2.8") != 0) return 200;
        freeaddrinfo(list);
        list = NULL;
        memset(&hints, 0, sizeof hints);
        hints.ai_family = AF_INET;
        hints.ai_socktype = SOCK_STREAM;
        if (getaddrinfo("order.test", "80", &hints, &list) != 0 || list == NULL)
            return 201;
        address = (const struct sockaddr_in *)list->ai_addr;
        if (inet_ntop(AF_INET, &address->sin_addr, numeric, sizeof numeric) == NULL
            || strcmp(numeric, "10.0.2.20") != 0) return 201;
        freeaddrinfo(list);
        list = NULL;
        /* Reset the fixture's alternating answer (it always returns NXDOMAIN). */
        memset(&hints, 0, sizeof hints);
        hints.ai_family = AF_INET;
        hints.ai_socktype = SOCK_STREAM;
        if (getaddrinfo("cache-reset.test", "80", &hints, &list) != EAI_NONAME)
            return 202;
        for (int round = 0; round < 2; ++round) {
            memset(&hints, 0, sizeof hints);
            hints.ai_family = AF_INET;
            hints.ai_socktype = SOCK_STREAM;
            if (getaddrinfo("cache.test", "80", &hints, &list) != 0 || list == NULL)
                return 202;
            address = (const struct sockaddr_in *)list->ai_addr;
            if (inet_ntop(AF_INET, &address->sin_addr, numeric, sizeof numeric) == NULL
                || strcmp(numeric, "10.0.2.30") != 0) return 202;
            freeaddrinfo(list);
            list = NULL;
        }
        if (getaddrinfo("::1", "53", NULL, &list) != 0 || list == NULL
            || list->ai_family != AF_INET6) return 178;
        freeaddrinfo(list);
        list = NULL;
        /* EDNS0 DO + COOKIE query; the fixture requires both and answers
         * with A + RRSIG + OPT (NSID) only when they are present. */
        memset(&hints, 0, sizeof hints);
        hints.ai_family = AF_INET;
        hints.ai_socktype = SOCK_STREAM;
        if (getaddrinfo("dnssec-edns.test", "80", &hints, &list) != 0
            || list == NULL) return 219;
        address = (const struct sockaddr_in *)list->ai_addr;
        if (inet_ntop(AF_INET, &address->sin_addr, numeric, sizeof numeric) == NULL
            || strcmp(numeric, "10.0.2.55") != 0) return 219;
        freeaddrinfo(list);
        list = NULL;
        /* Negative caching: the fixture returns SOA-backed NXDOMAIN/NODATA
         * once, then a positive answer for every later query of that type,
         * so the second lookup must be served from the kernel's negative
         * cache. Reset both names on every probe run. */
        if (getaddrinfo("neg-cache-reset.test", "80", &hints, &list) != EAI_NONAME
            || list != NULL) return 220;
        for (int round = 0; round < 2; ++round) {
            if (getaddrinfo("negcache.test", "80", &hints, &list) != EAI_NONAME
                || list != NULL) return 221;
            if (getaddrinfo("negdata.test", "80", &hints, &list) != EAI_NONAME
                || list != NULL) return 222;
        }
        static const char ndots_line[] =
            "nameserver 10.0.2.2:5399\n"
            "search lab.test\n"
            "options ndots:2\n";
        if (orb_fs_write("/etc/resolv.conf", sizeof "/etc/resolv.conf" - 1,
                         ndots_line, sizeof ndots_line - 1) != ORB_FS_OK)
            return 203;
        memset(&hints, 0, sizeof hints);
        hints.ai_family = AF_INET;
        hints.ai_socktype = SOCK_STREAM;
        if (getaddrinfo("ndots.test", "80", &hints, &list) != 0 || list == NULL)
            return 203;
        address = (const struct sockaddr_in *)list->ai_addr;
        if (inet_ntop(AF_INET, &address->sin_addr, numeric, sizeof numeric) == NULL
            || strcmp(numeric, "10.0.2.23") != 0) return 203;
        freeaddrinfo(list);
        list = NULL;
        if (orb_fs_write("/etc/resolv.conf", sizeof "/etc/resolv.conf" - 1,
                         resolver_line, sizeof resolver_line - 1) != ORB_FS_OK)
            return 204;
        freeaddrinfo(list);
        struct sockaddr_in reverse;
        memset(&reverse, 0, sizeof reverse);
        reverse.sin_family = AF_INET;
        reverse.sin_port = htons(80);
        if (inet_pton(AF_INET, "10.0.2.2", &reverse.sin_addr) != 1) return 178;
        char host[32], service[8];
        if (getnameinfo((const struct sockaddr *)&reverse, sizeof reverse,
                        host, sizeof host, service, sizeof service,
                        NI_NUMERICHOST | NI_NUMERICSERV) != 0) return 178;
        if (strcmp(host, "10.0.2.2") != 0 || strcmp(service, "80") != 0)
            return 178;
    }

    {
        static const char services_line[] =
            "orbita 47321/tcp\n"
            "orbita 47321/udp\n";
        if (orb_fs_write("/etc/services", sizeof "/etc/services" - 1,
                         services_line, sizeof services_line - 1) != ORB_FS_OK)
            return 182;
        struct addrinfo hints;
        struct addrinfo *list = NULL;
        memset(&hints, 0, sizeof hints);
        hints.ai_family = AF_INET6;
        hints.ai_socktype = SOCK_DGRAM;
        if (getaddrinfo("orbita.test", "orbita", &hints, &list) != 0)
            return 183;
        if (list == NULL || list->ai_family != AF_INET6) return 183;
        const struct sockaddr_in6 *answer6 = (const struct sockaddr_in6 *)list->ai_addr;
        if (ntohs(answer6->sin6_port) != 47321) return 184;
        if (answer6->sin6_addr.s6_addr[0] != 0x20
            || answer6->sin6_addr.s6_addr[15] != 2) return 185;
        freeaddrinfo(list);

        memset(&hints, 0, sizeof hints);
        hints.ai_socktype = SOCK_STREAM;
        if (getaddrinfo("orbita.test", NULL, &hints, &list) != 0
            || list == NULL) return 186;
        int v4_answers = 0;
        int v6_answers = 0;
        for (const struct addrinfo *entry = list; entry != NULL; entry = entry->ai_next) {
            if (entry->ai_family == AF_INET) ++v4_answers;
            if (entry->ai_family == AF_INET6) ++v6_answers;
        }
        freeaddrinfo(list);
        if (v4_answers != 1 || v6_answers != 1) return 187;

        struct sockaddr_in reverse;
        memset(&reverse, 0, sizeof reverse);
        reverse.sin_family = AF_INET;
        reverse.sin_port = htons(47321);
        if (inet_pton(AF_INET, "10.0.2.2", &reverse.sin_addr) != 1) return 188;
        char host[64], service[32];
        if (getnameinfo((const struct sockaddr *)&reverse, sizeof reverse,
                        host, sizeof host, service, sizeof service, 0) != 0)
            return 189;
        if (strcmp(host, "orbita.test") != 0 || strcmp(service, "orbita") != 0)
            return 190;
        struct sockaddr_in6 reverse6;
        memset(&reverse6, 0, sizeof reverse6);
        reverse6.sin6_family = AF_INET6;
        reverse6.sin6_port = htons(47321);
        if (inet_pton(AF_INET6, "2001:db8::2", &reverse6.sin6_addr) != 1)
            return 205;
        if (getnameinfo((const struct sockaddr *)&reverse6, sizeof reverse6,
                        host, sizeof host, service, sizeof service, 0) != 0)
            return 205;
        if (strcmp(host, "orbita.test") != 0 || strcmp(service, "orbita") != 0)
            return 205;
        if (getnameinfo((const struct sockaddr *)&reverse6, sizeof reverse6,
                        host, sizeof host, service, sizeof service,
                        NI_NUMERICHOST | NI_NUMERICSERV) != 0
            || strcmp(host, "2001:db8::2") != 0 || strcmp(service, "47321") != 0)
            return 206;
    }

    {
        struct sigaction action;
        struct sigaction previous;
        memset(&action, 0, sizeof action);
        action.sa_handler = signal_probe_handler;
        action.sa_flags = 0;
        if (sigaction(SIGUSR1, &action, &previous) != 0
            || previous.sa_handler != SIG_DFL) return 179;
        signal_probe_counter = 0;
        signal_probe_last = 0;
        if (raise(SIGUSR1) != 0 || signal_probe_counter != 1
            || signal_probe_last != SIGUSR1) return 179;
        if (kill(getpid(), SIGUSR1) != 0 || signal_probe_counter != 2)
            return 179;
        sigset_t mask;
        sigset_t old_mask;
        sigset_t pending;
        sigemptyset(&mask);
        sigaddset(&mask, SIGUSR2);
        if (sigaction(SIGUSR2, &action, NULL) != 0) return 179;
        if (sigprocmask(SIG_BLOCK, &mask, &old_mask) != 0) return 179;
        signal_probe_counter = 0;
        if (raise(SIGUSR2) != 0 || signal_probe_counter != 0) return 179;
        if (sigpending(&pending) != 0
            || sigismember(&pending, SIGUSR2) != 1) return 179;
        if (sigprocmask(SIG_UNBLOCK, &mask, NULL) != 0
            || signal_probe_counter != 1) return 179;
        action.sa_handler = SIG_IGN;
        if (sigaction(SIGUSR1, &action, NULL) != 0) return 179;
        if (raise(SIGUSR1) != 0 || signal_probe_counter != 1) return 179;
        action.sa_handler = SIG_DFL;
        if (sigaction(SIGUSR2, &action, NULL) != 0) return 179;
        if (raise(SIGCHLD) != 0) return 179;
        if (sigismember(&mask, SIGUSR2) != 1) return 179;
    }

    {
        struct sigaction action;
        memset(&action, 0, sizeof action);
        action.sa_handler = signal_probe_handler;
        if (sigaction(SIGUSR1, &action, NULL) != 0) return 181;
        sigset_t set;
        sigemptyset(&set);
        sigaddset(&set, SIGUSR1);
        if (sigprocmask(SIG_BLOCK, &set, NULL) != 0) return 181;
        if (raise(SIGUSR1) != 0) return 181;
        int signo = 0;
        if (sigwait(&set, &signo) != 0 || signo != SIGUSR1) return 181;
        siginfo_t info;
        memset(&info, 0, sizeof info);
        if (raise(SIGUSR1) != 0) return 181;
        if (sigwaitinfo(&set, &info) != SIGUSR1
            || info.si_signo != SIGUSR1) return 181;
        if (sigprocmask(SIG_UNBLOCK, &set, NULL) != 0) return 181;

        signal_probe_wait_ready = 0;
        signal_probe_wait_signo = 0;
        pthread_t waiter;
        if (pthread_create(&waiter, NULL, signal_probe_waiter, NULL) != 0)
            return 181;
        while (!signal_probe_wait_ready) thrd_yield();
        if (pthread_kill(waiter, SIGUSR2) != 0) return 181;
        void *wait_result = NULL;
        if (pthread_join(waiter, &wait_result) != 0 || wait_result != NULL)
            return 181;
        if (signal_probe_wait_signo != SIGUSR2) return 181;
        sigemptyset(&set);
        sigaddset(&set, SIGUSR2);
        if (sigprocmask(SIG_UNBLOCK, &set, NULL) != 0) return 181;

        action.sa_handler = signal_probe_alarm_handler;
        if (sigaction(SIGALRM, &action, NULL) != 0) return 181;
        signal_probe_alarms = 0;
        if (alarm(1) != 0) return 181;
        sigset_t empty;
        sigemptyset(&empty);
        errno = 0;
        if (sigsuspend(&empty) != -1 || errno != EINTR) return 181;
        if (signal_probe_alarms != 1) return 181;
        if (alarm(0) != 0) return 181;
        action.sa_handler = SIG_DFL;
        if (sigaction(SIGALRM, &action, NULL) != 0) return 181;
    }

    {
        pthread_t victim;
        void *result = NULL;
        pthread_cancel_started = 0;
        pthread_cancel_cleanups = 0;
        if (pthread_create(&victim, NULL, pthread_cancel_worker,
                           &pthread_cancel_cleanups) != 0) return 180;
        while (!pthread_cancel_started) thrd_yield();
        if (pthread_cancel(victim) != 0) return 180;
        if (pthread_join(victim, &result) != 0 || result != PTHREAD_CANCELED)
            return 180;
        if (pthread_cancel_cleanups != 1) return 180;

        int old_type = -1;
        if (pthread_setcanceltype(PTHREAD_CANCEL_ASYNCHRONOUS, &old_type) != 0
            || old_type != PTHREAD_CANCEL_DEFERRED) return 180;
        if (pthread_setcanceltype(PTHREAD_CANCEL_DEFERRED, NULL) != 0) return 180;

        pthread_cancel_disabled_ready = 0;
        pthread_cancel_release = 0;
        pthread_cancel_cleanups = 0;
        if (pthread_create(&victim, NULL, pthread_cancel_disabled_worker,
                           &pthread_cancel_cleanups) != 0) return 180;
        while (!pthread_cancel_disabled_ready) thrd_yield();
        if (pthread_cancel(victim) != 0) return 180;
        pthread_cancel_release = 1;
        result = NULL;
        if (pthread_join(victim, &result) != 0 || result != PTHREAD_CANCELED)
            return 180;
        if (pthread_cancel_cleanups != 1) return 180;

        int manual_cleanups = 0;
        pthread_cleanup_push(pthread_cleanup_counter, &manual_cleanups);
        pthread_cleanup_pop(1);
        if (manual_cleanups != 1) return 180;

        pthread_cond_waiting = 0;
        pthread_cond_result = -1;
        if (pthread_create(&victim, NULL, pthread_cond_worker, NULL) != 0)
            return 180;
        while (!pthread_cond_waiting) thrd_yield();
        {
            const struct timespec pause = {0, 2000000};
            thrd_sleep(&pause, NULL);
        }
        if (pthread_cond_signal(&pthread_cond_probe) != 0) return 180;
        if (pthread_join(victim, &result) != 0 || pthread_cond_result != 0)
            return 180;

        pthread_mutex_lock(&pthread_cond_mutex);
        struct timespec deadline;
        clock_gettime(CLOCK_MONOTONIC, &deadline);
        deadline.tv_nsec += 5000000L;
        if (deadline.tv_nsec >= 1000000000L) {
            deadline.tv_nsec -= 1000000000L;
            ++deadline.tv_sec;
        }
        const int timeout = pthread_cond_timedwait(&pthread_cond_probe,
                                                   &pthread_cond_mutex, &deadline);
        pthread_mutex_unlock(&pthread_cond_mutex);
        if (timeout != ETIMEDOUT) return 180;
    }

    {
        int fds[2];
        if (pipe(fds) != 0) return 183;
        char text[8];
        if (write(fds[1], "ping", 4) != 4) return 183;
        struct pollfd readable = {.fd = fds[0], .events = POLLIN, .revents = 0};
        if (poll(&readable, 1, 0) != 1 || (readable.revents & POLLIN) == 0)
            return 183;
        if (read(fds[0], text, 4) != 4 || memcmp(text, "ping", 4) != 0)
            return 183;
        if (close(fds[1]) != 0) return 183;
        if (read(fds[0], text, 4) != 0) return 183;
        if (close(fds[0]) != 0) return 183;

        if (pipe(fds) != 0) return 183;
        pipe_probe_fd = fds[0];
        pipe_probe_read = -1;
        pthread_t reader;
        if (pthread_create(&reader, NULL, pipe_probe_reader, NULL) != 0)
            return 183;
        {
            const struct timespec pause = {0, 10000000};
            thrd_sleep(&pause, NULL);
        }
        if (write(fds[1], "wake", 4) != 4) return 183;
        void *pipe_result = NULL;
        if (pthread_join(reader, &pipe_result) != 0 || pipe_result != NULL)
            return 183;
        if (pipe_probe_read != 4 || memcmp(pipe_probe_data, "wake", 4) != 0)
            return 183;
        if (close(fds[0]) != 0 || close(fds[1]) != 0) return 183;
    }

    {
        unsigned char packet[64];
        const size_t packet_length = build_wait_launch(packet, sizeof packet);
        if (packet_length == 0) return 184;
        static const char child_path[] = "/apps/wait-child.orbpkg";
        const int64_t spawned = orb_process_spawn_ex(
            child_path, sizeof child_path - 1, packet, packet_length);
        if (spawned < 0) return 184;
        const int64_t child = spawned >> 32;
        if (child <= 0) return 184;
        int status = 0;
        if (waitpid((pid_t)child, &status, 0) != (pid_t)child) return 184;
        if (!WIFEXITED(status) || WEXITSTATUS(status) != 42) return 184;
        errno = 0;
        if (waitpid((pid_t)child, &status, 0) != -1 || errno != ECHILD)
            return 184;

        const int64_t second = orb_process_spawn_ex(
            child_path, sizeof child_path - 1, packet, packet_length);
        if (second < 0) return 184;
        const int64_t second_child = second >> 32;
        if (second_child <= 0) return 184;
        status = 0;
        if (wait(&status) != (pid_t)second_child) return 184;
        if (!WIFEXITED(status) || WEXITSTATUS(status) != 42) return 184;
    }

    if (orb_process_clone_selftest() != 1) return 185;
    return 0;
}
#endif

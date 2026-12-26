/* Exercise open/openat/fcntl and poll against a counted token model. */
#include <assert.h>
#undef assert
#define assert(condition) do { if (!(condition)) return __LINE__; } while (0)
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <sys/select.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#include "orbita.h"
#include "path_internal.h"

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

int orb_path_absolute(const char *path, char *out, size_t capacity) {
    size_t length = strlen(path);
    if (length + 1 > capacity) { error_slot = ENAMETOOLONG; return -1; }
    memcpy(out, path, length + 1);
    return 0;
}
int orb_path_errno(int64_t status) { return status == 0 ? 0 : EIO; }

static int exists_read = 1;
static int exists_write = 1;
int64_t orb_std_stat(const void *path, size_t length, struct orb_stat *out) {
    assert(path && length);
    if (!strcmp(path, "/read")) {
        if (!exists_read) return -ORB_FS_NOT_FOUND;
    } else if (!strcmp(path, "/write")) {
        if (!exists_write) return -ORB_FS_NOT_FOUND;
    } else if (!strcmp(path, "/new")) {
        if (!exists_write) return -ORB_FS_NOT_FOUND;
    }
    *out = (struct orb_stat){.size = 3, .kind = 0, .mode = 0644};
    return 0;
}

static uint64_t next_token = 21;
static uint64_t last_opened;
static uint64_t last_closed;
int64_t orb_fd_open_read(const char *path, size_t length) {
    assert(!strcmp(path, "/read")); (void)length;
    last_opened = next_token; return (int64_t)next_token++;
}
int64_t orb_std_fd_create(const void *path, size_t length) {
    (void)path; (void)length; last_opened = next_token; return (int64_t)next_token++;
}
int64_t orb_fd_append_create(const char *path, size_t length) {
    (void)path; (void)length; last_opened = next_token; return (int64_t)next_token++;
}
int64_t orb_std_fd_append(const void *path, size_t length) {
    (void)path; (void)length; last_opened = next_token; return (int64_t)next_token++;
}
int64_t orb_fd_open_write(const char *path, size_t length) {
    (void)path; (void)length; last_opened = next_token; return (int64_t)next_token++;
}
int64_t orb_fd_open_rw(const char *path, size_t length) {
    (void)path; (void)length; last_opened = next_token; return (int64_t)next_token++;
}
int64_t orb_fd_dup(uint64_t token, uint64_t minimum) {
    if (token < 21 || token > 27 || token == last_closed)
        return -ORB_FS_BAD_DESCRIPTOR;
    uint64_t duplicated = next_token;
    if (duplicated < minimum) duplicated = minimum;
    next_token = duplicated + 1;
    return (int64_t)duplicated;
}
int orb_fd_close(uint64_t token) { last_closed = token; return 0; }
void orb_posix_forget(uint64_t token);
int close(int descriptor) {
    const int result = orb_fd_close((uint64_t)descriptor);
    if (result == 0) orb_posix_forget((uint64_t)descriptor);
    return result;
}
int64_t orb_fd_stat(uint64_t token, struct orb_stat *out) {
    if (token < 21 || token > 26 || token == last_closed)
        return -ORB_FS_BAD_DESCRIPTOR;
    *out = (struct orb_stat){.size = 3, .kind = 0, .mode = 0644};
    return 0;
}
static int64_t stdin_pending;
int64_t orb_stdin_pending(void) { return stdin_pending; }
uint64_t orb_std_millis(void) { return 0; }

static int socket_is_fd;
static int64_t socket_readiness;
int orb_socket_fd_info(uint64_t fd, uint64_t *token, int *udp) {
    if (socket_is_fd && fd == (uint64_t)0x40000005u) {
        *token = fd;
        *udp = 0;
        return 1;
    }
    return 0;
}
int64_t orb_park_network(uint64_t deadline) {
    (void)deadline; return -ORB_FS_UNSUPPORTED;
}
int64_t orb_socket_poll(uint64_t token) {
    return token == (uint64_t)0x40000005u ? socket_readiness : -ORB_FS_BAD_DESCRIPTOR;
}
static int socket6_is_fd_value;
int orb_socket6_is_fd(int fd) {
    return socket6_is_fd_value && fd == (int)0x51000005u;
}
int64_t orb_socket6_poll(int fd) { (void)fd; return -ORB_FS_BAD_DESCRIPTOR; }

int main(void) {
    const int read_fd = open("/read", O_RDONLY);
    assert(read_fd == 21 && last_opened == 21);
    assert(fcntl(read_fd, F_GETFL) == O_RDONLY);
    assert(fcntl(read_fd, F_GETFD) == 0);
    assert(fcntl(read_fd, F_SETFD, FD_CLOEXEC) == 0);
    assert(fcntl(read_fd, F_GETFD) == FD_CLOEXEC);
    assert(fcntl(read_fd, F_SETFL, O_NONBLOCK) == 0);
    assert(fcntl(read_fd, F_GETFL) == O_NONBLOCK);
    error_slot = 0;
    assert(fcntl(read_fd, 99) == -1 && error_slot == EINVAL);
    assert(close(read_fd) == 0 && last_closed == 21);
    error_slot = 0;
    assert(fcntl(read_fd, F_GETFD) == -1 && error_slot == EBADF);

    const int write_fd = open("/write", O_WRONLY | O_CREAT | O_TRUNC);
    assert(write_fd == 22);
    assert(open("/write", O_WRONLY | O_APPEND | O_CREAT) == 23);
    assert(open("/write", O_WRONLY) == 24);
    assert(openat(AT_FDCWD, "/read", O_RDONLY) == 25);
    const int rw_fd = open("/read", O_RDWR);
    assert(rw_fd == 26 && (fcntl(rw_fd, F_GETFL) & O_ACCMODE) == O_RDWR);
    assert(close(rw_fd) == 0);

    const int dup_fd = fcntl(write_fd, F_DUPFD, 3);
    assert(dup_fd >= 3 && dup_fd != write_fd);
    assert(fcntl(dup_fd, F_GETFL) == fcntl(write_fd, F_GETFL));
    assert(fcntl(dup_fd, F_GETFD) == 0);
    const int low_dup = fcntl(write_fd, F_DUPFD, 30);
    assert(low_dup >= 30);
    const int cloexec_dup = fcntl(write_fd, F_DUPFD_CLOEXEC, 0);
    assert(cloexec_dup > 0 && fcntl(cloexec_dup, F_GETFD) == FD_CLOEXEC);
    assert(close(dup_fd) == 0 && close(low_dup) == 0 && close(cloexec_dup) == 0);

    error_slot = 0;
    assert(openat(4, "/read", O_RDONLY) == -1 && error_slot == EBADF);
    error_slot = 0;
    assert(open("/read", O_RDWR | O_TRUNC) == -1 && error_slot == ENOTSUP);
    error_slot = 0;
    assert(open("/read", O_WRONLY | O_CREAT | O_EXCL) == -1 && error_slot == EEXIST);
    error_slot = 0;
    assert(open("/read", O_RDONLY | O_TRUNC) == -1 && error_slot == EINVAL);
    error_slot = 0;
    assert(open("/write", O_WRONLY | 0x80000000) == -1 && error_slot == EINVAL);

    struct pollfd fds[3] = {
        {.fd = write_fd, .events = POLLIN | POLLOUT},
        {.fd = 99, .events = POLLIN},
        {.fd = -1, .events = POLLIN},
    };
    assert(poll(fds, 3, 0) == 2);
    assert((fds[0].revents & (POLLIN | POLLOUT)) == (POLLIN | POLLOUT));
    assert(fds[1].revents == POLLNVAL);
    assert(fds[2].revents == 0);

    socket_is_fd = 1;
    const int socket_test_fd = (int)0x40000005u;
    assert(fcntl(socket_test_fd, F_GETFL) == O_RDWR);
    assert(fcntl(socket_test_fd, F_SETFL, fcntl(socket_test_fd, F_GETFL) | O_NONBLOCK) == 0);
    assert((fcntl(socket_test_fd, F_GETFL) & O_NONBLOCK) != 0);
    assert(orb_posix_nonblocking((uint64_t)socket_test_fd));
    assert(fcntl(socket_test_fd, F_SETFL, 0) == 0);
    assert(!orb_posix_nonblocking((uint64_t)socket_test_fd));
    socket6_is_fd_value = 1;
    const int socket6_test_fd = (int)0x51000005u;
    assert(fcntl(socket6_test_fd, F_GETFL) == O_RDWR);
    assert(fcntl(socket6_test_fd, F_SETFL, O_NONBLOCK) == 0);
    assert(orb_posix_nonblocking((uint64_t)socket6_test_fd));
    assert(fcntl(socket6_test_fd, F_SETFL, 0) == 0);
    socket6_is_fd_value = 0;

    socket_readiness = 3;
    struct pollfd socket_ready = {.fd = (int)0x40000005u, .events = POLLIN};
    assert(poll(&socket_ready, 1, 0) == 1 && socket_ready.revents == POLLIN);
    socket_readiness = 8;
    socket_ready.events = POLLPRI;
    assert(poll(&socket_ready, 1, 0) == 1 && socket_ready.revents == POLLPRI);
    fd_set exceptional;
    FD_ZERO(&exceptional);
    FD_SET(socket_ready.fd, &exceptional);
    struct timeval immediate = {0, 0};
    assert(select(socket_ready.fd + 1, NULL, NULL, &exceptional, &immediate) == 1);
    assert(FD_ISSET(socket_ready.fd, &exceptional));
    socket_ready.events = POLLIN;
    socket_readiness = 5;
    socket_ready.revents = 0;
    assert(poll(&socket_ready, 1, 0) == 1
           && socket_ready.revents == (POLLIN | POLLHUP));
    socket_readiness = 2;
    socket_ready.revents = 0;
    assert(poll(&socket_ready, 1, 0) == 0 && socket_ready.revents == 0);
    socket_readiness = -ORB_FS_BAD_DESCRIPTOR;
    socket_ready.revents = 0;
    assert(poll(&socket_ready, 1, 0) == 1 && socket_ready.revents == POLLNVAL);
    socket_is_fd = 0;

    stdin_pending = 0;
    struct pollfd input = {.fd = 0, .events = POLLIN};
    assert(poll(&input, 1, 0) == 0 && input.revents == 0);
    stdin_pending = 1;
    assert(poll(&input, 1, 0) == 1 && input.revents == POLLIN);

    struct timeval zero = {0, 0};
    fd_set read_set;
    fd_set write_set;
    FD_ZERO(&read_set);
    FD_ZERO(&write_set);
    FD_SET(write_fd, &read_set);
    FD_SET(write_fd, &write_set);
    assert(select(write_fd + 1, &read_set, &write_set, NULL, &zero) == 2);
    assert(FD_ISSET(write_fd, &read_set) && FD_ISSET(write_fd, &write_set));

    fd_set clear_set;
    FD_ZERO(&clear_set);
    FD_SET(write_fd, &clear_set);
    FD_SET(26, &clear_set);
    FD_CLR(write_fd, &clear_set);
    assert(clear_set.count == 1 && !FD_ISSET(write_fd, &clear_set)
           && FD_ISSET(26, &clear_set));

    stdin_pending = 0;
    FD_ZERO(&read_set);
    FD_SET(0, &read_set);
    assert(select(1, &read_set, NULL, NULL, &zero) == 0 && read_set.count == 0);
    stdin_pending = 1;
    FD_ZERO(&read_set);
    FD_SET(0, &read_set);
    assert(select(1, &read_set, NULL, NULL, &zero) == 1 && FD_ISSET(0, &read_set));

    socket_is_fd = 1;
    socket_readiness = 3;
    FD_ZERO(&read_set);
    FD_SET((int)0x40000005u, &read_set);
    assert(select(0, &read_set, NULL, NULL, &zero) == 1
           && FD_ISSET((int)0x40000005u, &read_set));
    FD_ZERO(&read_set);
    FD_ZERO(&write_set);
    FD_SET((int)0x40000005u, &read_set);
    FD_SET((int)0x40000005u, &write_set);
    assert(select(0, &read_set, &write_set, NULL, &zero) == 2);
    socket_readiness = 2;
    FD_ZERO(&read_set);
    FD_ZERO(&write_set);
    FD_SET((int)0x40000005u, &read_set);
    FD_SET((int)0x40000005u, &write_set);
    assert(select(0, &read_set, &write_set, NULL, &zero) == 1
           && read_set.count == 0 && FD_ISSET((int)0x40000005u, &write_set));
    socket_readiness = -ORB_FS_BAD_DESCRIPTOR;
    FD_ZERO(&read_set);
    FD_SET((int)0x40000005u, &read_set);
    error_slot = 0;
    assert(select(0, &read_set, NULL, NULL, &zero) == -1 && error_slot == EBADF);
    socket_is_fd = 0;

    assert(select(0, NULL, NULL, NULL, &zero) == 0);
    error_slot = 0;
    assert(select(-1, NULL, NULL, NULL, &zero) == -1 && error_slot == EINVAL);
    return 0;
}

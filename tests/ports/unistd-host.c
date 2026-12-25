/* Exercise <unistd.h> against a counted descriptor model. */
#include <assert.h>
#include <stdint.h>
#include <limits.h>
#include <string.h>
#include "errno.h"
#include "orbita.h"
#include "sys/acl.h"
#include "sys/capability.h"
#include "sys/stat.h"
#include "unistd.h"

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

static uint32_t credentials[6];
int64_t orb_process_credentials(uint32_t out[6]) {
    for (int i = 0; i < 6; ++i) out[i] = credentials[i];
    return 0;
}
int64_t orb_process_setresuid(uint32_t real, uint32_t effective, uint32_t saved) {
    if (credentials[0] != 0) {
        if ((real != UINT32_MAX && real != credentials[0]
             && real != credentials[2] && real != credentials[4])
            || (effective != UINT32_MAX && effective != credentials[0]
                && effective != credentials[2] && effective != credentials[4])
            || (saved != UINT32_MAX && saved != credentials[0]
                && saved != credentials[2] && saved != credentials[4]))
            return -ORB_FS_PERMISSION_DENIED;
    }
    if (real != UINT32_MAX) credentials[2] = real;
    if (effective != UINT32_MAX) credentials[0] = effective;
    if (saved != UINT32_MAX) credentials[4] = saved;
    return 0;
}
int64_t orb_process_setresgid(uint32_t real, uint32_t effective, uint32_t saved) {
    if (credentials[1] != 0) {
        if ((real != UINT32_MAX && real != credentials[1]
             && real != credentials[3] && real != credentials[5])
            || (effective != UINT32_MAX && effective != credentials[1]
                && effective != credentials[3] && effective != credentials[5])
            || (saved != UINT32_MAX && saved != credentials[1]
                && saved != credentials[3] && saved != credentials[5]))
            return -ORB_FS_PERMISSION_DENIED;
    }
    if (real != UINT32_MAX) credentials[3] = real;
    if (effective != UINT32_MAX) credentials[1] = effective;
    if (saved != UINT32_MAX) credentials[5] = saved;
    return 0;
}

/* The adapter test uses absolute names; only pass-through is required. */
int orb_path_absolute(const char *path, char *out, size_t capacity) {
    size_t length = strlen(path);
    if (length + 1 > capacity) { error_slot = ENAMETOOLONG; return -1; }
    memcpy(out, path, length + 1);
    return 0;
}

static int64_t read_result, write_result, close_result, seek_result, stat_result;
static unsigned read_calls, write_calls, close_calls, seek_calls, stat_calls;
static uint64_t last_token;
static size_t last_length;
static int64_t last_offset;
static unsigned last_origin;
static uint32_t last_uid;
static uint32_t last_gid;

static void fill(unsigned char *out, size_t capacity, int64_t result) {
    if (result < 0) return;
    size_t count = (size_t)result;
    if (count > capacity) count = capacity;
    for (size_t i = 0; i < count; ++i) out[i] = (unsigned char)(0x40 + i);
}

int64_t orb_fd_read(uint64_t token, void *out, size_t capacity) {
    ++read_calls;
    last_token = token;
    last_length = capacity;
    if (read_result > (int64_t)capacity) read_result = (int64_t)capacity;
    fill(out, capacity, read_result);
    return read_result;
}

int64_t orb_fd_write(uint64_t token, const void *data, size_t length) {
    ++write_calls;
    last_token = token;
    last_length = length;
    (void)data;
    return write_result;
}

int orb_fd_close(uint64_t token) {
    ++close_calls;
    last_token = token;
    return (int)close_result;
}
static uint64_t socket_close_token;
static uint64_t socket_read_token;
static uint64_t socket_udp_token;
static int64_t socket_read_result;
static int64_t socket_send_result;
static int64_t socket_poll_bits;
static int64_t socket_udp_recv_result;
static int64_t socket_udp_send_result;
int orb_socket_fd_info(uint64_t fd, uint64_t *token, int *udp) {
    if (fd != 0 && fd == socket_close_token) {
        *token = fd;
        *udp = 0;
        return 1;
    }
    if (fd != 0 && fd == socket_read_token) {
        *token = fd;
        *udp = 0;
        return 1;
    }
    if (fd != 0 && fd == socket_udp_token) {
        *token = fd;
        *udp = 1;
        return 1;
    }
    return 0;
}
int orb_posix_socket_close_fd(int descriptor) {
    return (uint64_t)descriptor == socket_close_token ? 0 : -ORB_FS_BAD_DESCRIPTOR;
}
int orb_socket_close_fd(uint64_t token) {
    return token == socket_close_token ? 0 : -ORB_FS_BAD_DESCRIPTOR;
}
static int socket_nonblocking;
static int wait_yields;
void thrd_yield(void) {
    ++wait_yields;
    socket_poll_bits = 3;
    socket_read_result = 1;
}
uint64_t orb_socket_deadline(int fd, int sending) {
    (void)fd; (void)sending; return 0;
}
int64_t orb_posix_tcp_prepare(int fd, int dontwait) {
    (void)fd; (void)dontwait;
    return 0;
}
int orb_posix_nonblocking(uint64_t token) {
    (void)token;
    return socket_nonblocking;
}
int64_t orb_park_network(uint64_t deadline) {
    (void)deadline; thrd_yield(); return 0;
}
int64_t orb_socket_poll(uint64_t token) {
    return (token == socket_udp_token || token == socket_read_token)
        ? socket_poll_bits : -ORB_FS_BAD_DESCRIPTOR;
}
int64_t orb_socket_read(uint64_t token, void *data, size_t length, uint32_t peek) {
    (void)data; (void)length; (void)peek;
    return token == socket_read_token ? socket_read_result : -ORB_FS_BAD_DESCRIPTOR;
}
int64_t orb_socket_send(uint64_t token, const void *data, size_t length) {
    (void)data; (void)length;
    return token == socket_read_token ? socket_send_result : -ORB_FS_BAD_DESCRIPTOR;
}
int64_t orb_socket_udp_recv(uint64_t token, void *data, size_t length, void *source) {
    (void)source;
    if (token != socket_udp_token) return -ORB_FS_BAD_DESCRIPTOR;
    if (data != NULL && length != 0) *(char *)data = 'U';
    return socket_udp_recv_result;
}
int64_t orb_socket_udp_send(uint64_t token, const void *data, size_t length,
                            const void *destination) {
    (void)data; (void)length;
    if (token != socket_udp_token || destination != NULL)
        return -ORB_FS_BAD_DESCRIPTOR;
    return socket_udp_send_result;
}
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

int64_t orb_fd_seek(uint64_t token, int64_t offset, unsigned origin) {
    ++seek_calls;
    last_token = token;
    last_offset = offset;
    last_origin = origin;
    return seek_result;
}

static struct orb_stat mock_stat_info;
int64_t orb_std_stat(const void *path, size_t length, struct orb_stat *out) {
    ++stat_calls;
    (void)path;
    (void)length;
    if (out) *out = mock_stat_info;
    return stat_result;
}

int64_t orb_std_lstat(const void *path, size_t length, struct orb_stat *out) {
    (void)path;
    (void)length;
    (void)out;
    return -ORB_FS_UNSUPPORTED;
}

static unsigned char mock_acl[64 * 8];
static int mock_acl_count;
static int64_t mock_acl_error;
static struct orb_cap_sets mock_cap_sets;

int64_t orb_acl_get(const char *path, void *buffer, size_t capacity) {
    if (mock_acl_error) return mock_acl_error;
    if (strcmp(path, "/home/acl") != 0) return 0;
    if (buffer == NULL || capacity == 0) return mock_acl_count;
    if (capacity < (size_t)mock_acl_count) return -ORB_FS_BUFFER_TOO_SMALL;
    memcpy(buffer, mock_acl, (size_t)mock_acl_count * 8);
    return mock_acl_count;
}

int64_t orb_cap_get_proc_sets(struct orb_cap_sets *sets) {
    if (sets == NULL) return -ORB_FS_INVALID_ARGUMENT;
    *sets = mock_cap_sets;
    return 0;
}

static void set_acl_entry(int index, acl_tag_t tag, uint32_t id, unsigned perms) {
    unsigned char *entry = mock_acl + index * 8;
    memset(entry, 0, 8);
    entry[0] = (unsigned char)tag;
    entry[1] = (unsigned char)(tag >> 8);
    entry[2] = (unsigned char)(perms & 7u);
    entry[4] = (unsigned char)id;
    entry[5] = (unsigned char)(id >> 8);
    entry[6] = (unsigned char)(id >> 16);
    entry[7] = (unsigned char)(id >> 24);
}

static const uint64_t *clock_samples;
static size_t clock_len, clock_index;
static unsigned clock_calls;

static void set_clock(const uint64_t *samples, size_t count)
{
    clock_samples = samples;
    clock_len = count;
    clock_index = 0;
    clock_calls = 0;
}

uint64_t orb_std_millis(void)
{
    ++clock_calls;
    assert(clock_len != 0);
    const uint64_t value = clock_samples[clock_index];
    if (clock_index + 1 < clock_len) ++clock_index;
    return value;
}

static void check_sleep(void)
{
    static const uint64_t backwards[] = {41, 40};
    static const uint64_t step_then_back[] = {50, 2051, 2050};
    static const uint64_t wrap[] = {UINT64_MAX, 0};
    static const uint64_t frozen[] = {0};
    static const uint64_t partial[] = {100, 1100, 1101};
    static const uint64_t edge[] = {2400, 3400};
    static const uint64_t elapsed[] = {2400, 3400, 3401};
    static const uint64_t max_elapsed[] = {0, (uint64_t)UINT_MAX * 1000 + 1};

    set_clock(NULL, 0);
    error_slot = EDOM;
    assert(orb_test_sleep(0) == 0 && clock_calls == 0 && error_slot == EDOM);

    set_clock(backwards, 2);
    assert(orb_test_sleep(3) == 3 && clock_calls == 2);
    set_clock(step_then_back, 3);
    assert(orb_test_sleep(3) == 3 && clock_calls == 3);
    set_clock(wrap, 2);
    assert(orb_test_sleep(2) == 2 && clock_calls == 2);
    set_clock(frozen, 1);
    assert(orb_test_sleep(1) == 1 && clock_calls > 1 && clock_calls < 1000000);

    set_clock(partial, 3);
    assert(orb_test_sleep(2) == 1);
    set_clock(edge, 2);
    assert(orb_test_sleep(1) == 1);
    set_clock(elapsed, 3);
    assert(orb_test_sleep(1) == 0 && clock_calls == 3);
    set_clock(max_elapsed, 2);
    assert(orb_test_sleep(UINT_MAX) == 0 && clock_calls == 2);
    set_clock(frozen, 1);
    assert(orb_test_sleep(UINT_MAX) == UINT_MAX && error_slot == EDOM);
}

uint32_t orb_process_id(void) { return 173; }
int64_t orb_fd_truncate(uint64_t token, uint64_t size) {
    if (token != 25) return -ORB_FS_BAD_DESCRIPTOR;
    assert(size == 4);
    return 0;
}
int64_t orb_fd_fsync(uint64_t token) {
    return token == 25 ? 0 : -ORB_FS_BAD_DESCRIPTOR;
}
int64_t orb_fd_stat(uint64_t token, struct orb_stat *out) {
    if (token != 25 || out == NULL) return -ORB_FS_BAD_DESCRIPTOR;
    *out = (struct orb_stat){.size = 4, .kind = 0, .mode = 0644,
                              .uid = 12, .gid = 34};
    return 0;
}
int64_t orb_fd_chmod(uint64_t token, uint32_t mode) {
    return token == 25 && mode == 0600 ? 0 : -ORB_FS_BAD_DESCRIPTOR;
}
int64_t orb_fd_chown(uint64_t token, uint32_t owner, uint32_t group) {
    if (token != 25) return -ORB_FS_BAD_DESCRIPTOR;
    last_uid = owner;
    last_gid = group;
    return 0;
}

int main(void) {
    unsigned char buffer[8];

    read_result = 4;
    memset(buffer, 0, sizeof buffer);
    assert(orb_test_read(21, buffer, sizeof buffer) == 4);
    assert(read_calls == 1 && last_token == 21 && last_length == sizeof buffer);
    assert(buffer[0] == 0x40 && buffer[3] == 0x43);

    error_slot = EDOM;
    read_result = 4;
    assert(orb_test_read(21, buffer, 2) == 2 && error_slot == EDOM);

    read_result = -ORB_FS_BAD_DESCRIPTOR;
    error_slot = 0;
    assert(orb_test_read(21, buffer, sizeof buffer) == -1 && error_slot == EBADF);
    read_result = -ORB_FS_NOT_FOUND;
    assert(orb_test_read(21, buffer, 1) == -1 && error_slot == ENOENT);
    error_slot = 0;
    assert(orb_test_read(21, NULL, 1) == -1 && error_slot == EINVAL);

    write_result = 5;
    assert(orb_test_write(22, "hello", 5) == 5);
    assert(write_calls == 1 && last_token == 22 && last_length == 5);
    write_result = -ORB_FS_DESCRIPTOR_LIMIT;
    assert(orb_test_write(22, "x", 1) == -1 && error_slot == EMFILE);
    error_slot = 0;
    assert(orb_test_write(22, NULL, 1) == -1 && error_slot == EINVAL);

    close_result = 0;
    assert(orb_test_close(23) == 0 && close_calls == 1 && last_token == 23);
    close_result = -ORB_FS_BAD_DESCRIPTOR;
    assert(orb_test_close(23) == -1 && error_slot == EBADF);

    const unsigned close_before_socket = close_calls;
    socket_close_token = (uint64_t)0x40000005u;
    assert(orb_test_close((int)socket_close_token) == 0
           && close_calls == close_before_socket);
    socket_close_token = 0;

    socket_read_token = (uint64_t)0x40000005u;
    socket_poll_bits = 3;
    socket_nonblocking = 0;
    socket_read_result = 3;
    const unsigned read_before_socket = read_calls;
    assert(orb_test_read((int)socket_read_token, buffer, sizeof buffer) == 3
           && read_calls == read_before_socket);
    socket_read_result = -ORB_FS_BUSY;
    socket_poll_bits = 0;
    assert(orb_test_read((int)socket_read_token, NULL, 0) == 0 && wait_yields == 0);
    assert(orb_test_read((int)socket_read_token, buffer, 1) == 1 && wait_yields == 1);
    socket_read_result = -ORB_FS_BUSY;
    socket_nonblocking = 1;
    socket_poll_bits = 2;
    error_slot = 0;
    assert(orb_test_read((int)socket_read_token, buffer, 1) == -1
           && error_slot == EAGAIN);
    socket_nonblocking = 0;
    socket_poll_bits = 3;
    socket_send_result = 5;
    assert(orb_test_write((int)socket_read_token, "hello", 5) == 5);
    socket_nonblocking = 1;
    socket_send_result = -ORB_FS_BUSY;
    socket_poll_bits = 1;
    error_slot = 0;
    assert(orb_test_write((int)socket_read_token, "x", 1) == -1
           && error_slot == EAGAIN);
    socket_nonblocking = 0;
    socket_poll_bits = 3;
    socket_send_result = 0;
    error_slot = 0;
    assert(orb_test_write((int)socket_read_token, "x", 1) == -1
           && error_slot == EIO);

    socket_udp_token = (uint64_t)0x60000007u;
    socket_poll_bits = 3;
    socket_udp_recv_result = 1;
    buffer[0] = 0;
    assert(orb_test_read((int)socket_udp_token, buffer, 1) == 1
           && buffer[0] == 'U');
    socket_udp_recv_result = -1;
    socket_nonblocking = 1;
    socket_poll_bits = 2;
    error_slot = 0;
    assert(orb_test_read((int)socket_udp_token, buffer, 1) == -1
           && error_slot == EAGAIN);
    socket_nonblocking = 0;
    socket_poll_bits = 3;
    socket_udp_send_result = 1;
    assert(orb_test_write((int)socket_udp_token, "u", 1) == 1);
    char large[1473] = {0};
    error_slot = 0;
    assert(orb_test_write((int)socket_udp_token, large, sizeof large) == -1
           && error_slot == EMSGSIZE);
    socket_read_token = 0;
    socket_udp_token = 0;

    seek_result = 17;
    assert(orb_test_lseek(24, -3, SEEK_END) == 17);
    assert(seek_calls == 1 && last_offset == -3 && last_origin == SEEK_END);
    seek_result = -ORB_FS_UNSUPPORTED;
    assert(orb_test_lseek(24, 0, SEEK_SET) == -1 && error_slot == ENOTSUP);
    error_slot = 0;
    assert(orb_test_lseek(24, 0, 7) == -1 && error_slot == EINVAL && seek_calls == 2);

    stat_result = 0;
    assert(orb_test_access("/home/known", F_OK) == 0 && stat_calls == 1);
    stat_result = -ORB_FS_NOT_FOUND;
    assert(orb_test_access("/home/missing", R_OK) == -1 && error_slot == ENOENT);
    assert(orb_test_access(NULL, F_OK) == -1 && error_slot == EINVAL);
    assert(orb_test_access("/home", 64) == -1 && error_slot == EINVAL);
    error_slot = 0;
    assert(orb_test_access("", F_OK) == -1 && error_slot == ENOENT);

    /* access(2) uses real ids; mode bits select owner/group/other. */
    stat_result = 0;
    for (int i = 0; i < 6; ++i) credentials[i] = 0;
    credentials[0] = 1234;
    credentials[1] = 1234;
    credentials[2] = 1000;
    credentials[3] = 1000;
    mock_stat_info = (struct orb_stat){.kind = 0, .mode = 0400,
                                       .uid = 1000, .gid = 1000};
    assert(orb_test_access("/home/known", R_OK) == 0);
    error_slot = 0;
    assert(orb_test_access("/home/known", W_OK) == -1 && error_slot == EACCES);
    error_slot = 0;
    assert(orb_test_access("/home/known", X_OK) == -1 && error_slot == EACCES);

    /* Group bits require a matching real gid. */
    mock_stat_info = (struct orb_stat){.kind = 0, .mode = 0040,
                                       .uid = 1000, .gid = 2000};
    credentials[2] = 1234;
    credentials[3] = 2000;
    assert(orb_test_access("/home/known", R_OK) == 0);
    error_slot = 0;
    assert(orb_test_access("/home/known", W_OK) == -1 && error_slot == EACCES);
    credentials[3] = 3000;
    error_slot = 0;
    assert(orb_test_access("/home/known", R_OK) == -1 && error_slot == EACCES);

    /* Other bits. */
    mock_stat_info = (struct orb_stat){.kind = 0, .mode = 0004,
                                       .uid = 1000, .gid = 2000};
    assert(orb_test_access("/home/known", R_OK) == 0);
    mock_stat_info.mode = 0000;
    error_slot = 0;
    assert(orb_test_access("/home/known", R_OK) == -1 && error_slot == EACCES);

    /* Real root and effective CAP_DAC_OVERRIDE bypass permission bits. */
    credentials[2] = 0;
    credentials[3] = 0;
    assert(orb_test_access("/home/known", R_OK | W_OK | X_OK) == 0);
    credentials[2] = 1234;
    credentials[3] = 1234;
    mock_cap_sets.effective = (uint64_t)1 << CAP_DAC_OVERRIDE;
    assert(orb_test_access("/home/known", R_OK | W_OK | X_OK) == 0);
    mock_cap_sets.effective = 0;
    error_slot = 0;
    assert(orb_test_access("/home/known", R_OK) == -1 && error_slot == EACCES);

    /* Extended ACL replaces mode bits, mirroring the VFS. */
    mock_stat_info = (struct orb_stat){.kind = 0, .mode = 0700,
                                       .uid = 0, .gid = 0};
    credentials[2] = 1234;
    credentials[3] = 1234;
    mock_acl_count = 5;
    set_acl_entry(0, ACL_USER_OBJ, 0, ACL_READ | ACL_WRITE | ACL_EXECUTE);
    set_acl_entry(1, ACL_USER, 1234, ACL_READ);
    set_acl_entry(2, ACL_GROUP_OBJ, 0, ACL_WRITE);
    set_acl_entry(3, ACL_MASK, 0, ACL_READ);
    set_acl_entry(4, ACL_OTHER, 0, 0);
    assert(orb_test_access("/home/acl", R_OK) == 0);
    error_slot = 0;
    assert(orb_test_access("/home/acl", W_OK) == -1 && error_slot == EACCES);
    error_slot = 0;
    assert(orb_test_access("/home/acl", X_OK) == -1 && error_slot == EACCES);

    /* Owner ACL_USER_OBJ entry. */
    mock_stat_info = (struct orb_stat){.kind = 0, .mode = 0700,
                                       .uid = 1000, .gid = 1000};
    credentials[2] = 1000;
    credentials[3] = 1000;
    set_acl_entry(0, ACL_USER_OBJ, 0, ACL_WRITE | ACL_EXECUTE);
    error_slot = 0;
    assert(orb_test_access("/home/acl", R_OK) == -1 && error_slot == EACCES);
    assert(orb_test_access("/home/acl", W_OK) == 0);
    assert(orb_test_access("/home/acl", X_OK) == 0);

    /* Group object is masked by ACL_MASK. */
    mock_stat_info = (struct orb_stat){.kind = 0, .mode = 0777,
                                       .uid = 1000, .gid = 2000};
    credentials[2] = 1234;
    credentials[3] = 2000;
    set_acl_entry(0, ACL_USER_OBJ, 0, ACL_READ | ACL_WRITE | ACL_EXECUTE);
    set_acl_entry(1, ACL_GROUP_OBJ, 0, ACL_READ | ACL_WRITE);
    set_acl_entry(2, ACL_MASK, 0, ACL_READ);
    set_acl_entry(3, ACL_OTHER, 0, ACL_READ | ACL_WRITE | ACL_EXECUTE);
    mock_acl_count = 4;
    assert(orb_test_access("/home/acl", R_OK) == 0);
    error_slot = 0;
    assert(orb_test_access("/home/acl", W_OK) == -1 && error_slot == EACCES);
    error_slot = 0;
    assert(orb_test_access("/home/acl", X_OK) == -1 && error_slot == EACCES);

    /* OTHER entry applies when no user/group entry matches. */
    credentials[3] = 3000;
    set_acl_entry(0, ACL_USER_OBJ, 0, 0);
    set_acl_entry(1, ACL_GROUP_OBJ, 0, 0);
    set_acl_entry(2, ACL_OTHER, 0, ACL_EXECUTE);
    mock_acl_count = 3;
    error_slot = 0;
    assert(orb_test_access("/home/acl", R_OK) == -1 && error_slot == EACCES);
    assert(orb_test_access("/home/acl", X_OK) == 0);
    error_slot = 0;
    assert(orb_test_access("/home/acl", X_OK | W_OK) == -1 && error_slot == EACCES);

    /* Unsupported ACL query falls back to mode bits; other errors fail. */
    mock_acl_error = -ORB_FS_UNSUPPORTED;
    mock_stat_info = (struct orb_stat){.kind = 0, .mode = 0040,
                                       .uid = 1000, .gid = 1234};
    credentials[2] = 1234;
    credentials[3] = 1234;
    assert(orb_test_access("/home/acl", R_OK) == 0);
    error_slot = 0;
    assert(orb_test_access("/home/acl", W_OK) == -1 && error_slot == EACCES);
    mock_acl_error = -ORB_FS_PERMISSION_DENIED;
    error_slot = 0;
    assert(orb_test_access("/home/acl", R_OK) == -1 && error_slot == EACCES);
    mock_acl_error = 0;
    mock_acl_count = 0;
    mock_stat_info = (struct orb_stat){0};
    for (int i = 0; i < 6; ++i) credentials[i] = 0;
    stat_result = 0;

    assert(orb_test_ftruncate(25, 4) == 0);
    assert(orb_test_fsync(25) == 0);
    assert(orb_test_fdatasync(25) == 0);
    error_slot = 0;
    assert(orb_test_ftruncate(26, 4) == -1 && error_slot == EBADF);
    error_slot = 0;
    assert(orb_test_fsync(26) == -1 && error_slot == EBADF);
    error_slot = 0;
    assert(orb_test_ftruncate(25, -1) == -1 && error_slot == EINVAL);
    struct stat info;
    assert(orb_test_fstat(25, &info) == 0 && S_ISREG(info.st_mode)
           && info.st_size == 4 && (info.st_mode & 0777) == 0644
           && info.st_uid == 12 && info.st_gid == 34);
    assert(orb_test_fchmod(25, 0600) == 0);
    assert(orb_test_fchown(25, 56, 78) == 0
           && last_uid == 56 && last_gid == 78);
    error_slot = 0;
    assert(orb_test_fchown(26, 1, 2) == -1 && error_slot == EBADF);
    error_slot = 0;
    assert(orb_test_fstat(26, &info) == -1 && error_slot == EBADF);

    assert(orb_test_getpid() == 173);
    uid_t real_uid = 9, effective_uid = 9, saved_uid = 9;
    gid_t real_gid = 9, effective_gid = 9, saved_gid = 9;
    assert(getresuid(&real_uid, &effective_uid, &saved_uid) == 0);
    assert(real_uid == 0 && effective_uid == 0 && saved_uid == 0);
    assert(getresgid(&real_gid, &effective_gid, &saved_gid) == 0);
    assert(real_gid == 0 && effective_gid == 0 && saved_gid == 0);
    assert(setresuid(0, 1234, 0) == 0);
    assert(getuid() == 0 && geteuid() == 1234);
    assert(getresuid(&real_uid, &effective_uid, &saved_uid) == 0);
    assert(real_uid == 0 && effective_uid == 1234 && saved_uid == 0);
    assert(seteuid(0) == 0 && geteuid() == 0);
    assert(setresuid(1234, 1234, 1234) == 0);
    assert(getuid() == 1234 && geteuid() == 1234);
    error_slot = 0;
    assert(setuid(0) == -1 && error_slot == EPERM);
    for (int i = 0; i < 6; ++i) credentials[i] = 0;
    assert(getuid() == 0 && geteuid() == 0);
    assert(orb_test_isatty(0) == 0);
    check_sleep();
    return 0;
}

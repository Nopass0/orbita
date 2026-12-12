/* Exercise <unistd.h> against a counted descriptor model. */
#include <assert.h>
#include <stdint.h>
#include <limits.h>
#include <string.h>
#include "errno.h"
#include "orbita.h"
#include "unistd.h"

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

static int64_t read_result, write_result, close_result, seek_result, stat_result;
static unsigned read_calls, write_calls, close_calls, seek_calls, stat_calls;
static uint64_t last_token;
static size_t last_length;
static int64_t last_offset;
static unsigned last_origin;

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

int64_t orb_fd_seek(uint64_t token, int64_t offset, unsigned origin) {
    ++seek_calls;
    last_token = token;
    last_offset = offset;
    last_origin = origin;
    return seek_result;
}

int64_t orb_std_stat(const void *path, size_t length, struct orb_stat *out) {
    ++stat_calls;
    (void)path;
    (void)length;
    if (out) *out = (struct orb_stat){0};
    return stat_result;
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

    assert(orb_test_getpid() == 1);
    assert(orb_test_isatty(0) == 0);
    check_sleep();
    return 0;
}

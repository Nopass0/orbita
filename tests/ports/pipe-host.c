/* Host check of the POSIX pipe facade over a mocked kernel pipe. */
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#include "orbita.h"

int orb_pipe_is_fd(int fd);
int64_t orb_pipe_poll_fd(int fd);
ssize_t orb_pipe_read_fd(int fd, void *buffer, size_t count);
ssize_t orb_pipe_write_fd(int fd, const void *buffer, size_t count);
int orb_pipe_close_fd(int fd);
int orb_test_thrd_sleep(const struct timespec *duration, struct timespec *remaining);

static unsigned char ring[16];
static size_t ring_count;
static size_t ring_read;
static size_t ring_write;
static int reader_open;
static int writer_open;
static int create_fail;
static int partial_writes;
static int busy_reads;
static int busy_writes;
static int sleep_calls;
static int sigpipes;
static int interrupt_reads;
static int interrupt_writes;
static int interrupt_mode;
static int interrupt_state;
void orb_signal_broken_pipe(void) { ++sigpipes; }
void orb_signal_reset_interrupt(void) { interrupt_state = 0; }
int orb_signal_take_interrupt(void) {
    const int state = interrupt_state;
    interrupt_state = 0;
    return state;
}

int orb_test_thrd_sleep(const struct timespec *duration, struct timespec *remaining) {
    (void)duration;
    (void)remaining;
    ++sleep_calls;
    return 0;
}

int64_t orb_pipe_create(void) {
    if (create_fail) return -ORB_FS_DESCRIPTOR_LIMIT;
    ring_count = ring_read = ring_write = 0;
    reader_open = writer_open = 1;
    partial_writes = 0;
    busy_reads = busy_writes = 0;
    sleep_calls = 0;
    return 3;
}

int64_t orb_pipe_read(uint32_t id, void *out, size_t capacity) {
    assert(id == 3);
    if (!reader_open) return -ORB_FS_BAD_DESCRIPTOR;
    if (interrupt_reads > 0) {
        --interrupt_reads;
        interrupt_state = interrupt_mode;
        return -ORB_FS_INTERRUPTED;
    }
    if (busy_reads > 0) {
        --busy_reads;
        return -ORB_FS_BUSY;
    }
    if (ring_count == 0) return writer_open ? -ORB_FS_BUSY : 0;
    const size_t take = ring_count < capacity ? ring_count : capacity;
    unsigned char *bytes = out;
    for (size_t i = 0; i < take; ++i) {
        bytes[i] = ring[(ring_read + i) % sizeof ring];
    }
    ring_read = (ring_read + take) % sizeof ring;
    ring_count -= take;
    return (int64_t)take;
}

int64_t orb_pipe_write(uint32_t id, const void *data, size_t length) {
    assert(id == 3);
    if (!writer_open) return -ORB_FS_BAD_DESCRIPTOR;
    if (!reader_open) return -ORB_FS_NOT_FOUND;
    if (interrupt_writes > 0) {
        --interrupt_writes;
        interrupt_state = interrupt_mode;
        return -ORB_FS_INTERRUPTED;
    }
    if (busy_writes > 0) {
        --busy_writes;
        return -ORB_FS_BUSY;
    }
    size_t space = sizeof ring - ring_count;
    if (space == 0) return -ORB_FS_BUSY;
    size_t put = space < length ? space : length;
    if (partial_writes && put > 3) put = 3;
    const unsigned char *bytes = data;
    for (size_t i = 0; i < put; ++i) {
        ring[(ring_write + i) % sizeof ring] = bytes[i];
    }
    ring_write = (ring_write + put) % sizeof ring;
    ring_count += put;
    return (int64_t)put;
}

int64_t orb_pipe_close(uint32_t id, int write_end) {
    assert(id == 3);
    if (write_end) writer_open = 0;
    else reader_open = 0;
    return 0;
}

int64_t orb_pipe_status(uint32_t id) {
    assert(id == 3);
    int64_t bits = 0;
    if (ring_count != 0) bits |= 1;
    if (ring_count < sizeof ring && reader_open) bits |= 2;
    if (!writer_open) bits |= 4;
    if (!reader_open) bits |= 8;
    return bits;
}

int main(void) {
    int fds[2];
    assert(pipe(fds) == 0);
    assert(fds[0] == (int)(ORB_PIPE_FD_BASE | 3));
    assert(fds[1] == (int)(ORB_PIPE_FD_BASE | ORB_PIPE_FD_WRITE | 3));
    assert(orb_pipe_is_fd(fds[0]) && orb_pipe_is_fd(fds[1]));

    assert(orb_pipe_poll_fd(fds[0]) == 2);
    assert(orb_pipe_write_fd(fds[1], "ping", 4) == 4);
    assert(orb_pipe_poll_fd(fds[0]) == 3);
    char buffer[8];
    assert(orb_pipe_read_fd(fds[0], buffer, 4) == 4);
    assert(memcmp(buffer, "ping", 4) == 0);
    assert(orb_pipe_poll_fd(fds[0]) == 2);

    /* A blocking read retries after BUSY. */
    busy_reads = 1;
    assert(orb_pipe_write_fd(fds[1], "x", 1) == 1);
    assert(orb_pipe_read_fd(fds[0], buffer, 1) == 1 && buffer[0] == 'x');
    assert(sleep_calls == 1);

    /* Partial writes loop until the whole buffer is queued. */
    partial_writes = 1;
    busy_writes = 1;
    assert(orb_pipe_write_fd(fds[1], "abcdef", 6) == 6);
    assert(orb_pipe_read_fd(fds[0], buffer, 6) == 6 && memcmp(buffer, "abcdef", 6) == 0);
    assert(sleep_calls >= 2);

    orb_pipe_close_fd(fds[1]);
    {
        const int64_t bits = orb_pipe_poll_fd(fds[0]);
        assert((bits & 4) != 0 && (bits & 1) == 0);
    }
    assert(orb_pipe_read_fd(fds[0], buffer, 4) == 0);
    orb_pipe_close_fd(fds[0]);

    assert(pipe2(fds, O_NONBLOCK) == 0);
    assert(orb_pipe_read_fd(fds[0], buffer, 1) == -1 && errno == EAGAIN);
    assert(orb_pipe_write_fd(fds[1], "y", 1) == 1);
    assert(orb_pipe_read_fd(fds[0], buffer, 1) == 1 && buffer[0] == 'y');
    assert(orb_pipe_write_fd(fds[1], "y", 1) == 1);
    orb_pipe_close_fd(fds[0]);
    assert(sigpipes == 0);
    assert(orb_pipe_write_fd(fds[1], "z", 1) == -1 && errno == EPIPE);
    assert(sigpipes == 1);
    orb_pipe_close_fd(fds[1]);

    create_fail = 1;
    assert(pipe(fds) == -1 && errno == EMFILE);
    assert(pipe2(fds, 0x4000) == -1 && errno == EINVAL);

    /* A deliverable signal without SA_RESTART maps to EINTR; SA_RESTART retries. */
    create_fail = 0;
    assert(pipe(fds) == 0);
    interrupt_reads = 1;
    interrupt_mode = 1;
    errno = 0;
    assert(orb_pipe_read_fd(fds[0], buffer, 1) == -1 && errno == EINTR);
    assert(orb_pipe_write_fd(fds[1], "q", 1) == 1);
    interrupt_reads = 1;
    interrupt_mode = 2;
    assert(orb_pipe_read_fd(fds[0], buffer, 1) == 1 && buffer[0] == 'q');
    interrupt_writes = 1;
    interrupt_mode = 1;
    errno = 0;
    assert(orb_pipe_write_fd(fds[1], "z", 1) == -1 && errno == EINTR);
    interrupt_writes = 1;
    interrupt_mode = 2;
    assert(orb_pipe_write_fd(fds[1], "z", 1) == 1);
    orb_pipe_close_fd(fds[0]);
    orb_pipe_close_fd(fds[1]);
    return 0;
}

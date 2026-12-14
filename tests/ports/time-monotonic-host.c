#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <time.h>

static uint64_t ticks;
static unsigned reads;
static int last_error;

int *orb_errno_location(void) { return &last_error; }
uint64_t orb_std_millis(void) { ++reads; return ticks; }
int64_t orb_c_unix_seconds(void) {
    assert(!"monotonic calls must not read the RTC");
    return -1;
}
int orb_c_realtime_available(void) { return 0; }

static void check(uint64_t input, time_t sec, long nsec) {
    struct timespec out = {9, 17};
    ticks = input;
    last_error = ERANGE;
    const unsigned before = reads;
    assert(clock_gettime(CLOCK_MONOTONIC, &out) == 0);
    assert(out.tv_sec == sec && out.tv_nsec == nsec);
    assert(reads == before + 1 && last_error == ERANGE);
}

int main(void) {
    check(0, 0, 0);
    check(1, 0, 1000000L);
    check(999, 0, 999000000L);
    check(1000, 1, 0);
    check(1001, 1, 1000000L);
    check(UINT64_MAX, INT64_C(18446744073709551), 615000000L);
    struct timespec sentinel = {8, 42};
    const unsigned before = reads;
    assert(clock_gettime(-1, &sentinel) == -1 && errno == EINVAL);
    assert(sentinel.tv_sec == 8 && sentinel.tv_nsec == 42);
    last_error = 0;
    assert(clock_gettime(CLOCK_MONOTONIC, NULL) == -1 && errno == EINVAL);
    assert(reads == before);
    return 0;
}

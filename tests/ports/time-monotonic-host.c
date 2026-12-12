#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <time.h>

static int64_t rtc;
int64_t orb_rtc_seconds(void) { return rtc; }
static uint64_t ticks;
static unsigned reads;
static int last_error;

int *orb_errno_location(void) { return &last_error; }
uint64_t orb_std_millis(void) { ++reads; return ticks; }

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
    time_t stored = 42;
    assert(time(&stored) == 0 && stored == 0);
    rtc = INT64_C(4000000000);
    assert(time(NULL) == rtc);
    assert(timespec_get(&sentinel, 99) == 0 && sentinel.tv_sec == 8);
    assert(timespec_get(&sentinel, TIME_UTC) == TIME_UTC);
    assert(sentinel.tv_sec == rtc && sentinel.tv_nsec == 0);
    rtc = -3;
    assert(time(&stored) == -1 && stored == -1 && errno == EIO);
    assert(timespec_get(&sentinel, TIME_UTC) == 0 && errno == EIO);
    assert(sentinel.tv_sec == INT64_C(4000000000) && sentinel.tv_nsec == 0);
    return 0;
}

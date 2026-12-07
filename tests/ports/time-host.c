#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <time.h>

struct orb_c_tm {
    int tm_sec, tm_min, tm_hour, tm_mday, tm_mon, tm_year, tm_wday, tm_yday, tm_isdst;
};
struct orb_c_tm *orb_host_gmtime_r(const int64_t *timestamp, struct orb_c_tm *out);
struct orb_c_tm *orb_host_gmtime(const int64_t *timestamp);
double orb_host_difftime(int64_t later, int64_t earlier);

int *orb_errno_location(void) { return &errno; }

static int compare_date(int64_t stamp) {
    time_t input = (time_t)stamp;
    struct tm host;
    struct orb_c_tm test = {.tm_sec = -1};
    errno = EDOM;
    if (!gmtime_r(&input, &host)) {
        return !orb_host_gmtime_r(&stamp, &test) && errno == EOVERFLOW && test.tm_sec == -1;
    }
    return orb_host_gmtime_r(&stamp, &test) == &test
        && test.tm_sec == host.tm_sec && test.tm_min == host.tm_min && test.tm_hour == host.tm_hour
        && test.tm_mday == host.tm_mday && test.tm_mon == host.tm_mon && test.tm_year == host.tm_year
        && test.tm_wday == host.tm_wday && test.tm_yday == host.tm_yday
        && !test.tm_isdst && !host.tm_isdst && errno == EDOM;
}

int main(void) {
    const int64_t edge[] = {
        INT64_MIN, INT64_MIN + 1, -INT64_C(67768040609740801), -INT64_C(67768040609740800),
        -INT64_C(2203891200), -INT64_C(86401), -86400, -86399, -1, 0, 1, 86399, 86400,
        INT64_C(951782400), INT64_C(2147483647), INT64_C(2147483648), INT64_C(4107542400),
        INT64_C(67768036191676799), INT64_C(67768036191676800), INT64_MAX - 1, INT64_MAX
    };
    unsigned checks = 0;
    for (unsigned i = 0; i < sizeof edge / sizeof *edge; ++i) {
        if (!compare_date(edge[i])) return 1;
        ++checks;
        for (unsigned j = 0; j < sizeof edge / sizeof *edge; ++j) {
            if (orb_host_difftime(edge[i], edge[j]) != difftime((time_t)edge[i], (time_t)edge[j])) return 2;
        }
    }
    uint64_t state = UINT64_C(86400);
    for (unsigned i = 0; i < 32000; ++i) {
        state = state * UINT64_C(6364136223846793005) + 1;
        int64_t stamp = (int64_t)(state % UINT64_C(136000000000000000)) - INT64_C(68000000000000000);
        if (!compare_date(stamp)) {
            fprintf(stderr, "UTC mismatch for %lld\n", (long long)stamp);
            return 3;
        }
        ++checks;
    }
    for (int day = -4; day < 146097 + 4; ++day) {
        int64_t stamp = (int64_t)day * 86400 + 43199;
        if (!compare_date(stamp)) return 4;
        ++checks;
    }
    int64_t zero = 0, one = 1, over = INT64_MAX;
    struct orb_c_tm *slot = orb_host_gmtime(&zero);
    if (!slot || slot->tm_sec != 0 || orb_host_gmtime(&one) != slot || slot->tm_sec != 1
        || orb_host_gmtime(&over) || slot->tm_sec != 1 || errno != EOVERFLOW) return 5;
    if (orb_host_gmtime_r(NULL, slot) || errno != EINVAL
        || orb_host_gmtime_r(&zero, NULL) || errno != EINVAL) return 6;
    printf("C time: %u UTC date comparisons and 441 wide differences\n", checks);
}

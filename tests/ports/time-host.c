#define _GNU_SOURCE
#include <limits.h>
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

struct orb_c_tm {
    int tm_sec, tm_min, tm_hour, tm_mday, tm_mon, tm_year, tm_wday, tm_yday, tm_isdst;
};
struct orb_c_tm *orb_host_gmtime_r(const int64_t *timestamp, struct orb_c_tm *out);
struct orb_c_tm *orb_host_gmtime(const int64_t *timestamp);
double orb_host_difftime(int64_t later, int64_t earlier);
int64_t orb_host_timegm(struct orb_c_tm *stamp);
char *orb_host_asctime_r(const struct orb_c_tm *stamp, char *out);
char *orb_host_asctime(const struct orb_c_tm *stamp);
size_t orb_host_strftime(char *out, size_t cap, const char *fmt, const struct orb_c_tm *stamp);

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

static int same_fields(const struct orb_c_tm *a, const struct orb_c_tm *b) {
    return a->tm_year == b->tm_year && a->tm_mon == b->tm_mon && a->tm_mday == b->tm_mday
        && a->tm_hour == b->tm_hour && a->tm_min == b->tm_min && a->tm_sec == b->tm_sec
        && a->tm_yday == b->tm_yday && a->tm_wday == b->tm_wday && a->tm_isdst == b->tm_isdst;
}

static int compare_inverse(struct orb_c_tm input) {
    struct tm host = {.tm_year = input.tm_year, .tm_mon = input.tm_mon,
        .tm_mday = input.tm_mday, .tm_hour = input.tm_hour, .tm_min = input.tm_min,
        .tm_sec = input.tm_sec, .tm_isdst = input.tm_isdst};
    errno = 0;
    time_t expected = timegm(&host);
    int host_error = errno;
    struct orb_c_tm actual = input;
    errno = 0;
    int64_t stamp = orb_host_timegm(&actual);
    if (host_error) {
        return host_error == EOVERFLOW && stamp == -1 && errno == EOVERFLOW
            && same_fields(&actual, &input);
    }
    struct orb_c_tm normalized = {.tm_year = host.tm_year, .tm_mon = host.tm_mon,
        .tm_mday = host.tm_mday, .tm_hour = host.tm_hour, .tm_min = host.tm_min,
        .tm_sec = host.tm_sec, .tm_wday = host.tm_wday, .tm_yday = host.tm_yday, .tm_isdst = host.tm_isdst};
    return errno == 0 && stamp == expected && same_fields(&actual, &normalized);
}

static int bounded_random(uint64_t *state, unsigned span) {
    *state = *state * UINT64_C(6364136223846793005) + 1;
    return (int)((*state >> 33) % span) - (int)(span / 2);
}

static int compare_asctime(void) {
    int years[] = {1000, 1900, 1970, 2000, 9999};
    for (unsigned y = 0; y < sizeof years / sizeof *years; ++y) {
        for (int month = 0; month < 12; ++month) {
            for (int day = 1; day <= 31; ++day) {
                const int weekday = (month + day) % 7;
                struct orb_c_tm v = {.tm_year = years[y] - 1900, .tm_mon = month,
                    .tm_mday = day, .tm_wday = weekday, .tm_hour = 23, .tm_min = 59, .tm_sec = 60};
                struct tm host = {.tm_year = v.tm_year, .tm_mon = month,
                    .tm_mday = day, .tm_wday = weekday, .tm_hour = 23, .tm_min = 59, .tm_sec = 60};
                char expected[26], guarded[28];
                memset(guarded, '@', sizeof guarded);
                if (!asctime_r(&host, expected)) return 0;
                errno = EDOM;
                if (orb_host_asctime_r(&v, guarded + 1) != guarded + 1 || errno != EDOM
                    || memcmp(guarded + 1, expected, sizeof expected)
                    || guarded[0] != '@' || guarded[27] != '@') return 0;
            }
        }
    }
    struct orb_c_tm t = {.tm_year = 70, .tm_mon = 0, .tm_mday = 1, .tm_wday = 4};
    char memory[26];
    memset(memory, 'q', sizeof memory);
    char *slot = orb_host_asctime(&t);
    if (!slot || strcmp(slot, "Thu Jan  1 00:00:00 1970\n")) return 0;
    t.tm_year = INT_MAX;
    if (orb_host_asctime(&t) || errno != EOVERFLOW || strcmp(slot, "Thu Jan  1 00:00:00 1970\n")
        || orb_host_asctime_r(&t, memory) || errno != EOVERFLOW) return 0;
    t.tm_year = INT_MIN;
    if (orb_host_asctime_r(&t, memory) || errno != EOVERFLOW) return 0;
    t.tm_year = 70;
    t.tm_wday = -1;
    if (orb_host_asctime_r(&t, memory) || errno != EINVAL
        || orb_host_asctime_r(NULL, memory) || errno != EINVAL
        || orb_host_asctime_r(&t, NULL) || errno != EINVAL) return 0;
    for (unsigned i = 0; i < sizeof memory; ++i) {
        if (memory[i] != 'q') return 0;
    }
    t.tm_wday = 4;
    t.tm_sec = 1;
    return orb_host_asctime(&t) == slot && !strcmp(slot, "Thu Jan  1 00:00:01 1970\n");
}

static int compare_strftime(void) {
    static const char *const formats[] = {
        "%F %T", "%D %R %I %p", "%a %A %b %h %B", "%C/%y/%Y [%j,%u,%w]",
        "%e %d %m %% %n%t", "%H:%M:%S", "plain text", "%c | %x | %X | %r"
    };
    int count = 0;
    for (int64_t time = -INT64_C(2208988800); time <= INT64_C(4102444800); time += INT64_C(1234567)) {
        const time_t ts = (time_t)time;
        struct tm host;
        struct orb_c_tm candidate;
        if (!gmtime_r(&ts, &host) || !orb_host_gmtime_r(&time, &candidate)) return 0;
        for (size_t i = 0; i < sizeof formats / sizeof *formats; ++i) {
            char expected[96], guarded[98];
            size_t n = strftime(expected, sizeof expected, formats[i], &host);
            if (!n) return 0;
            memset(guarded, '@', sizeof guarded);
            errno = EDOM;
            if (orb_host_strftime(guarded + 1, n + 1, formats[i], &candidate) != n
                || errno != EDOM || memcmp(guarded + 1, expected, n + 1)
                || guarded[0] != '@' || guarded[n + 2] != '@') return 0;
            memset(guarded, '@', sizeof guarded);
            if (orb_host_strftime(guarded + 1, n, formats[i], &candidate) != 0 || errno != ERANGE) return 0;
            for (size_t j = 0; j < sizeof guarded; ++j) if (guarded[j] != '@') return 0;
            ++count;
        }
    }
    struct orb_c_tm invalid = {.tm_year = INT_MAX, .tm_wday = -1};
    char out[24];
    memset(out, '@', sizeof out);
    for (size_t i = 0; i < 6; ++i) {
        static const char *const bad[] = {"literal %Q", "literal %E", "literal %", "%a", "%Y", "%F"};
        errno = EDOM;
        if (orb_host_strftime(out, sizeof out, bad[i], &invalid) != 0 ||
            errno != (i >= 4 ? EOVERFLOW : EINVAL)) return 0;
        for (size_t j = 0; j < sizeof out; ++j) if (out[j] != '@') return 0;
    }
    errno = EDOM;
    if (orb_host_strftime(out, 0, "%Y", &invalid) || errno != EDOM || out[0] != '@') return 0;
    if (orb_host_strftime(out, sizeof out, "", &invalid) || errno != EDOM ||
        out[0] != '\0' || out[1] != '@') return 0;
    for (int isdst = -1; isdst <= 1; ++isdst) {
        const struct orb_c_tm date = {.tm_isdst = isdst};
        const char *expected = isdst < 0 ? "[]" : "[+0000/UTC]";
        const size_t n = strlen(expected);
        memset(out, '@', sizeof out);
        errno = EDOM;
        if (orb_host_strftime(out + 1, n + 1, isdst < 0 ? "[%z%Z]" : "[%z/%Z]", &date) != n
            || errno != EDOM || strcmp(out + 1, expected) || out[0] != '@' || out[n + 2] != '@')
            return 0;
    }
    printf("C strftime subset: %d exact host comparisons with buffer guards\n", count);
    return count > 30000;
}

static int compare_week_dates(void) {
    const char *fmt = "%G-W%V-%u %g %U %W";
    unsigned count = 0;
    /* Every day of one complete Gregorian cycle, including year boundaries. */
    for (int64_t t = INT64_C(946684800); t < INT64_C(13569465600); t += 86400) {
        time_t instant = (time_t)t;
        struct tm host;
        struct orb_c_tm orb;
        char expected[40], guarded[42];
        if (!gmtime_r(&instant, &host) || !orb_host_gmtime_r(&t, &orb)) return 0;
        size_t n = strftime(expected, sizeof expected, fmt, &host);
        if (!n) return 0;
        memset(guarded, '@', sizeof guarded);
        errno = EDOM;
        if (orb_host_strftime(guarded + 1, n + 1, fmt, &orb) != n
            || errno != EDOM || memcmp(expected, guarded + 1, n + 1)
            || guarded[0] != '@' || guarded[n + 2] != '@') return 0;
        memset(guarded, '@', sizeof guarded);
        if (orb_host_strftime(guarded + 1, n, fmt, &orb) || errno != ERANGE) return 0;
        for (size_t i = 0; i < sizeof guarded; ++i) if (guarded[i] != '@') return 0;
        ++count;
    }
    for (size_t i = 0; i < 5; ++i) {
        static const struct orb_c_tm invalid[] = {
            {.tm_year = 121, .tm_yday = 365, .tm_wday = 3},
            {.tm_year = 121, .tm_yday = 1, .tm_wday = -1},
            {.tm_year = 121, .tm_yday = -1, .tm_wday = 1},
            {.tm_year = -900, .tm_yday = 0, .tm_wday = 5},
            {.tm_year = 8099, .tm_yday = 364, .tm_wday = 1},
        };
        char out[28];
        memset(out, '@', sizeof out);
        if (orb_host_strftime(out, sizeof out, "prefix %G %V", &invalid[i])
            || errno != (i < 3 ? EINVAL : EOVERFLOW)) return 0;
        for (size_t j = 0; j < sizeof out; ++j) if (out[j] != '@') return 0;
    }
    printf("C strftime weeks: %u exact day comparisons with buffer guards\n", count);
    return count == 146097;
}

int main(void) {
    if (!compare_asctime()) return 10;
    if (!compare_strftime()) return 11;
    if (!compare_week_dates()) return 12;
    puts("C asctime: 1860 host comparisons, bounds and unchanged failed result");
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
    const struct orb_c_tm inverse_edges[] = {
        {.tm_year = 70, .tm_mday = 1, .tm_sec = -1, .tm_isdst = 1, .tm_wday = 99, .tm_yday = 99},
        {.tm_year = 100, .tm_mon = 1, .tm_mday = 30},
        {.tm_year = 0, .tm_mon = 1, .tm_mday = 29},
        {.tm_year = -1901, .tm_mon = -13, .tm_mday = 0, .tm_hour = -1},
        {.tm_year = INT_MIN, .tm_mon = -12, .tm_mday = 1},
        {.tm_year = INT_MAX, .tm_mon = 12, .tm_mday = 1},
        {.tm_year = INT_MAX, .tm_mon = -12, .tm_mday = INT_MAX, .tm_hour = INT_MIN},
        {.tm_year = INT_MIN, .tm_mon = INT_MAX, .tm_mday = INT_MIN, .tm_min = INT_MAX},
        {.tm_year = INT_MAX, .tm_mon = INT_MIN, .tm_mday = INT_MAX, .tm_sec = INT_MIN},
        {.tm_year = INT_MAX, .tm_mon = 0, .tm_mday = 1},
        {.tm_year = INT_MIN, .tm_mon = 0, .tm_mday = 1},
    };
    unsigned inverse_checks = 0;
    for (unsigned i = 0; i < sizeof inverse_edges / sizeof *inverse_edges; ++i) {
        if (!compare_inverse(inverse_edges[i])) return 7;
        ++inverse_checks;
    }
    for (unsigned i = 0; i < 24000; ++i) {
        struct orb_c_tm parts = {0};
        parts.tm_year = i & 1 ? bounded_random(&state, 5000000)
            : (i & 2 ? INT_MAX - (int)(i % 300) : INT_MIN + (int)(i % 300));
        parts.tm_mon = bounded_random(&state, 9600);
        parts.tm_mday = bounded_random(&state, 18000);
        parts.tm_hour = bounded_random(&state, 150000);
        parts.tm_min = bounded_random(&state, 150000);
        parts.tm_sec = bounded_random(&state, 150000);
        parts.tm_yday = -7;
        parts.tm_wday = 56;
        parts.tm_isdst = 1;
        if (!compare_inverse(parts)) {
            fprintf(stderr, "UTC inverse mismatch: case %u in year-offset %d\n", i, parts.tm_year);
            return 8;
        }
        ++inverse_checks;
    }
    if (orb_host_timegm(NULL) != -1 || errno != EINVAL) return 9;
    printf("C timegm: %u UTC normalization comparisons and EINVAL guard\n", inverse_checks);
}

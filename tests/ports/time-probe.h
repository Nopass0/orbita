#ifndef ORBITA_TIME_PROBE_H
#define ORBITA_TIME_PROBE_H
#include <errno.h>
#include <stdint.h>
#include <time.h>
#include <wchar.h>
#include <string.h>

static int utc_probe(void) {
    time_t epoch = 0, before = -1, leap = INT64_C(951782400);
    time_t beyond = INT64_MAX, below = INT64_MIN;
    struct tm value;
    errno = EDOM;
    if (gmtime_r(&before, &value) != &value
        || value.tm_year != 69 || value.tm_mon != 11 || value.tm_mday != 31
        || value.tm_hour != 23 || value.tm_min != 59 || value.tm_sec != 59
        || value.tm_wday != 3 || value.tm_yday != 364 || value.tm_isdst) return 0;
    struct tm *slot = gmtime(&epoch);
    if (!slot || slot->tm_year != 70 || slot->tm_wday != 4 || slot->tm_mday != 1) return 0;
    if (gmtime(&leap) != slot || slot->tm_year != 100 || slot->tm_mon != 1
        || slot->tm_mday != 29 || slot->tm_yday != 59 || slot->tm_wday != 2) return 0;
    if (difftime(beyond, beyond - 1) != 1.0 || difftime(below, below + 1) != -1.0
        || difftime(beyond, below) != 18446744073709551616.0
        || difftime(below, beyond) != -18446744073709551616.0 || errno != EDOM) return 0;
    if (gmtime_r(&beyond, &value) || errno != EOVERFLOW || value.tm_mday != 31
        || gmtime_r(&below, &value) || errno != EOVERFLOW || value.tm_sec != 59) return 0;
    if (gmtime_r(0, &value) || errno != EINVAL || gmtime_r(&leap, 0) || errno != EINVAL) return 0;
    struct tm inverse = {0, 0, 0, 0, 0, 0, 0, 0, 0};
    inverse.tm_year = 70;
    inverse.tm_mday = 1;
    inverse.tm_sec = -1;
    inverse.tm_isdst = 1;
    errno = 0;
    if (timegm(&inverse) != -1 || errno || inverse.tm_year != 69
        || inverse.tm_mon != 11 || inverse.tm_mday != 31 || inverse.tm_sec != 59
        || inverse.tm_wday != 3 || inverse.tm_yday != 364 || inverse.tm_isdst) return 0;
    inverse.tm_year = 100;
    inverse.tm_mon = 1;
    inverse.tm_mday = 30;
    inverse.tm_hour = 0;
    inverse.tm_min = 0;
    inverse.tm_sec = 0;
    if (timegm(&inverse) != INT64_C(951868800) || inverse.tm_mon != 2
        || inverse.tm_mday != 1 || inverse.tm_wday != 3 || inverse.tm_yday != 60) return 0;
    inverse.tm_year = INT32_MAX;
    inverse.tm_mon = 12;
    if (timegm(&inverse) != -1 || errno != EOVERFLOW || inverse.tm_mon != 12
        || inverse.tm_year != INT32_MAX || inverse.tm_mday != 1) return 0;
    if (timegm(0) != -1 || errno != EINVAL) return 0;
    errno = EDOM;
    return 1;
}
static int calendar_text_probe(void) {
    time_t epoch = 0, leap = INT64_C(951782400);
    struct tm value;
    char buf[28];
    memset(buf, '@', sizeof buf);
    errno = EDOM;
    if (!gmtime_r(&epoch, &value) || asctime_r(&value, buf + 1) != buf + 1
        || strcmp(buf + 1, "Thu Jan  1 00:00:00 1970\n") || buf[0] != '@'
        || buf[27] != '@' || errno != EDOM) return 0;
    char *slot = asctime(&value);
    if (!slot || strcmp(slot, buf + 1)) return 0;
    value.tm_year = INT32_MAX;
    if (asctime_r(&value, buf + 1) || errno != EOVERFLOW || asctime(&value)
        || errno != EOVERFLOW || strcmp(slot, buf + 1)) return 0;
    value.tm_year = 70;
    value.tm_mon = -1;
    if (asctime_r(&value, buf + 1) || errno != EINVAL
        || strcmp(buf + 1, "Thu Jan  1 00:00:00 1970\n")) return 0;
    errno = EDOM;
    return gmtime_r(&leap, &value) && asctime(&value) == slot
        && !strcmp(slot, "Tue Feb 29 00:00:00 2000\n") && errno == EDOM;
}
static int calendar_format_probe(void) {
    time_t stamp = INT64_C(951782400);
    struct tm value;
    char result[48];
    memset(result, '@', sizeof result);
    const char *fmt = "%F %T %a %j %%";
    const char expected[] = "2000-02-29 00:00:00 Tue 060 %";
    const size_t capacity = sizeof expected;
    errno = EDOM;
    if (!gmtime_r(&stamp, &value) || strftime(result + 1, capacity, fmt, &value) != capacity - 1 ||
        strcmp(result + 1, expected) || result[0] != '@' || result[capacity + 1] != '@' || errno != EDOM)
        return 0;
    if (strftime(result + 1, capacity - 1, fmt, &value) || errno != ERANGE ||
        strcmp(result + 1, expected) || result[capacity + 1] != '@') return 0;
    wchar_t calendar[32];
    if (wcsftime(calendar, 32, L"\u2605 %EY %Om %z %Z", &value) != 19
        || wcscmp(calendar, L"\u2605 2000 02 +0000 UTC")) return 0;
    return !strftime(result + 1, 47, "unknown %Q", &value) && errno == EINVAL &&
           !strcmp(result + 1, expected);
}
static int calendar_week_probe(void) {
    time_t stamp = INT64_C(1609459200);
    struct tm value;
    static const char first[] = "2020-W53-5 20 00 00";
    const char *fmt = "%G-W%V-%u %g %U %W";
    char out[sizeof first + 2];
    memset(out, '@', sizeof out);
    errno = EDOM;
    if (!gmtime_r(&stamp, &value)
        || strftime(out + 1, sizeof first, fmt, &value) != sizeof first - 1
        || strcmp(out + 1, first) || errno != EDOM || out[0] != '@'
        || out[sizeof first + 1] != '@') return 0;
    if (strftime(out + 1, sizeof first - 1, fmt, &value) || errno != ERANGE
        || strcmp(out + 1, first)) return 0;
    stamp += 3 * 86400;
    if (!gmtime_r(&stamp, &value)
        || strftime(out + 1, sizeof first, fmt, &value) != sizeof first - 1
        || strcmp(out + 1, "2021-W01-1 21 01 01")) return 0;
    value.tm_wday = -1;
    return !strftime(out + 1, sizeof first, "prefix %V", &value)
        && errno == EINVAL && !strcmp(out + 1, "2021-W01-1 21 01 01");
}
/* Check mixed calendar templates and guard the entire output on failure. */
static int calendar_c_locale_probe(void) {    const time_t stamp = 0;
    struct tm value;
    static const char expected[] = "Thu Jan  1 12:00:00 1970 | 01/01/70 | 12:00:00 | 12:00:00 PM";
    static const char format[] = "%c | %x | %X | %r";
    char out[sizeof expected + 2];
    memset(out, '@', sizeof out);
    if (!gmtime_r(&stamp, &value)) return 0;
    value.tm_hour = 12;
    errno = EDOM;
    if (strftime(out + 1, sizeof expected, format, &value) != sizeof expected - 1
        || strcmp(out + 1, expected) || errno != EDOM || out[0] != '@'
        || out[sizeof expected + 1] != '@') return 0;
    if (strftime(out + 1, sizeof expected - 1, format, &value) || errno != ERANGE
        || strcmp(out + 1, expected)) return 0;
    value.tm_min = 60;
    return !strftime(out + 1, sizeof expected, "literal %x %c", &value)
        && errno == EINVAL && !strcmp(out + 1, expected);
}
/* Local time is UTC in the fixed C locale: no zone database is installed. */
static int clock_resolution_probe(void) {
    struct timespec out = {-8, 777};
    errno = EDOM;
    if (clock_getres(CLOCK_REALTIME, &out) != 0 || out.tv_sec != 1 ||
        out.tv_nsec != 0 || errno != EDOM ||
        clock_getres(CLOCK_REALTIME, NULL) != 0 || errno != EDOM) return 0;
    if (clock_getres(CLOCK_MONOTONIC, &out) != 0 || out.tv_sec != 0 ||
        out.tv_nsec != 1000000L || errno != EDOM ||
        clock_getres(CLOCK_MONOTONIC, NULL) != 0 || errno != EDOM) return 0;
    return clock_getres(-1, &out) == -1 && errno == EINVAL &&
        out.tv_sec == 0 && out.tv_nsec == 1000000L;
}

static int wall_resolution_probe(void) {
    struct timespec out = {-8, 777};
    errno = EDOM;
    if (timespec_getres(&out, TIME_UTC) != TIME_UTC ||
        out.tv_sec != 1 || out.tv_nsec != 0 || errno != EDOM ||
        timespec_getres(NULL, TIME_UTC) != TIME_UTC || errno != EDOM) return 0;
    return timespec_getres(&out, -1) == 0 && errno == EINVAL &&
        out.tv_sec == 1 && out.tv_nsec == 0;
}

static int realtime_probe(void) {
    time_t stored = -9;
    struct timespec ts = { -8, 777 };
    errno = EDOM;
    const time_t before = time(&stored);
    if (before < INT64_C(946684800) || stored != before || errno != EDOM) return 0;
    if (timespec_get(&ts, TIME_UTC) != TIME_UTC || ts.tv_nsec != 0 || errno != EDOM)
        return 0;
    struct timespec posix = {-7, 123};
    if (clock_gettime(CLOCK_REALTIME, &posix) != 0 || posix.tv_nsec != 0 || errno != EDOM)
        return 0;
    const time_t after = time(NULL);
    if (ts.tv_sec < before || ts.tv_sec > after || posix.tv_sec < before ||
        posix.tv_sec > after || errno != EDOM) return 0;
    const time_t cached = ts.tv_sec;
    return !timespec_get(&ts, -1) && errno == EINVAL && ts.tv_sec == cached && ts.tv_nsec == 0;
}

static int local_calendar_probe(void) {
    const time_t epoch = 0;
    struct tm value;
    errno = EDOM;
    time_t stored = 0;
    struct timespec now;
    if (time(&stored) < 1 || stored < 1 || errno != EDOM
        || timespec_get(&now, TIME_UTC) != TIME_UTC || now.tv_nsec != 0
        || now.tv_sec < stored || now.tv_sec - stored > 60) return 0;
    if (!localtime_r(&epoch, &value) || value.tm_year != 70 || value.tm_mon != 0
        || value.tm_mday != 1 || value.tm_wday != 4 || value.tm_yday != 0
        || value.tm_hour || value.tm_min || value.tm_sec || value.tm_isdst) return 0;
    struct tm *slot = localtime(&epoch);
    if (!slot || slot->tm_mday != 1 || slot != localtime(&epoch)) return 0;
    struct tm inverse = {0, 0, 0, 0, 0, 0, 0, 0, 0};
    inverse.tm_year = 70;
    inverse.tm_mday = 1;
    errno = 0;
    if (mktime(&inverse) != 0 || errno != 0 || inverse.tm_wday != 4
        || inverse.tm_yday != 0) return 0;
    char text[26];
    memset(text, '@', sizeof text);
    if (!ctime_r(&epoch, text) || strcmp(text, "Thu Jan  1 00:00:00 1970\n")) return 0;
    if (!ctime(&epoch) || strcmp(ctime(&epoch), text)) return 0;
    const time_t beyond = INT64_MAX;
    if (ctime_r(&beyond, text) || errno != EOVERFLOW) return 0;
    errno = EDOM;
    return 1;
}
#endif

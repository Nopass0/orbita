#ifndef ORBITA_TIME_PROBE_H
#define ORBITA_TIME_PROBE_H
#include <errno.h>
#include <stdint.h>
#include <time.h>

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
    errno = EDOM;
    return 1;
}
#endif

#include <errno.h>
#include <limits.h>
#include <stddef.h>
#include <time.h>

enum { SECONDS_PER_DAY = 86400, DAYS_PER_400_YEARS = 146097 };

static int leap_year(int64_t year) {
    return year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
}

double difftime(time_t later, time_t earlier) {
    /* Unsigned subtraction represents the full nonnegative difference
       even when the operands straddle zero. Round only once, at conversion. */
    if (later >= earlier) return (double)((uint64_t)later - (uint64_t)earlier);
    return -(double)((uint64_t)earlier - (uint64_t)later);
}

struct tm *gmtime_r(const time_t *timestamp, struct tm *out) {
    if (!timestamp || !out) {
        errno = EINVAL;
        return NULL;
    }
    int64_t days = *timestamp / SECONDS_PER_DAY;
    int seconds = (int)(*timestamp % SECONDS_PER_DAY);
    if (seconds < 0) {
        seconds += SECONDS_PER_DAY;
        --days;
    }
    /* Each 400-year interval starting on January 1 contains 146097
       days. Floor the cycle index so its residual day is nonnegative. */
    int64_t cycle = days / DAYS_PER_400_YEARS;
    int day = (int)(days % DAYS_PER_400_YEARS);
    if (day < 0) {
        day += DAYS_PER_400_YEARS;
        --cycle;
    }
    int64_t year = 1970 + cycle * 400;
    for (;;) {
        int count = 365 + leap_year(year);
        if (day < count) break;
        day -= count;
        ++year;
    }
    int64_t offset = year - 1900;
    if (offset < INT_MIN || offset > INT_MAX) {
        errno = EOVERFLOW;
        return NULL;
    }
    struct tm value = {0};
    value.tm_year = (int)offset;
    value.tm_yday = day;
    value.tm_wday = (int)((days + 4) % 7);
    if (value.tm_wday < 0) value.tm_wday += 7;
    static const unsigned char month_days[] = {31,28,31,30,31,30,31,31,30,31,30,31};
    for (int month = 0; month < 12; ++month) {
        int count = month_days[month] + (month == 1 && leap_year(year));
        if (day < count) {
            value.tm_mon = month;
            value.tm_mday = day + 1;
            break;
        }
        day -= count;
    }
    value.tm_hour = seconds / 3600;
    value.tm_min = seconds / 60 % 60;
    value.tm_sec = seconds % 60;
    *out = value;
    return out;
}

struct tm *gmtime(const time_t *timestamp) {
    static struct tm result;
    return gmtime_r(timestamp, &result);
}

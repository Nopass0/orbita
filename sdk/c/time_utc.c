#include <errno.h>
#include <limits.h>
#include <stddef.h>
#include <time.h>

enum { SECONDS_PER_DAY = 86400, DAYS_PER_400_YEARS = 146097 };

static int leap_year(int64_t year) {
    return year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
}

/* Return the length of zero-based Gregorian month 0 through 11. */
static int utc_month_days(int64_t year, int month) {
    static const unsigned char lengths[] = {31,28,31,30,31,30,31,31,30,31,30,31};
    return lengths[month] + (month == 1 && leap_year(year));
}

/* Floor division for any signed value and a positive divisor. */
static int64_t floor_div(int64_t value, int64_t divisor) {
    return value / divisor - (value % divisor < 0);
}

/* Cumulative Gregorian leap days strictly before January 1 of year. */
static int64_t leaps_before(int64_t year) {
    int64_t last = year - 1;
    return floor_div(last, 4) - floor_div(last, 100) + floor_div(last, 400);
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
    for (int month = 0; month < 12; ++month) {
        int count = utc_month_days(year, month);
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

time_t time(time_t *out) {
    errno = ENOSYS;
    if (out) *out = (time_t)-1;
    return (time_t)-1;
}

struct tm *localtime_r(const time_t *timestamp, struct tm *out) {
    return gmtime_r(timestamp, out);
}

struct tm *localtime(const time_t *timestamp) {
    return gmtime(timestamp);
}

time_t timegm(struct tm *value) {
    if (!value) {
        errno = EINVAL;
        return (time_t)-1;
    }
    /* For 32-bit tm fields, normalizing months gives |year| < 2.4e9.
       The complete day-to-second conversion, including any signed field
       offsets, therefore stays below 8e16 seconds in magnitude. */
    _Static_assert(INT_MAX == 2147483647 && INT_MIN == (-2147483647 - 1),
                   "Orbita struct tm normalization assumes 32-bit int fields");
    int64_t shift = floor_div(value->tm_mon, 12);
    int64_t year = (int64_t)value->tm_year + 1900 + shift;
    int month = (int)((int64_t)value->tm_mon - shift * 12);
    int64_t days = (year - 1970) * 365 + leaps_before(year) - leaps_before(1970);
    for (int m = 0; m < month; ++m) days += utc_month_days(year, m);
    days += (int64_t)value->tm_mday - 1;
    time_t stamp = days * SECONDS_PER_DAY + (int64_t)value->tm_hour * 3600
        + (int64_t)value->tm_min * 60 + value->tm_sec;
    /* This also checks the final encoded tm_year (after every carry),
       and leaves all input fields alone if the result is out of range. */
    return gmtime_r(&stamp, value) ? stamp : (time_t)-1;
}

/* Local time has no time zone in the fixed C locale, so this is timegm. */
time_t mktime(struct tm *value) {
    return timegm(value);
}


/* Legacy calendar formatting is independent of clock, locale and allocation. */
static void decimal_pair(char *out, int value) {
    out[0] = (char)('0' + value / 10);
    out[1] = (char)('0' + value % 10);
}

char *asctime_r(const struct tm *value, char *out) {
    static const char weekdays[7][4] = {"Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"};
    static const char months[12][4] = {"Jan", "Feb", "Mar", "Apr", "May", "Jun",
                                      "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"};

    if (!value || !out || (unsigned)value->tm_wday > 6 || (unsigned)value->tm_mon > 11
        || value->tm_mday < 1 || value->tm_mday > 31 || (unsigned)value->tm_hour > 23
        || (unsigned)value->tm_min > 59 || (unsigned)value->tm_sec > 60) {
        errno = EINVAL;
        return NULL;
    }
    if (value->tm_year < 1000 - 1900 || value->tm_year > 9999 - 1900) {
        errno = EOVERFLOW;
        return NULL;
    }

    int year = value->tm_year + 1900;
    char record[] = "Sun Jan  1 00:00:00 1970\n";
    for (size_t i = 0; i < 3; ++i) {
        record[i] = weekdays[value->tm_wday][i];
        record[4 + i] = months[value->tm_mon][i];
    }
    decimal_pair(record + 8, value->tm_mday);
    if (value->tm_mday < 10) record[8] = ' ';
    decimal_pair(record + 11, value->tm_hour);
    decimal_pair(record + 14, value->tm_min);
    decimal_pair(record + 17, value->tm_sec);
    decimal_pair(record + 20, year / 100);
    decimal_pair(record + 22, year % 100);
    for (size_t i = 0; i < sizeof record; ++i) out[i] = record[i];
    return out;
}

char *asctime(const struct tm *value) {
    static char out[26];
    return asctime_r(value, out);
}

char *ctime_r(const time_t *timestamp, char *out) {
    struct tm value;
    if (!timestamp || !out) {
        errno = EINVAL;
        return NULL;
    }
    if (!gmtime_r(timestamp, &value)) return NULL;
    return asctime_r(&value, out);
}

char *ctime(const time_t *timestamp) {
    static char out[26];
    return ctime_r(timestamp, out);
}

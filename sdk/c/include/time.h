#ifndef ORBITA_FREESTANDING_TIME_H
#define ORBITA_FREESTANDING_TIME_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Orbita x86-64 C SDK: seconds from 1970-01-01 00:00:00 UTC, with
 * a signed range and exactly 86,400 seconds per civil day. */
typedef int64_t time_t;

/* Calendar breakdown and the C11 threads timeout type. */
struct timespec {
    time_t tv_sec;
    long tv_nsec;
};

/* Orbita C SDK subset: CLOCK_MONOTONIC uses whole TIME_MS milliseconds;
 * CLOCK_REALTIME reads whole epoch seconds from the RTC configured for UTC.
 * Equal readings are allowed; only the monotonic clock cannot go backward.
 * Return -1 on failure without changing out: EINVAL for bad ID or null out,
 * ENOSYS for an unavailable RTC ABI, EIO for an invalid RTC reading. */
typedef int clockid_t;
#define CLOCK_REALTIME 0
#define CLOCK_MONOTONIC 1
int clock_gettime(clockid_t clock, struct timespec *out);

/* Source granularity, not a health/accuracy check: 1 ms for monotonic, 1 s
 * for realtime. Null out is allowed. Failure returns -1 with EINVAL for
 * an unknown clock or ENOSYS for an unavailable RTC ABI, leaving out alone. */
int clock_getres(clockid_t clock, struct timespec *out);

struct tm {
    int tm_sec;   /* 0–59; leap seconds are not represented. */
    int tm_min;   /* 0–59 */
    int tm_hour;  /* 0–23 */
    int tm_mday;  /* 1–31 */
    int tm_mon;   /* 0–11, January is zero. */
    int tm_year;  /* Gregorian year minus 1900. */
    int tm_wday;  /* 0–6, Sunday is zero. */
    int tm_yday;  /* 0–365, January 1 is zero. */
    int tm_isdst; /* Always 0 for UTC. */
};

/* Return later minus earlier in seconds as a double, rounded to the
 * precision of double. Subtraction never overflows the signed type. */
double difftime(time_t later, time_t earlier);

/* Read epoch seconds from the RTC configured for UTC. The clock has
 * one-second resolution and is not monotonic. On failure, return -1 and
 * write -1 to non-null out; errno is ENOSYS (ABI unavailable) or EIO. */
time_t time(time_t *out);

#define TIME_UTC 1
/* C11 UTC wall clock. Success returns TIME_UTC and stores tv_nsec=0.
 * Otherwise returns 0, with EINVAL, ENOSYS or EIO; an existing out is unchanged. */
int timespec_get(struct timespec *out, int base);

/* C23: report TIME_UTC resolution (one second), not the current time.
 * A null out queries support only. Return TIME_UTC on success without
 * changing errno, or 0 with EINVAL (base) / ENOSYS (RTC ABI unavailable).
 * A failure never changes a non-null out. */
int timespec_getres(struct timespec *out, int base);

/* Convert *timestamp to UTC into caller-owned *out. Returns out on
 * success, or null with EINVAL for a null pointer or EOVERFLOW for
 * a year outside tm_year. Failure leaves *out unchanged. */
struct tm *gmtime_r(const time_t *timestamp, struct tm *out);
/* Same UTC conversion using one application-local static buffer.
 * The next successful gmtime call overwrites the previous result. */
struct tm *gmtime(const time_t *timestamp);
/* Orbita has no time zone database: local time is UTC in the fixed C locale. */
struct tm *localtime_r(const time_t *timestamp, struct tm *out);
struct tm *localtime(const time_t *timestamp);

/* Normalize a broken-down UTC date and return signed Unix seconds.
 * Ignores input tm_wday, tm_yday and tm_isdst; updates all fields on success.
 * Returns -1 on error, with EINVAL or EOVERFLOW and no input changes.
 * -1 is also a valid timestamp: set errno to zero before calling to
 * distinguish it from failure. Success does not change errno. */
time_t timegm(struct tm *value);
/* Same normalization for local time; the fixed C locale has no time zone. */
time_t mktime(struct tm *value);

/* Format value as a 25-character C-locale calendar record (including newline)
 * plus NUL. out must provide at least 26 writable bytes. On invalid fields
 * or a null pointer return null and set EINVAL; years outside 1000..9999
 * return null with EOVERFLOW. Failure leaves out unchanged. */
char *asctime_r(const struct tm *value, char *out);
/* Same format with one application-local buffer, replaced only on success.
 * Prefer asctime_r when retaining more than one result. */
char *asctime(const struct tm *value);

/* Convert a timestamp to the C-locale calendar record from asctime_r.
 * ctime uses one application-local static buffer. Failure returns null. */
char *ctime_r(const time_t *timestamp, char *out);
char *ctime(const time_t *timestamp);

/* Format the Orbita C-locale subset into out (nonoverlapping inputs).
 * Supported: %% %a %A %b %B %c %C %d %D %e %F %g %G %h %H %I %j %m %M %n
 * %p %r %R %S %t %T %u %U %V %w %W %x %X %y %Y %z %Z. Bytes exclude NUL.
 * Failure leaves out unchanged (ERANGE, EINVAL or EOVERFLOW); size=0
 * returns 0 without accessing out or changing errno. The zone fields use
 * fixed UTC (+0000/UTC), or empty output if tm_isdst is negative. */
size_t strftime(char *out, size_t size, const char *format, const struct tm *value);

/* Parse input according to the same fixed C-locale format subset. Returns a
 * pointer past the last consumed byte, or NULL when a directive or literal
 * does not match. Fields not named by the format are copied from *result
 * unchanged. Supported: %% %a %A %b %B %c %C %d %D %e %F %h %H %I %j %m %M
 * %n %p %r %R %S %t %T %u %U %W %w %x %X %y %Y %z %Z. %z is validated and
 * discarded (Orbita stores no offset); %Z consumes an alphabetic zone name.
 * When year, month and day are all present, tm_yday and tm_wday are
 * recomputed; %U/%W are validated but do not rebuild the date. */
char *strptime(const char *input, const char *format, struct tm *result);

#ifdef __cplusplus
}
#endif

#endif

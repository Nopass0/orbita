/* POSIX strptime for the fixed C locale (UTC-oriented, no zone database). */
#include <ctype.h>
#include <string.h>
#include <time.h>

static const char *const month_names[12] = {
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
};

static const char *const day_names[7] = {
    "Sunday", "Monday", "Tuesday", "Wednesday",
    "Thursday", "Friday", "Saturday",
};

static int lower(int byte) {
    return byte >= 'A' && byte <= 'Z' ? byte + ('a' - 'A') : byte;
}

static void skip_space(const char **input) {
    while (isspace((unsigned char)**input)) ++*input;
}

/* Digits are consumed greedily up to `maximum`; fewer than `minimum`
 * digits is a failure. The value must fit `limit`. */
static int scan_number(const char **input, int minimum, int maximum, int limit,
                       int *value) {
    const char *cursor = *input;
    int result = 0;
    int count = 0;
    if (cursor[0] == '+' || cursor[0] == '-') ++cursor;
    while (count < maximum && isdigit((unsigned char)*cursor)) {
        result = result * 10 + (*cursor - '0');
        ++cursor;
        ++count;
    }
    if (count < minimum || result > limit) return 0;
    *value = result;
    *input = cursor;
    return 1;
}

/* Case-insensitive calendar name; at least three characters must match and
 * an abbreviated name ends at the first non-alphabetic byte. */
static int scan_name(const char **input, const char *const *names, int count,
                     int *index) {
    for (int i = 0; i < count; ++i) {
        const char *name = names[i];
        const char *cursor = *input;
        int matched = 0;
        while (name[matched] != '\0' && cursor[matched] != '\0' &&
               lower((unsigned char)cursor[matched]) == lower((unsigned char)name[matched])) {
            ++matched;
        }
        if (matched < 3) continue;
        if (name[matched] != '\0' && isalpha((unsigned char)cursor[matched])) continue;
        *index = i;
        *input = cursor + matched;
        return 1;
    }
    return 0;
}

static int leap(int year) {
    return (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
}

static int day_of_year(int year, int month, int day) {
    static const int starts[12] = {0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334};
    int result = starts[month] + day - 1;
    if (month >= 2 && leap(year)) ++result;
    return result;
}

static int weekday_of(int year, int month, int day) {
    static const int offsets[12] = {0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4};
    if (month < 3) --year;
    return (year + year / 4 - year / 100 + year / 400 + offsets[month - 1] + day) % 7;
}

char *strptime(const char *input, const char *format, struct tm *result) {
    if (input == NULL || format == NULL || result == NULL) return NULL;
    struct tm value = *result;
    int have_month = 0;
    int have_day = 0;
    int have_year = 0;
    int hour12 = -1;
    int pm = -1;
    const char *cursor = input;
    const char *spec = format;
    while (*spec != '\0') {
        if (isspace((unsigned char)*spec)) {
            while (isspace((unsigned char)*spec)) ++spec;
            skip_space(&cursor);
            continue;
        }
        if (*spec != '%') {
            if (*cursor != *spec) return NULL;
            ++spec;
            ++cursor;
            continue;
        }
        ++spec;
        if (*spec == 'E' || *spec == 'O') ++spec;
        const char directive = *spec++;
        switch (directive) {
            case '%':
                if (*cursor != '%') return NULL;
                ++cursor;
                break;
            case 'n':
            case 't':
                skip_space(&cursor);
                break;
            case 'a':
            case 'A': {
                int index = 0;
                if (!scan_name(&cursor, day_names, 7, &index)) return NULL;
                value.tm_wday = index;
                break;
            }
            case 'b':
            case 'B':
            case 'h': {
                int index = 0;
                if (!scan_name(&cursor, month_names, 12, &index)) return NULL;
                value.tm_mon = index;
                have_month = 1;
                break;
            }
            case 'C': {
                skip_space(&cursor);
                int century = 0;
                if (!scan_number(&cursor, 1, 2, 99, &century)) return NULL;
                value.tm_year = century * 100 + (value.tm_year >= 0 ? value.tm_year % 100 : 0);
                have_year = 1;
                break;
            }
            case 'd':
            case 'e':
                skip_space(&cursor);
                if (!scan_number(&cursor, 1, 2, 31, &value.tm_mday) || value.tm_mday < 1)
                    return NULL;
                have_day = 1;
                break;
            case 'D':
            case 'x': {
                const char *nested = "%m/%d/%y";
                char *next = strptime(cursor, nested, &value);
                if (next == NULL) return NULL;
                cursor = next;
                have_month = have_day = have_year = 1;
                break;
            }
            case 'F': {
                char *next = strptime(cursor, "%Y-%m-%d", &value);
                if (next == NULL) return NULL;
                cursor = next;
                have_month = have_day = have_year = 1;
                break;
            }
            case 'c':
                cursor = strptime(cursor, "%a %b %e %H:%M:%S %Y", &value);
                if (cursor == NULL) return NULL;
                have_month = have_day = have_year = 1;
                break;
            case 'H':
                skip_space(&cursor);
                if (!scan_number(&cursor, 1, 2, 23, &value.tm_hour)) return NULL;
                break;
            case 'I':
                skip_space(&cursor);
                if (!scan_number(&cursor, 1, 2, 12, &hour12) || hour12 < 1) return NULL;
                break;
            case 'j':
                skip_space(&cursor);
                if (!scan_number(&cursor, 1, 3, 366, &value.tm_yday) || value.tm_yday < 1)
                    return NULL;
                --value.tm_yday;
                break;
            case 'm':
                skip_space(&cursor);
                if (!scan_number(&cursor, 1, 2, 12, &value.tm_mon) || value.tm_mon < 1)
                    return NULL;
                --value.tm_mon;
                have_month = 1;
                break;
            case 'M':
                skip_space(&cursor);
                if (!scan_number(&cursor, 1, 2, 59, &value.tm_min)) return NULL;
                break;
            case 'p':
            case 'P': {
                const char *am = "AM";
                const char *pm_name = "PM";
                int matched_am = 1;
                int matched_pm = 1;
                for (int i = 0; i < 2; ++i) {
                    if (lower((unsigned char)cursor[i]) != lower((unsigned char)am[i])) matched_am = 0;
                    if (lower((unsigned char)cursor[i]) != lower((unsigned char)pm_name[i])) matched_pm = 0;
                }
                if (matched_am) pm = 0;
                else if (matched_pm) pm = 1;
                else return NULL;
                cursor += 2;
                break;
            }
            case 'r': {
                char *next = strptime(cursor, "%I:%M:%S %p", &value);
                if (next == NULL) return NULL;
                cursor = next;
                break;
            }
            case 'R': {
                char *next = strptime(cursor, "%H:%M", &value);
                if (next == NULL) return NULL;
                cursor = next;
                break;
            }
            case 'S':
                skip_space(&cursor);
                if (!scan_number(&cursor, 1, 2, 60, &value.tm_sec)) return NULL;
                break;
            case 'T':
            case 'X': {
                char *next = strptime(cursor, "%H:%M:%S", &value);
                if (next == NULL) return NULL;
                cursor = next;
                break;
            }
            case 'u':
            case 'w': {
                int day = 0;
                skip_space(&cursor);
                if (!scan_number(&cursor, 1, 1, 7, &day)) return NULL;
                if (directive == 'u') {
                    if (day < 1 || day > 7) return NULL;
                    value.tm_wday = day % 7;
                } else {
                    value.tm_wday = day;
                }
                break;
            }
            case 'U':
            case 'W': {
                int week = 0;
                skip_space(&cursor);
                if (!scan_number(&cursor, 1, 2, 53, &week)) return NULL;
                break;
            }
            case 'y':
                skip_space(&cursor);
                if (!scan_number(&cursor, 2, 2, 99, &value.tm_year)) return NULL;
                value.tm_year += value.tm_year <= 68 ? 100 : 0;
                have_year = 1;
                break;
            case 'Y':
                skip_space(&cursor);
                if (!scan_number(&cursor, 1, 4, 9999, &value.tm_year) || value.tm_year < 1)
                    return NULL;
                value.tm_year -= 1900;
                have_year = 1;
                break;
            case 'z': {
                if (*cursor == 'Z' || *cursor == 'z') {
                    ++cursor;
                    break;
                }
                if (*cursor != '+' && *cursor != '-') return NULL;
                ++cursor;
                int hours = 0;
                int minutes = 0;
                if (!scan_number(&cursor, 2, 2, 23, &hours)) return NULL;
                if (*cursor == ':') ++cursor;
                if (!scan_number(&cursor, 2, 2, 59, &minutes)) return NULL;
                break;
            }
            case 'Z':
                if (!isalpha((unsigned char)*cursor)) return NULL;
                while (isalpha((unsigned char)*cursor) || *cursor == '/' ||
                       *cursor == '_' || *cursor == '+' || *cursor == '-') ++cursor;
                break;
            default:
                return NULL;
        }
    }
    if (hour12 >= 0) {
        value.tm_hour = hour12 % 12;
        if (pm == 1) value.tm_hour += 12;
        else if (pm < 0) return NULL;
    }
    if (have_year && have_month && have_day) {
        const int year = value.tm_year + 1900;
        value.tm_yday = day_of_year(year, value.tm_mon, value.tm_mday);
        value.tm_wday = weekday_of(year, value.tm_mon + 1, value.tm_mday);
    }
    *result = value;
    return (char *)cursor;
}

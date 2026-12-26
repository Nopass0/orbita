/* Bounded C-locale calendar formatting. No clock, locale, or heap calls. */
#include <errno.h>
#include <time.h>
#include <wchar.h>

struct writer {
    char *out;
    wchar_t *wide;
    size_t len;
    size_t limit;
};

static int append(struct writer *w, const char *bytes, size_t count) {
    if (count > w->limit - w->len) return ERANGE;
    if (w->out) {
        for (size_t i = 0; i < count; ++i) w->out[w->len + i] = bytes[i];
    }
    if (w->wide) {
        for (size_t i = 0; i < count; ++i) w->wide[w->len + i] = (unsigned char)bytes[i];
    }
    w->len += count;
    return 0;
}

static int word(struct writer *w, const char *s, int short_name) {
    size_t n = 0;
    while (s[n] && (!short_name || n < 3)) ++n;
    return append(w, s, n);
}

static int number(struct writer *w, unsigned value, unsigned digits, char pad) {
    char buf[4];
    for (unsigned i = digits; i > 0; --i) {
        buf[i - 1] = (char)('0' + value % 10);
        value /= 10;
    }
    if (pad == ' ' && buf[0] == '0') buf[0] = ' ';
    return append(w, buf, digits);
}

static int field(struct writer *w, int value, int lo, int hi, unsigned digits, char pad) {
    return value < lo || value > hi ? EINVAL : number(w, (unsigned)value, digits, pad);
}

/* tm_wday uses Sunday=0, tm_yday January 1=0. */
static int locale_week(struct writer *w, const struct tm *d, int monday_first) {
    if ((unsigned)d->tm_wday > 6 || (unsigned)d->tm_yday > 365) return EINVAL;
    const int day = monday_first ? (d->tm_wday + 6) % 7 : d->tm_wday;
    return number(w, (unsigned)((d->tm_yday + 7 - day) / 7), 2, '0');
}

static int days_in_year(int year) {
    return 365 + (year % 4 == 0 && (year % 100 != 0 || year % 400 == 0));
}

static int iso_week(struct writer *w, const struct tm *d, char directive) {
    if (d->tm_year < -900 || d->tm_year > 8099) return EOVERFLOW;
    int year = d->tm_year + 1900;
    const int days = days_in_year(year);
    if ((unsigned)d->tm_wday > 6 || d->tm_yday < 0 || d->tm_yday >= days) return EINVAL;
    /* The Thursday of the same Monday-based week determines its ISO year. */
    int thursday = d->tm_yday + 3 - (d->tm_wday + 6) % 7;
    if (thursday < 0) {
        thursday += days_in_year(--year);
    } else if (thursday >= days) {
        thursday -= days;
        ++year;
    }
    if (year < 1000 || year > 9999) return EOVERFLOW;
    if (directive == 'V') return number(w, (unsigned)(thursday / 7 + 1), 2, '0');
    return number(w, (unsigned)(directive == 'g' ? year % 100 : year),
        directive == 'g' ? 2 : 4, '0');
}

static int format_date(struct writer *w, const char *format, const struct tm *date);

static int directive(struct writer *w, char ch, const struct tm *d) {
    static const char *const weekdays[] = {"Sunday", "Monday", "Tuesday",
        "Wednesday", "Thursday", "Friday", "Saturday"};
    static const char *const months[] = {"January", "February", "March",
        "April", "May", "June", "July", "August", "September", "October",
        "November", "December"};

    switch (ch) {
    case 'z': return d->tm_isdst < 0 ? 0 : append(w, "+0000", 5);
    case 'Z': return d->tm_isdst < 0 ? 0 : append(w, "UTC", 3);
    case '%': return append(w, "%", 1);
    case 'n': return append(w, "\n", 1);
    case 't': return append(w, "\t", 1);
    case 'F': return format_date(w, "%Y-%m-%d", d);
    /* Fixed C locale; this SDK has no configurable LC_TIME or TZ. */
    case 'c': return format_date(w, "%a %b %e %T %Y", d);
    case 'D': case 'x': return format_date(w, "%m/%d/%y", d);
    case 'r': return format_date(w, "%I:%M:%S %p", d);
    case 'R': return format_date(w, "%H:%M", d);
    case 'T': case 'X': return format_date(w, "%H:%M:%S", d);
    case 'a': case 'A':
        return (unsigned)d->tm_wday > 6 ? EINVAL : word(w, weekdays[d->tm_wday], ch == 'a');
    case 'b': case 'h': case 'B':
        return (unsigned)d->tm_mon > 11 ? EINVAL : word(w, months[d->tm_mon], ch != 'B');
    case 'p':
        return (unsigned)d->tm_hour > 23 ? EINVAL : append(w, d->tm_hour < 12 ? "AM" : "PM", 2);
    case 'I':
        return (unsigned)d->tm_hour > 23 ? EINVAL :
            number(w, (unsigned)((d->tm_hour + 11) % 12 + 1), 2, '0');
    case 'd': case 'e': return field(w, d->tm_mday, 1, 31, 2, ch == 'e' ? ' ' : '0');
    case 'm':
        return (unsigned)d->tm_mon > 11 ? EINVAL : number(w, (unsigned)d->tm_mon + 1, 2, '0');
    case 'j':
        return (unsigned)d->tm_yday > 365 ? EINVAL : number(w, (unsigned)d->tm_yday + 1, 3, '0');
    case 'u':
        return (unsigned)d->tm_wday > 6 ? EINVAL :
            number(w, d->tm_wday == 0 ? 7u : (unsigned)d->tm_wday, 1, '0');
    case 'U': case 'W': return locale_week(w, d, ch == 'W');
    case 'V': case 'G': case 'g': return iso_week(w, d, ch);
    case 'w': return field(w, d->tm_wday, 0, 6, 1, '0');
    case 'H': return field(w, d->tm_hour, 0, 23, 2, '0');
    case 'M': return field(w, d->tm_min, 0, 59, 2, '0');
    case 'S': return field(w, d->tm_sec, 0, 60, 2, '0');
    case 'Y': case 'y': case 'C': {
        if (d->tm_year < -900 || d->tm_year > 8099) return EOVERFLOW;
        unsigned year = (unsigned)(d->tm_year + 1900);
        if (ch == 'y') year %= 100;
        if (ch == 'C') year /= 100;
        return number(w, year, ch == 'Y' ? 4 : 2, '0');
    }
    default: return EINVAL;
    }
}

/* C locale alternate date representations are identical to the base forms. */
static int modifier_ok(unsigned modifier, unsigned kind) {
    const char *allowed = modifier == 'E' ? "cCxXyY" : "deHImMSuUVwWy";
    while (*allowed) if ((unsigned char)*allowed++ == kind) return 1;
    return 0;
}

static int format_units(struct writer *w, const char *bytes, const wchar_t *wide,
                        const struct tm *date) {
    size_t i = 0;
    for (;;) {
        unsigned c = wide ? (unsigned)wide[i] : (unsigned char)bytes[i];
        if (!c) return 0;
        ++i;
        if (c == '%') {
            unsigned kind = wide ? (unsigned)wide[i] : (unsigned char)bytes[i];
            if (kind == 'E' || kind == 'O') {
                ++i;
                unsigned next = wide ? (unsigned)wide[i] : (unsigned char)bytes[i];
                if (!modifier_ok(kind, next)) return EINVAL;
                kind = next;
            }
            if (!kind || kind > 127) return EINVAL;
            int error = directive(w, (char)kind, date);
            if (error) return error;
            ++i;
        } else {
            if (w->len == w->limit) return ERANGE;
            if (w->out) w->out[w->len] = (char)c;
            if (w->wide) w->wide[w->len] = (wchar_t)c;
            ++w->len;
        }
    }
}

static int format_date(struct writer *w, const char *format, const struct tm *date) {
    return format_units(w, format, NULL, date);
}

size_t strftime(char *out, size_t size, const char *format, const struct tm *date) {
    if (!size) return 0;
    if (!out || !format || !date) {
        errno = EINVAL;
        return 0;
    }
    /* Count/validate first, so a later failed directive cannot leave a partial
       output. The caller provides nonoverlapping inputs and destination. */
    struct writer w = {.limit = size - 1};
    const int status = format_date(&w, format, date);
    if (status) {
        errno = status;
        return 0;
    }
    w.out = out;
    w.len = 0;
    (void)format_date(&w, format, date);
    out[w.len] = '\0';
    return w.len;
}

size_t wcsftime(wchar_t *out, size_t size, const wchar_t *format, const struct tm *date) {
    if (!size) return 0;
    if (!out || !format || !date) { errno = EINVAL; return 0; }
    struct writer w = {.limit = size - 1};
    int error = format_units(&w, NULL, format, date);
    if (error) { errno = error; return 0; }
    w.wide = out;
    w.len = 0;
    format_units(&w, NULL, format, date);
    out[w.len] = 0;
    return w.len;
}

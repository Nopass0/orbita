#include "stdlib.h"
#include "errno.h"
#include <limits.h>
#include <inttypes.h>

/* The digit accumulator is shared by all narrow C-locale parsers. */
_Static_assert(UINTMAX_MAX == ULLONG_MAX, "intmax parser requires a full-width accumulator");

typedef unsigned long long Magnitude;

typedef struct {
    Magnitude value;
    int negative;
    int overflow;
} ParsedInteger;

static unsigned digit(unsigned char ch) {
    if (ch >= '0' && ch <= '9') return ch - '0';
    if (ch >= 'A' && ch <= 'Z') return ch - 'A' + 10u;
    if (ch >= 'a' && ch <= 'z') return ch - 'a' + 10u;
    return UINT_MAX;
}

static ParsedInteger parse_integer(const char *input, char **end, int base,
                                   Magnitude positive_limit, Magnitude negative_limit) {
    ParsedInteger result = {0, 0, 0};
    const unsigned char *p = (const unsigned char *)input;
    if (end) *end = (char *)input;
    if (base != 0 && (base < 2 || base > 36)) {
        errno = EINVAL;
        return result;
    }
    while (*p == ' ' || (*p >= '\t' && *p <= '\r')) ++p;
    if (*p == '+' || *p == '-') {
        result.negative = *p == '-';
        ++p;
    }
    /* A prefix is consumed only when a hex digit follows. In "0x?",
     * the leading zero still counts as a valid digit. */
    if ((base == 0 || base == 16) && *p == '0' && (p[1] == 'x' || p[1] == 'X') &&
        digit(p[2]) < 16u) {
        base = 16;
        p += 2;
    } else if (base == 0) {
        base = *p == '0' ? 8 : 10;
    }
    const unsigned char *first = p;
    const Magnitude limit = result.negative ? negative_limit : positive_limit;
    const Magnitude cutoff = limit / (unsigned)base;
    const Magnitude tail = limit % (unsigned)base;
    unsigned next;
    while ((next = digit(*p)) < (unsigned)base) {
        if (result.value > cutoff || (result.value == cutoff && next > tail)) {
            result.overflow = 1;
        } else if (!result.overflow) {
            result.value = result.value * (unsigned)base + next;
        }
        ++p;
    }
    if (end && p != first) *end = (char *)p;
    if (result.overflow) errno = ERANGE;
    return result;
}

#define SIGNED_CONVERSION(name, type, smallest, largest)                           \
    type name(const char *input, char **end, int base) {                          \
        const Magnitude abs_min = (Magnitude)(-((smallest) + 1)) + 1u;            \
        ParsedInteger r = parse_integer(input, end, base, (largest), abs_min);    \
        if (r.overflow || (r.negative && r.value == abs_min))                    \
            return r.negative ? (smallest) : (largest);                          \
        return r.negative ? -(type)r.value : (type)r.value;                       \
    }

#define UNSIGNED_CONVERSION(name, type, largest)                                  \
    type name(const char *input, char **end, int base) {                          \
        ParsedInteger r = parse_integer(input, end, base, (largest), (largest));  \
        if (r.overflow) return (largest);                                        \
        return r.negative ? (type)0 - (type)r.value : (type)r.value;               \
    }

SIGNED_CONVERSION(strtol, long, LONG_MIN, LONG_MAX)
UNSIGNED_CONVERSION(strtoul, unsigned long, ULONG_MAX)
SIGNED_CONVERSION(strtoll, long long, LLONG_MIN, LLONG_MAX)
UNSIGNED_CONVERSION(strtoull, unsigned long long, ULLONG_MAX)

SIGNED_CONVERSION(strtoimax, intmax_t, INTMAX_MIN, INTMAX_MAX)
UNSIGNED_CONVERSION(strtoumax, uintmax_t, UINTMAX_MAX)

/* Apply the int bounds before converting, even when long is wider. */
int atoi(const char *input) {
    const Magnitude abs_min = (Magnitude)(-(INT_MIN + 1)) + 1u;
    ParsedInteger r = parse_integer(input, NULL, 10, INT_MAX, abs_min);
    if (r.overflow || (r.negative && r.value == abs_min))
        return r.negative ? INT_MIN : INT_MAX;
    return r.negative ? -(int)r.value : (int)r.value;
}

long atol(const char *input) {
    return strtol(input, NULL, 10);
}

long long atoll(const char *input) {
    return strtoll(input, NULL, 10);
}

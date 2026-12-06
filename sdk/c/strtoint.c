#include "stdlib.h"
#include "errno.h"
#include <limits.h>
#include <inttypes.h>
#include "wchar.h"

/* Both character widths share a fixed C-locale integer grammar. */
_Static_assert(UINTMAX_MAX == ULLONG_MAX, "intmax parser requires a full-width accumulator");

typedef unsigned long long Magnitude;

typedef struct {
    Magnitude value;
    int negative;
    int overflow;
} ParsedInteger;

static unsigned digit(Magnitude ch) {
    if (ch >= '0' && ch <= '9') return (unsigned)(ch - '0');
    if (ch >= 'A' && ch <= 'Z') return (unsigned)(ch - 'A') + 10u;
    if (ch >= 'a' && ch <= 'z') return (unsigned)(ch - 'a') + 10u;
    return UINT_MAX;
}

#define ORB_INTEGER_INPUT char
#define ORB_INTEGER_READ unsigned char
#define ORB_INTEGER_PARSE parse_integer
#include "parse_integer.inc"
#undef ORB_INTEGER_INPUT
#undef ORB_INTEGER_READ
#undef ORB_INTEGER_PARSE

#define ORB_INTEGER_INPUT wchar_t
#define ORB_INTEGER_READ wchar_t
#define ORB_INTEGER_PARSE parse_wide_integer
#include "parse_integer.inc"
#undef ORB_INTEGER_INPUT
#undef ORB_INTEGER_READ
#undef ORB_INTEGER_PARSE

#define SIGNED_CONVERSION(name, type, input_type, parser, smallest, largest)             \
    type name(const input_type *input, input_type **end, int base) {                     \
        const Magnitude abs_min = (Magnitude)(-((smallest) + 1)) + 1u;                   \
        ParsedInteger r = parser(input, end, base, (largest), abs_min);                  \
        if (r.overflow || (r.negative && r.value == abs_min))                            \
            return r.negative ? (smallest) : (largest);                                  \
        return r.negative ? -(type)r.value : (type)r.value;                              \
    }

#define UNSIGNED_CONVERSION(name, type, input_type, parser, largest)                     \
    type name(const input_type *input, input_type **end, int base) {                     \
        ParsedInteger r = parser(input, end, base, (largest), (largest));                \
        if (r.overflow) return (largest);                                                \
        return r.negative ? (type)0 - (type)r.value : (type)r.value;                     \
    }

SIGNED_CONVERSION(strtol, long, char, parse_integer, LONG_MIN, LONG_MAX)
UNSIGNED_CONVERSION(strtoul, unsigned long, char, parse_integer, ULONG_MAX)
SIGNED_CONVERSION(strtoll, long long, char, parse_integer, LLONG_MIN, LLONG_MAX)
UNSIGNED_CONVERSION(strtoull, unsigned long long, char, parse_integer, ULLONG_MAX)

SIGNED_CONVERSION(strtoimax, intmax_t, char, parse_integer, INTMAX_MIN, INTMAX_MAX)
UNSIGNED_CONVERSION(strtoumax, uintmax_t, char, parse_integer, UINTMAX_MAX)

SIGNED_CONVERSION(wcstol, long, wchar_t, parse_wide_integer, LONG_MIN, LONG_MAX)
UNSIGNED_CONVERSION(wcstoul, unsigned long, wchar_t, parse_wide_integer, ULONG_MAX)
SIGNED_CONVERSION(wcstoll, long long, wchar_t, parse_wide_integer, LLONG_MIN, LLONG_MAX)
UNSIGNED_CONVERSION(wcstoull, unsigned long long, wchar_t, parse_wide_integer, ULLONG_MAX)
SIGNED_CONVERSION(wcstoimax, intmax_t, wchar_t, parse_wide_integer, INTMAX_MIN, INTMAX_MAX)
UNSIGNED_CONVERSION(wcstoumax, uintmax_t, wchar_t, parse_wide_integer, UINTMAX_MAX)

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

#include <ctype.h>
#include <errno.h>
#include <limits.h>
#include <stddef.h>
#include <stdlib.h>

int errno;

static int digit(unsigned char byte) {
    if (byte >= '0' && byte <= '9') return byte - '0';
    if (byte >= 'A' && byte <= 'Z') return byte - 'A' + 10;
    if (byte >= 'a' && byte <= 'z') return byte - 'a' + 10;
    return -1;
}

struct integer {
    unsigned long magnitude;
    int negative;
    int overflow;
};

static struct integer convert(const char *text, char **endptr, int base, int signed_result) {
    struct integer value = {0, 0, 0};
    if (endptr != NULL) *endptr = (char *)text;
    if (base != 0 && (base < 2 || base > 36)) {
        errno = EINVAL;
        return value;
    }
    const unsigned char *cursor = (const unsigned char *)text;
    while (isspace(*cursor)) ++cursor;
    value.negative = *cursor == '-';
    if (*cursor == '+' || *cursor == '-') ++cursor;

    if ((base == 0 || base == 16) && cursor[0] == '0'
        && (cursor[1] == 'x' || cursor[1] == 'X')) {
        const int next = digit(cursor[2]);
        if (next >= 0 && next < 16) {
            cursor += 2;
            base = 16;
        }
    }
    if (base == 0) base = *cursor == '0' ? 8 : 10;

    const unsigned char *first = cursor;
    unsigned long limit = ULONG_MAX;
    if (signed_result) limit = (unsigned long)LONG_MAX + value.negative;
    const unsigned long radix = (unsigned long)base;
    const unsigned long cutoff = limit / radix;
    const unsigned long remainder = limit % radix;
    for (int n = digit(*cursor); n >= 0 && n < base; n = digit(*++cursor)) {
        const unsigned long d = (unsigned long)n;
        if (value.magnitude > cutoff || (value.magnitude == cutoff && d > remainder)) {
            value.overflow = 1;
        } else if (!value.overflow) {
            value.magnitude = value.magnitude * radix + d;
        }
    }
    if (cursor != first && endptr != NULL) *endptr = (char *)cursor;
    if (value.overflow) errno = ERANGE;
    return value;
}

long strtol(const char *text, char **endptr, int base) {
    const struct integer value = convert(text, endptr, base, 1);
    if (value.overflow) return value.negative ? LONG_MIN : LONG_MAX;
    if (value.negative && value.magnitude != 0) return -((long)(value.magnitude - 1)) - 1;
    return (long)value.magnitude;
}

unsigned long strtoul(const char *text, char **endptr, int base) {
    const struct integer value = convert(text, endptr, base, 0);
    if (value.overflow) return ULONG_MAX;
    return value.negative ? 0 - value.magnitude : value.magnitude;
}

#ifndef ORBITA_ATO_PROBE_H
#define ORBITA_ATO_PROBE_H
#include <errno.h>
#include <limits.h>
#include <stdlib.h>

static int decimal_ato_probe(void) {
    errno = EDOM;
    if (atoi(" \t\v+007x") != 7 || atoi("-42z") != -42 ||
        atoi("0x2a") != 0 || atoi(" +x") != 0 || atoi("-2147483648!") != INT_MIN ||
        atol("9223372036854775807?") != LONG_MAX ||
        atoll("-9223372036854775808?") != LLONG_MIN ||
        atoll("\r\f+12!") != 12 || errno != EDOM) return 0;
    if (atoi("2147483648") != INT_MAX || errno != ERANGE) return 0;
    errno = EDOM;
    if (atoi("-2147483649") != INT_MIN || errno != ERANGE) return 0;
    errno = EDOM;
    if (atol("9223372036854775808") != LONG_MAX || errno != ERANGE) return 0;
    errno = EDOM;
    if (atoll("-9223372036854775809") != LLONG_MIN || errno != ERANGE) return 0;
    errno = EDOM;
    return 1;
}
#endif

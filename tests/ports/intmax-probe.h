#ifndef ORBITA_INTMAX_PROBE_H
#define ORBITA_INTMAX_PROBE_H

#include <errno.h>
#include <inttypes.h>

static int intmax_probe(void) {
    char *end = 0;
    const char none[] = " +?";
    errno = EDOM;
    if (strtoimax(" -0X2A!", &end, 0) != -42 || *end != '!' || errno != EDOM ||
        strtoimax("-9223372036854775808;", &end, 10) != INTMAX_MIN || *end != ';' ||
        strtoumax("-1?", &end, 10) != UINTMAX_MAX || *end != '?' ||
        strtoimax(none, &end, 10) != 0 || end != none || errno != EDOM) return 0;
    if (strtoimax("92233720368547758080!", &end, 10) != INTMAX_MAX ||
        *end != '!' || errno != ERANGE) return 0;
    errno = EDOM;
    if (strtoumax("18446744073709551616001;", &end, 10) != UINTMAX_MAX ||
        *end != ';' || errno != ERANGE) return 0;
    if (strtoumax(none, &end, 37) != 0 || end != none || errno != EINVAL) return 0;
    errno = EDOM;
    const imaxdiv_t d = imaxdiv(INTMAX_MIN, 3);
    return imaxabs(-INTMAX_MAX) == INTMAX_MAX &&
           d.quot == INTMAX_MIN / 3 && d.rem == -2 && errno == EDOM;
}
#endif

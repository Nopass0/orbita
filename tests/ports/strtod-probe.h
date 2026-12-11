#ifndef ORBITA_STRTOD_PROBE_H
#define ORBITA_STRTOD_PROBE_H
#include <errno.h>
#include <math.h>
#include <stdlib.h>
#include <string.h>

/* Exercise decimal/hex conversions, end pointers and range errors. */
static int strtod_probe(void) {
    char *end = NULL;
    errno = EDOM;
    if (strtod(" -12.75xyz", &end) != -12.75 || end == NULL
        || strcmp(end, "xyz") || errno != EDOM) return 0;
    if (atof("3.5e2") != 350.0 || strtof("0.5", NULL) != 0.5f) return 0;
    if (strtod("0x1.8p1", &end) != 3.0 || (end && *end)) return 0;
    errno = 0;
    const double huge = strtod("1e9999", &end);
    if (!isinf(huge) || huge < 0 || errno != ERANGE) return 0;
    errno = 0;
    const double tiny = strtod("1e-9999", &end);
    if (tiny != 0.0 || errno != ERANGE) return 0;
    errno = EDOM;
    if (strtod("abc", &end) != 0.0 || end == NULL || strcmp(end, "abc")
        || errno != EDOM) return 0;
    if (strtod("12.", &end) != 12.0 || *end) return 0;
    if (strtod("1e", &end) != 1.0 || strcmp(end, "e")) return 0;
    return 1;
}
#endif

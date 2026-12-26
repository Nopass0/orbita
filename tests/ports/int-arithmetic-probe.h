#ifndef ORBITA_INT_ARITHMETIC_PROBE_H
#define ORBITA_INT_ARITHMETIC_PROBE_H

#include <limits.h>
#include <stdlib.h>

/* Call the actual freestanding symbols from both package frontends. Include
 * LP64 operands above 32 bits and check both members of each returned struct. */
static int int_arithmetic_probe(void) {
    const div_t a = div(-25, 7);
    const ldiv_t b = ldiv(5000000002L, -3L);
    const lldiv_t c = lldiv(LLONG_MIN, 3LL);
    return abs(-42) == 42 && labs(-5000000002L) == 5000000002L &&
           llabs(-LLONG_MAX) == LLONG_MAX &&
           a.quot == -3 && a.rem == -4 &&
           b.quot == -1666666667L && b.rem == 1L &&
           c.quot == -3074457345618258602LL && c.rem == -2LL;
}

#endif

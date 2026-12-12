#ifndef ORBITA_MATH_LONG_DOUBLE_PROBE_H
#define ORBITA_MATH_LONG_DOUBLE_PROBE_H
#include <float.h>
#include <math.h>

/* Verify the x87 long double variants and, on the ELF target, their extra
 * precision beyond double. */
static int math_long_double_probe(void) {
    if (sqrtl(9.0L) != 3.0L || fabsl(-2.0L) != 2.0L
        || floorl(-0.25L) != -1.0L || ceill(-0.25L) != 0.0L
        || truncl(-1.75L) != -1.0L || roundl(2.5L) != 3.0L
        || roundl(-2.5L) != -3.0L || fmodl(7.5L, 2.0L) != 1.5L) return 0;
    if (expl(0.0L) != 1.0L || logl(1.0L) != 0.0L || exp2l(10.0L) != 1024.0L
        || sinl(0.0L) != 0.0L || cosl(0.0L) != 1.0L || tanl(0.0L) != 0.0L) return 0;
    const long double pi = atan2l(1.0L, 1.0L) * 4.0L;
    if (pi < 3.141592653589793238L || pi > 3.141592653589793239L) return 0;
    if (powl(2.0L, 10.0L) != 1024.0L || tanhl(INFINITY) != 1.0L
        || !isnan(sqrtl(-1.0L)) || !isnan(logl(-1.0L))) return 0;
#if LDBL_MANT_DIG > 53
    if (1.0L / 3.0L == (long double)(1.0 / 3.0)) return 0;
#endif
    return 1;
}
#endif

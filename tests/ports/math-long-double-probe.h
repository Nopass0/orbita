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
    if (fminl(1.0L, 2.0L) != 1.0L || fmaxl(1.0L, 2.0L) != 2.0L
        || !signbit(fminl(-0.0L, 0.0L)) || signbit(fmaxl(-0.0L, 0.0L))
        || hypotl(3.0L, 4.0L) != 5.0L || hypotl(INFINITY, NAN) != INFINITY) return 0;
    if (cbrtl(27.0L) != 3.0L || cbrtl(-8.0L) != -2.0L
        || acoshl(1.0L) != 0.0L || expm1l(0.0L) != 0.0L || log1pl(0.0L) != 0.0L
        || expm1l(INFINITY) != INFINITY || expm1l(-INFINITY) != -1.0L
        || log1pl(-1.0L) != -INFINITY) return 0;
    if (acoshl(2.0L) < 1.3169578969248166L || acoshl(2.0L) > 1.3169578969248169L
        || asinhl(1.0L) < 0.8813735870195429L || asinhl(1.0L) > 0.8813735870195431L
        || atanhl(0.5L) < 0.5493061443340548L || atanhl(0.5L) > 0.5493061443340549L
        || expm1l(1.0L) < 1.718281828459045L || expm1l(1.0L) > 1.718281828459046L
        || log1pl(1.0L) < 0.6931471805599452L || log1pl(1.0L) > 0.6931471805599454L) return 0;
    if (!isnan(acoshl(0.5L)) || !isnan(atanhl(2.0L)) || !isnan(log1pl(-2.0L))) return 0;
#if LDBL_MANT_DIG > 53
    if (1.0L / 3.0L == (long double)(1.0 / 3.0)) return 0;
    if (!(acoshl(1.0L + 1e-18L) > 1.0e-9L)) return 0;
    if (!(asinhl(1e-18L) > 0.99e-18L && asinhl(1e-18L) < 1.01e-18L)) return 0;
    if (!(atanhl(1e-18L) > 0.99e-18L && atanhl(1e-18L) < 1.01e-18L)) return 0;
    if (!(expm1l(1e-18L) > 0.99e-18L && expm1l(1e-18L) < 1.01e-18L)) return 0;
    if (!(log1pl(1e-18L) > 0.99e-18L && log1pl(1e-18L) < 1.01e-18L)) return 0;
#endif
    return 1;
}
#endif

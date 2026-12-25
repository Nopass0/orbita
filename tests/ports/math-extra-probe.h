#ifndef ORBITA_MATH_EXTRA_PROBE_H
#define ORBITA_MATH_EXTRA_PROBE_H
#include <math.h>
#include <float.h>
#include <errno.h>
#include <limits.h>
#include <string.h>

/* Verify the decomposition, rounding, Gamma and error-function additions in
 * the guest without depending on a reference libm.  Returns zero on success
 * or the number of the first failing group. */
static int math_extra_probe(void) {
    int exponent = 0;
    if (frexp(1.0, &exponent) != 0.5 || exponent != 1) return 1;
    if (frexp(0.5, &exponent) != 0.5 || exponent != 0) return 1;
    if (frexp(5e-324, &exponent) != 0.5 || exponent != -1073) return 1;
    if (ldexp(0.5, 1) != 1.0 || ldexp(1.0, -1074) != 5e-324
        || ldexp(1.0, 1024) != INFINITY || !signbit(ldexp(-1.0, -1074))) return 2;
    if (scalbn(3.0, 4) != 48.0 || scalbln(3.0, -2) != 0.75) return 2;
    if (frexpf(8.0f, &exponent) != 0.5f || exponent != 4) return 2;
    /* Force the library call and distinguish float-only overflow and
     * underflow from the double intermediate's representable result. */
    volatile float hi = FLT_MAX, lo = -FLT_TRUE_MIN;
    errno = 0;
    if (ldexpf(hi, 1) != INFINITY || errno != ERANGE) return 13;
    errno = 0;
    const float z = scalbnf(lo, -1);
    if (z != 0.0f || !signbit(z) || errno != ERANGE) return 13;
    errno = 0;
    if (scalblnf(-hi, 1L) != -INFINITY || errno != ERANGE) return 13;
    errno = EDOM;
    if (scalblnf(-0.0f, LONG_MAX) != 0.0f || errno != EDOM) return 13;
    const float sub = ldexpf(FLT_MIN, -(FLT_MANT_DIG - 1));
    if (sub != FLT_TRUE_MIN || errno != EDOM) return 13;


    double whole = 0.0;
    if (modf(3.75, &whole) != 0.75 || whole != 3.0) return 3;
    if (modf(-3.75, &whole) != -0.75 || whole != -3.0) return 3;
    double tiny = 0.0;
    if (!signbit(modf(-2.0, &whole)) || whole != -2.0) return 3;
    (void)tiny;

    if (logb(8.0) != 3.0 || logb(0.5) != -1.0 || ilogb(8.0) != 3 || ilogb(0.5) != -1) return 4;
    if (ilogb(0.0) != FP_ILOGB0 || !isinf(logb(0.0))) return 4;

    if (nextafter(1.0, 2.0) != 0x1.0000000000001p+0
        || nextafter(1.0, 0.0) != 0x1.fffffffffffffp-1
        || nextafter(-1.0, 0.0) != -0x1.fffffffffffffp-1) return 5;
    if (nextafter(0.0, 1.0) != 5e-324 || nextafter(0.0, -1.0) != -5e-324) return 5;

    if (rint(2.5) != 2.0 || rint(3.5) != 4.0 || rint(-2.5) != -2.0) return 6;
    if (nearbyint(2.5) != 2.0 || lrint(2.5) != 2 || llrint(3.5) != 4) return 6;
    if (lround(2.5) != 3 || lround(-2.5) != -3 || llround(2.4) != 2) return 6;

    if (remainder(5.0, 2.0) != 1.0 || remainder(7.5, 2.0) != -0.5
        || remainder(-7.5, 2.0) != 0.5 || remainder(4.0, 2.0) != 0.0) return 7;
    int quotient = 0;
    if (remainder(5.0, 2.0) != 1.0
        || remquo(5.0, 2.0, &quotient) != 1.0 || (quotient & 7) != 2) return 7;

    if (fdim(3.0, 1.0) != 2.0 || fdim(1.0, 3.0) != 0.0
        || !isnan(fdim(NAN, 1.0))) return 8;
    if (fma(2.0, 3.0, 4.0) != 10.0 || !isnan(fma(NAN, 1.0, 2.0))) return 8;
    if (!isnan(nan("guest")) || !isnan(nanf(""))) return 8;

    if (fabs(erf(0.5) - 0.5204998778130465) > 1e-14) return 9;
    if (fabs(erf(-0.5) + 0.5204998778130465) > 1e-14) return 9;
    if (fabs(erf(2.0) - 0.9953222650189527) > 1e-14) return 9;
    if (fabs(erfc(0.5) - 0.4795001221869535) > 1e-14) return 9;
    if (!(erfc(30.0) < 1e-300) || erfc(INFINITY) != 0.0) return 9;

    if (fabs(tgamma(5.0) - 24.0) > 1e-12 || tgamma(1.0) != 1.0) return 10;
    if (fabs(tgamma(0.5) - 1.772453850905516) > 1e-14) return 10;
    if (fabs(lgamma(0.5) - 0.5723649429247001) > 1e-14) return 10;
    if (lgamma(1.0) != 0.0 || lgamma(2.0) != 0.0) return 10;
    if (!isnan(tgamma(-1.0))) return 10;
    (void)lgamma(-0.5);
    if (signgam != -1) return 10;
    (void)lgamma(0.5);
    if (signgam != 1) return 10;

    long double extended_whole = 0.0L;
    exponent = 0;
    if (frexpl(1.0L, &exponent) != 0.5L || exponent != 1) return 11;
    if (ldexpl(0.5L, 1) != 1.0L || modfl(3.75L, &extended_whole) != 0.75L
        || extended_whole != 3.0L) return 11;
    if (fabs((double)erfl(0.5) - 0.5204998778130465) > 1e-15) return 11;
    if (fabs((double)tgammal(5.0L) - 24.0) > 1e-12) return 11;
#if LDBL_MANT_DIG == 64
    if (nextafterl(0.0L, 1.0L) != LDBL_TRUE_MIN
        || nextafterl(-1.0L, 0.0L) != -0xf.fffffffffffffffp-4L
        || nextafterl(LDBL_MIN, 0.0L) != LDBL_MIN - LDBL_TRUE_MIN
        || nextafterl(INFINITY, 0.0L) != LDBL_MAX) return 12;
#endif
    return 0;
}
#endif

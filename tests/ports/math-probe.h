#ifndef ORBITA_MATH_PROBE_H
#define ORBITA_MATH_PROBE_H
#include <errno.h>
#include <math.h>
#include <string.h>

/* Verify exact core results and IEEE classification in the guest.
 * Returns zero on success or the number of the first failing group. */
static int math_probe(void) {
    double value = -0.0;
    if (fabs(-3.5) != 3.5 || fabsf(-2.0f) != 2.0f
        || signbit(fabs(value)) || !signbit(copysign(2.0, value))) return 1;
    if (floor(2.9) != 2.0 || floor(-0.25) != -1.0 || !signbit(floor(value))
        || ceil(2.1) != 3.0 || !signbit(ceil(-0.25))
        || trunc(-1.75) != -1.0 || !signbit(trunc(-0.25))
        || round(2.5) != 3.0 || round(-2.5) != -3.0 || round(0.49999999999999994) != 0.0
        || floorf(-1.5f) != -2.0f || roundf(0.5f) != 1.0f) return 2;
    if (sqrt(9.0) != 3.0 || !(fabs(sqrt(2.0) * sqrt(2.0) - 2.0) < 1e-15)
        || sqrtf(16.0f) != 4.0f || !signbit(sqrt(value))) return 3;
    errno = EDOM;
    if (!isnan(sqrt(-1.0)) || errno != EDOM) return 4;
    errno = 0;
    if (fmod(7.5, 2.0) != 1.5 || fmod(-7.5, 2.0) != -1.5
        || !signbit(fmod(-4.0, 2.0)) || fmodf(5.5f, 2.0f) != 1.5f
        || fmod(4.0, INFINITY) != 4.0 || errno != 0) return 5;
    errno = 0;
    if (!isnan(fmod(1.0, 0.0)) || errno != EDOM
        || !isnan(fmod(INFINITY, 2.0)) || errno != EDOM) return 6;
    if (fmin(2.0, -3.0) != -3.0 || fmax(2.0, -3.0) != 2.0
        || !signbit(fmin(-0.0, 0.0)) || signbit(fmax(-0.0, 0.0))
        || fmin(NAN, 4.0) != 4.0 || fmax(4.0, NAN) != 4.0
        || fminf(1.0f, -1.0f) != -1.0f || fmaxf(1.0f, -1.0f) != 1.0f) return 7;
    if (!isnan(NAN) || isnan(1.0) || !isinf(INFINITY) || isinf(1.0)
        || !isfinite(1.0) || isfinite(INFINITY) || !isnormal(1.0) || isnormal(0.0)
        || !signbit(-0.0) || signbit(0.0)
        || fpclassify(NAN) != FP_NAN || fpclassify(INFINITY) != FP_INFINITE
        || fpclassify(0.0) != FP_ZERO || fpclassify(1.0) != FP_NORMAL
        || fpclassify(5e-324) != FP_SUBNORMAL
        || !isgreater(2.0, 1.0) || isgreater(1.0, 2.0)
        || !isless(1.0, 2.0) || !isunordered(NAN, 1.0)
        || isunordered(1.0, 2.0)) return 8;
    return 0;
}
#endif

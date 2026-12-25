#ifndef ORBITA_MATH_TRANSCENDENTAL_PROBE_H
#define ORBITA_MATH_TRANSCENDENTAL_PROBE_H
#include <math.h>

/* Relative comparison with an absolute floor for values near zero. */
static int math_close(double got, double want, double relative) {
    if (isnan(want)) return isnan(got);
    if (isinf(want)) return got == want;
    double difference = got - want;
    if (difference < 0) difference = -difference;
    double scale = want < 0 ? -want : want;
    if (scale < 1.0) scale = 1.0;
    return difference <= relative * scale;
}

/* Verify identities and known values of the transcendental core. */
static int math_transcendental_probe(void) {
    if (exp(0.0) != 1.0 || log(1.0) != 0.0 || tanh(0.0) != 0.0 || sin(0.0) != 0.0) return 0;
    if (!math_close(exp(1.0), 2.718281828459045, 1e-14)) return 0;
    if (!math_close(log(exp(2.5)), 2.5, 1e-13)) return 0;
    if (!math_close(pow(2.0, 10.0), 1024.0, 1e-13) || !math_close(pow(-2.0, 3.0), -8.0, 1e-13)) return 0;
    if (!math_close(sin(0.5) * sin(0.5) + cos(0.5) * cos(0.5), 1.0, 1e-14)) return 0;
    if (!math_close(tan(0.5), sin(0.5) / cos(0.5), 1e-13)) return 0;
    if (!math_close(atan2(1.0, 1.0) * 4.0, 3.141592653589793, 1e-13)) return 0;
    if (!math_close(asin(sin(0.4)), 0.4, 1e-13) || !math_close(acos(cos(0.4)), 0.4, 1e-13)) return 0;
    if (!math_close(cosh(0.0), 1.0, 1e-14) || sinh(0.0) != 0.0) return 0;
    if (!math_close(sinh(0.3), (exp(0.3) - exp(-0.3)) / 2.0, 1e-13)) return 0;
    if (!math_close(log10(1000.0), 3.0, 1e-13) || !math_close(log2(8.0), 3.0, 1e-13)
        || !math_close(exp2(10.0), 1024.0, 1e-13)) return 0;
    if (!isnan(sin(INFINITY)) || !isnan(log(-1.0)) || !isnan(asin(2.0))
        || !isnan(pow(-2.0, 0.5))) return 0;
    return 1;
}
#endif

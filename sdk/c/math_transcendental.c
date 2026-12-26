/* Transcendental core on x86-64 x87 instructions: fsin, fcos, fptan,
 * fpatan, f2xm1, fyl2x and fscale. No libm and no software series in the
 * normal path; the control word is raised to extended precision per call. */
#include "math.h"
#include "errno.h"
#include <stdint.h>

/* x87 transcendental instructions are most accurate at 64-bit precision.
 * Firmware or a host C runtime may leave 53-bit precision installed. */
static unsigned short x87_extended(void) {
    unsigned short saved;
    __asm__ volatile("fnstcw %0" : "=m"(saved));
    const unsigned short extended = (unsigned short)((saved & ~0x0300u) | 0x0300u);
    __asm__ volatile("fldcw %0" : : "m"(extended));
    return saved;
}

static void x87_restore(unsigned short saved) {
    __asm__ volatile("fldcw %0" : : "m"(saved));
}

/* 2^value for a finite value: split at the nearest integer, expand the
 * fraction with f2xm1 and scale by the integer part. */
static double exp2_hw(double value) {
    const unsigned short saved = x87_extended();
    double result;
    __asm__(
        "fld %%st(0)\n\t"
        "frndint\n\t"
        "fsubr %%st(0), %%st(1)\n\t"
        "fxch\n\t"
        "f2xm1\n\t"
        "fld1\n\t"
        "faddp\n\t"
        "fscale\n\t"
        "fstp %%st(1)"
        : "=t"(result) : "0"(value) : "st(1)");
    x87_restore(saved);
    return result;
}

static double exp_hw(double value) {
    const unsigned short saved = x87_extended();
    double result;
    __asm__(
        "fldl2e\n\t"
        "fmulp %%st, %%st(1)\n\t"
        "fld %%st(0)\n\t"
        "frndint\n\t"
        "fsubr %%st(0), %%st(1)\n\t"
        "fxch\n\t"
        "f2xm1\n\t"
        "fld1\n\t"
        "faddp\n\t"
        "fscale\n\t"
        "fstp %%st(1)"
        : "=t"(result) : "0"(value) : "st(1)");
    x87_restore(saved);
    return result;
}

static double log2_hw(double value) {
    const unsigned short saved = x87_extended();
    double result;
    __asm__("fyl2x" : "=t"(result) : "0"(value), "u"(1.0) : "st(1)");
    x87_restore(saved);
    return result;
}

static double pow_hw(double base, double power) {
    const unsigned short saved = x87_extended();
    double result;
    __asm__(
        "fyl2x\n\t"
        "fld %%st(0)\n\t"
        "frndint\n\t"
        "fsubr %%st(0), %%st(1)\n\t"
        "fxch\n\t"
        "f2xm1\n\t"
        "fld1\n\t"
        "faddp\n\t"
        "fscale\n\t"
        "fstp %%st(1)"
        : "=t"(result) : "0"(base), "u"(power) : "st(1)");
    x87_restore(saved);
    return result;
}

static double sin_hw(double value) {
    const unsigned short saved = x87_extended();
    double result;
    __asm__("fsin" : "=t"(result) : "0"(value));
    x87_restore(saved);
    return result;
}

static double cos_hw(double value) {
    const unsigned short saved = x87_extended();
    double result;
    __asm__("fcos" : "=t"(result) : "0"(value));
    x87_restore(saved);
    return result;
}

static double tan_hw(double value) {
    const unsigned short saved = x87_extended();
    double result;
    __asm__("fptan\n\tfstp %%st(0)" : "=t"(result) : "0"(value));
    x87_restore(saved);
    return result;
}

static double atan_hw(double value) {
    const unsigned short saved = x87_extended();
    double result;
    __asm__("fpatan" : "=t"(result) : "0"(1.0), "u"(value) : "st(1)");
    x87_restore(saved);
    return result;
}

static double atan2_hw(double y, double x) {
    const unsigned short saved = x87_extended();
    double result;
    __asm__("fpatan" : "=t"(result) : "0"(x), "u"(y) : "st(1)");
    x87_restore(saved);
    return result;
}

static double ln2_value(void) {
    return 0.69314718055994530942;
}

double exp(double value) {
    if (isnan(value)) return value;
    if (value == INFINITY) return value;
    if (value == -INFINITY) return 0.0;
    if (value > 709.782712893384) { errno = ERANGE; return INFINITY; }
    if (value < -745.1332191019412) { errno = ERANGE; return 0.0; }
    return exp_hw(value);
}

double exp2(double value) {
    if (isnan(value)) return value;
    if (value == INFINITY) return value;
    if (value == -INFINITY) return 0.0;
    if (value > 1024.0) { errno = ERANGE; return INFINITY; }
    if (value < -1075.0) { errno = ERANGE; return 0.0; }
    return exp2_hw(value);
}

double log(double value) {
    if (isnan(value)) return value;
    if (value < 0.0) { errno = EDOM; return NAN; }
    if (value == 0.0) { errno = ERANGE; return -INFINITY; }
    if (value == INFINITY) return value;
    return log2_hw(value) * ln2_value();
}

double log2(double value) {
    if (isnan(value)) return value;
    if (value < 0.0) { errno = EDOM; return NAN; }
    if (value == 0.0) { errno = ERANGE; return -INFINITY; }
    if (value == INFINITY) return value;
    return log2_hw(value);
}

double log10(double value) {
    if (isnan(value)) return value;
    if (value < 0.0) { errno = EDOM; return NAN; }
    if (value == 0.0) { errno = ERANGE; return -INFINITY; }
    if (value == INFINITY) return value;
    return log2_hw(value) * 0.30102999566398119521;
}

/* Integer test that is exact for every finite double. */
static int is_integer(double value) {
    return isfinite(value) && value == trunc(value);
}

static int is_odd_integer(double value) {
    if (!is_integer(value) || fabs(value) >= 9223372036854775808.0) return 0;
    return ((long long)value & 1) != 0;
}

double pow(double base, double power) {
    if (power == 0.0) return 1.0;
    if (base == 1.0) return 1.0;
    if (isnan(base) || isnan(power)) return NAN;
    if (base == 0.0) {
        if (power < 0.0) { errno = EDOM; return INFINITY; }
        return (signbit(base) && is_odd_integer(power)) ? -0.0 : 0.0;
    }
    if (isinf(power)) {
        const double magnitude = fabs(base);
        if (magnitude == 1.0) return 1.0;
        if ((magnitude > 1.0) == (power > 0.0)) return INFINITY;
        return 0.0;
    }
    int negative = 0;
    if (base < 0.0) {
        if (!is_integer(power)) { errno = EDOM; return NAN; }
        negative = is_odd_integer(power);
        base = -base;
    }
    double result = pow_hw(base, power);
    if (!isfinite(result) || result == 0.0) errno = ERANGE;
    return negative ? -result : result;
}

double sin(double value) {
    if (isnan(value) || isinf(value)) return NAN;
    if (fabs(value) >= 9223372036854775808.0) { errno = EDOM; return NAN; }
    return sin_hw(value);
}

double cos(double value) {
    if (isnan(value) || isinf(value)) return NAN;
    if (fabs(value) >= 9223372036854775808.0) { errno = EDOM; return NAN; }
    return cos_hw(value);
}

double tan(double value) {
    if (isnan(value) || isinf(value)) return NAN;
    if (fabs(value) >= 9223372036854775808.0) { errno = EDOM; return NAN; }
    return tan_hw(value);
}

double atan(double value) {
    if (isnan(value)) return value;
    if (isinf(value)) {
        const double half_pi = 1.57079632679489661923;
        return value > 0 ? half_pi : -half_pi;
    }
    return atan_hw(value);
}

double atan2(double y, double x) {
    if (isnan(x) || isnan(y)) return NAN;
    return atan2_hw(y, x);
}

double asin(double value) {
    if (isnan(value)) return value;
    if (value < -1.0 || value > 1.0) { errno = EDOM; return NAN; }
    const double root = sqrt((1.0 - value) * (1.0 + value));
    return atan2_hw(value, root);
}

double acos(double value) {
    if (isnan(value)) return value;
    if (value < -1.0 || value > 1.0) { errno = EDOM; return NAN; }
    const double root = sqrt((1.0 - value) * (1.0 + value));
    return atan2_hw(root, value);
}

/* Small-argument series avoid cancellation in exp(x) - exp(-x). */
static double sinh_small(double value) {
    static const double coefficients[] = {
        1.0, 1.0 / 6, 1.0 / 120, 1.0 / 5040, 1.0 / 362880,
        1.0 / 39916800, 1.0 / 6227020800.0,
    };
    const double square = value * value;
    double sum = coefficients[6];
    for (int i = 5; i >= 0; --i) sum = coefficients[i] + sum * square;
    return value * sum;
}

static double cosh_small(double value) {
    static const double coefficients[] = {
        1.0, 1.0 / 2, 1.0 / 24, 1.0 / 720, 1.0 / 40320,
        1.0 / 3628800, 1.0 / 479001600.0,
    };
    const double square = value * value;
    double sum = coefficients[6];
    for (int i = 5; i >= 0; --i) sum = coefficients[i] + sum * square;
    return sum;
}

double sinh(double value) {
    if (isnan(value)) return value;
    if (isinf(value)) return value;
    if (fabs(value) < 0.5) return sinh_small(value);
    const double positive = exp(value);
    const double negative = exp(-value);
    return (positive - negative) * 0.5;
}

double cosh(double value) {
    if (isnan(value)) return value;
    if (isinf(value)) return INFINITY;
    if (fabs(value) < 0.5) return cosh_small(value);
    const double positive = exp(value);
    const double negative = exp(-value);
    return (positive + negative) * 0.5;
}

double tanh(double value) {
    if (isnan(value)) return value;
    if (isinf(value)) return value > 0 ? 1.0 : -1.0;
    if (fabs(value) < 0.5) return sinh_small(value) / cosh_small(value);
    if (value > 20.0) return 1.0;
    if (value < -20.0) return -1.0;
    const double positive = exp(value);
    const double negative = exp(-value);
    return (positive - negative) / (positive + negative);
}

float expf(float value) { return (float)exp((double)value); }
float exp2f(float value) { return (float)exp2((double)value); }
float logf(float value) { return (float)log((double)value); }
float log2f(float value) { return (float)log2((double)value); }
float log10f(float value) { return (float)log10((double)value); }
float powf(float base, float power) { return (float)pow((double)base, (double)power); }
float sinf(float value) { return (float)sin((double)value); }
float cosf(float value) { return (float)cos((double)value); }
float tanf(float value) { return (float)tan((double)value); }
float atanf(float value) { return (float)atan((double)value); }
float atan2f(float y, float x) { return (float)atan2((double)y, (double)x); }
float asinf(float value) { return (float)asin((double)value); }
float acosf(float value) { return (float)acos((double)value); }
float sinhf(float value) { return (float)sinh((double)value); }
float coshf(float value) { return (float)cosh((double)value); }
float tanhf(float value) { return (float)tanh((double)value); }

double acosh(double value) {
    if (isnan(value)) return value;
    if (value < 1.0) { errno = EDOM; return NAN; }
    if (value == 1.0) return 0.0;
    if (isinf(value)) return value;
    return log(value + sqrt(value - 1.0) * sqrt(value + 1.0));
}

double asinh(double value) {
    if (isnan(value) || isinf(value)) return value;
    const double magnitude = fabs(value);
    const double result = log(magnitude + hypot(magnitude, 1.0));
    return signbit(value) ? -result : result;
}

double atanh(double value) {
    if (isnan(value)) return value;
    if (value < -1.0 || value > 1.0) { errno = EDOM; return NAN; }
    if (value == 1.0) { errno = ERANGE; return INFINITY; }
    if (value == -1.0) { errno = ERANGE; return -INFINITY; }
    return 0.5 * log((1.0 + value) / (1.0 - value));
}

/* The series keeps the leading term when exp(x) would round to one. */
double expm1(double value) {
    if (value == 0.0 || isnan(value)) return value;
    if (fabs(value) < 0.5) {
        double term = value;
        double sum = value;
        for (int n = 2; n <= 20; ++n) {
            term *= value / n;
            sum += term;
        }
        return sum;
    }
    return exp(value) - 1.0;
}

double log1p(double value) {
    if (value == 0.0 || isnan(value)) return value;
    if (value < -1.0) { errno = EDOM; return NAN; }
    if (value == -1.0) { errno = ERANGE; return -INFINITY; }
    if (fabs(value) < 0.5) {
        double term = value;
        double sum = 0.0;
        for (int n = 1; n <= 24; ++n) {
            sum += (n & 1) ? term / n : -term / n;
            term *= value;
        }
        return sum;
    }
    return log(1.0 + value);
}

double cbrt(double value) {
    if (value == 0.0 || isnan(value) || isinf(value)) return value;
    const double magnitude = fabs(value);
    double root = pow(magnitude, 1.0 / 3.0);
    /* One Newton step recovers the last bits lost by pow. */
    root += (magnitude / (root * root) - root) / 3.0;
    return signbit(value) ? -root : root;
}

float acoshf(float value) { return (float)acosh((double)value); }
float asinhf(float value) { return (float)asinh((double)value); }
float atanhf(float value) { return (float)atanh((double)value); }
float expm1f(float value) { return (float)expm1((double)value); }
float log1pf(float value) { return (float)log1p((double)value); }
float cbrtf(float value) { return (float)cbrt((double)value); }

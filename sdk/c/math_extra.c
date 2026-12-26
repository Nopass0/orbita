/* ISO C99 math functions that are not covered by math.c and the
 * transcendental cores.  Everything here is freestanding: no host libm is
 * linked, and the implementations do not call compiler builtins that would
 * expand to themselves. */
#include "math.h"
#include "errno.h"
#include <float.h>
#include <limits.h>
#include <stdint.h>

union orb_extra_double_bits {
    double value;
    uint64_t bits;
};

union orb_extra_float_bits {
    float value;
    uint32_t bits;
};

#if LDBL_MANT_DIG == 64
/* x86-64 SysV stores the x87 80-bit value in the first ten bytes of the
 * sixteen-byte long double object.  The compiler is free to leave the tail
 * uninitialised, so only the first two members are inspected. */
union orb_extra_long_double_bits {
    long double value;
    struct {
        uint64_t mantissa;
        uint16_t sign_exponent;
    } parts;
};
#endif

#define ORB_EXTRA_SIGN UINT64_C(0x8000000000000000)
#define ORB_EXTRA_MIN_SUBNORMAL_DOUBLE 0x1p-1074
#define ORB_EXTRA_MIN_SUBNORMAL_FLOAT 0x1p-149f
#define ORB_EXTRA_LN2 0.693147180559945309417232121458176568
#define ORB_EXTRA_LN_SQRT_2PI 0.918938533204672741780329736405617640
#define ORB_EXTRA_LN_PI 1.144729885849400174143427351353058711
#define ORB_EXTRA_PI 3.141592653589793238462643383279502884
#define ORB_EXTRA_LN_DBL_MAX 709.782712893383973096
#define ORB_EXTRA_LN_DBL_MIN -745.133219101941108420

/* Historical C and POSIX expose the sign of Gamma(x) through this object. */
int signgam = 1;

static double double_from_bits(uint64_t bits) {
    union orb_extra_double_bits value = {.bits = bits};
    return value.value;
}

static uint64_t double_to_bits(double value) {
    union orb_extra_double_bits bits = {.value = value};
    return bits.bits;
}

static float float_from_bits(uint32_t bits) {
    union orb_extra_float_bits value = {.bits = bits};
    return value.value;
}

static uint32_t float_to_bits(float value) {
    union orb_extra_float_bits bits = {.value = value};
    return bits.bits;
}

/* --------------------------------------------------------------------- */
/* Decomposition and scaling                                             */
/* --------------------------------------------------------------------- */

double frexp(double value, int *exponent) {
    if (value == 0.0 || isinf(value) || isnan(value)) {
        *exponent = 0;
        return value;
    }
    uint64_t bits = double_to_bits(value);
    int biased = (int)((bits >> 52) & 0x7ff);
    if (biased == 0) {
        value *= 0x1p54;
        bits = double_to_bits(value);
        biased = (int)((bits >> 52) & 0x7ff);
        biased -= 54;
    }
    *exponent = biased - 1022;
    bits = (bits & ~(UINT64_C(0x7ff) << 52)) | (UINT64_C(1022) << 52);
    return double_from_bits(bits);
}

float frexpf(float value, int *exponent) {
    return (float)frexp((double)value, exponent);
}

double ldexp(double value, int exponent) {
    if (value == 0.0 || isinf(value) || isnan(value) || exponent == 0) return value;
    if (exponent > 2200) {
        errno = ERANGE;
        return copysign(HUGE_VAL, value);
    }
    if (exponent < -2200) {
        errno = ERANGE;
        return copysign(0.0, value);
    }
    long n = exponent;
    while (n > 1023) {
        value *= 0x1p1023;
        n -= 1023;
        if (isinf(value)) {
            errno = ERANGE;
            return value;
        }
    }
    while (n < -1022) {
        value *= 0x1p-1022;
        n += 1022;
        if (value == 0.0) {
            errno = ERANGE;
            return value;
        }
    }
    value *= double_from_bits((uint64_t)(n + 1023) << 52);
    if (isinf(value)) errno = ERANGE;
    else if (value == 0.0) errno = ERANGE;
    return value;
}

/* The double core can succeed even when the final float is out of
 * range. Preserve the rounded result (including signed zero), and
 * report the range loss in the float API too. Exactly representable
 * subnormals and zero/non-finite inputs keep their existing behavior. */
static float scaled_float(float input, double scaled) {
    const float result = (float)scaled;
    if (isfinite(input) && input != 0.0f
        && (scaled > (double)FLT_MAX || scaled < -(double)FLT_MAX
            || result == 0.0f)) {
        errno = ERANGE;
    }
    return result;
}

float ldexpf(float value, int exponent) {
    return scaled_float(value, ldexp((double)value, exponent));
}

double scalbn(double value, int exponent) {
    return ldexp(value, exponent);
}

float scalbnf(float value, int exponent) {
    return ldexpf(value, exponent);
}

double scalbln(double value, long exponent) {
    const long bound = 1000000L;
    if (exponent > bound) exponent = bound;
    if (exponent < -bound) exponent = -bound;
    return ldexp(value, (int)exponent);
}

float scalblnf(float value, long exponent) {
    return scaled_float(value, scalbln((double)value, exponent));
}

double modf(double value, double *integral) {
    if (isnan(value)) {
        *integral = value;
        return value;
    }
    if (isinf(value)) {
        *integral = value;
        return copysign(0.0, value);
    }
    const double whole = trunc(value);
    *integral = whole;
    const double fraction = value - whole;
    return fraction == 0.0 ? copysign(0.0, value) : fraction;
}

float modff(float value, float *integral) {
    double whole = 0.0;
    float fraction = (float)modf((double)value, &whole);
    *integral = (float)whole;
    return fraction;
}

double logb(double value) {
    if (isnan(value)) return value;
    if (isinf(value)) return INFINITY;
    if (value == 0.0) {
        errno = ERANGE;
        return -HUGE_VAL;
    }
    int exponent = 0;
    (void)frexp(value, &exponent);
    return (double)(exponent - 1);
}

float logbf(float value) {
    return (float)logb((double)value);
}

int ilogb(double value) {
    if (isnan(value)) return FP_ILOGBNAN;
    if (isinf(value)) return INT_MAX;
    if (value == 0.0) {
        errno = ERANGE;
        return FP_ILOGB0;
    }
    int exponent = 0;
    (void)frexp(value, &exponent);
    return exponent - 1;
}

int ilogbf(float value) {
    return ilogb((double)value);
}

double nextafter(double from, double to) {
    if (isnan(from) || isnan(to)) return from + to;
    if (from == to) return to;
    if (from == 0.0) return copysign(ORB_EXTRA_MIN_SUBNORMAL_DOUBLE, to);
    uint64_t bits = double_to_bits(from);
    if ((to > from) == (from > 0.0)) ++bits;
    else --bits;
    return double_from_bits(bits);
}

float nextafterf(float from, float to) {
    if (isnan(from) || isnan(to)) return from + to;
    if (from == to) return to;
    if (from == 0.0f) return copysignf(ORB_EXTRA_MIN_SUBNORMAL_FLOAT, to);
    uint32_t bits = float_to_bits(from);
    if ((to > from) == (from > 0.0f)) ++bits;
    else --bits;
    return float_from_bits(bits);
}

double nexttoward(double from, long double to) {
    if (isnan(from) || isnan(to)) return from + (double)to;
    if ((long double)from == to) return (double)to;
    return nextafter(from, to > (long double)from ? INFINITY : -INFINITY);
}

float nexttowardf(float from, long double to) {
    if (isnan(from) || isnan(to)) return from + (float)to;
    if ((long double)from == to) return (float)to;
    return nextafterf(from, to > (long double)from ? INFINITY : -INFINITY);
}

/* --------------------------------------------------------------------- */
/* Rounding and combining                                                */
/* --------------------------------------------------------------------- */

static double round_to_nearest(double value) {
#if defined(__x86_64__) || defined(__i386__)
    /* FRNDINT follows the x87 control word, which fesetround keeps in sync
     * with MXCSR.  This preserves the caller's rounding mode. */
    double result;
    __asm__("frndint" : "=t"(result) : "0"(value));
    return result;
#else
    const double lower = floor(value);
    const double fraction = value - lower;
    if (fraction < 0.5) return lower;
    if (fraction > 0.5) return lower + 1.0;
    const double half = lower / 2.0;
    return trunc(half) == half ? lower : lower + 1.0;
#endif
}

double rint(double value) {
    if (!isfinite(value)) return value;
    return round_to_nearest(value);
}

float rintf(float value) {
    if (!isfinite(value)) return value;
    return (float)round_to_nearest((double)value);
}

double nearbyint(double value) {
    return rint(value);
}

float nearbyintf(float value) {
    return rintf(value);
}

long lrint(double value) {
    return (long)rint(value);
}

long lrintf(float value) {
    return (long)rintf(value);
}

long long llrint(double value) {
    return (long long)rint(value);
}

long long llrintf(float value) {
    return (long long)rintf(value);
}

long lround(double value) {
    return (long)round(value);
}

long lroundf(float value) {
    return (long)roundf(value);
}

long long llround(double value) {
    return (long long)round(value);
}

long long llroundf(float value) {
    return (long long)roundf(value);
}

static int integer_is_odd(double value) {
    return fmod(fabs(value), 2.0) == 1.0;
}

double remainder(double numerator, double denominator) {
    if (isnan(numerator) || isnan(denominator) || isinf(numerator) || denominator == 0.0) {
        errno = EDOM;
        return NAN;
    }
    if (isinf(denominator)) return numerator;
    const double rest = fmod(numerator, denominator);
    const double magnitude = fabs(rest);
    if (magnitude == 0.0) return rest;
    const double half = fabs(denominator) / 2.0;
    if (magnitude < half) return rest;
    if (magnitude > half) return rest - copysign(fabs(denominator), rest);
    /* Exactly halfway: choose the even quotient.  Comparing the ratio with
     * the host avoids the overflow of numerator - rest for huge operands. */
    const double quotient = floor(fabs(numerator / denominator));
    return integer_is_odd(quotient) ? rest - copysign(fabs(denominator), rest) : rest;
}

float remainderf(float numerator, float denominator) {
    return (float)remainder((double)numerator, (double)denominator);
}

double remquo(double numerator, double denominator, int *quotient) {
    const double rest = remainder(numerator, denominator);
    if (!isfinite(rest) && !isfinite(numerator)) {
        *quotient = 0;
        return rest;
    }
    /* Round the ratio instead of dividing numerator - rest, which can
     * overflow when the operands are near DBL_MAX.  The standard only
     * specifies the low bits of the quotient. */
    double raw = rint(numerator / denominator);
    if (!isfinite(raw)) raw = 0.0;
    raw = fmod(raw, 2147483648.0);
    long long whole = (long long)raw;
    *quotient = (int)(whole & 0x7fffffffLL);
    return rest;
}

float remquof(float numerator, float denominator, int *quotient) {
    return (float)remquo((double)numerator, (double)denominator, quotient);
}

double fdim(double left, double right) {
    if (isnan(left) || isnan(right)) return left + right;
    if (left <= right) return 0.0;
    return left - right;
}

float fdimf(float left, float right) {
    return (float)fdim((double)left, (double)right);
}

double fma(double left, double right, double addend) {
#if LDBL_MANT_DIG >= 64
    /* The x87 extended format has a 64-bit significand.  It holds the exact
     * product of two doubles, so the addition is a single extra rounding. */
    const long double product = (long double)left * (long double)right;
    return (double)(product + (long double)addend);
#else
    return left * right + addend;
#endif
}

float fmaf(float left, float right, float addend) {
    return (float)fma((double)left, (double)right, (double)addend);
}

double nan(const char *tag) {
    (void)tag;
    return NAN;
}

float nanf(const char *tag) {
    (void)tag;
    return (float)NAN;
}

/* --------------------------------------------------------------------- */
/* Gamma, error function and their logarithmic forms                     */
/* --------------------------------------------------------------------- */

/* Lanczos g=7, n=9 approximation.  The same coefficients are used by many
 * independent no_std math libraries; the relative error is a few ulp for
 * the positive half line outside the immediate neighbourhood of the poles. */
static double lanczos_sum(double z) {
    static const double coefficients[9] = {
        0.99999999999980993,
        676.5203681218851,
        -1259.1392167224028,
        771.32342877765313,
        -176.61502916214059,
        12.507343278686905,
        -0.13857109526572012,
        9.9843695780195716e-6,
        1.5056327351493116e-7,
    };
    double sum = coefficients[0];
    for (int i = 1; i < 9; ++i) sum += coefficients[i] / (z + (double)i);
    return sum;
}

static double lgamma_positive(double value) {
    /* value > 0 */
    const double z = value - 1.0;
    const double t = z + 7.5;
    const double sum = lanczos_sum(z);
    return ORB_EXTRA_LN_SQRT_2PI + (z + 0.5) * log(t) - t + log(sum);
}

static long double lanczos_sum_long_double(long double z) {
    static const long double coefficients[9] = {
        0.99999999999980993L,
        676.5203681218851L,
        -1259.1392167224028L,
        771.32342877765313L,
        -176.61502916214059L,
        12.507343278686905L,
        -0.13857109526572012L,
        9.9843695780195716e-6L,
        1.5056327351493116e-7L,
    };
    long double sum = coefficients[0];
    for (int i = 1; i < 9; ++i) sum += coefficients[i] / (z + (long double)i);
    return sum;
}

static long double lgamma_positive_long_double(long double value) {
    const long double z = value - 1.0L;
    const long double t = z + 7.5L;
    const long double sum = lanczos_sum_long_double(z);
    return 0.918938533204672741780329736405617640L
           + (z + 0.5L) * logl(t) - t + logl(sum);
}

static int gamma_sign(double value) {
    if (value >= 0.0) return 1;
    const double sine = sin(ORB_EXTRA_PI * value);
    if (sine == 0.0) return 1;
    return sine < 0.0 ? -1 : 1;
}

static int gamma_sign_long_double(long double value) {
    if (value >= 0.0L) return 1;
    const long double sine = sinl(3.141592653589793238462643383279502884L * value);
    if (sine == 0.0L) return 1;
    return sine < 0.0L ? -1 : 1;
}

static int is_negative_integer(double value) {
    return value < 0.0 && trunc(value) == value;
}

static int is_negative_integer_long_double(long double value) {
    return value < 0.0L && truncl(value) == value;
}

double lgamma_r(double value, int *sign) {
    if (isnan(value)) {
        *sign = 1;
        return value;
    }
    if (value == 0.0 || is_negative_integer(value)) {
        *sign = 1;
        errno = ERANGE;
        return HUGE_VAL;
    }
    if (isinf(value)) {
        *sign = 1;
        return HUGE_VAL;
    }
    if (value > 0.0 && value < 1e-7) {
        /* Lanczos subtracts 1.0 and loses every bit of a subnormal input;
         * the Euler-Maclaurin expansion is accurate here. */
        *sign = 1;
        return -log(value) - 0.5772156649015328606 * value;
    }
    if (value < 0.0 && value > -1e-7) {
        /* Reflection through sin(pi*x) would round pi*x to a subnormal
         * integer multiple and lose several digits; use the limit instead. */
        *sign = -1;
        return -log(-value) - 0.5772156649015328606 * value;
    }
    if (value < 0.5) {
        const double sine = sin(ORB_EXTRA_PI * value);
        *sign = sine < 0.0 ? -1 : 1;
        return ORB_EXTRA_LN_PI - log(fabs(sine)) - lgamma_positive(1.0 - value);
    }
    *sign = 1;
    return lgamma_positive(value);
}

float lgammaf_r(float value, int *sign) {
    return (float)lgamma_r((double)value, sign);
}

double lgamma(double value) {
    int sign = 1;
    const double result = lgamma_r(value, &sign);
    signgam = sign;
    return result;
}

float lgammaf(float value) {
    int sign = 1;
    const float result = (float)lgamma_r((double)value, &sign);
    signgam = sign;
    return result;
}

double tgamma(double value) {
    if (isnan(value)) return value;
    if (value == 0.0 || is_negative_integer(value)) {
        errno = EDOM;
        return NAN;
    }
    if (isinf(value)) {
        return value > 0.0 ? HUGE_VAL : NAN;
    }
    if (value > 0.0 && value < 1e-7) {
        const double reciprocal = 1.0 / value;
        if (isinf(reciprocal)) errno = ERANGE;
        return reciprocal - 0.5772156649015328606;
    }
    if (value < 0.0 && value > -1e-7) {
        const double reciprocal = 1.0 / value;
        if (isinf(reciprocal)) errno = ERANGE;
        return reciprocal - 0.5772156649015328606;
    }
    int sign = gamma_sign(value);
    const double logarithm = value < 0.5
        ? ORB_EXTRA_LN_PI - log(fabs(sin(ORB_EXTRA_PI * value)))
              - lgamma_positive(1.0 - value)
        : lgamma_positive(value);
    if (logarithm > ORB_EXTRA_LN_DBL_MAX) {
        errno = ERANGE;
        return sign < 0 ? -HUGE_VAL : HUGE_VAL;
    }
    if (logarithm < ORB_EXTRA_LN_DBL_MIN) {
        errno = ERANGE;
        return sign < 0 ? -0.0 : 0.0;
    }
    return sign < 0 ? -exp(logarithm) : exp(logarithm);
}

float tgammaf(float value) {
    return (float)tgamma((double)value);
}

static double regularized_gamma_q_continued(double a, double x, double logarithm);

/* Regularized incomplete gamma P(a, x), used with a = 1/2 by erf. */
static double regularized_gamma_p(double a, double x) {
    if (x <= 0.0) return 0.0;
    if (isinf(x)) return 1.0;
    const double logarithm = -x + a * log(x) - lgamma_positive(a);
    if (x < a + 1.0) {
        double term = 1.0 / a;
        double sum = term;
        double rising = a;
        for (int n = 0; n < 10000; ++n) {
            rising += 1.0;
            term *= x / rising;
            sum += term;
            if (fabs(term) <= fabs(sum) * 1e-17) break;
        }
        return sum * exp(logarithm);
    }
    /* Continued fraction for Q(a, x), returned as 1 - Q. */
    return 1.0 - regularized_gamma_q_continued(a, x, logarithm);
}

static double regularized_gamma_q_continued(double a, double x, double logarithm) {
    const double tiny = 1e-300;
    double b = x + 1.0 - a;
    double c = 1.0 / tiny;
    double d = 1.0 / b;
    double h = d;
    for (int i = 1; i < 10000; ++i) {
        const double an = -(double)i * ((double)i - a);
        b += 2.0;
        d = an * d + b;
        if (fabs(d) < tiny) d = tiny;
        c = b + an / c;
        if (fabs(c) < tiny) c = tiny;
        d = 1.0 / d;
        const double delta = d * c;
        h *= delta;
        if (fabs(delta - 1.0) <= 1e-17) break;
    }
    return exp(logarithm) * h;
}

static double regularized_gamma_q(double a, double x) {
    if (x <= 0.0) return 1.0;
    if (isinf(x)) return 0.0;
    if (x < a + 1.0) {
        const double p = regularized_gamma_p(a, x);
        return 1.0 - p;
    }
    const double logarithm = -x + a * log(x) - lgamma_positive(a);
    return regularized_gamma_q_continued(a, x, logarithm);
}

double erf(double value) {
    if (isnan(value)) return value;
    if (isinf(value)) return copysign(1.0, value);
    const double magnitude = fabs(value);
    if (magnitude == 0.0) return value;
    const double square = magnitude * magnitude;
    double probability;
    if (isinf(square)) probability = 1.0;
    else probability = regularized_gamma_p(0.5, square);
    if (probability > 1.0) probability = 1.0;
    return copysign(probability, value);
}

float erff(float value) {
    return (float)erf((double)value);
}

double erfc(double value) {
    if (isnan(value)) return value;
    if (value < 0.0) return 2.0 - erfc(-value);
    if (isinf(value)) return 0.0;
    const double square = value * value;
    if (isinf(square)) return 0.0;
    const double result = regularized_gamma_q(0.5, square);
    return result < 0.0 ? 0.0 : result;
}

float erfcf(float value) {
    return (float)erfc((double)value);
}

/* --------------------------------------------------------------------- */
/* long double variants                                                  */
/* --------------------------------------------------------------------- */

long double copysignl(long double magnitude, long double sign) {
#if LDBL_MANT_DIG == 64
    union orb_extra_long_double_bits magnitude_bits = {.value = magnitude};
    union orb_extra_long_double_bits sign_bits = {.value = sign};
    magnitude_bits.parts.sign_exponent =
        (uint16_t)((magnitude_bits.parts.sign_exponent & 0x7fff)
                   | (sign_bits.parts.sign_exponent & 0x8000));
    return magnitude_bits.value;
#else
    return (long double)copysign((double)magnitude, (double)sign);
#endif
}

long double frexpl(long double value, int *exponent) {
#if LDBL_MANT_DIG == 64
    if (value == 0.0L || isinf(value) || isnan(value)) {
        *exponent = 0;
        return value;
    }
    union orb_extra_long_double_bits bits = {.value = value};
    int biased = bits.parts.sign_exponent & 0x7fff;
    if (biased == 0) {
        value *= 0x1p63L;
        bits.value = value;
        biased = (bits.parts.sign_exponent & 0x7fff) - 63;
    }
    *exponent = biased - 16382;
    bits.parts.sign_exponent = (uint16_t)((bits.parts.sign_exponent & 0x8000) | 16382);
    return bits.value;
#else
    return (long double)frexp((double)value, exponent);
#endif
}

long double ldexpl(long double value, int exponent) {
#if LDBL_MANT_DIG == 64
    if (value == 0.0L || isinf(value) || isnan(value) || exponent == 0) return value;
    union orb_extra_long_double_bits bits = {.value = value};
    int biased = bits.parts.sign_exponent & 0x7fff;
    long n = exponent;
    if (biased == 0) {
        value *= 0x1p63L;
        bits.value = value;
        biased = bits.parts.sign_exponent & 0x7fff;
        n -= 63;
    }
    const long target = (long)biased + n;
    if (target >= 0x7fff) {
        errno = ERANGE;
        return copysign(HUGE_VAL, value);
    }
    if (target > 0) {
        bits.parts.sign_exponent = (uint16_t)((bits.parts.sign_exponent & 0x8000) | target);
        return bits.value;
    }
    if (target < -62) {
        /* Below the smallest subnormal exponent: no hidden-value recovery
         * is possible, and the loop stays bounded. */
        errno = ERANGE;
        return copysign(0.0L, value);
    }
    /* Gradual underflow: normalise to the smallest normal exponent and
     * apply at most 63 halvings. */
    bits.parts.sign_exponent = (uint16_t)((bits.parts.sign_exponent & 0x8000) | 1);
    value = bits.value;
    for (long step = target - 1; step < 0; ++step) value *= 0.5L;
    return value;
#else
    return (long double)ldexp((double)value, exponent);
#endif
}

long double scalbnl(long double value, int exponent) {
    return ldexpl(value, exponent);
}

long double scalblnl(long double value, long exponent) {
    const long bound = 1000000L;
    if (exponent > bound) exponent = bound;
    if (exponent < -bound) exponent = -bound;
    return ldexpl(value, (int)exponent);
}

long double modfl(long double value, long double *integral) {
    if (isnan(value)) {
        *integral = value;
        return value;
    }
    if (isinf(value)) {
        *integral = value;
        return copysign(0.0L, value);
    }
    const long double whole = truncl(value);
    *integral = whole;
    const long double fraction = value - whole;
    return fraction == 0.0L ? copysign(0.0L, value) : fraction;
}

long double logbl(long double value) {
    if (isnan(value)) return value;
    if (isinf(value)) return INFINITY;
    if (value == 0.0L) {
        errno = ERANGE;
        return -HUGE_VAL;
    }
    int exponent = 0;
    (void)frexpl(value, &exponent);
    return (long double)(exponent - 1);
}

int ilogbl(long double value) {
    if (isnan(value)) return FP_ILOGBNAN;
    if (isinf(value)) return INT_MAX;
    if (value == 0.0L) {
        errno = ERANGE;
        return FP_ILOGB0;
    }
    int exponent = 0;
    (void)frexpl(value, &exponent);
    return exponent - 1;
}

long double nextafterl(long double from, long double to) {
    if (isnan(from) || isnan(to)) return from + to;
    if (from == to) return to;
#if LDBL_MANT_DIG == 64
    const uint64_t integer_bit = UINT64_C(1) << 63;
    if (from == 0.0L) return copysignl(0x1p-16445L, to);
    union orb_extra_long_double_bits bits = {.value = from};
    const uint16_t sign = bits.parts.sign_exponent & 0x8000u;
    uint16_t exponent = bits.parts.sign_exponent & 0x7fffu;
    uint64_t mantissa = bits.parts.mantissa;
    /* x87 has an explicit integer bit. Carry/borrow across that bit
     * without producing an unsupported encoding, including at LDBL_MIN. */
    if ((to > from) == (sign == 0)) {
        if (mantissa == UINT64_MAX) {
            ++exponent;
            mantissa = integer_bit;
        } else if (++mantissa == integer_bit && exponent == 0) {
            exponent = 1;
        }
    } else if (exponent != 0 && mantissa == integer_bit) {
        --exponent;
        mantissa = exponent == 0 ? integer_bit - 1 : UINT64_MAX;
    } else {
        --mantissa;
    }
    bits.parts.mantissa = mantissa;
    bits.parts.sign_exponent = sign | exponent;
    return bits.value;
#else
    return (long double)nextafter((double)from, (double)to);
#endif
}

long double nexttowardl(long double from, long double to) {
    return nextafterl(from, to);
}

long double rintl(long double value) {
#if LDBL_MANT_DIG == 64
    if (!isfinite(value)) return value;
    long double result;
    __asm__("frndint" : "=t"(result) : "0"(value));
    return result;
#else
    return (long double)rint((double)value);
#endif
}

long double nearbyintl(long double value) {
    return rintl(value);
}

long lrintl(long double value) { return (long)rintl(value); }
long long llrintl(long double value) { return (long long)rintl(value); }
long lroundl(long double value) { return (long)roundl(value); }
long long llroundl(long double value) { return (long long)roundl(value); }

long double remainderl(long double numerator, long double denominator) {
    if (isnan(numerator) || isnan(denominator) || isinf(numerator) || denominator == 0.0L) {
        errno = EDOM;
        return NAN;
    }
    if (isinf(denominator)) return numerator;
    const long double rest = fmodl(numerator, denominator);
    const long double magnitude = fabsl(rest);
    if (magnitude == 0.0L) return rest;
    const long double half = fabsl(denominator) / 2.0L;
    if (magnitude < half) return rest;
    if (magnitude > half) return rest - copysignl(fabsl(denominator), rest);
    const long double quotient = (numerator - rest) / denominator;
    const long double even_test = fmodl(fabsl(quotient), 2.0L);
    return even_test == 1.0L ? rest - copysignl(fabsl(denominator), rest) : rest;
}

long double remquol(long double numerator, long double denominator, int *quotient) {
    const long double rest = remainderl(numerator, denominator);
    if (!isfinite(rest) && !isfinite(numerator)) {
        *quotient = 0;
        return rest;
    }
    long double raw = (numerator - rest) / denominator;
    if (!isfinite(raw)) raw = 0.0L;
    raw = fmodl(raw, 2147483648.0L);
    const long long whole = (long long)raw;
    *quotient = (int)(whole & 0x7fffffffLL);
    return rest;
}

long double fdiml(long double left, long double right) {
    if (isnan(left) || isnan(right)) return left + right;
    return left > right ? left - right : 0.0L;
}

long double fmal(long double left, long double right, long double addend) {
    return left * right + addend;
}

long double nanl(const char *tag) {
    (void)tag;
    return (long double)NAN;
}

long double lgammal_r(long double value, int *sign) {
    if (isnan(value)) {
        *sign = 1;
        return value;
    }
    if (value == 0.0L || is_negative_integer_long_double(value)) {
        *sign = 1;
        errno = ERANGE;
        return HUGE_VAL;
    }
    if (isinf(value)) {
        *sign = 1;
        return HUGE_VAL;
    }
    if (value > 0.0L && value < 1e-7L) {
        *sign = 1;
        return -logl(value) - 0.5772156649015328606L * value;
    }
    if (value < 0.0L && value > -1e-7L) {
        *sign = -1;
        return -logl(-value) - 0.5772156649015328606L * value;
    }
    if (value < 0.5L) {
        const long double sine = sinl(3.141592653589793238462643383279502884L * value);
        *sign = sine < 0.0L ? -1 : 1;
        return 1.144729885849400174143427351353058711L
               - logl(fabsl(sine)) - lgamma_positive_long_double(1.0L - value);
    }
    *sign = 1;
    return lgamma_positive_long_double(value);
}

long double lgammal(long double value) {
    int sign = 1;
    const long double result = lgammal_r(value, &sign);
    signgam = sign;
    return result;
}

long double tgammal(long double value) {
    if (isnan(value)) return value;
    if (value == 0.0L || is_negative_integer_long_double(value)) {
        errno = EDOM;
        return NAN;
    }
    if (isinf(value)) return value > 0.0L ? HUGE_VAL : NAN;
    if (value > 0.0L && value < 1e-7L) {
        const long double reciprocal = 1.0L / value;
        if (isinf(reciprocal)) errno = ERANGE;
        return reciprocal - 0.5772156649015328606L;
    }
    if (value < 0.0L && value > -1e-7L) {
        const long double reciprocal = 1.0L / value;
        if (isinf(reciprocal)) errno = ERANGE;
        return reciprocal - 0.5772156649015328606L;
    }
    int sign = gamma_sign_long_double(value);
    const long double logarithm = value < 0.5L
        ? 1.144729885849400174143427351353058711L
              - logl(fabsl(sinl(3.141592653589793238462643383279502884L * value)))
              - lgamma_positive_long_double(1.0L - value)
        : lgamma_positive_long_double(value);
    if (logarithm > 11356.523406294143949491L) {
        errno = ERANGE;
        return sign < 0 ? -HUGE_VAL : HUGE_VAL;
    }
    if (logarithm < -11377.153779681309107460L) {
        errno = ERANGE;
        return sign < 0 ? -0.0L : 0.0L;
    }
    return sign < 0 ? -expl(logarithm) : expl(logarithm);
}

long double erfl(long double value) {
    if (isnan(value)) return value;
    if (isinf(value)) return copysignl(1.0L, value);
    /* The double kernel supplies the correctly signed result.  A dedicated
     * 64-bit-mantissa series is tracked separately; until then this wrapper
     * is explicitly limited to double precision. */
    return (long double)erf((double)value);
}

long double erfcl(long double value) {
    return (long double)erfc((double)value);
}

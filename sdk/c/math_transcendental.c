/* Transcendental core in double-double arithmetic (no libm, no x87).
 * Results target at most a few ulp; the host differential test bounds them. */
#include "math.h"
#include "errno.h"
#include <stdint.h>
#include <string.h>

typedef struct {
    double hi;
    double lo;
} dd;

#define DD_SPLIT 134217729.0 /* 2^27 + 1 */

static dd dd_from(double value) {
    dd result = {value, 0.0};
    return result;
}

static void two_sum(double a, double b, double *sum, double *error) {
    *sum = a + b;
    const double b_virtual = *sum - a;
    *error = (a - (*sum - b_virtual)) + (b - b_virtual);
}

static void two_product(double a, double b, double *product, double *error) {
    *product = a * b;
    const double a_split = DD_SPLIT * a;
    const double a_high = a_split - (a_split - a);
    const double a_low = a - a_high;
    const double b_split = DD_SPLIT * b;
    const double b_high = b_split - (b_split - b);
    const double b_low = b - b_high;
    *error = ((a_high * b_high - *product) + a_high * b_low + a_low * b_high) + a_low * b_low;
}

static dd dd_add(dd a, dd b) {
    double sum, error;
    two_sum(a.hi, b.hi, &sum, &error);
    error += a.lo + b.lo;
    double high, low;
    two_sum(sum, error, &high, &low);
    dd result = {high, low};
    return result;
}

static dd dd_sub(dd a, dd b) {
    dd negated = {-b.hi, -b.lo};
    return dd_add(a, negated);
}

static dd dd_mul(dd a, dd b) {
    double product, error;
    two_product(a.hi, b.hi, &product, &error);
    error += a.hi * b.lo + a.lo * b.hi;
    double high, low;
    two_sum(product, error, &high, &low);
    dd result = {high, low};
    return result;
}

static dd dd_div_double(dd a, double b) {
    const double first = a.hi / b;
    double product, error;
    two_product(first, b, &product, &error);
    double rest_high, rest_low;
    two_sum(a.hi, -product, &rest_high, &rest_low);
    rest_low += a.lo - error;
    const double second = (rest_high + rest_low) / b;
    return dd_add(dd_from(first), dd_from(second));
}

static dd dd_div(dd a, dd b) {
    const double first = a.hi / b.hi;
    const dd rest = dd_sub(a, dd_mul(dd_from(first), b));
    const double second = rest.hi / b.hi;
    return dd_add(dd_from(first), dd_from(second));
}

static double dd_value(dd a) {
    return a.hi + a.lo;
}

/* Exact 2^k for the range of doubles; overflow and underflow are honest. */
static double pow2i(int k) {
    if (k > 1023) return INFINITY;
    if (k < -1074) return 0.0;
    union { double value; uint64_t bits; } number;
    if (k >= -1022) number.bits = (uint64_t)(k + 1023) << 52;
    else number.bits = UINT64_C(1) << (k + 1074);
    return number.value;
}

static double scale_pow2(double value, int k) {
    if (value == 0.0 || !isfinite(value)) return value;
    if (k > 1023) {
        value *= pow2i(1023);
        k -= 1023;
        if (!isfinite(value)) return value;
    }
    if (k < -1075) return 0.0;
    /* One extra halving keeps the final subnormal rounding correct. */
    if (k == -1075) return (value * 0.5) * pow2i(-1074);
    return value * pow2i(k);
}

static double nearest_integer(double value) {
    if (value >= 0.0) return (double)(long long)(value + 0.5);
    return (double)(long long)(value - 0.5);
}

static const double inv_ln2 = 1.44269504088896338700e+00;
static const dd ln2_dd = {6.93147180369123816490e-01, 1.90821492927058770002e-10};

/* exp(x) = 2^k * exp(r), r in [-ln2/2, ln2/2]. */
static dd exp_core(dd x, int *exponent) {
    static const double coefficients[] = {
        1.0, 1.0, 1.0 / 2, 1.0 / 6, 1.0 / 24, 1.0 / 120, 1.0 / 720,
        1.0 / 5040, 1.0 / 40320, 1.0 / 362880, 1.0 / 3628800,
        1.0 / 39916800, 1.0 / 479001600, 1.0 / 6227020800.0,
        1.0 / 87178291200.0,
    };
    const int k = (int)nearest_integer(x.hi * inv_ln2);
    const dd k_ln2 = dd_mul(dd_from((double)k), ln2_dd);
    const dd r = dd_sub(x, k_ln2);
    dd sum = dd_from(coefficients[14]);
    for (int i = 13; i >= 0; --i) sum = dd_add(dd_from(coefficients[i]), dd_mul(sum, r));
    *exponent = k;
    return sum;
}

double exp(double value) {
    if (isnan(value)) return value;
    if (value == INFINITY) return value;
    if (value == -INFINITY) return 0.0;
    if (value > 709.782712893384) { errno = ERANGE; return INFINITY; }
    if (value < -1100.0) { errno = ERANGE; return 0.0; }
    int exponent;
    const dd result = exp_core(dd_from(value), &exponent);
    return scale_pow2(dd_value(result), exponent);
}

double exp2(double value) {
    if (isnan(value)) return value;
    if (value == INFINITY) return value;
    if (value == -INFINITY) return 0.0;
    if (value > 1024.0) { errno = ERANGE; return INFINITY; }
    if (value < -1075.0) { errno = ERANGE; return 0.0; }
    const double whole = nearest_integer(value);
    const int exponent = (int)whole;
    const dd fraction = dd_sub(dd_from(value), dd_from(whole));
    int extra;
    const dd result = exp_core(dd_mul(fraction, ln2_dd), &extra);
    return scale_pow2(dd_value(result), exponent + extra);
}

static dd log_core(double value) {
    union { double value; uint64_t bits; } input = {.value = value};
    int exponent = (int)((input.bits >> 52) & 0x7ff) - 1023;
    uint64_t fraction = input.bits & UINT64_C(0x000fffffffffffff);
    if (((input.bits >> 52) & 0x7ff) == 0) {
        /* Subnormal: scale into the normal range first. */
        input.value *= 0x1p54;
        exponent = (int)((input.bits >> 52) & 0x7ff) - 1023 - 54;
        fraction = input.bits & UINT64_C(0x000fffffffffffff);
    }
    union { double value; uint64_t bits; } mantissa;
    mantissa.bits = (UINT64_C(1023) << 52) | fraction;
    double m = mantissa.value;
    if (m > 1.41421356237309504880) {
        m *= 0.5;
        ++exponent;
    }
    const dd numerator = dd_from(m - 1.0);
    const double denominator = m + 1.0;
    const dd t = dd_div_double(numerator, denominator);
    const dd t2 = dd_mul(t, t);
    dd sum = dd_from(0.0);
    for (int n = 14; n >= 0; --n) {
        sum = dd_add(dd_from(1.0 / (2 * n + 1)), dd_mul(sum, t2));
    }
    sum = dd_mul(sum, t);
    sum = dd_add(sum, sum);
    return dd_add(dd_mul(dd_from((double)exponent), ln2_dd), sum);
}

double log(double value) {
    if (isnan(value)) return value;
    if (value < 0.0) { errno = EDOM; return NAN; }
    if (value == 0.0) { errno = ERANGE; return -INFINITY; }
    if (value == INFINITY) return value;
    return dd_value(log_core(value));
}

double log2(double value) {
    return log(value) * inv_ln2;
}

double log10(double value) {
    return log(value) * 0.43429448190325182765;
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
    int exponent;
    const dd logarithm = log_core(base);
    const dd product = dd_mul(dd_from(power), logarithm);
    if (product.hi > 709.782712893384) { errno = ERANGE; return negative ? -INFINITY : INFINITY; }
    if (product.hi < -1100.0) { errno = ERANGE; return negative ? -0.0 : 0.0; }
    const dd result = exp_core(product, &exponent);
    const double value = scale_pow2(dd_value(result), exponent);
    return negative ? -value : value;
}

static const dd pi_dd = {3.14159265358979311600e+00, 1.22464679914735320717e-16};
static const dd pi2_dd = {1.57079632679489655800e+00, 6.12323399573676603587e-17};
static const dd pi4_dd = {7.85398163397448279000e-01, 3.06161699786838301793e-17};

/* π/2 with enough low bits for |x| below 2^30. */
static const dd pio2_dd = {
    1.57079632673412561417e+00,
    6.07710050650619224932e-11 + 2.02226624879595063154e-21 + 8.47842766036889956997e-32,
};

static void sin_cos_reduced(dd r, dd *sin_value, dd *cos_value) {
    static const double sin_coefficients[] = {
        1.0, -1.0 / 6, 1.0 / 120, -1.0 / 5040, 1.0 / 362880,
        -1.0 / 39916800, 1.0 / 6227020800.0, -1.0 / 1307674368000.0,
        1.0 / 355687428096000.0, -1.0 / 121645100408832000.0,
    };
    static const double cos_coefficients[] = {
        1.0, -1.0 / 2, 1.0 / 24, -1.0 / 720, 1.0 / 40320,
        -1.0 / 3628800, 1.0 / 479001600.0, -1.0 / 87178291200.0,
        1.0 / 20922789888000.0, -1.0 / 6402373705728000.0,
    };
    const dd r2 = dd_mul(r, r);
    dd sin_sum = dd_from(sin_coefficients[9]);
    for (int i = 8; i >= 0; --i) sin_sum = dd_add(dd_from(sin_coefficients[i]), dd_mul(sin_sum, r2));
    dd cos_sum = dd_from(cos_coefficients[9]);
    for (int i = 8; i >= 0; --i) cos_sum = dd_add(dd_from(cos_coefficients[i]), dd_mul(cos_sum, r2));
    *sin_value = dd_mul(r, sin_sum);
    *cos_value = cos_sum;
}

/* Shared reduction; returns the quadrant (0..3) or -1 for unbounded input. */
static int reduce_quadrant(double value, dd *reduced) {
    if (!isfinite(value)) return -1;
    if (fabs(value) > 1073741824.0) return -1;
    const int quadrant = (int)nearest_integer(value * 0.63661977236758134308);
    const dd product = dd_mul(dd_from((double)quadrant), pio2_dd);
    *reduced = dd_sub(dd_from(value), product);
    return quadrant & 3;
}

double sin(double value) {
    if (isnan(value) || isinf(value)) return NAN;
    dd reduced;
    const int quadrant = reduce_quadrant(value, &reduced);
    if (quadrant < 0) { errno = EDOM; return NAN; }
    dd sin_value, cos_value;
    sin_cos_reduced(reduced, &sin_value, &cos_value);
    switch (quadrant) {
        case 0: return dd_value(sin_value);
        case 1: return dd_value(cos_value);
        case 2: return -dd_value(sin_value);
        default: return -dd_value(cos_value);
    }
}

double cos(double value) {
    if (isnan(value) || isinf(value)) return NAN;
    dd reduced;
    const int quadrant = reduce_quadrant(value, &reduced);
    if (quadrant < 0) { errno = EDOM; return NAN; }
    dd sin_value, cos_value;
    sin_cos_reduced(reduced, &sin_value, &cos_value);
    switch (quadrant) {
        case 0: return dd_value(cos_value);
        case 1: return -dd_value(sin_value);
        case 2: return -dd_value(cos_value);
        default: return dd_value(sin_value);
    }
}

double tan(double value) {
    if (isnan(value) || isinf(value)) return NAN;
    dd reduced;
    const int quadrant = reduce_quadrant(value, &reduced);
    if (quadrant < 0) { errno = EDOM; return NAN; }
    dd sin_value, cos_value;
    sin_cos_reduced(reduced, &sin_value, &cos_value);
    if (quadrant & 1) {
        const dd swap = sin_value;
        sin_value = cos_value;
        cos_value = (dd){-swap.hi, -swap.lo};
    }
    return dd_value(dd_div(sin_value, cos_value));
}

/* atan(t) for |t| <= tan(pi/8), evaluated as a double-double. */
static dd atan_small(dd t) {
    const dd t2 = dd_mul(t, t);
    dd sum = dd_from(0.0);
    for (int n = 20; n >= 1; --n) {
        const dd term = dd_from((n & 1) ? -1.0 / (2 * n + 1) : 1.0 / (2 * n + 1));
        sum = dd_add(term, dd_mul(sum, t2));
    }
    sum = dd_add(dd_from(1.0), dd_mul(sum, t2));
    return dd_mul(t, sum);
}

static dd atan_positive(double value) {
    if (value > 1.0) {
        const double reciprocal = 1.0 / value;
        return dd_sub(pi2_dd, atan_positive(reciprocal));
    }
    if (value > 0.41421356237309503) {
        const dd t = dd_div_double(dd_from(value - 1.0), value + 1.0);
        return dd_add(pi4_dd, atan_small(t));
    }
    return atan_small(dd_from(value));
}

double atan(double value) {
    if (isnan(value)) return value;
    if (isinf(value)) return value > 0 ? dd_value(pi2_dd) : -dd_value(pi2_dd);
    const dd result = atan_positive(fabs(value));
    return value < 0.0 ? -dd_value(result) : dd_value(result);
}

double atan2(double y, double x) {
    if (isnan(x) || isnan(y)) return NAN;
    if (x > 0.0) return atan(y / x);
    if (x < 0.0) {
        const double base = atan(y / x);
        return y >= 0.0 ? base + dd_value(pi_dd) : base - dd_value(pi_dd);
    }
    if (y > 0.0) return dd_value(pi2_dd);
    if (y < 0.0) return -dd_value(pi2_dd);
    if (signbit(x)) return signbit(y) ? -dd_value(pi_dd) : dd_value(pi_dd);
    return y;
}

double asin(double value) {
    if (isnan(value)) return value;
    if (value < -1.0 || value > 1.0) { errno = EDOM; return NAN; }
    if (value == 1.0) return dd_value(pi2_dd);
    if (value == -1.0) return -dd_value(pi2_dd);
    const double root = sqrt((1.0 - value) * (1.0 + value));
    return atan2(value, root);
}

double acos(double value) {
    if (isnan(value)) return value;
    if (value < -1.0 || value > 1.0) { errno = EDOM; return NAN; }
    const double root = sqrt((1.0 - value) * (1.0 + value));
    return atan2(root, value);
}

/* Small-argument series avoid the cancellation between exp(x) and exp(-x). */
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

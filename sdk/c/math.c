/* Core math operations in plain IEEE-754 arithmetic and x86-64 SSE2. */
#include "math.h"
#include "errno.h"
#include <stdint.h>

union orb_double_bits {
    double value;
    uint64_t bits;
};

union orb_float_bits {
    float value;
    uint32_t bits;
};

enum {
    FRACTION_BITS = 52,
    EXPONENT_BIAS = 1023
};
#define ORB_SIGN UINT64_C(0x8000000000000000)

static double double_from_bits(uint64_t bits) {
    union orb_double_bits value = {.bits = bits};
    return value.value;
}

static uint64_t double_to_bits(double value) {
    union orb_double_bits bits = {.value = value};
    return bits.bits;
}

static float float_from_bits(uint32_t bits) {
    union orb_float_bits value = {.bits = bits};
    return value.value;
}

static uint32_t float_to_bits(float value) {
    union orb_float_bits bits = {.value = value};
    return bits.bits;
}

/* Unbiased exponent of a finite value; subnormals report below -1022. */
static int binary_exponent(double value) {
    return (int)((double_to_bits(value) >> FRACTION_BITS) & 0x7ff) - EXPONENT_BIAS;
}

double fabs(double value) {
    return double_from_bits(double_to_bits(value) & ~ORB_SIGN);
}

float fabsf(float value) {
    return float_from_bits(float_to_bits(value) & ~UINT32_C(0x80000000));
}

double copysign(double magnitude, double sign) {
    return double_from_bits((double_to_bits(magnitude) & ~ORB_SIGN)
                            | (double_to_bits(sign) & ORB_SIGN));
}

float copysignf(float magnitude, float sign) {
    return float_from_bits((float_to_bits(magnitude) & ~UINT32_C(0x80000000))
                           | (float_to_bits(sign) & UINT32_C(0x80000000)));
}

double floor(double value) {
    const uint64_t bits = double_to_bits(value);
    const int exponent = binary_exponent(value);
    if (exponent >= FRACTION_BITS) return value;
    if (exponent < 0) {
        if ((bits << 1) == 0) return value; /* Signed zero stays unchanged. */
        return bits >> 63 ? -1.0 : 0.0;
    }
    const uint64_t fraction = (UINT64_C(1) << (FRACTION_BITS - exponent)) - 1;
    if ((bits & fraction) == 0) return value;
    uint64_t magnitude = (bits & ~ORB_SIGN) & ~fraction;
    if (bits & ORB_SIGN) magnitude += UINT64_C(1) << (FRACTION_BITS - exponent);
    return double_from_bits((bits & ORB_SIGN) | magnitude);
}

double ceil(double value) {
    return -floor(-value);
}

double trunc(double value) {
    const uint64_t bits = double_to_bits(value);
    const int exponent = binary_exponent(value);
    if (exponent >= FRACTION_BITS) return value;
    if (exponent < 0) return double_from_bits(bits & ORB_SIGN);
    const uint64_t fraction = (UINT64_C(1) << (FRACTION_BITS - exponent)) - 1;
    return double_from_bits(bits & ~fraction);
}

double round(double value) {
    const double whole = trunc(value);
    const double fraction = value - whole;
    if (fabs(fraction) >= 0.5) return whole + copysign(1.0, value);
    return whole;
}

float floorf(float value) { return (float)floor((double)value); }
float ceilf(float value) { return (float)ceil((double)value); }
float truncf(float value) { return (float)trunc((double)value); }
float roundf(float value) { return (float)round((double)value); }

double sqrt(double value) {
    if (value < 0.0) {
        errno = EDOM;
        return NAN;
    }
    double result;
    __asm__("sqrtsd %1, %0" : "=x"(result) : "x"(value));
    return result;
}

float sqrtf(float value) {
    if (value < 0.0f) {
        errno = EDOM;
        return (float)NAN;
    }
    float result;
    __asm__("sqrtss %1, %0" : "=x"(result) : "x"(value));
    return result;
}

double fmod(double numerator, double denominator) {
    if (isnan(numerator) || isnan(denominator) || isinf(numerator) || denominator == 0.0) {
        errno = EDOM;
        return NAN;
    }
    if (isinf(denominator)) return numerator;
    const double divisor = fabs(denominator);
    double remainder = fabs(numerator);
    while (remainder >= divisor) {
        double step = divisor;
        while (step <= remainder / 2) step *= 2;
        remainder -= step;
    }
    return copysign(remainder, numerator);
}

float fmodf(float numerator, float denominator) {
    return (float)fmod((double)numerator, (double)denominator);
}

double fmin(double left, double right) {
    if (isnan(left)) return right;
    if (isnan(right)) return left;
    if (left == right) return signbit(left) ? left : right;
    return left < right ? left : right;
}

double fmax(double left, double right) {
    if (isnan(left)) return right;
    if (isnan(right)) return left;
    if (left == right) return signbit(left) ? right : left;
    return left > right ? left : right;
}

float fminf(float left, float right) { return (float)fmin((double)left, (double)right); }
float fmaxf(float left, float right) { return (float)fmax((double)left, (double)right); }

double hypot(double x, double y) {
    x = fabs(x);
    y = fabs(y);
    if (isinf(x) || isinf(y)) return INFINITY;
    if (isnan(x) || isnan(y)) return NAN;
    if (x < y) {
        const double swap = x;
        x = y;
        y = swap;
    }
    if (x == 0.0) return 0.0;
#if defined(__x86_64__) && defined(__ELF__)
    /* The x87 64-bit mantissa holds x^2 + y^2 without overflow for every
     * finite double, so only the final two roundings remain. */
    const long double extended = (long double)x * x + (long double)y * y;
    long double extended_root;
    __asm__("fsqrt" : "=t"(extended_root) : "0"(extended));
    return (double)extended_root;
#else
    /* x * sqrt(1 + (y/x)^2), with the square root refined in double-double
     * so the single final rounding is almost always the correct one. */
    const double ratio = y / x;
    const double split = 134217729.0 * ratio;
    const double high = split - (split - ratio);
    const double low = ratio - high;
    const double square = ratio * ratio;
    const double square_error = ((high * high - square) + 2.0 * high * low) + low * low;
    double sum = 1.0 + square;
    double sum_error;
    {
        const double virtual_square = sum - 1.0;
        sum_error = ((1.0 - (sum - virtual_square)) + (square - virtual_square)) + square_error;
    }
    double root = sqrt(sum);
    const double root_split = 134217729.0 * root;
    const double root_high = root_split - (root_split - root);
    const double root_low = root - root_high;
    const double root_square = root * root;
    const double root_error = ((root_high * root_high - root_square)
                               + 2.0 * root_high * root_low) + root_low * root_low;
    const double residual = (sum - root_square) + (sum_error - root_error);
    root += residual / (2.0 * root);
    return x * root;
#endif
}

float hypotf(float x, float y) { return (float)hypot((double)x, (double)y); }

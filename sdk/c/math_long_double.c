/* long double math on the x87 80-bit stack. The transcendental functions use
 * the extended instructions directly, so they keep the full 64-bit mantissa. */
#include "math.h"
#include "errno.h"
#include <stdint.h>
#include <string.h>

#if defined(__x86_64__) && defined(__ELF__)
#define ORBITA_EXTENDED_LONG_DOUBLE 1
#else
#define ORBITA_EXTENDED_LONG_DOUBLE 0
#endif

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

long double fabsl(long double value) {
    long double result;
    __asm__("fabs" : "=t"(result) : "0"(value));
    return result;
}

long double sqrtl(long double value) {
    if (value < 0.0L) {
        errno = EDOM;
        return (long double)NAN;
    }
    long double result;
    __asm__("fsqrt" : "=t"(result) : "0"(value));
    return result;
}

long double fmodl(long double numerator, long double denominator) {
    if (isnan(numerator) || isnan(denominator) || isinf(numerator) || denominator == 0.0L) {
        errno = EDOM;
        return (long double)NAN;
    }
    if (isinf(denominator)) return numerator;
    const unsigned short saved = x87_extended();
    long double result;
    __asm__(
        "1: fprem\n\t"
        "fnstsw %%ax\n\t"
        "testb $4, %%ah\n\t"
        "jnz 1b"
        : "=t"(result) : "0"(numerator), "u"(denominator) : "ax", "cc");
    x87_restore(saved);
    return result;
}

#if ORBITA_EXTENDED_LONG_DOUBLE
/* The x86-64 ELF long double is 80-bit extended: 64-bit explicit mantissa
 * and a 16-bit sign/exponent field, stored little-endian in 16 bytes. */
static long double extended_value(uint16_t sign_exponent, uint64_t mantissa) {
    unsigned char raw[sizeof(long double)] = {0};
    memcpy(raw, &mantissa, sizeof mantissa);
    memcpy(raw + sizeof mantissa, &sign_exponent, sizeof sign_exponent);
    long double result;
    memcpy(&result, raw, sizeof raw);
    return result;
}

static void extended_parts(long double value, uint16_t *sign_exponent, uint64_t *mantissa) {
    unsigned char raw[sizeof(long double)];
    memcpy(raw, &value, sizeof raw);
    memcpy(mantissa, raw, sizeof *mantissa);
    memcpy(sign_exponent, raw + sizeof *mantissa, sizeof *sign_exponent);
}

long double floorl(long double value) {
    uint16_t sign_exponent;
    uint64_t mantissa;
    extended_parts(value, &sign_exponent, &mantissa);
    const int exponent = (int)(sign_exponent & 0x7fffu) - 16383;
    if ((sign_exponent & 0x7fffu) == 0x7fffu || exponent >= 63) return value;
    if (exponent < 0) {
        if (mantissa == 0) return value;
        return (sign_exponent >> 15) ? -1.0L : 0.0L;
    }
    const unsigned shift = 63 - (unsigned)exponent;
    const uint64_t fraction = (UINT64_C(1) << shift) - 1;
    if ((mantissa & fraction) == 0) return value;
    uint64_t whole = mantissa & ~fraction;
    if (sign_exponent >> 15) {
        whole += UINT64_C(1) << shift;
        if (whole == 0) {
            sign_exponent = (uint16_t)((sign_exponent & 0x8000u) | ((sign_exponent & 0x7fffu) + 1));
            whole = UINT64_C(1) << 63;
        }
    }
    return extended_value(sign_exponent, whole);
}

long double truncl(long double value) {
    uint16_t sign_exponent;
    uint64_t mantissa;
    extended_parts(value, &sign_exponent, &mantissa);
    const int exponent = (int)(sign_exponent & 0x7fffu) - 16383;
    if ((sign_exponent & 0x7fffu) == 0x7fffu || exponent >= 63) return value;
    if (exponent < 0) return extended_value((uint16_t)(sign_exponent & 0x8000u), 0);
    const unsigned shift = 63 - (unsigned)exponent;
    const uint64_t fraction = (UINT64_C(1) << shift) - 1;
    return extended_value(sign_exponent, mantissa & ~fraction);
}
#else
long double floorl(long double value) { return (long double)floor((double)value); }
long double truncl(long double value) { return (long double)trunc((double)value); }
#endif

long double ceill(long double value) {
    return -floorl(-value);
}

long double roundl(long double value) {
    long double whole = truncl(value);
    const long double fraction = value - whole;
    if (fraction >= 0.5L) whole += 1.0L;
    else if (fraction <= -0.5L) whole -= 1.0L;
    return whole;
}

/* 2^value through f2xm1 and fscale. */
static long double exp2_hw(long double value) {
    const unsigned short saved = x87_extended();
    long double result;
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

static long double exp_hw(long double value) {
    const unsigned short saved = x87_extended();
    long double result;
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

static long double log_hw(long double value) {
    const unsigned short saved = x87_extended();
    long double result;
    __asm__("fldln2\n\tfxch\n\tfyl2x" : "=t"(result) : "0"(value) : "st(1)");
    x87_restore(saved);
    return result;
}

static long double log2_hw(long double value) {
    const unsigned short saved = x87_extended();
    long double result;
    __asm__("fyl2x" : "=t"(result) : "0"(value), "u"(1.0L) : "st(1)");
    x87_restore(saved);
    return result;
}

static long double log10_hw(long double value) {
    const unsigned short saved = x87_extended();
    long double result;
    __asm__("fldlg2\n\tfxch\n\tfyl2x" : "=t"(result) : "0"(value) : "st(1)");
    x87_restore(saved);
    return result;
}

static long double pow_hw(long double base, long double power) {
    const unsigned short saved = x87_extended();
    long double result;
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

long double expl(long double value) {
    if (isnan(value)) return value;
    if (value == INFINITY) return value;
    if (value == -INFINITY) return 0.0L;
    if (value > 11356.523406294143L) { errno = ERANGE; return INFINITY; }
    if (value < -11433.0L) { errno = ERANGE; return 0.0L; }
    const long double result = exp_hw(value);
    if (isinf(result) || result == 0.0L) errno = ERANGE;
    return result;
}

long double exp2l(long double value) {
    if (isnan(value)) return value;
    if (value == INFINITY) return value;
    if (value == -INFINITY) return 0.0L;
    if (value > 16384.0L) { errno = ERANGE; return INFINITY; }
    if (value < -16445.0L) { errno = ERANGE; return 0.0L; }
    const long double result = exp2_hw(value);
    if (isinf(result) || result == 0.0L) errno = ERANGE;
    return result;
}

long double logl(long double value) {
    if (isnan(value)) return value;
    if (value < 0.0L) { errno = EDOM; return (long double)NAN; }
    if (value == 0.0L) { errno = ERANGE; return -INFINITY; }
    if (value == INFINITY) return value;
    return log_hw(value);
}

long double log2l(long double value) {
    if (isnan(value)) return value;
    if (value < 0.0L) { errno = EDOM; return (long double)NAN; }
    if (value == 0.0L) { errno = ERANGE; return -INFINITY; }
    if (value == INFINITY) return value;
    return log2_hw(value);
}

long double log10l(long double value) {
    if (isnan(value)) return value;
    if (value < 0.0L) { errno = EDOM; return (long double)NAN; }
    if (value == 0.0L) { errno = ERANGE; return -INFINITY; }
    if (value == INFINITY) return value;
    return log10_hw(value);
}

static int long_double_is_integer(long double value) {
    return isfinite(value) && value == truncl(value);
}

static int long_double_is_odd(long double value) {
    if (!long_double_is_integer(value) || fabsl(value) >= 9223372036854775808.0L) return 0;
    return ((long long)value & 1) != 0;
}

long double powl(long double base, long double power) {
    if (power == 0.0L) return 1.0L;
    if (base == 1.0L) return 1.0L;
    if (isnan(base) || isnan(power)) return (long double)NAN;
    if (base == 0.0L) {
        if (power < 0.0L) { errno = EDOM; return INFINITY; }
        return (signbit(base) && long_double_is_odd(power)) ? -0.0L : 0.0L;
    }
    if (isinf(power)) {
        const long double magnitude = fabsl(base);
        if (magnitude == 1.0L) return 1.0L;
        if ((magnitude > 1.0L) == (power > 0.0L)) return INFINITY;
        return 0.0L;
    }
    int negative = 0;
    if (base < 0.0L) {
        if (!long_double_is_integer(power)) { errno = EDOM; return (long double)NAN; }
        negative = long_double_is_odd(power);
        base = -base;
    }
    long double result = pow_hw(base, power);
    if (!isfinite(result) || result == 0.0L) errno = ERANGE;
    return negative ? -result : result;
}

long double sinl(long double value) {
    if (isnan(value) || isinf(value)) return (long double)NAN;
    const unsigned short saved = x87_extended();
    long double result;
    __asm__("fsin" : "=t"(result) : "0"(value));
    x87_restore(saved);
    return result;
}

long double cosl(long double value) {
    if (isnan(value) || isinf(value)) return (long double)NAN;
    const unsigned short saved = x87_extended();
    long double result;
    __asm__("fcos" : "=t"(result) : "0"(value));
    x87_restore(saved);
    return result;
}

long double tanl(long double value) {
    if (isnan(value) || isinf(value)) return (long double)NAN;
    const unsigned short saved = x87_extended();
    long double result;
    __asm__("fptan\n\tfstp %%st(0)" : "=t"(result) : "0"(value));
    x87_restore(saved);
    return result;
}

long double atanl(long double value) {
    if (isnan(value)) return value;
    if (isinf(value)) {
        const long double half_pi = 1.5707963267948966192313216916398L;
        return value > 0 ? half_pi : -half_pi;
    }
    const unsigned short saved = x87_extended();
    long double result;
    __asm__("fpatan" : "=t"(result) : "0"(1.0L), "u"(value) : "st(1)");
    x87_restore(saved);
    return result;
}

long double atan2l(long double y, long double x) {
    if (isnan(x) || isnan(y)) return (long double)NAN;
    const unsigned short saved = x87_extended();
    long double result;
    __asm__("fpatan" : "=t"(result) : "0"(x), "u"(y) : "st(1)");
    x87_restore(saved);
    return result;
}

long double asinl(long double value) {
    if (isnan(value)) return value;
    if (value < -1.0L || value > 1.0L) { errno = EDOM; return (long double)NAN; }
    const long double root = sqrtl((1.0L - value) * (1.0L + value));
    return atan2l(value, root);
}

long double acosl(long double value) {
    if (isnan(value)) return value;
    if (value < -1.0L || value > 1.0L) { errno = EDOM; return (long double)NAN; }
    const long double root = sqrtl((1.0L - value) * (1.0L + value));
    return atan2l(root, value);
}

static long double sinh_small(long double value) {
    const long double square = value * value;
    return value * (1.0L + square * (1.0L / 6 + square * (1.0L / 120
        + square * (1.0L / 5040 + square * (1.0L / 362880
        + square * (1.0L / 39916800 + square / 6227020800.0L))))));
}

static long double cosh_small(long double value) {
    const long double square = value * value;
    return 1.0L + square * (1.0L / 2 + square * (1.0L / 24
        + square * (1.0L / 720 + square * (1.0L / 40320
        + square * (1.0L / 3628800 + square / 479001600.0L)))));
}

long double sinhl(long double value) {
    if (isnan(value)) return value;
    if (isinf(value)) return value;
    if (fabsl(value) < 0.5L) return sinh_small(value);
    const long double positive = expl(value);
    const long double negative = expl(-value);
    return (positive - negative) * 0.5L;
}

long double coshl(long double value) {
    if (isnan(value)) return value;
    if (isinf(value)) return INFINITY;
    if (fabsl(value) < 0.5L) return cosh_small(value);
    const long double positive = expl(value);
    const long double negative = expl(-value);
    return (positive + negative) * 0.5L;
}

long double tanhl(long double value) {
    if (isnan(value)) return value;
    if (isinf(value)) return value > 0 ? 1.0L : -1.0L;
    if (fabsl(value) < 0.5L) return sinh_small(value) / cosh_small(value);
    if (value > 20.0L) return 1.0L;
    if (value < -20.0L) return -1.0L;
    const long double positive = expl(value);
    const long double negative = expl(-value);
    return (positive - negative) / (positive + negative);
}

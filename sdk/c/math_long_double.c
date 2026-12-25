/* long double math on the x87 80-bit stack, with explicit residual
 * arithmetic for the ELF exp and pow range reductions. */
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

static long double exp_parts_hw(long double value, long double tail) {
    const unsigned short saved = x87_extended();
    const long double inv_ln2 = 1.442695040888963407359924681001892137L;
    const long double ln2_hi = 0x1.62e42fp-1L;
    const long double ln2_lo = 2.7897668087737544621458176568075500134e-8L;
    const long double t = value * inv_ln2;
    const long double scale = (long double)(long)(t + (t < 0.0L ? -0.5L : 0.5L));
    const long double reduced = (value - scale * ln2_hi) + (tail - scale * ln2_lo);
    const long double partial = exp2_hw(reduced * inv_ln2);
    long double result;
    __asm__("fscale" : "=t"(result) : "0"(partial), "u"(scale));
    x87_restore(saved);
    return result;
}

static long double exp_hw(long double value) { return exp_parts_hw(value, 0.0L); }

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

#if ORBITA_EXTENDED_LONG_DOUBLE
/* Keep residual precision until exp's range reduction; an x87 log returned
 * as a single extended value loses units before multiplication by power. */
typedef struct { long double hi, lo; } WidePair;

static WidePair pair_sum(long double a, long double b) {
    const long double hi = a + b;
    const long double part = hi - a;
    return (WidePair){hi, (a - (hi - part)) + (b - part)};
}

static WidePair pair_add(WidePair a, WidePair b) {
    const WidePair leading = pair_sum(a.hi, b.hi);
    return pair_sum(leading.hi, leading.lo + (a.lo + b.lo));
}

static WidePair pair_neg(WidePair n) { return (WidePair){-n.hi, -n.lo}; }

static WidePair pair_mul(WidePair a, WidePair b) {
    const long double splitter = 4294967297.0L;
    const long double ap = splitter * a.hi, bp = splitter * b.hi;
    const long double ah = ap - (ap - a.hi), bh = bp - (bp - b.hi);
    const long double al = a.hi - ah, bl = b.hi - bh;
    const long double hi = a.hi * b.hi;
    const long double residue = ((ah * bh - hi) + ah * bl + al * bh) + al * bl;
    return pair_sum(hi, residue + a.hi * b.lo + a.lo * b.hi);
}

static WidePair pair_div(WidePair a, WidePair b) {
    const long double guess = a.hi / b.hi;
    const WidePair product = pair_mul((WidePair){guess, 0.0L}, b);
    const WidePair remainder = pair_add(a, pair_neg(product));
    return pair_sum(guess, remainder.hi / b.hi);
}

static long double pow_hw(long double base, long double power) {
    const unsigned short saved = x87_extended();
    /* Even the float80 closest to 1 is far enough that this power
     * necessarily over/underflows whenever base != 1. */
    if (fabsl(power) > 0x1p80L) {
        x87_restore(saved);
        return ((base > 1.0L) == (power > 0.0L)) ? INFINITY : 0.0L;
    }
    uint16_t sign_exponent;
    uint64_t mantissa;
    extended_parts(base, &sign_exponent, &mantissa);
    int exponent = (int)(sign_exponent & 0x7fffu) - 16383;
    if ((sign_exponent & 0x7fffu) == 0) {
        ++exponent;
        while ((mantissa & (UINT64_C(1) << 63)) == 0) {
            mantissa <<= 1;
            --exponent;
        }
    }
    long double m = extended_value(16383, mantissa);
    if (m > 1.4142135623730950488L) {
        m *= 0.5L;
        ++exponent;
    }
    const WidePair v = pair_div((WidePair){m - 1.0L, 0.0L}, pair_sum(m, 1.0L));
    const WidePair square = pair_mul(v, v);
    WidePair term = v;
    WidePair sum = v;
    /* |v| <= 0.172, so terms beyond v^49 are below the needed residual. */
    for (int odd = 3; odd <= 49; odd += 2) {
        term = pair_mul(term, square);
        sum = pair_add(sum, pair_div(term, (WidePair){(long double)odd, 0.0L}));
    }
    const WidePair ln2 = {0x1.62e42fp-1L, 2.7897668087737544621458176568075500134e-8L};
    const WidePair magnitude = pair_add((WidePair){2.0L * sum.hi, 2.0L * sum.lo},
                                        pair_mul((WidePair){(long double)exponent, 0.0L}, ln2));
    const WidePair value = pair_mul(magnitude, (WidePair){power, 0.0L});
    long double result;
    if (value.hi > 11357.0L) result = INFINITY;
    else if (value.hi < -11434.0L) result = 0.0L;
    else result = exp_parts_hw(value.hi, value.lo);
    x87_restore(saved);
    return result;
}
#else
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
#endif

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
    if (isinf(base)) {
        const long double value = power < 0.0L ? 0.0L : INFINITY;
        return negative ? -value : value;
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
        + square * (1.0L / 39916800 + square * (1.0L / 6227020800.0L
        + square * (1.0L / 1307674368000.0L + square * (1.0L / 355687428096000.0L
        + square / 121645100408832000.0L)))))))));
}

static long double cosh_small(long double value) {
    const long double square = value * value;
    return 1.0L + square * (1.0L / 2 + square * (1.0L / 24
        + square * (1.0L / 720 + square * (1.0L / 40320
        + square * (1.0L / 3628800 + square * (1.0L / 479001600.0L
        + square * (1.0L / 87178291200.0L + square * (1.0L / 20922789888000.0L
        + square / 6402373705728000.0L))))))));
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

long double fminl(long double left, long double right) {
    if (isnan(left)) return right;
    if (isnan(right)) return left;
    if (left == right) return signbit(left) ? left : right;
    return left < right ? left : right;
}

long double fmaxl(long double left, long double right) {
    if (isnan(left)) return right;
    if (isnan(right)) return left;
    if (left == right) return signbit(left) ? right : left;
    return left > right ? left : right;
}

long double hypotl(long double x, long double y) {
    x = fabsl(x);
    y = fabsl(y);
    if (isinf(x) || isinf(y)) return INFINITY;
    if (isnan(x) || isnan(y)) return (long double)NAN;
    if (x < y) {
        const long double swap = x;
        x = y;
        y = swap;
    }
    if (x == 0.0L) return 0.0L;
    int exponent = 0;
    const long double scaled_x = frexpl(x, &exponent);
    int y_exponent = 0;
    const long double scaled_y_mantissa = frexpl(y, &y_exponent);
    const long double scaled_y = ldexpl(scaled_y_mantissa, y_exponent - exponent);
    return ldexpl(sqrtl(scaled_x * scaled_x + scaled_y * scaled_y), exponent);
}

long double cbrtl(long double value) {
    if (isnan(value) || isinf(value) || value == 0.0L) return value;
    const int negative = signbit(value);
    const long double magnitude = negative ? -value : value;
    long double guess = expl(logl(magnitude) / 3.0L);
    for (int iteration = 0; iteration < 3; ++iteration) {
        guess = (2.0L * guess + magnitude / (guess * guess)) / 3.0L;
    }
    return negative ? -guess : guess;
}

long double expm1l(long double value) {
    if (isnan(value)) return value;
    if (value == 0.0L || value == INFINITY || value == -INFINITY) {
        return value == -INFINITY ? -1.0L : value;
    }
    if (value > 11356.523406294143L) { errno = ERANGE; return INFINITY; }
    if (value < -11433.0L) { errno = ERANGE; return -1.0L; }
    if (fabsl(value) <= 0.5L) {
        long double term = value;
        long double sum = value;
        for (int n = 2; n <= 80; ++n) {
            term *= value / (long double)n;
            const long double next = sum + term;
            if (next == sum) break;
            sum = next;
        }
        return sum;
    }
    return expl(value) - 1.0L;
}

long double log1pl(long double value) {
    if (isnan(value)) return value;
    if (value < -1.0L) { errno = EDOM; return (long double)NAN; }
    if (value == -1.0L) { errno = ERANGE; return -INFINITY; }
    if (isinf(value) || value == 0.0L) return value;
    if (fabsl(value) <= 0.25L) {
        long double power = value;
        long double sum = value;
        for (int n = 2; n <= 200; ++n) {
            power *= -value;
            const long double next = sum + power / (long double)n;
            if (next == sum) break;
            sum = next;
        }
        return sum;
    }
    return logl(1.0L + value);
}

long double asinhl(long double value) {
    if (isnan(value) || isinf(value) || value == 0.0L) return value;
    const int negative = signbit(value);
    const long double magnitude = negative ? -value : value;
    long double result;
    if (magnitude > 1e150L) {
        result = logl(magnitude) + 0.693147180559945309417232121458176568L;
    } else {
        const long double square = magnitude * magnitude;
        result = log1pl(magnitude + square / (1.0L + sqrtl(1.0L + square)));
    }
    return negative ? -result : result;
}

long double acoshl(long double value) {
    if (isnan(value)) return value;
    if (value < 1.0L) { errno = EDOM; return (long double)NAN; }
    if (value == 1.0L) return 0.0L;
    if (isinf(value)) return value;
    if (value > 1e150L) {
        return logl(value) + 0.693147180559945309417232121458176568L;
    }
    const long double difference = value - 1.0L;
    return log1pl(difference + sqrtl(difference * (value + 1.0L)));
}

long double atanhl(long double value) {
    if (isnan(value)) return value;
    if (value < -1.0L || value > 1.0L) { errno = EDOM; return (long double)NAN; }
    if (value == 1.0L) { errno = ERANGE; return INFINITY; }
    if (value == -1.0L) { errno = ERANGE; return -INFINITY; }
    if (value == 0.0L) return value;
    const int negative = signbit(value);
    const long double magnitude = negative ? -value : value;
    const long double result = magnitude < 0.5L
        ? 0.5L * log1pl(2.0L * magnitude / (1.0L - magnitude))
        : 0.5L * logl((1.0L + magnitude) / (1.0L - magnitude));
    return negative ? -result : result;
}

#include "stdlib.h"
#include "wchar.h"
#include "errno.h"
#include "string.h"
#include <float.h>
#include <stdint.h>

/* C-locale floating-point conversions without libm or allocation.
 *
 * The subject sequence is the longest prefix matching:
 *   [space...] [+-] ( digits [. digits?] [eE [+-] digits]
 *                    | . digits [eE [+-] digits]
 *                    | 0x hexdigits [. hexdigits?] [pP [+-] digits]
 *                    | 0x . hexdigits [pP [+-] digits] )
 *
 * Decimal and hexadecimal digits are accumulated in a fixed-width big
 * integer and rounded exactly once, to nearest with ties to even. Results
 * therefore match a correctly rounded libc for binary32 and binary64.
 * At most ORB_STRTOD_MAX_DIGITS significant digits are kept; the tail is
 * folded in as a sticky digit, which only matters at an exact midpoint
 * (where it rounds away from the midpoint). 1200 digits exceed the worst
 * case needed to decide binary32/binary64 rounding and cover all but
 * adversarial binary80 inputs. The fixed C locale has no grouping, no
 * locale switching. INF, INFINITY and NAN are case-insensitive. A valid
 * NAN payload is consumed and represented by the default quiet NaN.
 *
 * Overflow returns +/-HUGE_VAL and sets ERANGE. A nonzero value that
 * rounds to a subnormal or zero sets ERANGE. A successful normal
 * conversion leaves errno unchanged. On no conversion the result is +0.0
 * and end points at input. A NULL input returns 0.0, sets EINVAL, and
 * stores NULL in *end when end is non-NULL.
 */

/* 768 32-bit limbs (24576 bits) cover the widest numerator or denominator
 * reachable from the digit cap and the binary32/64/80 exponent ranges; the
 * largest temporary is about 21300 bits. */
#define ORB_STRTOD_MAX_LIMBS 768
#define ORB_STRTOD_MAX_DIGITS 1200
#define ORB_STRTOD_EXPONENT_LIMIT 1000000
#define ORB_LOG10_2 0.30102999566398119521

typedef struct {
    uint32_t limb[ORB_STRTOD_MAX_LIMBS];
    int length; /* Significant limbs; zero has length 0. */
} OrbBig;

static void orb_big_normalize(OrbBig *value) {
    while (value->length > 0 && value->limb[value->length - 1] == 0)
        --value->length;
}

static void orb_big_zero(OrbBig *value) {
    value->length = 0;
}

static int orb_big_is_zero(const OrbBig *value) {
    return value->length == 0;
}

static void orb_big_set_u32(OrbBig *value, uint32_t small) {
    value->limb[0] = small;
    value->length = small != 0;
}

static void orb_big_copy(OrbBig *dst, const OrbBig *src) {
    for (int i = 0; i < src->length; ++i)
        dst->limb[i] = src->limb[i];
    dst->length = src->length;
}

static int orb_big_bit_length(const OrbBig *value) {
    if (value->length == 0)
        return 0;
    uint32_t top = value->limb[value->length - 1];
    int bits = 0;
    while (top != 0) {
        ++bits;
        top >>= 1;
    }
    return (value->length - 1) * 32 + bits;
}

static int orb_big_cmp(const OrbBig *left, const OrbBig *right) {
    if (left->length != right->length)
        return left->length < right->length ? -1 : 1;
    for (int i = left->length - 1; i >= 0; --i)
        if (left->limb[i] != right->limb[i])
            return left->limb[i] < right->limb[i] ? -1 : 1;
    return 0;
}

/* Compare left with right << shift without materializing the shift.
 * The two values share a bit length, so compare their limbs from the top. */
static int orb_big_cmp_shifted(const OrbBig *left, const OrbBig *right, int shift) {
    const int right_length = orb_big_bit_length(right);
    const int right_bits = right_length + shift;
    if (orb_big_bit_length(left) != right_bits)
        return orb_big_bit_length(left) < right_bits ? -1 : 1;
    const int words = shift / 32;
    const int offset = shift % 32;
    const int limbs = (right_bits + 31) / 32;
    for (int i = limbs - 1; i >= 0; --i) {
        const uint32_t l = i < left->length ? left->limb[i] : 0;
        const int j = i - words;
        uint32_t r = 0;
        if (j >= 0 && j < right->length)
            r = right->limb[j] << offset;
        if (offset != 0 && j - 1 >= 0 && j - 1 < right->length)
            r |= right->limb[j - 1] >> (32 - offset);
        if (l != r)
            return l < r ? -1 : 1;
    }
    return 0;
}

static void orb_big_mul_small(OrbBig *value, uint32_t factor) {
    uint64_t carry = 0;
    for (int i = 0; i < value->length; ++i) {
        const uint64_t product = (uint64_t)value->limb[i] * factor + carry;
        value->limb[i] = (uint32_t)product;
        carry = product >> 32;
    }
    while (carry != 0) {
        value->limb[value->length++] = (uint32_t)carry;
        carry >>= 32;
    }
}

static void orb_big_add_small(OrbBig *value, uint32_t addend) {
    if (value->length == 0) {
        if (addend != 0) {
            value->limb[0] = addend;
            value->length = 1;
        }
        return;
    }
    uint64_t carry = addend;
    for (int i = 0; carry != 0 && i < value->length; ++i) {
        const uint64_t sum = (uint64_t)value->limb[i] + carry;
        value->limb[i] = (uint32_t)sum;
        carry = sum >> 32;
    }
    while (carry != 0) {
        value->limb[value->length++] = (uint32_t)carry;
        carry >>= 32;
    }
}

/* left -= right, requires left >= right. */
static void orb_big_sub(OrbBig *left, const OrbBig *right) {
    uint64_t borrow = 0;
    for (int i = 0; i < left->length; ++i) {
        const uint64_t rhs = (i < right->length ? (uint64_t)right->limb[i] : 0) + borrow;
        const uint64_t lhs = left->limb[i];
        if (lhs >= rhs) {
            left->limb[i] = (uint32_t)(lhs - rhs);
            borrow = 0;
        } else {
            left->limb[i] = (uint32_t)(lhs + ((uint64_t)1 << 32) - rhs);
            borrow = 1;
        }
    }
    orb_big_normalize(left);
}

/* left -= right << shift, requires left >= right << shift. */
static void orb_big_sub_shifted(OrbBig *left, const OrbBig *right, int shift) {
    const int words = shift / 32;
    const int offset = shift % 32;
    uint64_t borrow = 0;
    for (int i = 0; i < left->length; ++i) {
        const int j = i - words;
        uint32_t word = 0;
        if (j >= 0 && j < right->length)
            word = right->limb[j] << offset;
        if (offset != 0 && j - 1 >= 0 && j - 1 < right->length)
            word |= right->limb[j - 1] >> (32 - offset);
        uint64_t rhs = (uint64_t)word + borrow;
        const uint64_t lhs = left->limb[i];
        if (lhs >= rhs) {
            left->limb[i] = (uint32_t)(lhs - rhs);
            borrow = 0;
        } else {
            left->limb[i] = (uint32_t)(lhs + ((uint64_t)1 << 32) - rhs);
            borrow = 1;
        }
    }
    orb_big_normalize(left);
}

/* Shift left in place. Returns zero when the fixed width would overflow;
 * the caller keeps the value within the documented capacity bounds. */
static int orb_big_shl(OrbBig *value, int bits) {
    if (value->length == 0 || bits == 0)
        return 1;
    const int words = bits / 32;
    const int offset = bits % 32;
    const int needed = value->length + words + (offset != 0 ? 1 : 0);
    if (needed > ORB_STRTOD_MAX_LIMBS)
        return 0;
    if (words != 0) {
        for (int i = value->length - 1; i >= 0; --i)
            value->limb[i + words] = value->limb[i];
        for (int i = 0; i < words; ++i)
            value->limb[i] = 0;
        value->length += words;
    }
    if (offset != 0) {
        uint32_t carry = 0;
        for (int i = words; i < value->length; ++i) {
            const uint32_t next = value->limb[i] >> (32 - offset);
            value->limb[i] = (value->limb[i] << offset) | carry;
            carry = next;
        }
        if (carry != 0)
            value->limb[value->length++] = carry;
    }
    return 1;
}

static void orb_big_mul_pow10(OrbBig *value, int exponent) {
    static const uint32_t chunk = 1000000000u;
    static const uint32_t small[10] = {
        1u, 10u, 100u, 1000u, 10000u, 100000u, 1000000u, 10000000u,
        100000000u, 1000000000u,
    };
    while (exponent >= 9) {
        orb_big_mul_small(value, chunk);
        exponent -= 9;
    }
    if (exponent > 0)
        orb_big_mul_small(value, small[exponent]);
}

static void orb_big_set_pow10(OrbBig *value, int exponent) {
    orb_big_set_u32(value, 1);
    orb_big_mul_pow10(value, exponent);
}

static int orb_is_space(int ch) {
    return ch == ' ' || (ch >= '\t' && ch <= '\r');
}

static int orb_is_digit(int ch) {
    return ch >= '0' && ch <= '9';
}

static int orb_hex_value(int ch) {
    if (ch >= '0' && ch <= '9')
        return ch - '0';
    if (ch >= 'a' && ch <= 'f')
        return ch - 'a' + 10;
    if (ch >= 'A' && ch <= 'F')
        return ch - 'A' + 10;
    return -1;
}

/* Accumulate one significant digit. Leading zeros do not count, so the
 * kept digit count is the decimal/hex width of the retained mantissa. */
typedef struct {
    OrbBig mantissa;
    int kept;
    int dropped;
    int sticky;
    int seen;
} OrbDigits;

static void orb_digits_init(OrbDigits *digits) {
    orb_big_zero(&digits->mantissa);
    digits->kept = 0;
    digits->dropped = 0;
    digits->sticky = 0;
    digits->seen = 0;
}

static void orb_digits_push(OrbDigits *digits, uint32_t base, uint32_t value) {
    digits->seen = 1;
    if (digits->kept == 0 && value == 0)
        return;
    if (digits->kept >= ORB_STRTOD_MAX_DIGITS) {
        ++digits->dropped;
        if (value != 0)
            digits->sticky = 1;
        return;
    }
    orb_big_mul_small(&digits->mantissa, base);
    orb_big_add_small(&digits->mantissa, value);
    ++digits->kept;
}

static int orb_exponent_digit(int magnitude, int digit) {
    if (magnitude > (ORB_STRTOD_EXPONENT_LIMIT - digit) / 10)
        return ORB_STRTOD_EXPONENT_LIMIT;
    return magnitude * 10 + digit;
}

typedef struct {
    uint64_t mantissa;
    int exponent; /* Value is mantissa * 2^exponent. */
    int negative;
    int overflow;
    int underflow; /* Nonzero input rounded to a subnormal or zero. */
    size_t end;
    enum { ORDINARY, INFINITY_LITERAL, NAN_LITERAL } literal;
} OrbParsedFloat;

/* Round num/den to p significant bits, nearest with ties to even, and
 * express the result as mantissa * 2^exponent. Consumes num and den. */
static void orb_round_ratio(OrbBig *num, OrbBig *den, int sticky,
                            int p, int emin, int emax,
                            uint64_t *mantissa, int *exponent, int *overflow) {
    int e = orb_big_bit_length(num) - orb_big_bit_length(den);
    if (e >= 0) {
        if (orb_big_cmp_shifted(num, den, e) < 0)
            --e;
    } else if (orb_big_cmp_shifted(den, num, -e) > 0) {
        --e;
    }
    *overflow = 0;
    if (e > emax) {
        *overflow = 1;
        *mantissa = 0;
        *exponent = 0;
        return;
    }
    int target = e < emin ? emin : e;
    const int shift = (p - 1) - target;
    if (shift >= 0)
        orb_big_shl(num, shift);
    else
        orb_big_shl(den, -shift);
    uint64_t quotient = 0;
    for (int bit = p - 1; bit >= 0; --bit) {
        if (orb_big_cmp_shifted(num, den, bit) >= 0) {
            orb_big_sub_shifted(num, den, bit);
            quotient |= (uint64_t)1 << bit;
        }
    }
    /* num is the remainder; compare it with the other half of den. */
    orb_big_sub(den, num);
    const int relation = orb_big_cmp(num, den);
    if (relation > 0 || (relation == 0 && ((quotient & 1u) != 0 || sticky))) {
        ++quotient;
        if (p < 64) {
            if (quotient == (uint64_t)1 << p) {
                quotient >>= 1;
                ++target;
            }
        } else if (quotient == 0) { /* 2^64 wrapped to zero */
            quotient = (uint64_t)1 << 63;
            ++target;
        }
    }
    if (target > emax) {
        *overflow = 1;
        *mantissa = 0;
        *exponent = 0;
        return;
    }
    *mantissa = quotient;
    *exponent = target - (p - 1);
}

typedef struct {
    const char *bytes;
    const wchar_t *wide;
} OrbFloatInput;

static unsigned orb_code(OrbFloatInput input, size_t at) {
    unsigned c = input.bytes ? (unsigned char)input.bytes[at] : (unsigned)input.wide[at];
    return c <= 127 ? c : 128;
}

static int orb_word(OrbFloatInput input, size_t at, const char *word) {
    for (; *word; ++at, ++word) {
        unsigned c = orb_code(input, at);
        if (c >= 'A' && c <= 'Z') c += 'a' - 'A';
        if (c != (unsigned char)*word) return 0;
    }
    return 1;
}

static OrbParsedFloat orb_parse_float(OrbFloatInput input, int p, int emin, int emax) {
    OrbParsedFloat result;
    result.mantissa = 0;
    result.exponent = 0;
    result.negative = 0;
    result.overflow = 0;
    result.underflow = 0;
    result.end = 0;

    size_t cursor = 0;
    result.literal = ORDINARY;
    while (orb_is_space(orb_code(input, cursor)))
        ++cursor;
    if (orb_code(input, cursor) == '+' || orb_code(input, cursor) == '-') {
        result.negative = orb_code(input, cursor) == '-';
        ++cursor;
    }

    if (orb_word(input, cursor, "inf")) {
        cursor += 3;
        result.end = cursor + (orb_word(input, cursor, "inity") ? 5 : 0);
        result.literal = INFINITY_LITERAL;
        return result;
    }
    if (orb_word(input, cursor, "nan")) {
        result.literal = NAN_LITERAL;
        cursor += 3;
        result.end = cursor;
        if (orb_code(input, cursor) == '(') {
            size_t scan = cursor + 1;
            unsigned c;
            while ((c = orb_code(input, scan)) == '_' || (c >= '0' && c <= '9')
                   || (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z'))
                ++scan;
            if (c == ')') result.end = scan + 1;
        }
        return result;
    }

    OrbDigits digits;
    orb_digits_init(&digits);
    int is_hex = 0;
    int fraction_digits = 0;
    int exponent = 0;

    if (orb_code(input, cursor) == '0' && (orb_code(input, cursor + 1) == 'x' || orb_code(input, cursor + 1) == 'X')) {
        size_t scan = cursor + 2;
        OrbDigits hex_digits;
        orb_digits_init(&hex_digits);
        int hex_fraction = 0;
        while (orb_hex_value(orb_code(input, scan)) >= 0) {
            orb_digits_push(&hex_digits, 16, (uint32_t)orb_hex_value(orb_code(input, scan)));
            ++scan;
        }
        if (orb_code(input, scan) == '.') {
            ++scan;
            while (orb_hex_value(orb_code(input, scan)) >= 0) {
                orb_digits_push(&hex_digits, 16, (uint32_t)orb_hex_value(orb_code(input, scan)));
                ++scan;
                ++hex_fraction;
            }
        }
        if (hex_digits.seen) {
            int binary_exponent = 0;
            if (orb_code(input, scan) == 'p' || orb_code(input, scan) == 'P') {
                size_t mark = scan;
                size_t next = scan + 1;
                int sign = 1;
                if (orb_code(input, next) == '+' || orb_code(input, next) == '-') {
                    if (orb_code(input, next) == '-')
                        sign = -1;
                    ++next;
                }
                if (orb_is_digit(orb_code(input, next))) {
                    int magnitude = 0;
                    while (orb_is_digit(orb_code(input, next))) {
                        magnitude = orb_exponent_digit(magnitude, orb_code(input, next) - '0');
                        ++next;
                    }
                    binary_exponent = sign * magnitude;
                    scan = next;
                } else {
                    scan = mark;
                }
            }
            is_hex = 1;
            digits = hex_digits;
            fraction_digits = hex_fraction;
            exponent = binary_exponent;
            cursor = scan;
        }
    }
    if (!is_hex) {
        size_t scan = cursor;
        while (orb_is_digit(orb_code(input, scan))) {
            orb_digits_push(&digits, 10, (uint32_t)(orb_code(input, scan) - '0'));
            ++scan;
        }
        if (orb_code(input, scan) == '.') {
            size_t dot = scan++;
            while (orb_is_digit(orb_code(input, scan))) {
                orb_digits_push(&digits, 10, (uint32_t)(orb_code(input, scan) - '0'));
                ++scan;
                ++fraction_digits;
            }
            if (!digits.seen)
                scan = dot;
        }
        if (!digits.seen) {
            result.negative = 0; /* No conversion always yields +0.0. */
            result.end = 0;
            return result;
        }
        if (orb_code(input, scan) == 'e' || orb_code(input, scan) == 'E') {
            size_t next = scan + 1;
            int sign = 1;
            if (orb_code(input, next) == '+' || orb_code(input, next) == '-') {
                if (orb_code(input, next) == '-')
                    sign = -1;
                ++next;
            }
            if (orb_is_digit(orb_code(input, next))) {
                int magnitude = 0;
                while (orb_is_digit(orb_code(input, next))) {
                    magnitude = orb_exponent_digit(magnitude, orb_code(input, next) - '0');
                    ++next;
                }
                exponent = sign * magnitude;
                scan = next;
            }
        }
        cursor = scan;
    }
    result.end = cursor;
    if (orb_big_is_zero(&digits.mantissa))
        return result; /* Signed zero: no range error. */

    const long long scale = is_hex
        ? (long long)exponent - 4LL * fraction_digits + 4LL * digits.dropped
        : (long long)exponent - fraction_digits + digits.dropped;

    if (!is_hex) {
        const long long adjusted = scale + digits.kept - 1;
        const int max_decimal = (int)((emax + 1) * ORB_LOG10_2) + 2;
        const int min_decimal = (int)((emin - p) * ORB_LOG10_2) - 2;
        if (adjusted > max_decimal) {
            result.overflow = 1;
            return result;
        }
        if (adjusted < min_decimal) {
            result.underflow = 1;
            return result;
        }
    }

    OrbBig num;
    OrbBig den;
    orb_big_copy(&num, &digits.mantissa);
    orb_big_set_u32(&den, 1);
    if (is_hex) {
        const long long adjusted =
            (long long)orb_big_bit_length(&num) - 1 + scale;
        if (adjusted > emax + 1) {
            result.overflow = 1;
            return result;
        }
        if (adjusted < emin - p - 1) {
            result.underflow = 1;
            return result;
        }
        const int binary_scale = (int)scale;
        if (binary_scale >= 0)
            orb_big_shl(&num, binary_scale);
        else
            orb_big_shl(&den, -binary_scale);
    } else if (scale >= 0) {
        orb_big_mul_pow10(&num, (int)scale);
    } else {
        orb_big_set_pow10(&den, (int)-scale);
    }

    int overflow = 0;
    orb_round_ratio(&num, &den, digits.sticky, p, emin, emax,
                    &result.mantissa, &result.exponent, &overflow);
    if (overflow) {
        result.overflow = 1;
        return result;
    }
    if (result.mantissa == 0) {
        result.underflow = 1;
        return result;
    }
    uint64_t top = result.mantissa;
    int top_bit = -1;
    while (top != 0) {
        ++top_bit;
        top >>= 1;
    }
    if (top_bit + result.exponent < emin)
        result.underflow = 1;
    return result;
}

static double orb_scale_double(uint64_t mantissa, int exponent) {
    double value = (double)mantissa;
    while (exponent > 0) {
        value *= 2.0;
        --exponent;
    }
    while (exponent < 0) {
        value *= 0.5;
        ++exponent;
    }
    return value;
}

static float orb_scale_float(uint64_t mantissa, int exponent) {
    float value = (float)mantissa;
    while (exponent > 0) {
        value *= 2.0f;
        --exponent;
    }
    while (exponent < 0) {
        value *= 0.5f;
        ++exponent;
    }
    return value;
}

#if LDBL_MANT_DIG == 64 && LDBL_MAX_EXP == 16384
/* Build an x87 extended-precision value from its exact fields. Scaling with
 * x87 arithmetic would follow the FPU precision control word, which some
 * hosts (notably Windows processes) leave at 53 bits. The layout is the
 * little-endian x86 one: 64 significand bits, then sign and 15-bit exponent. */
static long double orb_make_extended(uint64_t mantissa, int exponent, int negative) {
    uint64_t significand = 0;
    uint16_t exponent_sign = negative ? 0x8000u : 0u;
    if (mantissa != 0) {
        int top = 63;
        while (((mantissa >> top) & 1u) == 0)
            --top;
        const int leading = exponent + top;
        if (leading >= LDBL_MIN_EXP - 1) {
            significand = mantissa << (63 - top);
            exponent_sign |= (uint16_t)(leading + 16383);
        } else {
            /* Subnormal: exponent field zero and the integer bit clear.
             * The mantissa is already a multiple of 2^(emin - 63). */
            significand = mantissa;
        }
    }
    unsigned char bytes[sizeof(long double)];
    memset(bytes, 0, sizeof bytes);
    memcpy(bytes, &significand, sizeof significand);
    memcpy(bytes + 8, &exponent_sign, sizeof exponent_sign);
    long double value;
    memcpy(&value, bytes, sizeof value);
    return value;
}
#else
static long double orb_scale_long_double(uint64_t mantissa, int exponent) {
    long double value = (long double)mantissa;
    while (exponent > 0) {
        value *= 2.0L;
        --exponent;
    }
    while (exponent < 0) {
        value *= 0.5L;
        ++exponent;
    }
    return value;
}
#endif

static double orb_strtod(OrbFloatInput source, size_t *consumed) {
    if (!source.bytes && !source.wide) {
        errno = EINVAL;
        return 0;
    }
    const OrbParsedFloat parsed =
        orb_parse_float(source, DBL_MANT_DIG, DBL_MIN_EXP - 1, DBL_MAX_EXP - 1);
    *consumed = parsed.end;
    if (parsed.literal == NAN_LITERAL)
        return parsed.negative ? -__builtin_nan("") : __builtin_nan("");
    if (parsed.literal == INFINITY_LITERAL)
        return parsed.negative ? -__builtin_huge_val() : __builtin_huge_val();
    if (parsed.overflow) {
        errno = ERANGE;
        return parsed.negative ? -__builtin_huge_val() : __builtin_huge_val();
    }
    double value = orb_scale_double(parsed.mantissa, parsed.exponent);
    if (parsed.negative)
        value = -value;
    if (parsed.underflow)
        errno = ERANGE;
    return value;
}

double strtod(const char *input, char **end) {
    size_t consumed = 0;
    double value = orb_strtod((OrbFloatInput){.bytes = input}, &consumed);
    if (end) *end = input ? (char *)input + consumed : NULL;
    return value;
}

double wcstod(const wchar_t *input, wchar_t **end) {
    size_t consumed = 0;
    double value = orb_strtod((OrbFloatInput){.wide = input}, &consumed);
    if (end) *end = input ? (wchar_t *)input + consumed : NULL;
    return value;
}

static float orb_strtof(OrbFloatInput source, size_t *consumed) {
    if (!source.bytes && !source.wide) {
        errno = EINVAL;
        return 0;
    }
    const OrbParsedFloat parsed =
        orb_parse_float(source, FLT_MANT_DIG, FLT_MIN_EXP - 1, FLT_MAX_EXP - 1);
    *consumed = parsed.end;
    if (parsed.literal == NAN_LITERAL)
        return parsed.negative ? -__builtin_nanf("") : __builtin_nanf("");
    if (parsed.literal == INFINITY_LITERAL)
        return parsed.negative ? -__builtin_huge_valf() : __builtin_huge_valf();
    if (parsed.overflow) {
        errno = ERANGE;
        return parsed.negative ? -__builtin_huge_valf() : __builtin_huge_valf();
    }
    float value = orb_scale_float(parsed.mantissa, parsed.exponent);
    if (parsed.negative)
        value = -value;
    if (parsed.underflow)
        errno = ERANGE;
    return value;
}

float strtof(const char *input, char **end) {
    size_t consumed = 0;
    float value = orb_strtof((OrbFloatInput){.bytes = input}, &consumed);
    if (end) *end = input ? (char *)input + consumed : NULL;
    return value;
}

float wcstof(const wchar_t *input, wchar_t **end) {
    size_t consumed = 0;
    float value = orb_strtof((OrbFloatInput){.wide = input}, &consumed);
    if (end) *end = input ? (wchar_t *)input + consumed : NULL;
    return value;
}

static long double orb_strtold(OrbFloatInput source, size_t *consumed) {
    if (!source.bytes && !source.wide) {
        errno = EINVAL;
        return 0;
    }
    const OrbParsedFloat parsed =
        orb_parse_float(source, LDBL_MANT_DIG, LDBL_MIN_EXP - 1, LDBL_MAX_EXP - 1);
    *consumed = parsed.end;
    if (parsed.literal == NAN_LITERAL)
        return parsed.negative ? -__builtin_nanl("") : __builtin_nanl("");
    if (parsed.literal == INFINITY_LITERAL)
        return parsed.negative ? -__builtin_huge_vall() : __builtin_huge_vall();
    if (parsed.overflow) {
        errno = ERANGE;
        return parsed.negative ? -__builtin_huge_vall() : __builtin_huge_vall();
    }
#if LDBL_MANT_DIG == 64 && LDBL_MAX_EXP == 16384
    const long double value =
        orb_make_extended(parsed.mantissa, parsed.exponent, parsed.negative);
#else
    long double value = orb_scale_long_double(parsed.mantissa, parsed.exponent);
    if (parsed.negative)
        value = -value;
#endif
    if (parsed.underflow)
        errno = ERANGE;
    return value;
}

long double strtold(const char *input, char **end) {
    size_t consumed = 0;
    long double value = orb_strtold((OrbFloatInput){.bytes = input}, &consumed);
    if (end) *end = input ? (char *)input + consumed : NULL;
    return value;
}

long double wcstold(const wchar_t *input, wchar_t **end) {
    size_t consumed = 0;
    long double value = orb_strtold((OrbFloatInput){.wide = input}, &consumed);
    if (end) *end = input ? (wchar_t *)input + consumed : NULL;
    return value;
}

double atof(const char *input) {
    return strtod(input, NULL);
}

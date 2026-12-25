/* Allocation-free formatting for the Orbita C SDK's fixed C locale. */
#include "stdio.h"
#include "errno.h"
#include "math.h"
#include <limits.h>
#include <stdint.h>
#include <string.h>

struct output {
    char *buffer;
    size_t capacity;
    size_t total;
};

enum { LEFT = 1, PLUS = 2, SPACE = 4, ALT = 8, ZERO = 16 };
enum length { DEFAULT, LONG, LONG_LONG, INT_MAX_LEN, SIZE_LEN, SHORT_LEN, CHAR_LEN, LONG_DOUBLE_LEN };

struct format {
    unsigned flags;
    size_t width;
    int precision;
    enum length length;
    char kind;
};

static size_t smaller(size_t a, size_t b) { return a < b ? a : b; }

/* Count even clipped bytes, but touch only the caller's available prefix. */
static int emit(struct output *out, const char *source, size_t count, char fill) {
    if (count > (size_t)INT_MAX - out->total) return ERANGE;
    if (out->capacity > 0 && out->total < out->capacity - 1) {
        size_t kept = smaller(out->capacity - 1 - out->total, count);
        if (kept && source) memcpy(out->buffer + out->total, source, kept);
        else if (kept) memset(out->buffer + out->total, (unsigned char)fill, kept);
    }
    out->total += count;
    return 0;
}

/* Parse an optional ASCII decimal without signed overflow. */
static int decimal(const char **cursor, int *result) {
    int n = 0;
    while (**cursor >= '0' && **cursor <= '9') {
        int digit = **cursor - '0';
        if (n > (INT_MAX - digit) / 10) return ERANGE;
        n = n * 10 + digit;
        ++*cursor;
    }
    *result = n;
    return 0;
}

static int parse(const char **cursor, struct format *f, va_list *args) {
    unsigned mask = 0;
    for (;;) {
        switch (**cursor) {
            case '-': mask |= LEFT; break;
            case '+': mask |= PLUS; break;
            case ' ': mask |= SPACE; break;
            case '#': mask |= ALT; break;
            case '0': mask |= ZERO; break;
            default: goto flags_done;
        }
        ++*cursor;
    }
flags_done:
    f->flags = mask;
    int width = 0;
    if (**cursor == '*') {
        ++*cursor;
        width = va_arg(*args, int);
        if (width < 0) {
            if (width == INT_MIN) return ERANGE;
            width = -width;
            f->flags |= LEFT;
        }
    } else {
        int error = decimal(cursor, &width);
        if (error) return error;
    }
    f->width = (size_t)width;
    f->precision = -1;
    if (**cursor == '.') {
        ++*cursor;
        if (**cursor == '*') {
            ++*cursor;
            f->precision = va_arg(*args, int);
        } else {
            int error = decimal(cursor, &f->precision);
            if (error) return error;
        }
    }
    f->length = DEFAULT;
    if (**cursor == 'l') {
        ++*cursor;
        f->length = LONG;
        if (**cursor == 'l') {
            ++*cursor;
            f->length = LONG_LONG;
        }
    } else if (**cursor == 'j') {
        ++*cursor;
        f->length = INT_MAX_LEN;
    } else if (**cursor == 'h') {
        ++*cursor;
        f->length = SHORT_LEN;
        if (**cursor == 'h') {
            ++*cursor;
            f->length = CHAR_LEN;
        }
    } else if (**cursor == 'z' || **cursor == 't') {
        ++*cursor;
        f->length = SIZE_LEN;
    } else if (**cursor == 'L') {
        ++*cursor;
        f->length = LONG_DOUBLE_LEN;
    }
    f->kind = **cursor;
    if (f->kind == 0) return EINVAL;
    ++*cursor;
    return 0;
}

static intmax_t signed_arg(va_list *args, enum length length) {
    switch (length) {
        case SHORT_LEN: return (short)va_arg(*args, int);
        case CHAR_LEN: return (signed char)va_arg(*args, int);
        case LONG: return va_arg(*args, long);
        case LONG_LONG: return va_arg(*args, long long);
        case INT_MAX_LEN: return va_arg(*args, intmax_t);
        /* The Orbita x86-64 LP64 SDK uses ptrdiff_t as signed size_t. */
        case SIZE_LEN: return va_arg(*args, ptrdiff_t);
        default: return va_arg(*args, int);
    }
}

static uintmax_t unsigned_arg(va_list *args, enum length length) {
    switch (length) {
        case SHORT_LEN: return (unsigned short)va_arg(*args, int);
        case CHAR_LEN: return (unsigned char)va_arg(*args, int);
        case LONG: return va_arg(*args, unsigned long);
        case LONG_LONG: return va_arg(*args, unsigned long long);
        case INT_MAX_LEN: return va_arg(*args, uintmax_t);
        case SIZE_LEN: return va_arg(*args, size_t);
        default: return va_arg(*args, unsigned int);
    }
}

static int text_field(struct output *out, const struct format *f, va_list *args) {
    char byte = 0;
    const char *text = &byte;
    size_t len = 1;
    if (f->length != DEFAULT || (f->flags & ~LEFT)) return ENOTSUP;
    if (f->kind == 'c') {
        if (f->precision >= 0) return ENOTSUP;
        byte = (char)(unsigned char)va_arg(*args, int);
    } else {
        text = va_arg(*args, const char *);
        if (text == NULL) return EINVAL;
        len = 0;
        const size_t limit = f->precision >= 0 ? (size_t)f->precision : (size_t)INT_MAX;
        while (len < limit && text[len]) ++len;
        if (f->precision < 0 && len == limit && text[len]) return ERANGE;
    }
    const size_t padding = f->width > len ? f->width - len : 0;
    int error = f->flags & LEFT ? 0 : emit(out, NULL, padding, ' ');
    if (!error) error = emit(out, text, len, 0);
    if (!error && f->flags & LEFT) error = emit(out, NULL, padding, ' ');
    return error;
}

/* %n counts the full logical output even when the destination was clipped. */
static int store_count(size_t count, const struct format *f, va_list *args) {
    if (f->flags || f->width || f->precision >= 0) return EINVAL;
#define STORE(type, limit) do { \
    type *dst = va_arg(*args, type *); \
    if (!dst) return EINVAL; \
    if (count > (size_t)(limit)) return ERANGE; \
    *dst = (type)count; \
    return 0; \
} while (0)
    switch (f->length) {
        case CHAR_LEN: STORE(signed char, SCHAR_MAX);
        case SHORT_LEN: STORE(short, SHRT_MAX);
        case LONG: STORE(long, LONG_MAX);
        case LONG_LONG: STORE(long long, LLONG_MAX);
        case INT_MAX_LEN: STORE(intmax_t, INTMAX_MAX);
        case SIZE_LEN: STORE(ptrdiff_t, PTRDIFF_MAX);
        default: STORE(int, INT_MAX);
    }
#undef STORE
}

static int integer_field(struct output *out, const struct format *f, va_list *args) {
    char digits[sizeof(uintmax_t) * CHAR_BIT];
    char *end = digits + sizeof digits;
    char *start = end;
    char prefix[2];
    size_t npre = 0;
    const int is_signed = f->kind == 'd' || f->kind == 'i';
    const unsigned radix = f->kind == 'o' ? 8u :
                           (f->kind == 'x' || f->kind == 'X' || f->kind == 'p') ? 16u : 10u;
    if ((f->flags & ALT) && radix == 10) return ENOTSUP;
    if (!is_signed && (f->flags & (PLUS | SPACE))) return ENOTSUP;
    uintmax_t n;
    if (f->kind == 'p') {
        if (f->length != DEFAULT || f->precision >= 0 || (f->flags & ALT)) return ENOTSUP;
        n = (uintptr_t)va_arg(*args, void *);
        prefix[npre++] = '0';
        prefix[npre++] = 'x';
    } else if (is_signed) {
        intmax_t s = signed_arg(args, f->length);
        n = s < 0 ? (uintmax_t)0 - (uintmax_t)s : (uintmax_t)s;
        if (s < 0 || f->flags & (PLUS | SPACE))
            prefix[npre++] = s < 0 ? '-' : (f->flags & PLUS) ? '+' : ' ';
    } else {
        n = unsigned_arg(args, f->length);
    }
    if (radix == 16 && n && (f->flags & ALT)) {
        prefix[npre++] = '0';
        prefix[npre++] = f->kind;
    }
    if (n || f->precision != 0) {
        const char *table = f->kind == 'X' ? "0123456789ABCDEF" : "0123456789abcdef";
        do {
            *--start = table[n % radix];
            n /= radix;
        } while (n);
    }
    const size_t digit_count = (size_t)(end - start);
    size_t precision = f->precision > 0 ? (size_t)f->precision : 0;
    if (radix == 8 && (f->flags & ALT) &&
        (!digit_count || *start != '0') && precision <= digit_count)
        precision = digit_count + 1;
    size_t nzero = precision > digit_count ? precision - digit_count : 0;
    const size_t body = npre + nzero + digit_count;
    size_t padding = f->width > body ? f->width - body : 0;
    if ((f->flags & ZERO) && !(f->flags & LEFT) && f->precision < 0) {
        nzero += padding;
        padding = 0;
    }
    int error = f->flags & LEFT ? 0 : emit(out, NULL, padding, ' ');
    if (!error) error = emit(out, prefix, npre, 0);
    if (!error) error = emit(out, NULL, nzero, '0');
    if (!error) error = emit(out, start, digit_count, 0);
    if (!error && f->flags & LEFT) error = emit(out, NULL, padding, ' ');
    return error;
}

/* --- floating-point fields ------------------------------------------------ */

struct big_integer {
    uint32_t limb[96];
    size_t length;
};

/* Exact value as 0.digits * 10^point. */
struct exact_decimal {
    char digit[800];
    size_t length;
    int point;
};

static void big_set(struct big_integer *value, uint64_t number) {
    value->length = 0;
    while (number) {
        value->limb[value->length++] = (uint32_t)number;
        number >>= 32;
    }
}

static void big_multiply(struct big_integer *value, uint32_t factor) {
    uint64_t carry = 0;
    for (size_t i = 0; i < value->length; ++i) {
        const uint64_t product = (uint64_t)value->limb[i] * factor + carry;
        value->limb[i] = (uint32_t)product;
        carry = product >> 32;
    }
    if (carry) value->limb[value->length++] = (uint32_t)carry;
}

static void big_shift(struct big_integer *value, unsigned bits) {
    const unsigned words = bits / 32;
    const unsigned shift = bits % 32;
    if (words) {
        for (size_t i = value->length; i-- > 0;) value->limb[i + words] = value->limb[i];
        for (unsigned i = 0; i < words; ++i) value->limb[i] = 0;
        value->length += words;
    }
    if (shift) {
        uint32_t carry = 0;
        for (size_t i = words; i < value->length; ++i) {
            const uint32_t next = value->limb[i] >> (32 - shift);
            value->limb[i] = (value->limb[i] << shift) | carry;
            carry = next;
        }
        if (carry) value->limb[value->length++] = carry;
    }
}

static size_t big_decimal(const struct big_integer *source, char *out) {
    struct big_integer value = *source;
    char reversed[800];
    size_t count = 0;
    if (value.length == 0) {
        out[0] = '0';
        out[1] = 0;
        return 1;
    }
    while (value.length) {
        uint64_t remainder = 0;
        for (size_t i = value.length; i-- > 0;) {
            const uint64_t current = (remainder << 32) | value.limb[i];
            value.limb[i] = (uint32_t)(current / 1000000000u);
            remainder = current % 1000000000u;
        }
        while (value.length && value.limb[value.length - 1] == 0) --value.length;
        for (int i = 0; i < 9; ++i) {
            reversed[count++] = (char)('0' + remainder % 10);
            remainder /= 10;
        }
    }
    while (count > 1 && reversed[count - 1] == '0') --count;
    for (size_t i = 0; i < count; ++i) out[i] = reversed[count - 1 - i];
    out[count] = 0;
    return count;
}

/* Every finite binary value is m * 2^e. Multiplying by 5 for a negative e
 * turns it into an exact terminating decimal with -e fractional places. */
static void exact_decimal_components(uint64_t mantissa, int exponent,
                                     struct exact_decimal *out) {
    if (mantissa == 0) {
        out->digit[0] = '0';
        out->digit[1] = 0;
        out->length = 1;
        out->point = 1;
        return;
    }
    struct big_integer big;
    big_set(&big, mantissa);
    int places = 0;
    if (exponent >= 0) {
        big_shift(&big, (unsigned)exponent);
    } else {
        places = -exponent;
        for (int i = 0; i < places; ++i) big_multiply(&big, 5);
    }
    out->length = big_decimal(&big, out->digit);
    out->point = (int)out->length - places;
    while (out->length > 1 && out->digit[out->length - 1] == '0') --out->length;
}

static void exact_decimal(double value, struct exact_decimal *out) {
    union { double value; uint64_t bits; } input = {.value = value};
    const uint64_t fraction = input.bits & UINT64_C(0x000fffffffffffff);
    const unsigned exponent_field = (unsigned)((input.bits >> 52) & 0x7ff);
    uint64_t mantissa = fraction;
    int exponent = -1074;
    if (exponent_field) {
        mantissa |= UINT64_C(1) << 52;
        exponent = (int)exponent_field - 1075;
    }
    exact_decimal_components(mantissa, exponent, out);
}

static void exact_decimal_long_double(long double value,
                                      struct exact_decimal *out) {
    if (value == 0.0L) {
        exact_decimal_components(0, 0, out);
        return;
    }
    int exponent = 0;
    const long double fraction = frexpl(fabsl(value), &exponent);
    const uint64_t mantissa =
        (uint64_t)ldexpl(fraction, 64);
    /* The exact big-integer path is bounded by its digit/limb arrays. Values
     * outside that range fall back to double precision instead of
     * overflowing the formatter. */
    if (exponent > 2500 || exponent < -1000) {
        exact_decimal((double)value, out);
        return;
    }
    exact_decimal_components(mantissa, exponent - 64, out);
}

/* Round to `keep` significant digits, nearest with ties to even. */
static void round_significant(struct exact_decimal *value, long long keep) {
    if (keep <= 0) {
        int up = 0;
        if (keep == 0 && value->length) {
            const char first = value->digit[0];
            if (first > '5') {
                up = 1;
            } else if (first == '5') {
                for (size_t i = 1; i < value->length; ++i) {
                    if (value->digit[i] != '0') { up = 1; break; }
                }
                /* An exact tie keeps the implicit even zero before the cutoff. */
            }
        }
        if (up) {
            value->digit[0] = '1';
            value->length = 1;
            value->point++;
        } else {
            value->length = 0;
        }
        return;
    }
    if ((long long)value->length <= keep) return;
    const char next = value->digit[keep];
    int up = 0;
    if (next > '5') {
        up = 1;
    } else if (next == '5') {
        up = (value->digit[keep - 1] - '0') & 1;
        if (!up) {
            for (size_t i = (size_t)keep + 1; i < value->length; ++i) {
                if (value->digit[i] != '0') { up = 1; break; }
            }
        }
    }
    value->length = (size_t)keep;
    if (!up) return;
    long long i = keep - 1;
    while (i >= 0 && value->digit[i] == '9') value->digit[i--] = '0';
    if (i < 0) {
        memmove(value->digit + 1, value->digit, (size_t)keep);
        value->digit[0] = '1';
        value->length = (size_t)keep + 1;
        value->point++;
    } else {
        ++value->digit[i];
    }
}

static int fixed_body(struct output *out, const struct exact_decimal *value,
                      int precision, int alternate) {
    if (value->point > 0) {
        for (int i = 0; i < value->point; ++i) {
            const char digit = i < (int)value->length ? value->digit[i] : '0';
            if (emit(out, &digit, 1, 0)) return 1;
        }
    } else if (emit(out, "0", 1, 0)) {
        return 1;
    }
    if ((precision > 0 || alternate) && emit(out, ".", 1, 0)) return 1;
    int written = 0;
    for (; written < precision; ++written) {
        const long long index = (long long)value->point + written;
        if (index >= (long long)value->length) break;
        if (index < 0) {
            if (emit(out, "0", 1, 0)) return 1;
            continue;
        }
        if (emit(out, value->digit + index, 1, 0)) return 1;
    }
    if (written < precision && emit(out, NULL, (size_t)(precision - written), '0')) return 1;
    return 0;
}

static int scientific_body(struct output *out, const struct exact_decimal *value,
                           int precision, int alternate, int upper) {
    const int exponent = value->length ? value->point - 1 : 0;
    const char lead = value->length ? value->digit[0] : '0';
    if (emit(out, &lead, 1, 0)) return 1;
    if ((precision > 0 || alternate) && emit(out, ".", 1, 0)) return 1;
    int written = 0;
    for (; written < precision; ++written) {
        const size_t index = (size_t)written + 1;
        if (index >= value->length) break;
        if (emit(out, value->digit + index, 1, 0)) return 1;
    }
    if (written < precision && emit(out, NULL, (size_t)(precision - written), '0')) return 1;
    char suffix[16];
    size_t used = 0;
    suffix[used++] = (char)(upper ? 'E' : 'e');
    suffix[used++] = exponent < 0 ? '-' : '+';
    unsigned magnitude = exponent < 0 ? (unsigned)-exponent : (unsigned)exponent;
    char digits[8];
    size_t count = 0;
    do {
        digits[count++] = (char)('0' + magnitude % 10);
        magnitude /= 10;
    } while (magnitude);
    while (count < 2) digits[count++] = '0';
    while (count) suffix[used++] = digits[--count];
    return emit(out, suffix, used, 0);
}

static int float_field(struct output *out, const struct format *f, va_list *args) {
    if (f->length != DEFAULT && f->length != LONG
        && f->length != LONG_DOUBLE_LEN) return ENOTSUP;
    const long double wide = f->length == LONG_DOUBLE_LEN
        ? va_arg(*args, long double) : (long double)va_arg(*args, double);
    const int upper = f->kind >= 'A' && f->kind <= 'Z';
    const char kind = (char)(upper ? f->kind + ('a' - 'A') : f->kind);
    if (kind != 'f' && kind != 'e' && kind != 'g') return ENOTSUP;
    int precision = f->precision;
    if (precision < 0) precision = 6;
    if (kind == 'g' && precision == 0) precision = 1;

    char prefix[2];
    size_t prefix_length = 0;
    if (signbit(wide)) prefix[prefix_length++] = '-';
    else if (f->flags & PLUS) prefix[prefix_length++] = '+';
    else if (f->flags & SPACE) prefix[prefix_length++] = ' ';

    const int special = isnan(wide) || isinf(wide);
    const int nan_value = isnan(wide);
    struct exact_decimal exact;
    if (!special) {
        if (f->length == LONG_DOUBLE_LEN)
            exact_decimal_long_double(wide, &exact);
        else
            exact_decimal((double)wide, &exact);
        if (kind == 'f') round_significant(&exact, (long long)exact.point + precision);
        else if (kind == 'e') round_significant(&exact, (long long)precision + 1);
        else {
            round_significant(&exact, precision);
            while (exact.length > 1 && exact.digit[exact.length - 1] == '0') --exact.length;
        }
    }

    /* Count the body first so width padding needs no second buffer. */
    struct output count = {NULL, 0, 0};
    int error;
    if (special) {
        const char *text = upper ? (nan_value ? "NAN" : "INF") : (nan_value ? "nan" : "inf");
        error = emit(&count, text, 3, 0);
    } else if (kind == 'f') {
        error = fixed_body(&count, &exact, precision, (f->flags & ALT) != 0);
    } else if (kind == 'e') {
        error = scientific_body(&count, &exact, precision, (f->flags & ALT) != 0, upper);
    } else {
        const int exponent = exact.length ? exact.point - 1 : 0;
        if (exponent >= -4 && exponent < precision) {
            int fraction = precision - 1 - exponent;
            if (fraction < 0) fraction = 0;
            if (!(f->flags & ALT)) {
                int available = (int)exact.length - exact.point;
                if (available < 0) available = 0;
                if (fraction > available) fraction = available;
            }
            error = fixed_body(&count, &exact, fraction, (f->flags & ALT) != 0);
        } else {
            int fraction = precision - 1;
            if (!(f->flags & ALT)) {
                int available = exact.length ? (int)exact.length - 1 : 0;
                if (fraction > available) fraction = available;
            }
            error = scientific_body(&count, &exact, fraction, (f->flags & ALT) != 0, upper);
        }
    }
    if (error) return error;

    const size_t total = prefix_length + count.total;
    size_t padding = f->width > total ? f->width - total : 0;
    if (f->flags & LEFT) {
        if ((error = emit(out, prefix, prefix_length, 0))) return error;
    } else if ((f->flags & ZERO) && !special) {
        if ((error = emit(out, prefix, prefix_length, 0))) return error;
        if ((error = emit(out, NULL, padding, '0'))) return error;
        padding = 0;
    } else {
        if ((error = emit(out, NULL, padding, ' '))) return error;
        if ((error = emit(out, prefix, prefix_length, 0))) return error;
        padding = 0;
    }
    if (special) {
        const char *text = upper ? (nan_value ? "NAN" : "INF") : (nan_value ? "nan" : "inf");
        error = emit(out, text, 3, 0);
    } else if (kind == 'f') {
        error = fixed_body(out, &exact, precision, (f->flags & ALT) != 0);
    } else if (kind == 'e') {
        error = scientific_body(out, &exact, precision, (f->flags & ALT) != 0, upper);
    } else {
        const int exponent = exact.length ? exact.point - 1 : 0;
        if (exponent >= -4 && exponent < precision) {
            int fraction = precision - 1 - exponent;
            if (fraction < 0) fraction = 0;
            if (!(f->flags & ALT)) {
                int available = (int)exact.length - exact.point;
                if (available < 0) available = 0;
                if (fraction > available) fraction = available;
            }
            error = fixed_body(out, &exact, fraction, (f->flags & ALT) != 0);
        } else {
            int fraction = precision - 1;
            if (!(f->flags & ALT)) {
                int available = exact.length ? (int)exact.length - 1 : 0;
                if (fraction > available) fraction = available;
            }
            error = scientific_body(out, &exact, fraction, (f->flags & ALT) != 0, upper);
        }
    }
    if (!error && (f->flags & LEFT)) error = emit(out, NULL, padding, ' ');
    return error;
}

int vsnprintf(char *buffer, size_t size, const char *format, va_list source_args) {
    if (size && !buffer) { errno = EINVAL; return -1; }
    struct output out = {buffer, size, 0};
    int error = format == NULL ? EINVAL : 0;
    va_list args;
    va_copy(args, source_args);
    while (!error && *format) {
        const char *start = format;
        while (*format && *format != '%') ++format;
        error = emit(&out, start, (size_t)(format - start), 0);
        if (error || !*format) break;
        ++format;
        if (*format == '%') {
            error = emit(&out, format++, 1, 0);
            continue;
        }
        struct format field;
        error = parse(&format, &field, &args);
        if (error) break;
        switch (field.kind) {
            case 'n':
                error = store_count(out.total, &field, &args);
                break;
            case 'p':
            case 'd': case 'i': case 'u': case 'o': case 'x': case 'X':
                error = integer_field(&out, &field, &args);
                break;
            case 'c': case 's':
                error = text_field(&out, &field, &args);
                break;
            case 'f': case 'F': case 'e': case 'E': case 'g': case 'G':
                error = float_field(&out, &field, &args);
                break;
            default:
                error = ENOTSUP;
                break;
        }
    }
    va_end(args);
    if (size) buffer[error ? 0 : smaller(out.total, size - 1)] = 0;
    if (error) { errno = error; return -1; }
    return (int)out.total;
}

int snprintf(char *buffer, size_t size, const char *format, ...) {
    va_list args;
    va_start(args, format);
    const int length = vsnprintf(buffer, size, format, args);
    va_end(args);
    return length;
}

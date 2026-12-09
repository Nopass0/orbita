/* Allocation-free formatting for the Orbita C SDK's fixed C locale. */
#include "stdio.h"
#include "errno.h"
#include <limits.h>
#include <stdint.h>
#include <string.h>

struct output {
    char *buffer;
    size_t capacity;
    size_t total;
};

enum { LEFT = 1, PLUS = 2, SPACE = 4, ALT = 8, ZERO = 16 };
enum length { DEFAULT, LONG, LONG_LONG, INT_MAX_LEN, SIZE_LEN };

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
    } else if (**cursor == 'z') {
        ++*cursor;
        f->length = SIZE_LEN;
    }
    f->kind = **cursor;
    if (f->kind == 0) return EINVAL;
    ++*cursor;
    return 0;
}

static intmax_t signed_arg(va_list *args, enum length length) {
    switch (length) {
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

static int integer_field(struct output *out, const struct format *f, va_list *args) {
    char digits[sizeof(uintmax_t) * CHAR_BIT];
    char *end = digits + sizeof digits;
    char *start = end;
    char prefix[2];
    size_t npre = 0;
    const int is_signed = f->kind == 'd' || f->kind == 'i';
    const unsigned radix = f->kind == 'o' ? 8u :
                           (f->kind == 'x' || f->kind == 'X') ? 16u : 10u;
    if ((f->flags & ALT) && radix == 10) return ENOTSUP;
    if (!is_signed && (f->flags & (PLUS | SPACE))) return ENOTSUP;
    uintmax_t n;
    if (is_signed) {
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
            case 'd': case 'i': case 'u': case 'o': case 'x': case 'X':
                error = integer_field(&out, &field, &args);
                break;
            case 'c': case 's':
                error = text_field(&out, &field, &args);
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

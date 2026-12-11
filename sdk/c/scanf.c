/* Minimal ISO C input formatting for the Orbita C SDK's fixed C locale. */
#include "stdio.h"
#include "errno.h"
#include "stdlib.h"
#include <ctype.h>
#include <inttypes.h>
#include <limits.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

enum length { LEN_DEFAULT, LEN_HH, LEN_H, LEN_L, LEN_LL, LEN_J, LEN_Z, LEN_T };

/* LIFO lookahead plus room for an unparsed integer suffix. */
struct source {
    int (*next)(struct source *);
    int (*back)(struct source *, int);
    void *state;
    size_t consumed;
    unsigned char pending[8];
    size_t pending_len;
};

static int take(struct source *source) {
    int byte;
    if (source->pending_len) byte = source->pending[--source->pending_len];
    else byte = source->next(source);
    if (byte != EOF) ++source->consumed;
    return byte;
}

static void put_back(struct source *source, int byte) {
    if (byte == EOF || source->pending_len == sizeof source->pending) return;
    source->pending[source->pending_len++] = (unsigned char)byte;
    --source->consumed;
}

/* Return pending bytes oldest first so a stream's single ungetc slot keeps
 * the byte immediately after the parsed item. */
static void flush_source(struct source *source) {
    for (size_t i = 0; i < source->pending_len; ++i) {
        source->back(source, source->pending[i]);
    }
    source->pending_len = 0;
}

static int string_next(struct source *source) {
    const char **cursor = source->state;
    const unsigned char byte = (unsigned char)**cursor;
    if (byte == '\0') return EOF;
    ++*cursor;
    return byte;
}

static int string_back(struct source *source, int byte) {
    (void)byte;
    --*(const char **)source->state;
    return byte;
}

static int file_next(struct source *source) {
    return fgetc((FILE *)source->state);
}

static int file_back(struct source *source, int byte) {
    return ungetc(byte, (FILE *)source->state);
}

static void store_signed(va_list *args, enum length length, intmax_t value) {
    switch (length) {
        case LEN_HH: *va_arg(*args, signed char *) = (signed char)value; break;
        case LEN_H: *va_arg(*args, short *) = (short)value; break;
        case LEN_L: *va_arg(*args, long *) = (long)value; break;
        case LEN_LL: *va_arg(*args, long long *) = (long long)value; break;
        case LEN_J: *va_arg(*args, intmax_t *) = value; break;
        case LEN_Z: *va_arg(*args, size_t *) = (size_t)value; break;
        case LEN_T: *va_arg(*args, ptrdiff_t *) = (ptrdiff_t)value; break;
        default: *va_arg(*args, int *) = (int)value; break;
    }
}

static void store_unsigned(va_list *args, enum length length, uintmax_t value) {
    switch (length) {
        case LEN_HH: *va_arg(*args, unsigned char *) = (unsigned char)value; break;
        case LEN_H: *va_arg(*args, unsigned short *) = (unsigned short)value; break;
        case LEN_L: *va_arg(*args, unsigned long *) = (unsigned long)value; break;
        case LEN_LL: *va_arg(*args, unsigned long long *) = (unsigned long long)value; break;
        case LEN_J: *va_arg(*args, uintmax_t *) = value; break;
        case LEN_Z: *va_arg(*args, size_t *) = (size_t)value; break;
        case LEN_T: *va_arg(*args, ptrdiff_t *) = (ptrdiff_t)value; break;
        default: *va_arg(*args, unsigned *) = (unsigned)value; break;
    }
}

/* Collect an integer token for `base`, stopping before the first byte that
 * cannot extend it. One lookahead byte is pushed back. */
static int integer_token(struct source *source, int width, int base,
                         char *token, size_t capacity, size_t *used) {
    size_t length = 0;
    int limit = width > 0 ? width : INT_MAX;
    int byte = take(source);
    while (byte != EOF && isspace(byte)) byte = take(source);
    if (byte == EOF) return 0;
#define KEEP(value) do { if (length + 1 < capacity) token[length++] = (char)(value); } while (0)
    if ((byte == '+' || byte == '-') && limit > 0) {
        KEEP(byte);
        --limit;
        byte = take(source);
    }
    if (limit > 0 && (base == 0 || base == 16) && byte == '0') {
        KEEP('0');
        --limit;
        byte = take(source);
        if (limit > 0 && (byte == 'x' || byte == 'X')) {
            KEEP(byte);
            --limit;
            byte = take(source);
            while (limit > 0 && byte != EOF && isxdigit(byte)) {
                KEEP(byte);
                --limit;
                byte = take(source);
            }
            goto done;
        }
        if (base == 0) {
            while (limit > 0 && byte >= '0' && byte <= '7') {
                KEEP(byte);
                --limit;
                byte = take(source);
            }
            goto done;
        }
        /* Base 16: the leading zero already counts as a hex digit. */
        while (limit > 0 && byte != EOF && isxdigit(byte)) {
            KEEP(byte);
            --limit;
            byte = take(source);
        }
        goto done;
    }
    while (limit > 0 && byte != EOF &&
           (base == 16 ? isxdigit(byte) : base == 8 ? (byte >= '0' && byte <= '7') : isdigit(byte))) {
        KEEP(byte);
        --limit;
        byte = take(source);
    }
done:
#undef KEEP
    put_back(source, byte);
    token[length] = '\0';
    *used = length;
    return 1;
}

/* Return 1 on assignment, 0 on matching failure, -1 on input failure. */
static int convert_integer(struct source *source, int width, int base, int is_signed,
                           int suppress, enum length length, va_list *args) {
    char token[64];
    size_t used = 0;
    if (!integer_token(source, width, base, token, sizeof token, &used)) return -1;
    char *end = token;
    errno = 0;
    if (is_signed) {
        const intmax_t value = strtoimax(token, &end, base);
        if (end == token) return 0;
        for (size_t i = used; i > (size_t)(end - token); --i) put_back(source, token[i - 1]);
        if (!suppress) store_signed(args, length, value);
    } else {
        const uintmax_t value = strtoumax(token, &end, base);
        if (end == token) return 0;
        for (size_t i = used; i > (size_t)(end - token); --i) put_back(source, token[i - 1]);
        if (!suppress) store_unsigned(args, length, value);
    }
    return 1;
}

/* Collect the longest syntactically valid floating prefix for strtod. */
static int float_token(struct source *source, int width,
                       char *token, size_t capacity, size_t *used) {
    size_t length = 0;
    int limit = width > 0 ? width : INT_MAX;
    int byte = take(source);
    while (byte != EOF && isspace(byte)) byte = take(source);
    if (byte == EOF) return 0;
#define KEEP(value) do { if (length + 1 < capacity) token[length++] = (char)(value); } while (0)
    if ((byte == '+' || byte == '-') && limit > 0) {
        KEEP(byte);
        --limit;
        byte = take(source);
    }
    int hex = 0, digits = 0, point = 0, exponent = 0;
    if (limit > 0 && byte == '0') {
        KEEP('0');
        --limit;
        byte = take(source);
        if (limit > 0 && (byte == 'x' || byte == 'X')) {
            hex = 1;
            KEEP(byte);
            --limit;
            byte = take(source);
        } else {
            digits = 1;
        }
    }
    while (limit > 0 && byte != EOF) {
        int accepted = 0;
        if (hex) {
            if (isxdigit(byte)) { accepted = 1; digits = 1; }
            else if (byte == '.' && !point && !exponent) { accepted = 1; point = 1; }
            else if ((byte == 'p' || byte == 'P') && !exponent && digits) { accepted = 1; exponent = 1; }
            else if ((byte == '+' || byte == '-') && exponent
                     && (token[length - 1] == 'p' || token[length - 1] == 'P')) accepted = 1;
        } else {
            if (isdigit(byte)) { accepted = 1; digits = 1; }
            else if (byte == '.' && !point && !exponent) { accepted = 1; point = 1; }
            else if ((byte == 'e' || byte == 'E') && !exponent && digits) { accepted = 1; exponent = 1; }
            else if ((byte == '+' || byte == '-') && exponent
                     && (token[length - 1] == 'e' || token[length - 1] == 'E')) accepted = 1;
        }
        if (!accepted) break;
        KEEP(byte);
        --limit;
        byte = take(source);
    }
#undef KEEP
    put_back(source, byte);
    token[length] = '\0';
    *used = length;
    return 1;
}

/* %f/%e/%g/%a share strtod's grammar; l selects double, default float. */
static int convert_float(struct source *source, int width, int suppress,
                         enum length length, va_list *args) {
    char token[512];
    size_t used = 0;
    if (!float_token(source, width, token, sizeof token, &used)) return -1;
    char *end = token;
    errno = 0;
    const double value = strtod(token, &end);
    if (end == token) return 0;
    for (size_t i = used; i > (size_t)(end - token); --i) put_back(source, token[i - 1]);
    if (!suppress) {
        if (length == LEN_L) *va_arg(*args, double *) = value;
        else if (length == LEN_DEFAULT) *va_arg(*args, float *) = (float)value;
        else return 0;
    }
    return 1;
}

static int convert_text(struct source *source, int width, char kind,
                        int suppress, enum length length, va_list *args) {
    int limit = width > 0 ? width : 1;
    if (kind == 'c') {
        if (suppress) {
            for (int i = 0; i < limit; ++i) if (take(source) == EOF) return i ? 1 : -1;
            return 1;
        }
        if (length == LEN_L) {
            wchar_t *out = va_arg(*args, wchar_t *);
            for (int i = 0; i < limit; ++i) {
                const int byte = take(source);
                if (byte == EOF) return i ? 1 : -1;
                out[i] = (wchar_t)(unsigned char)byte;
            }
        } else {
            char *out = va_arg(*args, char *);
            for (int i = 0; i < limit; ++i) {
                const int byte = take(source);
                if (byte == EOF) return i ? 1 : -1;
                out[i] = (char)byte;
            }
        }
        return 1;
    }
    /* %s skips leading white space and stops at the next white-space byte. */
    int byte = take(source);
    while (byte != EOF && isspace(byte)) byte = take(source);
    if (byte == EOF) return -1;
    const size_t limit_chars = width > 0 ? (size_t)width : SIZE_MAX;
    char *narrow = NULL;
    wchar_t *wide = NULL;
    if (!suppress) {
        if (length == LEN_L) wide = va_arg(*args, wchar_t *);
        else narrow = va_arg(*args, char *);
    }
    size_t stored = 0;
    while (byte != EOF && !isspace(byte) && stored < limit_chars) {
        if (!suppress) {
            if (wide) wide[stored] = (wchar_t)(unsigned char)byte;
            else narrow[stored] = (char)byte;
        }
        ++stored;
        byte = take(source);
    }
    put_back(source, byte);
    if (stored == 0) return 0;
    if (!suppress) {
        if (wide) wide[stored] = L'\0';
        else narrow[stored] = '\0';
    }
    return 1;
}

/* %[ set ] reads bytes from a caller-built membership table. */
static int convert_set(struct source *source, int width, const unsigned char *set,
                       int suppress, enum length length, va_list *args) {
    int byte = take(source);
    if (byte == EOF) return -1;
    char *narrow = NULL;
    wchar_t *wide = NULL;
    if (!suppress) {
        if (length == LEN_L) wide = va_arg(*args, wchar_t *);
        else narrow = va_arg(*args, char *);
    }
    size_t stored = 0;
    while (byte != EOF && set[(unsigned char)byte] &&
           (width <= 0 || stored < (size_t)width)) {
        if (!suppress) {
            if (wide) wide[stored] = (wchar_t)(unsigned char)byte;
            else narrow[stored] = (char)byte;
        }
        ++stored;
        byte = take(source);
    }
    put_back(source, byte);
    if (stored == 0) return 0;
    if (!suppress) {
        if (wide) wide[stored] = L'\0';
        else narrow[stored] = '\0';
    }
    return 1;
}

static int scan(struct source *source, const char *format, va_list *args) {
    int assigned = 0;
    int input_failure = 0;
    while (*format) {
        if (isspace((unsigned char)*format)) {
            while (*format && isspace((unsigned char)*format)) ++format;
            int byte = take(source);
            while (byte != EOF && isspace(byte)) byte = take(source);
            put_back(source, byte);
            continue;
        }
        if (*format != '%') {
            const int byte = take(source);
            if (byte == EOF) { input_failure = 1; break; }
            if (byte != (unsigned char)*format) { put_back(source, byte); break; }
            ++format;
            continue;
        }
        ++format;
        if (*format == '%') {
            const int byte = take(source);
            if (byte == EOF) { input_failure = 1; break; }
            if (byte != '%') { put_back(source, byte); break; }
            ++format;
            continue;
        }
        int suppress = 0;
        if (*format == '*') { suppress = 1; ++format; }
        int width = 0;
        while (isdigit((unsigned char)*format)) {
            if (width < INT_MAX / 10) width = width * 10 + (*format - '0');
            ++format;
        }
        enum length length = LEN_DEFAULT;
        if (*format == 'h') {
            ++format;
            length = LEN_H;
            if (*format == 'h') { ++format; length = LEN_HH; }
        } else if (*format == 'l') {
            ++format;
            length = LEN_L;
            if (*format == 'l') { ++format; length = LEN_LL; }
        } else if (*format == 'j') { ++format; length = LEN_J; }
        else if (*format == 'z') { ++format; length = LEN_Z; }
        else if (*format == 't') { ++format; length = LEN_T; }
        const char kind = *format;
        if (kind == '\0') { errno = EINVAL; break; }
        ++format;
        int result;
        switch (kind) {
            case 'd': result = convert_integer(source, width, 10, 1, suppress, length, args); break;
            case 'i': result = convert_integer(source, width, 0, 1, suppress, length, args); break;
            case 'u': result = convert_integer(source, width, 10, 0, suppress, length, args); break;
            case 'o': result = convert_integer(source, width, 8, 0, suppress, length, args); break;
            case 'x': case 'X': result = convert_integer(source, width, 16, 0, suppress, length, args); break;
            case 'f': case 'F': case 'e': case 'E': case 'g': case 'G': case 'a': case 'A':
                result = convert_float(source, width, suppress, length, args);
                break;
            case 'c': case 's':
                result = convert_text(source, width, kind, suppress, length, args);
                break;
            case '[': {
                unsigned char set[256] = {0};
                int negate = 0;
                if (*format == '^') { negate = 1; ++format; }
                int first = 1;
                unsigned char previous = 0;
                int have_range = 0;
                while (*format && (*format != ']' || first)) {
                    const unsigned char current = (unsigned char)*format++;
                    first = 0;
                    if (current == '-' && have_range && *format && *format != ']') {
                        const unsigned char last = (unsigned char)*format++;
                        for (unsigned value = previous; value <= last; ++value) set[value] = 1;
                        have_range = 0;
                    } else {
                        set[current] = 1;
                        previous = current;
                        have_range = 1;
                    }
                }
                if (*format == ']') ++format;
                else { errno = EINVAL; result = 0; break; }
                if (negate) for (int i = 0; i < 256; ++i) set[i] = !set[i];
                result = convert_set(source, width, set, suppress, length, args);
                break;
            }
            case 'n':
                if (!suppress) store_signed(args, length, (intmax_t)source->consumed);
                result = 1;
                break;
            default:
                errno = ENOTSUP;
                result = 0;
                break;
        }
        if (result < 0) { input_failure = 1; break; }
        if (result == 0) break;
        if (!suppress && kind != 'n') ++assigned;
    }
    flush_source(source);
    return input_failure && assigned == 0 ? EOF : assigned;
}

int vsscanf(const char *input, const char *format, va_list args) {
    if (input == NULL || format == NULL) {
        errno = EINVAL;
        return EOF;
    }
    struct source source = {string_next, string_back, &input, 0, {0}, 0};
    va_list copy;
    va_copy(copy, args);
    const int result = scan(&source, format, &copy);
    va_end(copy);
    return result;
}

int sscanf(const char *input, const char *format, ...) {
    va_list args;
    va_start(args, format);
    const int result = vsscanf(input, format, args);
    va_end(args);
    return result;
}

int vfscanf(FILE *stream, const char *format, va_list args) {
    if (stream == NULL || format == NULL) {
        errno = EINVAL;
        return EOF;
    }
    struct source source = {file_next, file_back, stream, 0, {0}, 0};
    va_list copy;
    va_copy(copy, args);
    const int result = scan(&source, format, &copy);
    va_end(copy);
    return result;
}

int fscanf(FILE *stream, const char *format, ...) {
    va_list args;
    va_start(args, format);
    const int result = vfscanf(stream, format, args);
    va_end(args);
    return result;
}

int vscanf(const char *format, va_list args) {
    return vfscanf(stdin, format, args);
}

int scanf(const char *format, ...) {
    va_list args;
    va_start(args, format);
    const int result = vscanf(format, args);
    va_end(args);
    return result;
}

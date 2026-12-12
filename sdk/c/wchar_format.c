/* Wide formatted output: the bounded subset of the narrow formatter plus
 * wide strings and characters. Long results grow a heap buffer and are
 * copied to the caller once. */
#include "wchar.h"
#include "stdio.h"
#include "errno.h"
#include <limits.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

struct wide_output {
    wchar_t *text;
    size_t length;
    size_t capacity;
    int failed;
};

enum wide_length { WL_DEFAULT, WL_HH, WL_H, WL_L, WL_LL, WL_J, WL_Z, WL_T };

/* Variadic wint_t arguments arrive after the default argument promotions. */
typedef __typeof__((wint_t)0 + 0) promoted_wint_t;

static int reserve(struct wide_output *out, size_t extra) {
    if (out->failed) return 0;
    if (extra > (size_t)INT_MAX - out->length) { errno = EOVERFLOW; out->failed = 1; return 0; }
    const size_t need = out->length + extra + 1;
    if (need <= out->capacity) return 1;
    size_t capacity = out->capacity ? out->capacity : 64;
    while (capacity < need) {
        if (capacity > SIZE_MAX / 2) { capacity = need; break; }
        capacity *= 2;
    }
    if (capacity > SIZE_MAX / sizeof(wchar_t)) { errno = EOVERFLOW; out->failed = 1; return 0; }
    wchar_t *grown = realloc(out->text, capacity * sizeof *grown);
    if (grown == NULL) { out->failed = 1; return 0; }
    out->text = grown;
    out->capacity = capacity;
    return 1;
}

static int put(struct wide_output *out, wchar_t value) {
    if (!reserve(out, 1)) return 0;
    out->text[out->length++] = value;
    return 1;
}

static int put_bytes(struct wide_output *out, const char *text, size_t length) {
    for (size_t i = 0; i < length; ++i) {
        if (!put(out, (wchar_t)(unsigned char)text[i])) return 0;
    }
    return 1;
}

/* Numeric fields are ASCII in the C locale. Let the narrow formatter size
 * the result before copying so width and precision can exceed local storage. */
static int numeric_field(struct wide_output *out, const char *spec, ...) {
    char local[64];
    va_list args, copy;
    va_start(args, spec);
    va_copy(copy, args);
    const int count = vsnprintf(local, sizeof local, spec, copy);
    va_end(copy);
    int ok = 0;
    if (count >= 0 && reserve(out, (size_t)count)) {
        if ((size_t)count < sizeof local) {
            ok = put_bytes(out, local, (size_t)count);
        } else {
            char *field = malloc((size_t)count + 1);
            if (field && vsnprintf(field, (size_t)count + 1, spec, args) == count)
                ok = put_bytes(out, field, (size_t)count);
            free(field);
        }
    }
    va_end(args);
    return ok;
}

static intmax_t signed_argument(va_list *args, enum wide_length length) {
    switch (length) {
        case WL_HH: return (signed char)va_arg(*args, int);
        case WL_H: return (short)va_arg(*args, int);
        case WL_L: return va_arg(*args, long);
        case WL_LL: return va_arg(*args, long long);
        case WL_J: return va_arg(*args, intmax_t);
        case WL_Z: return (intmax_t)va_arg(*args, ptrdiff_t);
        case WL_T: return (intmax_t)va_arg(*args, ptrdiff_t);
        default: return va_arg(*args, int);
    }
}

static uintmax_t unsigned_argument(va_list *args, enum wide_length length) {
    switch (length) {
        case WL_HH: return (unsigned char)va_arg(*args, unsigned);
        case WL_H: return (unsigned short)va_arg(*args, unsigned);
        case WL_L: return va_arg(*args, unsigned long);
        case WL_LL: return va_arg(*args, unsigned long long);
        case WL_J: return va_arg(*args, uintmax_t);
        case WL_Z: return va_arg(*args, size_t);
        case WL_T: return (uintmax_t)va_arg(*args, ptrdiff_t);
        default: return va_arg(*args, unsigned);
    }
}

/* Emit a counted wide string with optional minimum field width. */
static int put_wide_field(struct wide_output *out, const wchar_t *text,
                          size_t length, int width, int left) {
    size_t padding = width > 0 && (size_t)width > length ? (size_t)width - length : 0;
    if (!left) while (padding--) if (!put(out, L' ')) return 0;
    for (size_t i = 0; i < length; ++i) if (!put(out, text[i])) return 0;
    if (left) while (padding--) if (!put(out, L' ')) return 0;
    return 1;
}

/* The SDK C locale has one byte per multibyte character (ASCII). */
static int put_narrow_field(struct wide_output *out, const char *text,
                            int precision, int width, int left) {
    size_t length = 0;
    while ((precision < 0 || length < (size_t)precision) && text[length]) {
        if ((unsigned char)text[length] > 0x7f) { errno = EILSEQ; return 0; }
        ++length;
    }
    size_t padding = width > 0 && (size_t)width > length ? (size_t)width - length : 0;
    if (!left) while (padding--) if (!put(out, L' ')) return 0;
    if (!put_bytes(out, text, length)) return 0;
    if (left) while (padding--) if (!put(out, L' ')) return 0;
    return 1;
}

/* Format the whole directive sequence. Returns zero on error with errno set. */
static int format_wide(struct wide_output *out, const wchar_t *format, va_list source_args) {
    if (format == NULL) { errno = EINVAL; return 0; }
    va_list args;
    va_copy(args, source_args);
    const wchar_t *cursor = format;
    while (*cursor) {
        if (*cursor != L'%') { if (!put(out, *cursor++)) goto failed; continue; }
        ++cursor;
        if (*cursor == L'%') { if (!put(out, L'%')) goto failed; ++cursor; continue; }
        int left = 0, plus = 0, space = 0, alternate = 0, zero = 0;
        for (;; ++cursor) {
            if (*cursor == L'-') left = 1;
            else if (*cursor == L'+') plus = 1;
            else if (*cursor == L' ') space = 1;
            else if (*cursor == L'#') alternate = 1;
            else if (*cursor == L'0') zero = 1;
            else break;
        }
        int width = 0;
        if (*cursor == L'*') {
            ++cursor;
            width = va_arg(args, int);
            if (width < 0) { left = 1; width = width == INT_MIN ? INT_MAX : -width; }
        } else while (*cursor >= L'0' && *cursor <= L'9') {
            if (width < INT_MAX / 10) width = width * 10 + (int)(*cursor - L'0');
            ++cursor;
        }
        int precision = -1;
        if (*cursor == L'.') {
            ++cursor;
            precision = 0;
            if (*cursor == L'*') {
                ++cursor;
                precision = va_arg(args, int);
                if (precision < 0) precision = -1;
            } else while (*cursor >= L'0' && *cursor <= L'9') {
                if (precision < INT_MAX / 10) precision = precision * 10 + (int)(*cursor - L'0');
                ++cursor;
            }
        }
        enum wide_length length = WL_DEFAULT;
        if (*cursor == L'h') {
            ++cursor;
            length = WL_H;
            if (*cursor == L'h') { ++cursor; length = WL_HH; }
        } else if (*cursor == L'l') {
            ++cursor;
            length = WL_L;
            if (*cursor == L'l') { ++cursor; length = WL_LL; }
        } else if (*cursor == L'j') { ++cursor; length = WL_J; }
        else if (*cursor == L'z') { ++cursor; length = WL_Z; }
        else if (*cursor == L't') { ++cursor; length = WL_T; }
        const wchar_t kind = *cursor;
        if (kind == 0) { errno = EINVAL; goto failed; }
        ++cursor;
        switch (kind) {
            case L'd': case L'i': case L'u': case L'o': case L'x': case L'X':
            case L'f': case L'F': case L'e': case L'E': case L'g': case L'G': {
                const int floating = kind == L'f' || kind == L'F' || kind == L'e'
                    || kind == L'E' || kind == L'g' || kind == L'G';
                if (floating && length != WL_DEFAULT && length != WL_L) { errno = EINVAL; goto failed; }
                char spec[32];
                size_t used = 0;
                spec[used++] = '%';
                if (left) spec[used++] = '-';
                if (plus) spec[used++] = '+';
                if (space) spec[used++] = ' ';
                if (alternate) spec[used++] = '#';
                if (zero) spec[used++] = '0';
                spec[used++] = '*';
                spec[used++] = '.';
                spec[used++] = '*';
                if (!floating) spec[used++] = 'j';
                spec[used++] = (char)kind;
                spec[used] = 0;
                int ok;
                if (floating)
                    ok = numeric_field(out, spec, width, precision, va_arg(args, double));
                else if (kind == L'd' || kind == L'i')
                    ok = numeric_field(out, spec, width, precision, signed_argument(&args, length));
                else
                    ok = numeric_field(out, spec, width, precision, unsigned_argument(&args, length));
                if (!ok) goto failed;
                break;
            }
            case L'c': {
                wchar_t text;
                if (length == WL_L) {
                    text = (wchar_t)va_arg(args, promoted_wint_t);
                } else if (length == WL_DEFAULT) {
                    const unsigned char byte = (unsigned char)va_arg(args, int);
                    if (byte > 0x7f) { errno = EILSEQ; goto failed; }
                    text = (wchar_t)byte;
                } else { errno = ENOTSUP; goto failed; }
                if (!put_wide_field(out, &text, 1, width, left)) goto failed;
                break;
            }
            case L's': {
                if (length == WL_DEFAULT) {
                    const char *text = va_arg(args, const char *);
                    if (text == NULL) { errno = EINVAL; goto failed; }
                    if (!put_narrow_field(out, text, precision, width, left)) goto failed;
                } else if (length == WL_L) {
                    const wchar_t *text = va_arg(args, const wchar_t *);
                    if (text == NULL) { errno = EINVAL; goto failed; }
                    size_t text_length = 0;
                    while ((precision < 0 || text_length < (size_t)precision) && text[text_length]) ++text_length;
                    if (!put_wide_field(out, text, text_length, width, left)) goto failed;
                } else { errno = ENOTSUP; goto failed; }
                break;
            }
            case L'n': {
                const intmax_t count = (intmax_t)out->length;
                switch (length) {
                    case WL_HH: *va_arg(args, signed char *) = (signed char)count; break;
                    case WL_H: *va_arg(args, short *) = (short)count; break;
                    case WL_L: *va_arg(args, long *) = (long)count; break;
                    case WL_LL: *va_arg(args, long long *) = (long long)count; break;
                    case WL_J: *va_arg(args, intmax_t *) = count; break;
                    case WL_Z: *va_arg(args, size_t *) = (size_t)count; break;
                    case WL_T: *va_arg(args, ptrdiff_t *) = (ptrdiff_t)count; break;
                    default: *va_arg(args, int *) = (int)count; break;
                }
                break;
            }
            default:
                errno = ENOTSUP;
                goto failed;
        }
    }
    va_end(args);
    return 1;
failed:
    va_end(args);
    return 0;
}

int vswprintf(wchar_t *buffer, size_t capacity, const wchar_t *format, va_list args) {
    if (buffer == NULL && capacity != 0) { errno = EINVAL; return -1; }
    struct wide_output out = {0};
    if (!format_wide(&out, format, args)) { free(out.text); return -1; }
    if (capacity == 0) { free(out.text); return -1; }
    const size_t copied = out.length < capacity ? out.length : capacity - 1;
    for (size_t i = 0; i < copied; ++i) buffer[i] = out.text[i];
    buffer[copied] = L'\0';
    const int result = out.length < capacity ? (int)out.length : -1;
    free(out.text);
    return result;
}

int swprintf(wchar_t *buffer, size_t capacity, const wchar_t *format, ...) {
    va_list args;
    va_start(args, format);
    const int result = vswprintf(buffer, capacity, format, args);
    va_end(args);
    return result;
}

int vfwprintf(FILE *stream, const wchar_t *format, va_list args) {
    if (stream == NULL) { errno = EINVAL; return -1; }
    struct wide_output out = {0};
    if (!format_wide(&out, format, args)) { free(out.text); return -1; }
    char *encoded = malloc(out.length * MB_LEN_MAX + 1);
    if (encoded == NULL) { free(out.text); errno = ENOMEM; return -1; }
    mbstate_t state = {0};
    size_t total = 0;
    int written = -1;
    for (size_t i = 0; i < out.length; ++i) {
        const size_t count = wcrtomb(encoded + total, out.text[i], &state);
        if (count == (size_t)-1) goto done;
        total += count;
    }
    written = fwrite(encoded, 1, total, stream) == total ? (int)out.length : -1;
done:
    free(encoded);
    free(out.text);
    return written;
}

int fwprintf(FILE *stream, const wchar_t *format, ...) {
    va_list args;
    va_start(args, format);
    const int result = vfwprintf(stream, format, args);
    va_end(args);
    return result;
}

int vwprintf(const wchar_t *format, va_list args) {
    return vfwprintf(stdout, format, args);
}

int wprintf(const wchar_t *format, ...) {
    va_list args;
    va_start(args, format);
    const int result = vwprintf(format, args);
    va_end(args);
    return result;
}

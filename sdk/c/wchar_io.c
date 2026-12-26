/* Wide character input/output over the byte-oriented FILE streams. */
#include "wchar.h"
#include "stdio.h"
#include "errno.h"
#include <limits.h>

wint_t fgetwc(FILE *stream) {
    const int byte = fgetc(stream);
    if (byte == EOF) return WEOF;
    const char input = (char)byte;
    wchar_t value = 0;
    mbstate_t state = {0};
    const size_t count = mbrtowc(&value, &input, 1, &state);
    if (count == (size_t)-1 || count == (size_t)-2) return WEOF;
    return (wint_t)value;
}

wint_t fputwc(wchar_t value, FILE *stream) {
    char bytes[MB_LEN_MAX];
    mbstate_t state = {0};
    const size_t count = wcrtomb(bytes, value, &state);
    if (count == (size_t)-1) return WEOF;
    return fwrite(bytes, 1, count, stream) == count ? (wint_t)value : WEOF;
}

wint_t ungetwc(wint_t value, FILE *stream) {
    if (value == WEOF) return WEOF;
    char bytes[MB_LEN_MAX];
    mbstate_t state = {0};
    const size_t count = wcrtomb(bytes, (wchar_t)value, &state);
    /* The fixed ASCII locale encodes one byte, matching ungetc's slot. */
    if (count != 1) return WEOF;
    return ungetc((unsigned char)bytes[0], stream) == EOF ? WEOF : value;
}

wchar_t *fgetws(wchar_t *out, int capacity, FILE *stream) {
    if (out == NULL || capacity <= 0) {
        errno = EINVAL;
        return NULL;
    }
    int used = 0;
    while (used < capacity - 1) {
        const wint_t value = fgetwc(stream);
        if (value == WEOF) return used ? out : NULL;
        out[used++] = (wchar_t)value;
        if (value == L'\n') break;
    }
    out[used] = L'\0';
    return out;
}

int fputws(const wchar_t *text, FILE *stream) {
    if (text == NULL) {
        errno = EINVAL;
        return WEOF;
    }
    while (*text) {
        if (fputwc(*text++, stream) == WEOF) return WEOF;
    }
    return 0;
}

wint_t getwc(FILE *stream) { return fgetwc(stream); }
wint_t putwc(wchar_t value, FILE *stream) { return fputwc(value, stream); }
wint_t getwchar(void) { return fgetwc(stdin); }
wint_t putwchar(wchar_t value) { return fputwc(value, stdout); }

/* Streams in this SDK are byte-oriented; a requested orientation is not
 * installed and the existing byte mode is reported. */
int fwide(FILE *stream, int mode) {
    (void)stream;
    (void)mode;
    return -1;
}

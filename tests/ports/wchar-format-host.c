/* Compare the SDK wide formatter with the host C library. */
#include <assert.h>
#include <errno.h>
#include <limits.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>
#include <wchar.h>

/* Windows host C library lacks the long double helper names. */
long double orb_test_fabsl(long double value) {
    return value < 0.0L ? -value : value;
}
long double orb_test_frexpl(long double value, int *exponent) {
    return (long double)frexp((double)value, exponent);
}
long double orb_test_ldexpl(long double value, int exponent) {
    return (long double)ldexp((double)value, exponent);
}

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

static int console_slot;
FILE *orb_fake_stdout = (FILE *)&console_slot;

int orb_test_swprintf(wchar_t *, size_t, const wchar_t *, ...);
int orb_test_vswprintf(wchar_t *, size_t, const wchar_t *, va_list);
int orb_test_fwprintf(FILE *, const wchar_t *, ...);
int orb_test_vfwprintf(FILE *, const wchar_t *, va_list);
int orb_test_wprintf(const wchar_t *, ...);
int orb_test_vwprintf(const wchar_t *, va_list);

/* ASCII C-locale conversion boundary and a captured stream. */
size_t orb_wfmt_wcrtomb(char *dst, wchar_t value, mbstate_t *state) {
    (void)state;
    if (dst == NULL) return 1;
    if ((unsigned)value > 0x7f) { error_slot = EILSEQ; return (size_t)-1; }
    *dst = (char)value;
    return 1;
}

static char stream_bytes[256];
static size_t stream_len;
size_t orb_wfmt_fwrite(const void *data, size_t size, size_t count, FILE *stream) {
    (void)stream;
    const size_t total = size * count;
    assert(stream_len + total <= sizeof stream_bytes);
    memcpy(stream_bytes + stream_len, data, total);
    stream_len += total;
    return count;
}

static unsigned comparisons;

static void check_int(const wchar_t *format, int value) {
    wchar_t host[128], sdk[128];
    const int hr = swprintf(host, 128, format, value);
    const int sr = orb_test_swprintf(sdk, 128, format, value);
    if (hr != sr || wcscmp(host, sdk)) {
        fwprintf(stderr, L"int mismatch %ls: %d/%ls %d/%ls\n", format, hr, host, sr, sdk);
        abort();
    }
    ++comparisons;
}

static void check_long_long(const wchar_t *format, long long value) {
    wchar_t host[128], sdk[128];
    const int hr = swprintf(host, 128, format, value);
    const int sr = orb_test_swprintf(sdk, 128, format, value);
    assert(hr == sr && !wcscmp(host, sdk));
    ++comparisons;
}

static void check_intmax(const wchar_t *format, intmax_t value) {
    wchar_t host[128], sdk[128];
    const int hr = swprintf(host, 128, format, value);
    const int sr = orb_test_swprintf(sdk, 128, format, value);
    assert(hr == sr && !wcscmp(host, sdk));
    ++comparisons;
}

static void check_size(const wchar_t *format, ptrdiff_t value) {
    wchar_t host[128], sdk[128];
    const int hr = swprintf(host, 128, format, value);
    const int sr = orb_test_swprintf(sdk, 128, format, value);
    assert(hr == sr && !wcscmp(host, sdk));
    ++comparisons;
}

static void check_size_unsigned(const wchar_t *format, size_t value) {
    wchar_t host[128], sdk[128];
    const int hr = swprintf(host, 128, format, value);
    const int sr = orb_test_swprintf(sdk, 128, format, value);
    assert(hr == sr && !wcscmp(host, sdk));
    ++comparisons;
}

static void check_text(const wchar_t *format, const wchar_t *value) {
    wchar_t host[128], sdk[128];
    const int hr = swprintf(host, 128, format, value);
    const int sr = orb_test_swprintf(sdk, 128, format, value);
    assert(hr == sr && !wcscmp(host, sdk));
    ++comparisons;
}

static void check_char(const wchar_t *format, wchar_t value) {
    wchar_t host[128], sdk[128];
    const int hr = swprintf(host, 128, format, value);
    const int sr = orb_test_swprintf(sdk, 128, format, value);
    assert(hr == sr && !wcscmp(host, sdk));
    ++comparisons;
}

static void check_mixed(const wchar_t *format, int number, const wchar_t *text, wchar_t letter) {
    wchar_t host[128], sdk[128];
    const int hr = swprintf(host, 128, format, number, text, letter);
    const int sr = orb_test_swprintf(sdk, 128, format, number, text, letter);
    assert(hr == sr && !wcscmp(host, sdk));
    ++comparisons;
}

int main(void) {
    static const wchar_t *const int_formats[] = {
        L"%d", L"%i", L"%u", L"%x", L"%X", L"%o", L"%#x", L"%#o", L"%08d",
        L"%-6d", L"%+d", L"% d", L"%5.3d", L"%.0d", L"%*d", L"%-*d", L"%.*d",
    };
    static const int int_values[] = {0, 1, -1, 42, -42, INT_MAX, INT_MIN};
    for (size_t f = 0; f < sizeof int_formats / sizeof *int_formats; ++f) {
        for (size_t v = 0; v < sizeof int_values / sizeof *int_values; ++v) {
            if (!wcscmp(int_formats[f], L"%*d") || !wcscmp(int_formats[f], L"%-*d")) {
                wchar_t host[128], sdk[128];
                const int hr = swprintf(host, 128, int_formats[f], 7, int_values[v]);
                const int sr = orb_test_swprintf(sdk, 128, int_formats[f], 7, int_values[v]);
                assert(hr == sr && !wcscmp(host, sdk));
                ++comparisons;
            } else if (!wcscmp(int_formats[f], L"%.*d")) {
                wchar_t host[128], sdk[128];
                const int hr = swprintf(host, 128, int_formats[f], 4, int_values[v]);
                const int sr = orb_test_swprintf(sdk, 128, int_formats[f], 4, int_values[v]);
                assert(hr == sr && !wcscmp(host, sdk));
                ++comparisons;
            } else {
                check_int(int_formats[f], int_values[v]);
            }
        }
    }
    check_long_long(L"%lld", LLONG_MIN);
    check_long_long(L"%lld", LLONG_MAX);
    check_long_long(L"%llu", ULLONG_MAX);
    check_int(L"%hhd", 300);
    check_int(L"%hd", 70000);
    check_intmax(L"%jd", INTMAX_MAX);
    check_intmax(L"%jd", INTMAX_MIN);
    check_size(L"%zd", (ptrdiff_t)-3);
    check_size_unsigned(L"%zu", (size_t)3);
    static const wchar_t *const text_formats[] = {L"%ls", L"%5.2ls", L"%-5ls", L"%.0ls", L"%10ls", L"%.3ls"};
    static const wchar_t *const texts[] = {L"", L"a", L"abcdef", L"wide text"};
    for (size_t f = 0; f < sizeof text_formats / sizeof *text_formats; ++f) {
        for (size_t v = 0; v < sizeof texts / sizeof *texts; ++v) check_text(text_formats[f], texts[v]);
    }
    static const wchar_t *const narrow_formats[] = {L"%s", L"%5.2s", L"%-5s", L"%.0s"};
    static const char *const narrow_texts[] = {"", "a", "abcdef", "text with space"};
    for (size_t f = 0; f < sizeof narrow_formats / sizeof *narrow_formats; ++f) {
        for (size_t v = 0; v < sizeof narrow_texts / sizeof *narrow_texts; ++v) {
            wchar_t host[128], sdk[128];
            int hr = swprintf(host, 128, narrow_formats[f], narrow_texts[v]);
            int sr = orb_test_swprintf(sdk, 128, narrow_formats[f], narrow_texts[v]);
            assert(hr == sr && !wcscmp(host, sdk));
            ++comparisons;
        }
    }
    check_char(L"%c", L'Z');
    check_char(L"%5c", L'Z');
    check_char(L"%-3c", L'Z');
    check_char(L"%lc", L'Z');
    check_mixed(L"%d/%ls/%c", -7, L"mix", L'!');
    check_mixed(L"%+d|%10.3ls|%2lc", 9, L"abcdef", L'x');

    wchar_t host[128], sdk[128];
    assert(swprintf(host, 128, L"%d%%%ls", 5, L"tail") == orb_test_swprintf(sdk, 128, L"%d%%%ls", 5, L"tail"));
    assert(!wcscmp(host, sdk));

    int sdk_tail = -1;
    assert(orb_test_swprintf(sdk, 128, L"abc%n", &sdk_tail) == 3 && sdk_tail == 3);

    error_slot = 0;
    assert(swprintf(host, 128, L"%+090.4f|%.1E", 1.125, 2.5)
        == orb_test_swprintf(sdk, 128, L"%+090.4f|%.1E", 1.125, 2.5));
    assert(!wcscmp(host, sdk));
    assert(orb_test_swprintf(sdk, 128, L"%0100d", 1) == 100 && sdk[98] == L'0' && sdk[99] == L'1');
    assert(orb_test_swprintf(sdk, 4, L"%d", 12345) == -1 && !wcscmp(sdk, L"123"));

    stream_len = 0;
    assert(orb_test_fwprintf(orb_fake_stdout, L"%d/%ls", 12, L"wide") == 7);
    assert(stream_len == 7 && !memcmp(stream_bytes, "12/wide", 7));
    wchar_t formatted[32];
    const int length = swprintf(formatted, 32, L"%d/%ls", 12, L"wide");
    stream_len = 0;
    assert(orb_test_fwprintf(orb_fake_stdout, L"%ls", formatted) == length);
    assert(stream_len == (size_t)length && !memcmp(stream_bytes, "12/wide", stream_len));
    printf("C wide format: %u exact host comparisons plus truncation and errors\n", comparisons);
    return 0;
}

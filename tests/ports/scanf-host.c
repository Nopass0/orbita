/* Compare the SDK's sscanf subset with the host C library. */
#include <assert.h>
#include <errno.h>
#include <limits.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int orb_test_sscanf(const char *, const char *, ...);
int orb_test_vsscanf(const char *, const char *, va_list);

/* The SDK only passes its opaque stream pointer to these byte adapters.
 * Never resolve the fake console pointer through the host CRT. */
struct orb_c_file {
    const char *next;
    int pushed;
};
static struct orb_c_file console = {"", EOF};
struct orb_c_file *orb_scan_stdin = &console;

static int sdk_errno;
int *orb_errno_location(void) { return &sdk_errno; }

int orb_scan_fgetc(struct orb_c_file *stream) {
    if (stream->pushed != EOF) {
        const int result = stream->pushed;
        stream->pushed = EOF;
        return result;
    }
    if (*stream->next == '\0') return EOF;
    return (unsigned char)*stream->next++;
}

int orb_scan_ungetc(int byte, struct orb_c_file *stream) {
    if (byte == EOF || stream->pushed != EOF) return EOF;
    stream->pushed = (unsigned char)byte;
    return stream->pushed;
}

int orb_test_scanf(const char *, ...);
int orb_test_fscanf(struct orb_c_file *, const char *, ...);

static void check_stream_boundary(void) {
    struct orb_c_file input = {" 42 tail", EOF};
    int number = -1;
    char word[5] = {0};
    assert(orb_test_fscanf(&input, "%d %4s", &number, word) == 2);
    assert(number == 42 && strcmp(word, "tail") == 0);
    assert(orb_test_fscanf(&input, "%d", &number) == EOF && number == 42);

    console = (struct orb_c_file){"7!", EOF};
    assert(orb_test_scanf("%d", &number) == 1 && number == 7);
    assert(orb_scan_fgetc(&console) == '!');

    sdk_errno = 0;
    assert(orb_test_fscanf(NULL, "%d", &number) == EOF);
    assert(sdk_errno == EINVAL && number == 7);
}

static unsigned comparisons;

#ifdef TRACE_CASES
#define TRACE(input, format) fprintf(stderr, "%s | %s\n", (input), (format))
#else
#define TRACE(input, format) ((void)0)
#endif

static void check_int(const char *input, const char *format) {
    TRACE(input, format);
    int host = 0x1234567, sdk = 0x1234567;
    const int hr = sscanf(input, format, &host);
    const int sr = orb_test_sscanf(input, format, &sdk);
    if (!(hr == sr && host == sdk)) {
        fprintf(stderr, "int mismatch input=%s format=%s host=%d/%d sdk=%d/%d\n",
                input, format, hr, host, sr, sdk);
        abort();
    }
    ++comparisons;
}

static void check_uint(const char *input, const char *format) {
    TRACE(input, format);
    unsigned host = 0x89abcdefu, sdk = 0x89abcdefu;
    const int hr = sscanf(input, format, &host);
    const int sr = orb_test_sscanf(input, format, &sdk);
    if (!(hr == sr && host == sdk)) {
        fprintf(stderr, "uint mismatch input=%s format=%s host=%d/%u sdk=%d/%u\n",
                input, format, hr, host, sr, sdk);
        abort();
    }
    ++comparisons;
}

static void check_string(const char *input, const char *format) {
    TRACE(input, format);
    char host[64], sdk[64];
    memset(host, 0x5a, sizeof host);
    memset(sdk, 0x5a, sizeof sdk);
    const int hr = sscanf(input, format, host);
    const int sr = orb_test_sscanf(input, format, sdk);
    assert(hr == sr && !memcmp(host, sdk, sizeof host));
    ++comparisons;
}

static void check_char(const char *input, const char *format) {
    TRACE(input, format);
    char host[8], sdk[8];
    memset(host, 0x5a, sizeof host);
    memset(sdk, 0x5a, sizeof sdk);
    const int hr = sscanf(input, format, host);
    const int sr = orb_test_sscanf(input, format, sdk);
    if (!(hr == sr && !memcmp(host, sdk, sizeof host))) {
        fprintf(stderr, "char mismatch input=%s format=%s host=%d sdk=%d\n", input, format, hr, sr);
        abort();
    }
    ++comparisons;
}

static void check_tail(const char *input, const char *format) {
    TRACE(input, format);
    int host_value = 0, sdk_value = 0, host_tail = -1, sdk_tail = -1;
    const int hr = sscanf(input, format, &host_value, &host_tail);
    const int sr = orb_test_sscanf(input, format, &sdk_value, &sdk_tail);
    assert(hr == sr && host_value == sdk_value && host_tail == sdk_tail);
    ++comparisons;
}

static void check_string_tail(const char *input, const char *format) {
    TRACE(input, format);
    char host_text[64], sdk_text[64];
    int host_tail = -1, sdk_tail = -1;
    memset(host_text, 0x5a, sizeof host_text);
    memset(sdk_text, 0x5a, sizeof sdk_text);
    const int hr = sscanf(input, format, host_text, &host_tail);
    const int sr = orb_test_sscanf(input, format, sdk_text, &sdk_tail);
    assert(hr == sr && !memcmp(host_text, sdk_text, sizeof host_text) && host_tail == sdk_tail);
    ++comparisons;
}

static void check_mixed(const char *input, const char *format) {
    TRACE(input, format);
    int host_int = 0, sdk_int = 0;
    char host_text[64], sdk_text[64];
    memset(host_text, 0x5a, sizeof host_text);
    memset(sdk_text, 0x5a, sizeof sdk_text);
    const int hr = sscanf(input, format, &host_int, host_text);
    const int sr = orb_test_sscanf(input, format, &sdk_int, sdk_text);
    assert(hr == sr && host_int == sdk_int && !memcmp(host_text, sdk_text, sizeof host_text));
    ++comparisons;
}

int main(void) {
    static const char *const inputs[] = {
        "", " ", "42", "  -42x", "0x2a", "077", "abc", "12abc", "2147483648",
        "-2147483648", "+7", "999999999999999999999", "  123  word  Z",
        "word", "a b c", "12 456", "  +0x1f rest", "1 2 3", "   ", "\t\n 8",
        "0x10g", "-0", "00123", "  hello,world 42", "abc123", "   7",
    };
    static const char *const int_formats[] = {"%d", "%i", "%3d", "%*d %d"};
    static const char *const uint_formats[] = {"%u", "%x", "%X", "%o", "%5u", "%*u %u"};
    static const char *const text_formats[] = {"%s", "%3s", "%[a-z]", "%[^,]", "%*s %s", "%[0-9]"};
    for (size_t i = 0; i < sizeof inputs / sizeof *inputs; ++i) {
        for (size_t k = 0; k < sizeof int_formats / sizeof *int_formats; ++k) check_int(inputs[i], int_formats[k]);
        for (size_t k = 0; k < sizeof uint_formats / sizeof *uint_formats; ++k) check_uint(inputs[i], uint_formats[k]);
        for (size_t k = 0; k < sizeof text_formats / sizeof *text_formats; ++k) check_string(inputs[i], text_formats[k]);
        check_char(inputs[i], "%c");
        if (strlen(inputs[i]) >= 3) check_char(inputs[i], "%3c");
        check_tail(inputs[i], "%d%n");
        check_string_tail(inputs[i], "%s%n");
        check_mixed(inputs[i], "%d %s");
        check_mixed(inputs[i], "%i,%s");
    }
    {
        int host = 0, sdk = 0;
        assert(sscanf("", "%d", &host) == EOF && orb_test_sscanf("", "%d", &sdk) == EOF);
        assert(sscanf("abc", "%d", &host) == 0 && orb_test_sscanf("abc", "%d", &sdk) == 0);
        assert(sscanf("12", "%d %d", &host, &sdk) == 1 && orb_test_sscanf("12", "%d %d", &sdk, &host) == 1);
    }
    {
        short host_short = 0, sdk_short = 0;
        long host_long = 0, sdk_long = 0;
        long long host_llong = 0, sdk_llong = 0;
        assert(sscanf("-7 9000000000 -9000000000", "%hd %ld %lld", &host_short, &host_long, &host_llong) == 3);
        assert(orb_test_sscanf("-7 9000000000 -9000000000", "%hd %ld %lld", &sdk_short, &sdk_long, &sdk_llong) == 3);
        assert(host_short == sdk_short && host_long == sdk_long && host_llong == sdk_llong);
    }
    {
        const char input[] = " 42 rest";
        int value = 0;
        assert(orb_test_sscanf(input, "%d", &value) == 1 && value == 42);
        assert(orb_test_sscanf(input + 3, "%s", (char[8]){0}) == 1);
    }
    {
        float hf = 0, sf = 0;
        double hd = 0, sd = 0;
        assert(sscanf("1.5 -2.25e3", "%f %lf", &hf, &hd) == 2);
        assert(orb_test_sscanf("1.5 -2.25e3", "%f %lf", &sf, &sd) == 2);
        assert(hf == sf && hd == sd);
    }
    {
        double hd = 0, sd = 0;
        int ht = -1, st = -1;
        assert(sscanf(" -1.25e2tail", "%lf%n", &hd, &ht) == 1);
        assert(orb_test_sscanf(" -1.25e2tail", "%lf%n", &sd, &st) == 1);
        assert(hd == sd && ht == st);
    }
    check_stream_boundary();
    printf("C scanf subset: %u exact host comparisons plus failure returns\n", comparisons);
    return 0;
}

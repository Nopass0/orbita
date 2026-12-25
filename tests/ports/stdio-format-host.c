#include <assert.h>
#include <errno.h>
#include <inttypes.h>
#include <limits.h>
#include <stddef.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>
#include <math.h>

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

static int orb_error;
int *orb_errno_location(void) { return &orb_error; }
int orb_test_snprintf(char *, size_t, const char *, ...);
int orb_test_vsnprintf(char *, size_t, const char *, va_list);

static unsigned count;
static void compare(size_t size, const char *format, ...) {
    char model[112], actual[112], second[112];
    assert(size <= sizeof actual && format != NULL);
    memset(model, 0x59, sizeof model);
    memset(actual, 0x59, sizeof actual);
    memset(second, 0x59, sizeof second);
    va_list source, host;
    va_start(source, format);
    va_copy(host, source);
    int expected = vsnprintf(size ? model : NULL, size, format, host);
    va_end(host);
    orb_error = EDOM;
    const int output = orb_test_vsnprintf(size ? actual : NULL, size, format, source);
    const int replay = orb_test_vsnprintf(size ? second : NULL, size, format, source);
    va_end(source);
    if (expected != output || output != replay || orb_error != EDOM ||
        memcmp(model, actual, sizeof model) || memcmp(model, second, sizeof model)) {
        fprintf(stderr, "mismatch for %s capacity %zu: %d / %d / %d\n",
                format, size, expected, output, replay);
        assert(0);
    }
    ++count;
}

int main(void) {
    const char *sign[] = {"%*d", "%+*.*d", "% *.*i", "%0*d", "%-0*.*d"};
    const char *bases[] = {"%*u", "%#*.*x", "%#*.*X", "%#0*x", "%#*.*o"};
    const int ints[] = {INT_MIN, -42, -1, 0, 1, 12345, INT_MAX};
    const unsigned uints[] = {0u, 1u, 8u, 255u, UINT_MAX};
    for (size_t n = 0; n <= 23; ++n) {
        for (int w = -12; w <= 12; w += 4) {
            for (int p = -2; p <= 9; p += 2) {
                for (size_t i = 0; i < sizeof ints / sizeof *ints; ++i) {
                    for (size_t k = 0; k < 5; ++k) {
                        if (k == 0 || k == 3) compare(n, sign[k], w, ints[i]);
                        else compare(n, sign[k], w, p, ints[i]);
                    }
                }
                for (size_t i = 0; i < sizeof uints / sizeof *uints; ++i) {
                    for (size_t k = 0; k < 5; ++k) {
                        if (k == 0 || k == 3) compare(n, bases[k], w, uints[i]);
                        else compare(n, bases[k], w, p, uints[i]);
                    }
                }
                compare(n, "|%-*.*s|%*c|%%", w, p, "abcdef", w, 0);
            }
        }
        compare(n, "%ld|%lld|%ju|%zu", LONG_MIN, LLONG_MAX, UINTMAX_MAX, (size_t)5432);
        compare(n, "%zd|%#llX|%#.0o|%#.0x", (ptrdiff_t)-123, ULLONG_MAX, 0u, 0u);
        compare(n, "%.3s", (const char[3]){'a','b','c'}); /* No NUL within the bound. */
        static const double floating[] = {
            0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 1.5, 2.5, -2.5, 0.1,
            123.456, 1e-7, 1e20, 1e300, 5e-324, 1.7976931348623157e308,
            0.000123456789, 999999.9999995, 9.999999999999999e-5, 1.0 / 3.0,
        };
        for (size_t i = 0; i < sizeof floating / sizeof *floating; ++i) {
            const double d = floating[i];
            compare(n, "%f", d);
            compare(n, "%e", d);
            compare(n, "%g", d);
            compare(n, "%.0f", d);
            compare(n, "%.3f", d);
            compare(n, "%.10e", d);
            compare(n, "%.3g", d);
            if (d == 999999.9999995) {
                /* The carry selects the e form and # retains all six
                 * significant digits (C11 7.21.6.1); some host CRTs
                 * suppress the zeros when the exponent first rolls over. */
                const char text[] = "1.00000e+06";
                char actual[24], expected[24];
                memset(actual, 0x59, sizeof actual);
                memset(expected, 0x59, sizeof expected);
                if (n != 0) {
                    const size_t copied = n <= sizeof text ? n - 1 : sizeof text - 1;
                    memcpy(expected, text, copied);
                    expected[copied] = '\0';
                }
                orb_error = EDOM;
                assert(orb_test_snprintf(n ? actual : NULL, n, "%#g", d) == (int)sizeof text - 1);
                assert(orb_error == EDOM && !memcmp(expected, actual, sizeof expected));
                ++count;
            } else {
                compare(n, "%#g", d);
            }
            compare(n, "%+010.2f", d);
            compare(n, "%-12.4e", d);
            compare(n, "%.17g", d);
        }
    }
    char buf[5];
    int sentinel = 92;
    assert(orb_test_snprintf(buf, sizeof buf, "prefix%n", &sentinel) == 6 &&
           sentinel == 6 && !strcmp(buf, "pref"));
    assert(orb_test_snprintf(buf, sizeof buf, "%p", (void *)0) == 3 && !strcmp(buf, "0x0"));
    signed char tiny = 7;
    assert(orb_test_snprintf(NULL, 0, "%128d%hhn", 0, &tiny) == -1 &&
           tiny == 7 && orb_error == ERANGE);
    short h; long l; long long ll; intmax_t j; ptrdiff_t t, z;
    assert(orb_test_snprintf(NULL, 0, "x%hhn%hn%ln%lln%jn%tn%zn",
                             &tiny, &h, &l, &ll, &j, &t, &z) == 1);
    assert(tiny == 1 && h == 1 && l == 1 && ll == 1 && j == 1 && t == 1 && z == 1);
    assert(orb_test_snprintf(buf, sizeof buf, "bad%") == -1 && orb_error == EINVAL);
    assert(orb_test_snprintf(buf, sizeof buf, "%2147483648d", 0) == -1 && orb_error == ERANGE);
    assert(orb_test_snprintf(buf, sizeof buf, "%*d", INT_MIN, 1) == -1 && orb_error == ERANGE);
    assert(orb_test_snprintf(buf, sizeof buf, "%*d!", INT_MAX, 1) == -1 && orb_error == ERANGE);
    assert(orb_test_snprintf(buf, sizeof buf, "%*d", INT_MAX, 1) == INT_MAX && !strcmp(buf, "    "));
    assert(orb_test_snprintf(NULL, 1, "%d", 1) == -1 && orb_error == EINVAL);
    char wide[128];
    assert(orb_test_snprintf(wide, sizeof wide, "%.2Lf", 1.5L) == 4 &&
           !strcmp(wide, "1.50"));
    assert(orb_test_snprintf(wide, sizeof wide, "%.3Le", -0.125L) == 10 &&
           !strcmp(wide, "-1.250e-01"));
    assert(orb_test_snprintf(wide, sizeof wide, "%.5Lg", 1.25L) == 4 &&
           !strcmp(wide, "1.25"));
    printf("C stdio format: %u exact host comparisons plus bounds and error checks\n", count);
    return 0;
}

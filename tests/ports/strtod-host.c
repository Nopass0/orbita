/* Compare the SDK floating-point string conversions with the host C library.
 * Build with sdk/c/strtod.c compiled under -Dstrtod=orb_test_strtod (and the
 * same for strtof, strtold and atof) so the host libc keeps its own symbols. */
#include <assert.h>
#include <errno.h>
#include <float.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

double orb_test_wcstod(const wchar_t *, wchar_t **);
float orb_test_wcstof(const wchar_t *, wchar_t **);
long double orb_test_wcstold(const wchar_t *, wchar_t **);

double orb_test_strtod(const char *, char **);
float orb_test_strtof(const char *, char **);
long double orb_test_strtold(const char *, char **);
double orb_test_atof(const char *);

/* sdk/c/include/errno.h owns the SDK error numbering. */
#define SDK_ERANGE 34
#define SDK_EINVAL 22

static int sdk_errno;
int *orb_errno_location(void) { return &sdk_errno; }

static uint64_t double_bits(double value) {
    uint64_t bits;
    memcpy(&bits, &value, sizeof bits);
    return bits;
}

static uint32_t float_bits(float value) {
    uint32_t bits;
    memcpy(&bits, &value, sizeof bits);
    return bits;
}

static int comparisons;

#define REPORT(kind, input, host, sdk)                                              \
    fprintf(stderr, "%s mismatch for \"%s\": host %016llx sdk %016llx\n", kind,      \
            input, (unsigned long long)(host), (unsigned long long)(sdk))

/* Numeric bits and consumed input are compared with the host. The SDK's
 * documented range status depends on the rounded result; some libcs can
 * signal underflow even when rounding lands on the smallest normal value. */
static void check_range(int sdk_error, int host_error, int classification) {
    const int range = classification == FP_SUBNORMAL
        || ((classification == FP_ZERO || classification == FP_INFINITE) && host_error == ERANGE);
    assert(sdk_error == (range ? SDK_ERANGE : 0));
}

static void compare_double(const char *input) {
    char *host_end = NULL;
    char *sdk_end = NULL;
    errno = 0;
    sdk_errno = 0;
    double host = strtod(input, &host_end);
    const int host_error = errno;
    double sdk = orb_test_strtod(input, &sdk_end);
    const int sdk_error = sdk_errno;
    if (double_bits(sdk) != double_bits(host)) {
        REPORT("strtod value", input, double_bits(host), double_bits(sdk));
        assert(0);
    }
    if (sdk_end - input != host_end - input) {
        fprintf(stderr, "strtod end mismatch for \"%s\": host %d sdk %d\n", input,
                (int)(host_end - input), (int)(sdk_end - input));
        assert(0);
    }
    check_range(sdk_error, host_error, fpclassify(host));
    ++comparisons;
}

static void compare_float(const char *input) {
    char *host_end = NULL;
    char *sdk_end = NULL;
    errno = 0;
    sdk_errno = 0;
    float host = strtof(input, &host_end);
    const int host_error = errno;
    float sdk = orb_test_strtof(input, &sdk_end);
    const int sdk_error = sdk_errno;
    assert(float_bits(sdk) == float_bits(host));
    assert(sdk_end - input == host_end - input);
    check_range(sdk_error, host_error, fpclassify(host));
    ++comparisons;
}

static void compare_long_double(const char *input) {
    /* Beyond the documented significant-digit cap, binary80 correct rounding
     * is not guaranteed; the host may need more digits to decide a midpoint. */
    if (strlen(input) > 1200)
        return;
    char *host_end = NULL;
    char *sdk_end = NULL;
    errno = 0;
    sdk_errno = 0;
    long double host = strtold(input, &host_end);
    const int host_error = errno;
    long double sdk = orb_test_strtold(input, &sdk_end);
    const int sdk_error = sdk_errno;
    /* Padding bytes of an x87 long double make memcmp unreliable. */
    assert(sdk == host);
    if (host == 0.0L)
        assert(signbit(sdk) == signbit(host));
    assert(sdk_end - input == host_end - input);
    check_range(sdk_error, host_error, fpclassify(host));
    ++comparisons;
}

static void compare_atof(const char *input) {
    assert(double_bits(orb_test_atof(input)) == double_bits(atof(input)));
    ++comparisons;
}

static void compare_all(const char *input) {
    compare_double(input);
    compare_float(input);
    compare_long_double(input);
    compare_atof(input);
}

static void compare_long_runs(void) {
    char buffer[4096];

    /* 2000 significant digits: exercises the significant-digit cap. The
     * value overflows binary64/binary32; binary80 comparisons are skipped
     * by the length guard in compare_long_double. */
    int length = 0;
    for (int i = 0; i < 200; ++i) {
        memcpy(buffer + length, "1234567890", 10);
        length += 10;
    }
    buffer[length] = '\0';
    compare_all(buffer);

    /* The same mantissa with a decimal exponent keeps it in range. */
    memcpy(buffer + length, "e-1800", 6);
    buffer[length + 6] = '\0';
    compare_double(buffer);
    compare_float(buffer);

    /* Exactly one half-ulp tie for binary64: 2^53 + 1 rounds to even. */
    compare_all("9007199254740993");

    /* 750 zeros then a one: underflows to zero. */
    length = 0;
    buffer[length++] = '0';
    buffer[length++] = '.';
    for (int i = 0; i < 750; ++i)
        buffer[length++] = '0';
    buffer[length++] = '1';
    buffer[length] = '\0';
    compare_all(buffer);

    /* A 1000-digit tail after a double-representable prefix. */
    length = 0;
    memcpy(buffer + length, "1.00000000000000011102230246251565404236316680908203125", 54);
    length += 54;
    for (int i = 0; i < 1000; ++i)
        buffer[length++] = '0';
    buffer[length] = '\0';
    compare_all(buffer);
}

static void check_contract(void) {
    char *end = (char *)"unchanged";
    sdk_errno = 0;
    assert(orb_test_strtod(NULL, &end) == 0.0);
    assert(end == NULL);
    assert(sdk_errno == SDK_EINVAL);
    sdk_errno = 0;
    assert(orb_test_strtod(NULL, NULL) == 0.0);
    assert(sdk_errno == SDK_EINVAL);
    sdk_errno = 0;
    assert(orb_test_atof(NULL) == 0.0);
    assert(sdk_errno == SDK_EINVAL);

    sdk_errno = EDOM;
    assert(orb_test_strtod("1.5", NULL) == 1.5);
    assert(sdk_errno == EDOM);
    sdk_errno = EDOM;
    assert(orb_test_strtof("1.5", NULL) == 1.5f);
    assert(sdk_errno == EDOM);
    sdk_errno = EDOM;
    assert(orb_test_strtold("1.5", NULL) == 1.5L);
    assert(sdk_errno == EDOM);

    const char *none = " \t+x";
    assert(orb_test_strtod(none, &end) == 0.0);
    assert(end == none);

    sdk_errno = 0;
    assert(orb_test_strtod("1e9999", NULL) == HUGE_VAL);
    assert(sdk_errno == SDK_ERANGE);
    sdk_errno = 0;
    assert(orb_test_strtod("-1e9999", NULL) == -HUGE_VAL);
    assert(sdk_errno == SDK_ERANGE);
    sdk_errno = 0;
    double tiny = orb_test_strtod("1e-9999", NULL);
    assert(tiny == 0.0 && !signbit(tiny));
    assert(sdk_errno == SDK_ERANGE);
    sdk_errno = 0;
    double negative_tiny = orb_test_strtod("-1e-9999", NULL);
    assert(negative_tiny == 0.0 && signbit(negative_tiny));
    assert(sdk_errno == SDK_ERANGE);

    /* Two inputs on either side of the rounded normal boundary. */
    sdk_errno = 0;
    assert(double_bits(orb_test_strtod("2.2250738585072011e-308", NULL))
        == UINT64_C(0x000fffffffffffff) && sdk_errno == SDK_ERANGE);
    sdk_errno = 0;
    assert(double_bits(orb_test_strtod("2.2250738585072012e-308", NULL))
        == UINT64_C(0x0010000000000000) && sdk_errno == 0);

    /* Subnormal results report ERANGE, as the host C library does. */
    sdk_errno = 0;
    assert(orb_test_strtod("1e-320", NULL) > 0.0);
    assert(sdk_errno == SDK_ERANGE);
}

int main(void) {
    static const char *const inputs[] = {
        "", " ", "   \t\r\n", "abc", "  -12.75xyz", "x1.5", "+ 1.5",
        "+", "-", ".", "-.", "e5", "1e 3",
        "0", "-0", "+0", "0.0", "-0.0", "000", "-000.000",
        "1", "1.", ".5", "5.", "1.5", "-1.5", "+1.5", "-.5", "+.25", "-.0",
        "1e3", "1E3", "1e+3", "1e-3", "1.e2", ".5e2", "1e", "1e+", "1e-",
        ".e3", "0.e1", "1e+0003", "1e-0003", "1e00000000000000000000000003",
        "1e9999", "-1e9999", "1e-9999", "-1e-9999",
        "1e308", "1e309", "-1e309", "1e-308", "1e-323", "5e-324", "4.9e-324",
        "1e4932", "1e4933", "1e-4950", "1e-4951",
        "2.2250738585072011e-308", "2.2250738585072012e-308",
        "1.7976931348623157e308", "1.7976931348623159e308",
        "9007199254740993", "9007199254740995", "4503599627370497",
        "0.1", "0.2", "0.3", "1.0000000000000002", "1.0000000000000001",
        "1234567890123456789012345678901234567890",
        "  +123.456e-7  tail",
        "3.14159265358979323846264338327950288419716939937510582097494459230781640628620899862803482534211706798214808651328230664709384460955058223172535940812848111745028410270193852110555964462294895493038196",
        "0.00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001",
        "0x1p3", "0X1P-2", "0x1.8p1", "0x.8p1", "0x.8", "0x1.", "0x1.8", "0x1p", "0x1p+", "0x1p-",
        "0x1.8p", "0x0p999999",
        "0x", "0x.", "0x.p1", "0xg", "0x1g", "0x1.8p1x",
        "0x1p-1074", "0x1p-1075", "0x1.8p-1074", "0x1p1024",
        "0x1p-16445", "0x1p-16446",
        "0x1.fffffffffffffp1023", "0x1.fffffffffffff8p0",
        "0x1.fffffffffffff7ffffffp0", "0x123456789abcdef0123456789abcdef0p-64",
        "0x1.0000000000000000000000000000000000000000000000000001p0",
    };
    for (size_t i = 0; i < sizeof inputs / sizeof *inputs; ++i)
        compare_all(inputs[i]);
    static const wchar_t *const wide[] = { L"  -.25e2!", L"0x1.123456789abcdefp+2",
        L"1e-5000", L"123\u0139", L"\u0131", L"inFiniTy?", L"-nAn(foo_1)", L"NAN(a!", L"+.x" };
    for (size_t i = 0; i < sizeof wide / sizeof *wide; ++i) {
        wchar_t *host, *sdk;
        long double a = wcstold(wide[i], &host), b = orb_test_wcstold(wide[i], &sdk);
        assert(host == sdk && (a == b || (isnan(a) && isnan(b))));
        double c = wcstod(wide[i], &host), d = orb_test_wcstod(wide[i], &sdk);
        assert(host == sdk && (c == d || (isnan(c) && isnan(d))));
        float e = wcstof(wide[i], &host), f = orb_test_wcstof(wide[i], &sdk);
        assert(host == sdk && (e == f || (isnan(e) && isnan(f))));
    }
    compare_long_runs();
    check_contract();
    printf("C strtod: %d host comparisons plus contract checks\n", comparisons);
    return 0;
}

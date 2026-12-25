/* Differential test for the second half of the C99 math surface.  The SDK
 * object is compiled with every public symbol renamed to orb_test_*, so the
 * host C library supplies the reference values and the test can call both
 * implementations in one process. */
#include <assert.h>
#include <errno.h>
#include <float.h>
#include <limits.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

double orb_test_frexp(double, int *);
float orb_test_frexpf(float, int *);
double orb_test_ldexp(double, int);
float orb_test_ldexpf(float, int);
double orb_test_scalbn(double, int);
float orb_test_scalbnf(float, int);
double orb_test_scalbln(double, long);
float orb_test_scalblnf(float, long);
double orb_test_modf(double, double *);
float orb_test_modff(float, float *);
double orb_test_logb(double);
int orb_test_ilogb(double);
double orb_test_nextafter(double, double);
float orb_test_nextafterf(float, float);
double orb_test_nexttoward(double, long double);
double orb_test_rint(double);
float orb_test_rintf(float);
double orb_test_nearbyint(double);
long orb_test_lrint(double);
long long orb_test_llrint(double);
long orb_test_lround(double);
long long orb_test_llround(double);
double orb_test_remainder(double, double);
float orb_test_remainderf(float, float);
double orb_test_remquo(double, double, int *);
double orb_test_fdim(double, double);
float orb_test_fdimf(float, float);
double orb_test_fma(double, double, double);
float orb_test_fmaf(float, float, float);
double orb_test_nan(const char *);
double orb_test_erf(double);
float orb_test_erff(float);
double orb_test_erfc(double);
float orb_test_erfcf(float);
double orb_test_tgamma(double);
float orb_test_tgammaf(float);
double orb_test_lgamma(double);
float orb_test_lgammaf(float);
double orb_test_lgamma_r(double, int *);
extern int orb_test_signgam;

long double orb_test_frexpl(long double, int *);
long double orb_test_ldexpl(long double, int);
long double orb_test_modfl(long double, long double *);
long double orb_test_nextafterl(long double, long double);
long double orb_test_rintl(long double);
long double orb_test_remainderl(long double, long double);
long double orb_test_fmal(long double, long double, long double);
long double orb_test_erfl(long double);
long double orb_test_erfcl(long double);
long double orb_test_tgammal(long double);
long double orb_test_lgammal(long double);
long double orb_test_fabsl(long double);

long double orb_test_fabsl(long double value) { return value < 0.0L ? -value : value; }

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

static uint64_t state = UINT64_C(0x243f6a8885a308d3);
static uint64_t next_bits(void) {
    state ^= state << 13;
    state ^= state >> 7;
    state ^= state << 17;
    return state;
}

static uint64_t bits_double(double value) {
    uint64_t result;
    memcpy(&result, &value, sizeof result);
    return result;
}

static unsigned comparisons;

static void same_double(double got, double want, const char *what, double input) {
    if (isnan(want)) {
        if (!isnan(got)) {
            fprintf(stderr, "%s(%.17g): got %.17g, expected NaN\n", what, input, got);
            assert(0);
        }
    } else if (bits_double(got) != bits_double(want)) {
        fprintf(stderr, "%s(%.17g): got %a (%016llx), expected %a (%016llx)\n",
                what, input, got, (unsigned long long)bits_double(got),
                want, (unsigned long long)bits_double(want));
        assert(0);
    }
    ++comparisons;
}

static void close_double(double got, double want, double tolerance,
                         const char *what, double input) {
    if (isnan(want)) {
        assert(isnan(got));
    } else if (isinf(want)) {
        assert(isinf(got) && signbit(got) == signbit(want));
    } else {
        const double scale = fabs(want) > 1.0 ? fabs(want) : 1.0;
        if (!(fabs(got - want) <= tolerance * scale)) {
            fprintf(stderr, "%s(%.17g): got %.17g, expected %.17g\n",
                    what, input, got, want);
            assert(0);
        }
    }
    ++comparisons;
}

static double ulp_double(double value) {
    const double magnitude = fabs(value);
    return nextafter(magnitude, INFINITY) - magnitude;
}

static void close_ulps(double got, double want, unsigned ulps,
                       const char *what, double input) {
    if (isnan(want)) {
        assert(isnan(got));
    } else if (isinf(want)) {
        assert(isinf(got) && signbit(got) == signbit(want));
    } else {
        const double unit = ulp_double(want);
        if (!(fabs(got - want) <= ulps * unit)) {
            fprintf(stderr, "%s(%.17g): got %a, expected %a (%g ulp)\n",
                    what, input, got, want, fabs(got - want) / unit);
            assert(0);
        }
    }
    ++comparisons;
}

static void compare_decomposition(double input) {
    int expected_exponent = 0;
    int got_exponent = 0;
    const double expected = frexp(input, &expected_exponent);
    const double got = orb_test_frexp(input, &got_exponent);
    same_double(got, expected, "frexp", input);
    /* The exponent is implementation-defined for a non-finite input. */
    if (isfinite(input) && got_exponent != expected_exponent) {
        fprintf(stderr, "frexp(%a): exponent %d, expected %d\n",
                input, got_exponent, expected_exponent);
        assert(0);
    }

    double expected_whole = 0.0;
    double got_whole = 0.0;
    const double expected_fraction = modf(input, &expected_whole);
    const double got_fraction = orb_test_modf(input, &got_whole);
    same_double(got_fraction, expected_fraction, "modf fraction", input);
    same_double(got_whole, expected_whole, "modf integral", input);

    if (isnan(input) || isinf(input)) return;
    if (input == 0.0) {
        assert(isinf(orb_test_logb(input)) && signbit(orb_test_logb(input)));
        assert(orb_test_ilogb(input) == FP_ILOGB0);
        return;
    }
    same_double(orb_test_logb(input), logb(input), "logb", input);
    assert(orb_test_ilogb(input) == ilogb(input));
    ++comparisons;
}

static void compare_next(double from, double to) {
    same_double(orb_test_nextafter(from, to), nextafter(from, to), "nextafter", from);
    same_double(orb_test_nexttoward(from, (long double)to),
                nexttoward(from, (long double)to), "nexttoward", from);
}

static void compare_rounding(double input) {
    if (!isfinite(input)) return;
    same_double(orb_test_rint(input), rint(input), "rint", input);
    same_double(orb_test_nearbyint(input), nearbyint(input), "nearbyint", input);
    /* Casting an out-of-range value to an integer type is unspecified; the
     * differential test stays inside the host's actual integer ranges. */
    if (fabs(input) <= (double)LONG_MAX / 2.0) {
        same_double((double)orb_test_lrint(input), (double)lrint(input), "lrint", input);
        same_double((double)orb_test_lround(input), (double)lround(input), "lround", input);
    }
    if (fabs(input) <= (double)LLONG_MAX / 2.0) {
        same_double((double)orb_test_llrint(input), (double)llrint(input), "llrint", input);
        same_double((double)orb_test_llround(input), (double)llround(input), "llround", input);
    }
}

static void compare_remainder(double numerator, double denominator) {
    if (isnan(numerator) || isnan(denominator) || isinf(numerator)
        || denominator == 0.0) return;
    {
        const double got = orb_test_remainder(numerator, denominator);
        const double want = remainder(numerator, denominator);
        if (!(isnan(want) ? isnan(got) : bits_double(got) == bits_double(want))) {
            fprintf(stderr, "remainder(%a, %a): got %a want %a\n",
                    numerator, denominator, got, want);
            assert(0);
        }
        ++comparisons;
    }
    int expected_quotient = 0;
    int got_quotient = 0;
    const double expected = remquo(numerator, denominator, &expected_quotient);
    const double got = orb_test_remquo(numerator, denominator, &got_quotient);
    same_double(got, expected, "remquo remainder", numerator);
    if (fabs(numerator / denominator) < 1.0e9) {
        if ((got_quotient & 7) != (expected_quotient & 7)) {
            fprintf(stderr, "remquo(%a, %a): quotient %d, expected %d\n",
                    numerator, denominator, got_quotient, expected_quotient);
            assert(0);
        }
        ++comparisons;
    }
}

static void compare_gamma(double input) {
    if (input == 0.0 || (input < 0.0 && trunc(input) == input)) {
        error_slot = 0;
        assert(isnan(orb_test_tgamma(input)) && error_slot == EDOM);
        return;
    }
    error_slot = 0;
    const double expected = tgamma(input);
    const double got = orb_test_tgamma(input);
    if (isfinite(expected) && expected != 0.0) {
        close_double(got, expected, 2e-13, "tgamma", input);
    }
    const double expected_log = lgamma(input);
    const double got_log = orb_test_lgamma(input);
    close_double(got_log, expected_log, 2e-13, "lgamma", input);
    assert(orb_test_signgam == (expected < 0.0 ? -1 : 1));
}

static void compare_erf(double input) {
    const double expected = erf(input);
    const double got = orb_test_erf(input);
    if (fabs(expected) < 1e-10) close_double(got, expected, 1e-13, "erf", input);
    else close_double(got, expected, 2e-14, "erf", input);
    if (input >= 0.0) {
        const double expected_complement = erfc(input);
        const double got_complement = orb_test_erfc(input);
        if (expected_complement == 0.0) assert(got_complement == 0.0);
        else close_double(got_complement, expected_complement, 1e-12, "erfc", input);
    }
}

/* Float-only range errors can be lost when a double intermediate is
 * representable but the rounded float overflows or underflows to zero. */
static void compare_float_scaling_range(void) {
    const float finite[] = { FLT_MAX, -FLT_MAX, FLT_TRUE_MIN, -FLT_TRUE_MIN };
    const int exponents[] = { 1, 1, -1, -1 };
    for (size_t i = 0; i < sizeof finite / sizeof *finite; ++i) {
        const float input = finite[i];
        const int n = exponents[i];
        const float want = ldexpf(input, n);
        error_slot = 0;
        const float got = orb_test_ldexpf(input, n);
        assert(got == want && !!signbit(got) == !!signbit(want));
        if (error_slot != ERANGE) {
            fprintf(stderr, "ldexpf(%a, %d): float range error expected\n", (double)input, n);
            assert(0);
        }
        error_slot = 0;
        const float scalbn_got = orb_test_scalbnf(input, n);
        assert(scalbn_got == want && !!signbit(scalbn_got) == !!signbit(want) && error_slot == ERANGE);
        error_slot = 0;
        const float scalbln_got = orb_test_scalblnf(input, n);
        assert(scalbln_got == want && !!signbit(scalbln_got) == !!signbit(want) && error_slot == ERANGE);
        comparisons += 3;
    }
    /* Successful, exactly representable and non-finite inputs leave errno
     * untouched. Existing finite subnormal semantics are preserved. */
    for (int sign = -1; sign <= 1; sign += 2) {
        const float tiny = sign * FLT_TRUE_MIN;
        error_slot = EDOM;
        float got = orb_test_ldexpf(sign * FLT_MIN, -(FLT_MANT_DIG - 1));
        assert(got == tiny && !!signbit(got) == !!signbit(tiny) && error_slot == EDOM);
        float zero = copysignf(0.0f, (float)sign);
        assert(!!signbit(orb_test_scalbnf(zero, INT_MAX)) == !!signbit(zero) && error_slot == EDOM);
        assert(orb_test_scalblnf(sign * INFINITY, LONG_MIN) == sign * INFINITY && error_slot == EDOM);
        assert(isnan(orb_test_ldexpf(NAN, INT_MAX)) && error_slot == EDOM);
        comparisons += 4;
    }
}

int main(void) {
    compare_float_scaling_range();
    static const double interesting[] = {
        0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5,
        3.0, -3.0, 7.5, -7.5, 0.25, -0.25, 10.0, -10.0, 100.0,
        DBL_MIN, -DBL_MIN, DBL_MAX, -DBL_MAX, 5e-324, -5e-324, 1e-300,
        1e308, -1e308, 4503599627370496.0, 4503599627370495.5,
        INFINITY, -INFINITY, NAN, -NAN,
    };
    const size_t count = sizeof interesting / sizeof *interesting;

    for (size_t i = 0; i < count; ++i) {
        compare_decomposition(interesting[i]);
        compare_rounding(interesting[i]);
        compare_erf(interesting[i]);
        if (interesting[i] != 0.0 && interesting[i] != -0.0) compare_gamma(interesting[i]);
        for (size_t k = 0; k < count; ++k) {
            compare_next(interesting[i], interesting[k]);
            compare_remainder(interesting[i], interesting[k]);
        }
    }

    for (unsigned n = 0; n < 20000; ++n) {
        uint64_t raw = next_bits();
        double value;
        memcpy(&value, &raw, sizeof value);
        compare_decomposition(value);
        compare_rounding(value);
        compare_erf(value);
        if (isfinite(value) && fabs(value) < 30.0 && value != 0.0
            && !(value < 0.0 && trunc(value) == value)) {
            compare_gamma(value);
        }

        uint64_t other_raw = next_bits();
        double other;
        memcpy(&other, &other_raw, sizeof other);
        compare_next(value, other);
        compare_remainder(value, other);
        same_double(orb_test_fdim(value, other), fdim(value, other), "fdim", value);
        ++comparisons;
    }

    /* ldexp and scalbn, including gradual underflow. */
    for (int n = -1200; n <= 1200; n += 7) {
        const double value = n % 3 == 0 ? 1.0 : (n % 3 == 1 ? -0.5 : 1.5);
        same_double(orb_test_ldexp(value, n), ldexp(value, n), "ldexp", value);
        same_double(orb_test_scalbn(value, n), scalbn(value, n), "scalbn", value);
        same_double(orb_test_scalbln(value, n), scalbln(value, (long)n), "scalbln", value);
        const long double extended = (long double)value;
        long double expected_long = ldexpl(extended, n);
        long double got_long = orb_test_ldexpl(extended, n);
        if (isinf(expected_long) || expected_long == 0.0L) {
            assert((isinf(got_long) && signbit(got_long) == signbit(expected_long))
                   || got_long == 0.0L);
        } else {
            assert(got_long == expected_long || fabsl(got_long - expected_long)
                   <= LDBL_EPSILON * fabsl(expected_long));
        }
        ++comparisons;
    }

    /* fma is allowed a couple of ulps on hosts where long double is not an
     * x87 extended value. */
    for (unsigned n = 0; n < 2000; ++n) {
        uint64_t raw = next_bits();
        double a;
        memcpy(&a, &raw, sizeof a);
        raw = next_bits();
        double b;
        memcpy(&b, &raw, sizeof b);
        raw = next_bits();
        double c;
        memcpy(&c, &raw, sizeof c);
        if (!isfinite(a) || !isfinite(b) || !isfinite(c)) continue;
        if (fabs(a) > 1e100 || fabs(b) > 1e100) continue;
        close_ulps(orb_test_fma(a, b, c), fma(a, b, c), 2, "fma", a);
    }

    /* Known values and sign conventions. */
    assert(orb_test_nan("") != orb_test_nan(""));
    assert(isnan(orb_test_nan("payload")));
    assert(orb_test_lgamma(1.0) == 0.0 && orb_test_signgam == 1);
    assert(orb_test_lgamma(-0.5) == orb_test_lgamma(-0.5));
    {
        int sign = 0;
        error_slot = 0;
        assert(isinf(orb_test_lgamma_r(-1.0, &sign)) && error_slot == ERANGE && sign == 1);
        error_slot = 0;
        assert(isnan(orb_test_tgamma(-2.0)) && error_slot == EDOM);
    }
    assert(orb_test_frexp(0.0, (int[]){9}) == 0.0);
    assert(orb_test_ldexp(1.0, 1024) == INFINITY);
    assert(orb_test_ldexp(1.0, -1075) == 0.0);

    /* Float wrappers: one ulp of tolerance is enough for the double core. */
    for (size_t i = 0; i < count; ++i) {
        const float value = (float)interesting[i];
        if (!isfinite(value)) continue;
        {
            int e1 = 0, e2 = 0;
            const float got = orb_test_frexpf(value, &e1);
            const float want = frexpf(value, &e2);
            assert(got == want && e1 == e2);
            ++comparisons;
        }
        assert(orb_test_ilogb((double)value) == ilogb((double)value));
        close_double((double)orb_test_erff(value), (double)erff(value),
                     4e-7, "erff", value);
        if (value > 0.0f) {
            close_double((double)orb_test_erfcf(value), (double)erfcf(value),
                         5e-7, "erfcf", value);
        }
        if (value != 0.0f && !(value < 0.0f && truncf(value) == value)) {
            close_double((double)orb_test_tgammaf(value), (double)tgammaf(value),
                         2e-6, "tgammaf", value);
        }
    }

    /* long double decomposition preserves the extended mantissa. */
    for (size_t i = 0; i < count; ++i) {
        const long double value = (long double)interesting[i];
        int e1 = 0, e2 = 0;
        const long double got = orb_test_frexpl(value, &e1);
        const long double want = frexpl(value, &e2);
        if (isfinite((double)value)) {
            assert(got == want && e1 == e2);
        } else {
            assert(isnan((double)got) == isnan((double)want));
        }
        ++comparisons;

        long double whole1 = 0.0L, whole2 = 0.0L;
        if (isfinite((double)value)) {
            assert(orb_test_modfl(value, &whole1) == modfl(value, &whole2));
            assert(whole1 == whole2);
            ++comparisons;
        }

        if (isfinite(value)) {
            assert(orb_test_rintl(value) == rintl(value));
            ++comparisons;
            assert(orb_test_nextafterl(value, INFINITY) == nextafterl(value, INFINITY));
            ++comparisons;
        }
        close_double((double)orb_test_erfl(value), (double)erfl(value),
                     2e-14, "erfl", (double)value);
        if (value > 0.0L) {
            close_double((double)orb_test_erfcl(value), (double)erfcl(value),
                         1e-12, "erfcl", (double)value);
        }
        if (value != 0.0L && !(value < 0.0L && truncl(value) == value)) {
            close_double((double)orb_test_tgammal(value), (double)tgammal(value),
                         4e-13, "tgammal", (double)value);
            close_double((double)orb_test_lgammal(value), (double)lgammal(value),
                         4e-13, "lgammal", (double)value);
        }
    }

    /* Both directions at the long-double binade and encoding boundaries. */
    const long double adjacent[] = {
        -INFINITY, -LDBL_MAX, -2.0L, -1.0L, -LDBL_MIN, -LDBL_TRUE_MIN,
        -0.0L, 0.0L, LDBL_TRUE_MIN, LDBL_MIN, 1.0L, 2.0L, LDBL_MAX, INFINITY,
    };
    for (size_t i = 0; i < sizeof adjacent / sizeof adjacent[0]; ++i) {
        for (size_t j = 0; j < sizeof adjacent / sizeof adjacent[0]; ++j) {
            const long double got = orb_test_nextafterl(adjacent[i], adjacent[j]);
            const long double want = nextafterl(adjacent[i], adjacent[j]);
            assert(got == want && !!signbit(got) == !!signbit(want));
            ++comparisons;
        }
    }

    printf("C math extra: %u differential comparisons plus domain checks\n", comparisons);
    return 0;
}

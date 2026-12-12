/* Compare the SDK core math routines with the host C library bit for bit. */
#include <assert.h>
#include <errno.h>
#include <float.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

double orb_test_fabs(double);
float orb_test_fabsf(float);
double orb_test_copysign(double, double);
float orb_test_copysignf(float, float);
double orb_test_floor(double);
float orb_test_floorf(float);
double orb_test_ceil(double);
float orb_test_ceilf(float);
double orb_test_trunc(double);
float orb_test_truncf(float);
double orb_test_round(double);
float orb_test_roundf(float);
double orb_test_sqrt(double);
float orb_test_sqrtf(float);
double orb_test_fmod(double, double);
float orb_test_fmodf(float, float);
double orb_test_fmin(double, double);
float orb_test_fminf(float, float);
double orb_test_fmax(double, double);
float orb_test_fmaxf(float, float);
double orb_test_hypot(double, double);

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

static unsigned long long state = UINT64_C(0x9e3779b97f4a7c15);
static uint64_t next_bits(void) {
    state ^= state << 13;
    state ^= state >> 7;
    state ^= state << 17;
    return state;
}

static uint64_t bits(double value) {
    uint64_t result;
    memcpy(&result, &value, sizeof result);
    return result;
}

static unsigned comparisons;

static void same(double got, double want, const char *what, double input) {
    if (isnan(want)) {
        if (!isnan(got)) {
            fprintf(stderr, "%s(%.17g): got %.17g but expected NaN\n", what, input, got);
            assert(0);
        }
    } else if (bits(got) != bits(want)) {
        fprintf(stderr, "%s(%.17g): got %a but expected %a\n", what, input, got, want);
        assert(0);
    }
    ++comparisons;
}

static void one_ulp(double got, double want, const char *what, double input) {
    if (isnan(want)) {
        assert(isnan(got));
    } else if (isinf(want)) {
        assert(isinf(got) && signbit(got) == signbit(want));
    } else {
        const double unit = nextafter(fabs(want), INFINITY) - fabs(want);
        if (!(fabs(got - want) <= unit)) {
            fprintf(stderr, "%s(%.17g): got %a want %a\n", what, input, got, want);
            assert(0);
        }
    }
    ++comparisons;
}

static void compare_unary(double input) {
    same(orb_test_fabs(input), fabs(input), "fabs", input);
    same(orb_test_floor(input), floor(input), "floor", input);
    same(orb_test_ceil(input), ceil(input), "ceil", input);
    same(orb_test_trunc(input), trunc(input), "trunc", input);
    same(orb_test_round(input), round(input), "round", input);
    same((double)orb_test_floorf((float)input), (double)floorf((float)input), "floorf", input);
    same((double)orb_test_ceilf((float)input), (double)ceilf((float)input), "ceilf", input);
    same((double)orb_test_truncf((float)input), (double)truncf((float)input), "truncf", input);
    same((double)orb_test_roundf((float)input), (double)roundf((float)input), "roundf", input);
    if (!isnan(input) && input >= 0.0) {
        same(orb_test_sqrt(input), sqrt(input), "sqrt", input);
        same((double)orb_test_sqrtf((float)input), (double)sqrtf((float)input), "sqrtf", input);
    }
    same(orb_test_copysign(input, -1.0), copysign(input, -1.0), "copysign", input);
    one_ulp(orb_test_hypot(input, 3.0), hypot(input, 3.0), "hypot", input);
}

static void compare_binary(double left, double right) {
    if (isnan(left) || isnan(right)) {
        assert(isnan(orb_test_fmod(left, right)));
    } else if (right == 0.0 || isinf(left)) {
        error_slot = 0;
        assert(isnan(orb_test_fmod(left, right)) && error_slot == EDOM);
    } else {
        same(orb_test_fmod(left, right), fmod(left, right), "fmod", left);
        same((double)orb_test_fmodf((float)left, (float)right),
             (double)fmodf((float)left, (float)right), "fmodf", left);
    }
    const double small = orb_test_fmin(left, right);
    const double large = orb_test_fmax(left, right);
    if (isnan(left)) {
        assert(bits(small) == bits(right) && bits(large) == bits(right));
    } else if (isnan(right)) {
        assert(bits(small) == bits(left) && bits(large) == bits(left));
    } else {
        assert(small == fmin(left, right) && large == fmax(left, right));
        if (left == 0.0 && right == 0.0) {
            const int any_negative = signbit(left) || signbit(right);
            const int both_negative = signbit(left) && signbit(right);
            assert(signbit(small) == any_negative);
            assert(signbit(large) == both_negative);
        }
    }
    ++comparisons;
}

int main(void) {
    static const double interesting[] = {
        0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5,
        3.0, -3.0, 7.5, -7.5, DBL_MIN, -DBL_MIN, DBL_MAX, -DBL_MAX,
        5e-324, -5e-324, 1e308, -1e308, 4503599627370496.0,
        4503599627370495.5, INFINITY, -INFINITY, NAN, -NAN,
    };
    for (size_t i = 0; i < sizeof interesting / sizeof *interesting; ++i) {
        compare_unary(interesting[i]);
        for (size_t k = 0; k < sizeof interesting / sizeof *interesting; ++k) {
            compare_binary(interesting[i], interesting[k]);
        }
    }
    for (unsigned n = 0; n < 20000; ++n) {
        const uint64_t raw = next_bits();
        double value;
        memcpy(&value, &raw, sizeof value);
        compare_unary(value);
        double other;
        const uint64_t raw_other = next_bits();
        memcpy(&other, &raw_other, sizeof other);
        compare_binary(value, other);
    }
    error_slot = 0;
    assert(isnan(orb_test_sqrt(-1.0)) && error_slot == EDOM);
    error_slot = 0;
    assert(orb_test_fmod(4.0, INFINITY) == 4.0 && error_slot == 0);
    error_slot = 0;
    assert(orb_test_fabsf(-2.0f) == 2.0f && orb_test_fabs(-2.0) == 2.0 && error_slot == 0);
    printf("C math core: %u exact host comparisons plus domain checks\n", comparisons);
    return 0;
}

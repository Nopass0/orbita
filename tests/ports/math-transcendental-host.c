/* Bound the SDK transcendental functions against the host C library. */
#include <assert.h>
#include <float.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

double orb_test_exp(double);
double orb_test_exp2(double);
double orb_test_log(double);
double orb_test_log2(double);
double orb_test_log10(double);
double orb_test_pow(double, double);
double orb_test_sin(double);
double orb_test_cos(double);
double orb_test_tan(double);
double orb_test_atan(double);
double orb_test_atan2(double, double);
double orb_test_asin(double);
double orb_test_acos(double);
double orb_test_sinh(double);
double orb_test_cosh(double);
double orb_test_tanh(double);

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

struct bound {
    const char *name;
    uint64_t worst;
    double input;
};

static struct bound exp_bound = {"exp", 0, 0};
static struct bound exp2_bound = {"exp2", 0, 0};
static struct bound log_bound = {"log", 0, 0};
static struct bound log2_bound = {"log2", 0, 0};
static struct bound log10_bound = {"log10", 0, 0};
static struct bound pow_bound = {"pow", 0, 0};
static struct bound sin_bound = {"sin", 0, 0};
static struct bound cos_bound = {"cos", 0, 0};
static struct bound tan_bound = {"tan", 0, 0};
static struct bound atan_bound = {"atan", 0, 0};
static struct bound atan2_bound = {"atan2", 0, 0};
static struct bound asin_bound = {"asin", 0, 0};
static struct bound acos_bound = {"acos", 0, 0};
static struct bound sinh_bound = {"sinh", 0, 0};
static struct bound cosh_bound = {"cosh", 0, 0};
static struct bound tanh_bound = {"tanh", 0, 0};

static void measure_floor(struct bound *record, double got, double want,
                          double input, double floor_value) {
    if (isnan(want)) {
        assert(isnan(got));
        return;
    }
    if (isinf(want)) {
        if (!isinf(got) || signbit(got) != signbit(want)) {
            record->worst = UINT64_MAX;
            record->input = input;
        }
        return;
    }
    if (isinf(got)) {
        record->worst = UINT64_MAX;
        record->input = input;
        return;
    }
    const double reference = fabs(want) > floor_value ? fabs(want) : floor_value;
    uint64_t distance;
    if (reference == 0.0) {
        distance = (got == want) ? 0 : UINT64_MAX;
    } else {
        const double unit = nextafter(reference, INFINITY) - reference;
        distance = (uint64_t)(fabs(got - want) / unit + 0.5);
    }
    if (distance > record->worst) {
        record->worst = distance;
        record->input = input;
    }
}

static void measure(struct bound *record, double got, double want, double input) {
    measure_floor(record, got, want, input, 0.0);
}

/* Trigonometric results near a zero are compared with an absolute scale of
 * one ulp of the input, since no implementation can keep the ulp of zero. */
static void measure_trig(struct bound *record, double got, double want, double input) {
    if (isnan(want)) {
        assert(isnan(got));
        return;
    }
    if (isinf(want) || isinf(got)) {
        if (isinf(got) != isinf(want)) {
            record->worst = UINT64_MAX;
            record->input = input;
        }
        return;
    }
    const double scale = fabs(input) > 1.0 ? fabs(input) : 1.0;
    const double absolute_unit = 2.220446049250313e-16 * scale;
    double relative_unit = nextafter(fabs(want), INFINITY) - fabs(want);
    if (!(relative_unit > 0.0)) relative_unit = 5e-324;
    const double error = fabs(got - want);
    const double relative = error / relative_unit;
    const double absolute = error / absolute_unit;
    const double best = relative < absolute ? relative : absolute;
    const uint64_t distance = best >= 9.2e18 ? UINT64_MAX : (uint64_t)(best + 0.5);
    if (distance > record->worst) {
        record->worst = distance;
        record->input = input;
    }
}

static unsigned long long state = UINT64_C(0x243f6a8885a308d3);
static double next_random(void) {
    state ^= state << 13;
    state ^= state >> 7;
    state ^= state << 17;
    double value;
    memcpy(&value, &state, sizeof value);
    return value;
}

static void check(double input) {
    if (isfinite(input) && input < 709.0 && input > -745.0) {
        measure(&exp_bound, orb_test_exp(input), exp(input), input);
    }
    if (isfinite(input) && input < 1023.0 && input > -1074.0) {
        measure(&exp2_bound, orb_test_exp2(input), exp2(input), input);
    }
    if (input > 0.0 && isfinite(input)) {
        measure(&log_bound, orb_test_log(input), log(input), input);
        measure(&log2_bound, orb_test_log2(input), log2(input), input);
        measure(&log10_bound, orb_test_log10(input), log10(input), input);
    }
    /* The host reference is reliable only while its own argument reduction
     * is; wider arguments are bounded by the guest probe and the EDOM limit. */
    if (isfinite(input) && fabs(input) < 100.0) {
        measure_trig(&sin_bound, orb_test_sin(input), sin(input), input);
        measure_trig(&cos_bound, orb_test_cos(input), cos(input), input);
        const double tangent = tan(input);
        /* Near a pole a one-bit input difference dominates the result. */
        if (fabs(tangent) < 1e10) measure_trig(&tan_bound, orb_test_tan(input), tangent, input);
    }
    if (isfinite(input)) {
        measure(&atan_bound, orb_test_atan(input), atan(input), input);
        measure(&sinh_bound, orb_test_sinh(input), sinh(input), input);
        measure(&cosh_bound, orb_test_cosh(input), cosh(input), input);
        measure(&tanh_bound, orb_test_tanh(input), tanh(input), input);
        measure(&atan2_bound, orb_test_atan2(input, 1.5), atan2(input, 1.5), input);
    }
    if (input >= -1.0 && input <= 1.0) {
        measure(&asin_bound, orb_test_asin(input), asin(input), input);
        measure(&acos_bound, orb_test_acos(input), acos(input), input);
    }
    if (input > 0.0 && isfinite(input)) {
        for (double power = -8.5; power <= 8.5; power += 1.7) {
            measure(&pow_bound, orb_test_pow(input, power), pow(input, power), input);
        }
    }
}

int main(void) {
    static const double interesting[] = {
        0.0, -0.0, 1.0, -1.0, 2.0, -2.0, 0.5, -0.5, 1e-300, -1e-300,
        1e-10, 1e10, 1e100, -1e100, 1e300, 5e-324, DBL_MIN, DBL_MAX,
        1.4142135623730951, 0.6931471805599453, 3.141592653589793,
        1.5707963267948966, 0.7853981633974483, 0.41421356237309503,
        123.456, -123.456, 9007199254740992.0,
    };
    for (size_t i = 0; i < sizeof interesting / sizeof *interesting; ++i) check(interesting[i]);
    for (unsigned n = 0; n < 20000; ++n) check(next_random());

    assert(orb_test_exp(0.0) == 1.0);
    assert(orb_test_log(1.0) == 0.0);
    assert(orb_test_pow(3.0, 0.0) == 1.0);
    assert(orb_test_pow(2.0, 10.0) == 1024.0);
    assert(orb_test_pow(-2.0, 3.0) == -8.0);
    assert(isnan(orb_test_pow(-2.0, 0.5)));
    assert(orb_test_sin(0.0) == 0.0 && orb_test_cos(0.0) == 1.0);
    assert(orb_test_atan(0.0) == 0.0);
    assert(orb_test_asin(1.0) == orb_test_atan(INFINITY));
    assert(isnan(orb_test_sin(INFINITY)) && isnan(orb_test_log(-1.0)));
    assert(orb_test_tanh(INFINITY) == 1.0 && orb_test_tanh(-INFINITY) == -1.0);

    const struct bound *bounds[] = {
        &exp_bound, &exp2_bound, &log_bound, &log2_bound, &log10_bound, &pow_bound,
        &sin_bound, &cos_bound, &tan_bound, &atan_bound, &atan2_bound, &asin_bound,
        &acos_bound, &sinh_bound, &cosh_bound, &tanh_bound,
    };
    uint64_t worst = 0;
    for (size_t i = 0; i < sizeof bounds / sizeof *bounds; ++i) {
        if (bounds[i]->worst > worst) worst = bounds[i]->worst;
        if (bounds[i]->worst > 4) {
            fprintf(stderr, "%s: %llu ulp at %.17g\n", bounds[i]->name,
                    (unsigned long long)bounds[i]->worst, bounds[i]->input);
        }
        assert(bounds[i]->worst <= 4);
    }
    printf("C transcendental core: 16 functions, worst %llu ulp over 20027 inputs\n",
           (unsigned long long)worst);
    return 0;
}

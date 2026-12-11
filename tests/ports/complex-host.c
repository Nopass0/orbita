/* Bound the SDK complex core against independent formulas on the host. */
#include <assert.h>
#include <errno.h>
#include <float.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

double orb_test_creal(double _Complex);
double orb_test_cimag(double _Complex);
double _Complex orb_test_conj(double _Complex);
double orb_test_cabs(double _Complex);
double orb_test_carg(double _Complex);
double _Complex orb_test_cadd(double _Complex, double _Complex);
double _Complex orb_test_csub(double _Complex, double _Complex);
double _Complex orb_test_cmul(double _Complex, double _Complex);
double _Complex orb_test_cdiv(double _Complex, double _Complex);
double _Complex orb_test_cexp(double _Complex);
double _Complex orb_test_clog(double _Complex);
double _Complex orb_test_csqrt(double _Complex);
double _Complex orb_test_cpow(double _Complex, double _Complex);

static double real_part(double _Complex value) { return __real__ value; }
static double imag_part(double _Complex value) { return __imag__ value; }

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

#define MAKE(real, imaginary) (__builtin_complex((real), (imaginary)))

/* Compare one component, allowing a few ulp and an absolute floor tied to
 * the operand magnitude (component cancellation can approach zero). */
static unsigned checks;

static void component(double got, double want, double magnitude, const char *what) {
    if (isnan(want)) {
        assert(isnan(got));
        ++checks;
        return;
    }
    if (isinf(want)) {
        assert(isinf(got) && signbit(got) == signbit(want));
        ++checks;
        return;
    }
    const double tolerance = DBL_EPSILON * (1.0 + magnitude);
    double unit = 0.0;
    if (fabs(want) > 0.0) unit = nextafter(fabs(want), INFINITY) - fabs(want);
    const double allowed = unit > tolerance ? unit : tolerance;
    const double ratio = fabs(got - want) / allowed;
    if (ratio > 8.0) {
        fprintf(stderr, "%s: got %a want %a (%.1f allowed)\n", what, got, want, ratio);
        assert(0);
    }
    ++checks;
}

static void pair(double _Complex got, double _Complex want, double magnitude, const char *what) {
    component(real_part(got), real_part(want), magnitude, what);
    component(imag_part(got), imag_part(want), magnitude, what);
}

static unsigned long long state = UINT64_C(0xa4093822299f31d0);
static double next_random(void) {
    state ^= state << 13;
    state ^= state >> 7;
    state ^= state << 17;
    double value;
    memcpy(&value, &state, sizeof value);
    return value;
}

static void check(double x, double y) {
    if (!isfinite(x) || !isfinite(y)) return;
    const double _Complex z = MAKE(x, y);
    const double magnitude = fabs(x) + fabs(y);
    assert(real_part(orb_test_conj(z)) == x && imag_part(orb_test_conj(z)) == -y);
    pair(orb_test_cadd(z, z), MAKE(2.0 * x, 2.0 * y), magnitude, "cadd");
    pair(orb_test_csub(z, z), MAKE(0.0, 0.0), magnitude, "csub");
    pair(orb_test_cmul(z, orb_test_conj(z)), MAKE(x * x + y * y, 0.0), magnitude * magnitude, "cmul");
    if (x != 0.0 || y != 0.0) {
        pair(orb_test_cdiv(z, z), MAKE(1.0, 0.0), magnitude, "cdiv");
        if (magnitude < 1e150) {
            pair(orb_test_cdiv(orb_test_cmul(z, z), z), z, magnitude, "cdiv");
        }
        if (isfinite(real_part(orb_test_clog(z)))) {
            const double _Complex expected_log = MAKE(log(hypot(x, y)), atan2(y, x));
            pair(orb_test_clog(z), expected_log, magnitude, "clog");
        }
    }
    const double _Complex exponential = orb_test_cexp(z);
    const double scale = exp(x);
    pair(exponential, MAKE(scale * cos(y), scale * sin(y)), scale * (1.0 + fabs(y)), "cexp");

    const double _Complex root = orb_test_csqrt(z);
    assert(real_part(root) >= 0.0);
    if (y < 0.0 || (y == 0.0 && signbit(y))) assert(!(imag_part(root) > 0.0));
    if (magnitude < 1e150) pair(orb_test_cmul(root, root), z, magnitude, "csqrt^2");

    if (x != 0.0 || y != 0.0) {
        const double _Complex power = MAKE(1.5, -0.5);
        const double _Complex expected_pow = orb_test_cexp(orb_test_cmul(power, orb_test_clog(z)));
        pair(orb_test_cpow(z, power), expected_pow, magnitude, "cpow");
    }
    component(orb_test_cabs(z), hypot(x, y), magnitude, "cabs");
    component(orb_test_carg(z), atan2(y, x), magnitude, "carg");
}

int main(void) {
    static const double interesting[] = {
        0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 2.0, -2.0, 3.0, 4.0, -3.0, -4.0,
        1e-300, -1e-300, 1e300, -1e300, 0.1, 0.7853981633974483,
        3.141592653589793, 1.4142135623730951,
    };
    for (size_t i = 0; i < sizeof interesting / sizeof *interesting; ++i) {
        for (size_t k = 0; k < sizeof interesting / sizeof *interesting; ++k) {
            check(interesting[i], interesting[k]);
        }
    }
    for (unsigned n = 0; n < 5000; ++n) check(next_random(), next_random());

    const double _Complex z = MAKE(3.0, 4.0);
    assert(orb_test_creal(z) == 3.0 && orb_test_cimag(z) == 4.0);
    assert(orb_test_cabs(z) == 5.0);
    pair(orb_test_cdiv(MAKE(1.0, 0.0), MAKE(0.0, 0.0)), MAKE(NAN, NAN), 1.0, "cdiv domain");
    assert(orb_test_cexp(MAKE(0.0, 0.0)) == MAKE(1.0, 0.0));
    assert(orb_test_clog(MAKE(1.0, 0.0)) == MAKE(0.0, 0.0));
    pair(orb_test_csqrt(MAKE(-1.0, 0.0)), MAKE(0.0, 1.0), 1.0, "csqrt -1");
    pair(orb_test_cpow(MAKE(2.0, 0.0), MAKE(10.0, 0.0)), MAKE(1024.0, 0.0), 1024.0, "cpow 2^10");
    printf("C complex core: %u component comparisons plus exact cases\n", checks);
    return 0;
}

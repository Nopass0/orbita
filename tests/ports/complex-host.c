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
double _Complex orb_test_csin(double _Complex);
double _Complex orb_test_ccos(double _Complex);
double _Complex orb_test_ctan(double _Complex);
double _Complex orb_test_csinh(double _Complex);
double _Complex orb_test_ccosh(double _Complex);
double _Complex orb_test_ctanh(double _Complex);
double _Complex orb_test_casin(double _Complex);
double _Complex orb_test_cacos(double _Complex);
double _Complex orb_test_catan(double _Complex);
double _Complex orb_test_casinh(double _Complex);
double _Complex orb_test_cacosh(double _Complex);
double _Complex orb_test_catanh(double _Complex);
double _Complex orb_test_cproj(double _Complex);
float orb_test_crealf(float _Complex);
float orb_test_cimagf(float _Complex);
float _Complex orb_test_conjf(float _Complex);
float orb_test_cabsf(float _Complex);
float orb_test_cargf(float _Complex);
float _Complex orb_test_cexpf(float _Complex);
float _Complex orb_test_clogf(float _Complex);
float _Complex orb_test_csqrtf(float _Complex);
float _Complex orb_test_cpowf(float _Complex, float _Complex);
float _Complex orb_test_csinf(float _Complex);
float _Complex orb_test_ccosf(float _Complex);
float _Complex orb_test_ctanf(float _Complex);
float _Complex orb_test_csinhf(float _Complex);
float _Complex orb_test_ccoshf(float _Complex);
float _Complex orb_test_ctanhf(float _Complex);
float _Complex orb_test_casinf(float _Complex);
float _Complex orb_test_cacosf(float _Complex);
float _Complex orb_test_catanf(float _Complex);
float _Complex orb_test_casinhf(float _Complex);
float _Complex orb_test_cacoshf(float _Complex);
float _Complex orb_test_catanhf(float _Complex);
float _Complex orb_test_cprojf(float _Complex);
long double orb_test_creall(long double _Complex);
long double orb_test_cimagl(long double _Complex);
long double _Complex orb_test_conjl(long double _Complex);
long double orb_test_cabsl(long double _Complex);
long double orb_test_cargl(long double _Complex);
long double _Complex orb_test_cexpl(long double _Complex);
long double _Complex orb_test_clogl(long double _Complex);
long double _Complex orb_test_csqrtl(long double _Complex);
long double _Complex orb_test_cpowl(long double _Complex, long double _Complex);
long double _Complex orb_test_csinl(long double _Complex);
long double _Complex orb_test_ccosl(long double _Complex);
long double _Complex orb_test_ctanl(long double _Complex);
long double _Complex orb_test_csinhl(long double _Complex);
long double _Complex orb_test_ccoshl(long double _Complex);
long double _Complex orb_test_ctanhl(long double _Complex);
long double _Complex orb_test_casinl(long double _Complex);
long double _Complex orb_test_cacosl(long double _Complex);
long double _Complex orb_test_catanl(long double _Complex);
long double _Complex orb_test_casinhl(long double _Complex);
long double _Complex orb_test_cacoshl(long double _Complex);
long double _Complex orb_test_catanhl(long double _Complex);
long double _Complex orb_test_cprojl(long double _Complex);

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
        if (!isnan(got)) fprintf(stderr, "%s: got %a want nan\n", what, got);
        assert(isnan(got));
        ++checks;
        return;
    }
    if (isnan(got)) {
        fprintf(stderr, "%s: got nan want %a\n", what, want);
        assert(!isnan(got));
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
    if (magnitude < 1e150)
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

    const double sin_x = sin(x), cos_x = cos(x);
    const double sinh_y = sinh(y), cosh_y = cosh(y);
    pair(orb_test_csin(z), MAKE(sin_x * cosh_y, cos_x * sinh_y),
         magnitude * (1.0 + cosh_y), "csin");
    pair(orb_test_ccos(z), MAKE(cos_x * cosh_y, -sin_x * sinh_y),
         magnitude * (1.0 + cosh_y), "ccos");
    const double tan_denominator = cos(2.0 * x) + cosh(2.0 * y);
    if (isfinite(tan_denominator) && fabs(tan_denominator) > 1e-300) {
        pair(orb_test_ctan(z),
             MAKE(sin(2.0 * x) / tan_denominator,
                  sinh(2.0 * y) / tan_denominator),
             (1.0 + magnitude) / fabs(tan_denominator), "ctan");
    }
    pair(orb_test_csinh(z), MAKE(sinh(x) * cos(y), cosh(x) * sin(y)),
         magnitude * (1.0 + cosh(x)), "csinh");
    pair(orb_test_ccosh(z), MAKE(cosh(x) * cos(y), sinh(x) * sin(y)),
         magnitude * (1.0 + cosh(x)), "ccosh");
    const double tanh_denominator = cosh(2.0 * x) + cos(2.0 * y);
    if (isfinite(tanh_denominator) && fabs(tanh_denominator) > 1e-300) {
        pair(orb_test_ctanh(z),
             MAKE(sinh(2.0 * x) / tanh_denominator,
                  sin(2.0 * y) / tanh_denominator),
             (1.0 + magnitude) / fabs(tanh_denominator), "ctanh");
    }

    if (fabs(x) <= 8.0 && fabs(y) <= 8.0 && fabs(y) >= 1e-3
        && hypot(x, y - 1.0) > 0.05 && hypot(x, y + 1.0) > 0.05
        && hypot(x - 1.0, y) > 0.05 && hypot(x + 1.0, y) > 0.05) {
        const double inverse_scale = 64.0 * (1.0 + magnitude);
        pair(orb_test_csin(orb_test_casin(z)), z, inverse_scale, "casin roundtrip");
        pair(orb_test_ccos(orb_test_cacos(z)), z, inverse_scale, "cacos roundtrip");
        pair(orb_test_ctan(orb_test_catan(z)), z, inverse_scale * (1.0 + magnitude),
             "catan roundtrip");
        pair(orb_test_csinh(orb_test_casinh(z)), z, inverse_scale, "casinh roundtrip");
        pair(orb_test_ccosh(orb_test_cacosh(z)), z, inverse_scale, "cacosh roundtrip");
        pair(orb_test_ctanh(orb_test_catanh(z)), z, inverse_scale * (1.0 + magnitude),
             "catanh roundtrip");
    }
}

static void component_float(float got, double want, double magnitude,
                            const char *what) {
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
    if (isnan(got)) {
        fprintf(stderr, "%sf: got nan want %a\n", what, want);
        assert(!isnan(got));
    }
    const double allowed = 64.0 * FLT_EPSILON * (1.0 + fabs(want) + magnitude);
    const double difference = fabs((double)got - want);
    if (difference > allowed) {
        fprintf(stderr, "%sf: got %a want %a (%.1f allowed)\n", what,
                (double)got, want, difference / allowed);
        assert(0);
    }
    ++checks;
}

static void pair_float(float _Complex got, float _Complex want,
                       double magnitude, const char *what) {
    component_float(__real__ got, (double)__real__ want, magnitude, what);
    component_float(__imag__ got, (double)__imag__ want, magnitude, what);
}

static void component_long_double(long double got, long double want,
                                  long double magnitude, const char *what) {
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
    if (isnan(got)) {
        fprintf(stderr, "%sl: got nan want %La\n", what, want);
        assert(!isnan(got));
    }
    const long double allowed =
        128.0L * LDBL_EPSILON * (1.0L + fabsl(want) + magnitude);
    const long double difference = fabsl(got - want);
    if (difference > allowed) {
        fprintf(stderr, "%sl: got %La want %La (%.1Lf allowed)\n", what,
                got, want, difference / allowed);
        assert(0);
    }
    ++checks;
}

static void pair_long_double(long double _Complex got,
                             long double _Complex want,
                             long double magnitude, const char *what) {
    component_long_double(__real__ got, __real__ want, magnitude, what);
    component_long_double(__imag__ got, __imag__ want, magnitude, what);
}

static double next_limited(void) {
    state ^= state << 13;
    state ^= state >> 7;
    state ^= state << 17;
    return (double)(state % 16001) / 1000.0 - 8.0;
}

static void check_float(double xd, double yd) {
    const float x = (float)xd, y = (float)yd;
    if (!isfinite(x) || !isfinite(y)) return;
    const float _Complex z = MAKE(x, y);
    const double magnitude = (double)fabsf(x) + fabsf(y);
    assert(__real__ orb_test_conjf(z) == x && __imag__ orb_test_conjf(z) == -y);
    component_float(orb_test_cabsf(z), hypotf(x, y), 1.0, "cabs");
    component_float(orb_test_cargf(z), atan2f(y, x), 1.0, "carg");
    const float sin_x = sinf(x), cos_x = cosf(x);
    const float sinh_y = sinhf(y), cosh_y = coshf(y);
    pair_float(orb_test_csinf(z), MAKE(sin_x * cosh_y, cos_x * sinh_y),
               magnitude, "csin");
    pair_float(orb_test_ccosf(z), MAKE(cos_x * cosh_y, -sin_x * sinh_y),
               magnitude, "ccos");
    pair_float(orb_test_csinhf(z), MAKE(sinhf(x) * cosf(y), coshf(x) * sinf(y)),
               magnitude, "csinh");
    pair_float(orb_test_ccoshf(z), MAKE(coshf(x) * cosf(y), sinhf(x) * sinf(y)),
               magnitude, "ccosh");
    const float tangent_denominator = cosf(2.0f * x) + coshf(2.0f * y);
    if (isfinite(tangent_denominator) && fabsf(tangent_denominator) > 1e-30f) {
        pair_float(orb_test_ctanf(z),
                   MAKE(sinf(2.0f * x) / tangent_denominator,
                        sinhf(2.0f * y) / tangent_denominator),
                   (1.0 + magnitude) / fabsf(tangent_denominator), "ctan");
    }
    if (fabsf(x) <= 5.0f && fabsf(y) <= 5.0f && fabsf(y) >= 1e-3f
        && hypotf(x, y - 1.0f) > 0.05f && hypotf(x, y + 1.0f) > 0.05f
        && hypotf(x - 1.0f, y) > 0.05f && hypotf(x + 1.0f, y) > 0.05f) {
        const double inverse_scale = 64.0 * (1.0 + magnitude);
        pair_float(orb_test_csinf(orb_test_casinf(z)), z, inverse_scale,
                   "casin roundtrip");
        pair_float(orb_test_ccosf(orb_test_cacosf(z)), z, inverse_scale,
                   "cacos roundtrip");
        pair_float(orb_test_csinhf(orb_test_casinhf(z)), z, inverse_scale,
                   "casinh roundtrip");
        pair_float(orb_test_ccoshf(orb_test_cacoshf(z)), z, inverse_scale,
                   "cacosh roundtrip");
    }
    if (x != 0.0f || y != 0.0f)
        pair_float(orb_test_cexpf(orb_test_clogf(z)), z, 64.0, "cexpf/clogf");
}

static long double hypotl_local(long double x, long double y);

static void check_long_double(double xd, double yd) {
    const long double x = (long double)xd, y = (long double)yd;
    if (!isfinite(x) || !isfinite(y)) return;
    const long double _Complex z = MAKE(x, y);
    const long double magnitude = fabsl(x) + fabsl(y);
    assert(__real__ orb_test_conjl(z) == x && __imag__ orb_test_conjl(z) == -y);
    component_long_double(orb_test_cabsl(z),
                          sqrtl(x * x + y * y), 1.0L, "cabs");
    component_long_double(orb_test_cargl(z), atan2l(y, x), 1.0L, "carg");
    pair_long_double(orb_test_csinl(z),
                     MAKE(sinl(x) * coshl(y), cosl(x) * sinhl(y)),
                     magnitude, "csin");
    pair_long_double(orb_test_ccosl(z),
                     MAKE(cosl(x) * coshl(y), -sinl(x) * sinhl(y)),
                     magnitude, "ccos");
    pair_long_double(orb_test_csinhl(z),
                     MAKE(sinhl(x) * cosl(y), coshl(x) * sinl(y)),
                     magnitude, "csinh");
    pair_long_double(orb_test_ccoshl(z),
                     MAKE(coshl(x) * cosl(y), sinhl(x) * sinl(y)),
                     magnitude, "ccosh");
    if (fabsl(x) <= 5.0L && fabsl(y) <= 5.0L && fabsl(y) >= 1e-3L
        && hypotl_local(x, y - 1.0L) > 0.05L
        && hypotl_local(x, y + 1.0L) > 0.05L
        && hypotl_local(x - 1.0L, y) > 0.05L
        && hypotl_local(x + 1.0L, y) > 0.05L) {
        const long double inverse_scale = 256.0L * (1.0L + magnitude);
        pair_long_double(orb_test_csinl(orb_test_casinl(z)), z, inverse_scale,
                         "casin roundtrip");
        pair_long_double(orb_test_ccosl(orb_test_cacosl(z)), z, inverse_scale,
                         "cacos roundtrip");
        pair_long_double(orb_test_csinhl(orb_test_casinhl(z)), z, inverse_scale,
                         "casinh roundtrip");
        pair_long_double(orb_test_ccoshl(orb_test_cacoshl(z)), z, inverse_scale,
                         "cacosh roundtrip");
    }
}

static long double hypotl_local(long double x, long double y) {
    return orb_test_cabsl(MAKE(x, y));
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

    for (size_t i = 0; i < sizeof interesting / sizeof *interesting; ++i) {
        if (fabs(interesting[i]) > 8.0) continue;
        for (size_t k = 0; k < sizeof interesting / sizeof *interesting; ++k) {
            if (fabs(interesting[k]) > 8.0) continue;
            check_float(interesting[i], interesting[k]);
            check_long_double(interesting[i], interesting[k]);
        }
    }
    for (unsigned n = 0; n < 1500; ++n) {
        const double x = next_limited();
        const double y = next_limited();
        check_float(x, y);
        check_long_double(x, y);
    }

    const double _Complex z = MAKE(3.0, 4.0);
    assert(orb_test_creal(z) == 3.0 && orb_test_cimag(z) == 4.0);
    assert(orb_test_cabs(z) == 5.0);
    pair(orb_test_cdiv(MAKE(1.0, 0.0), MAKE(0.0, 0.0)), MAKE(NAN, NAN), 1.0, "cdiv domain");
    assert(orb_test_cexp(MAKE(0.0, 0.0)) == MAKE(1.0, 0.0));
    assert(orb_test_clog(MAKE(1.0, 0.0)) == MAKE(0.0, 0.0));
    pair(orb_test_csqrt(MAKE(-1.0, 0.0)), MAKE(0.0, 1.0), 1.0, "csqrt -1");
    pair(orb_test_cpow(MAKE(2.0, 0.0), MAKE(10.0, 0.0)), MAKE(1024.0, 0.0), 1024.0, "cpow 2^10");
    assert(orb_test_csin(MAKE(0.0, 0.0)) == MAKE(0.0, 0.0));
    assert(orb_test_ccos(MAKE(0.0, 0.0)) == MAKE(1.0, 0.0));
    assert(orb_test_ctan(MAKE(0.0, 0.0)) == MAKE(0.0, 0.0));
    assert(orb_test_csinh(MAKE(0.0, 0.0)) == MAKE(0.0, 0.0));
    assert(orb_test_ccosh(MAKE(0.0, 0.0)) == MAKE(1.0, 0.0));
    assert(orb_test_ctanh(MAKE(0.0, 0.0)) == MAKE(0.0, 0.0));
    pair(orb_test_casin(MAKE(0.5, 0.0)), MAKE(0.5235987755982989, 0.0), 1.0, "casin 0.5");
    pair(orb_test_cacos(MAKE(0.5, 0.0)), MAKE(1.0471975511965976, 0.0), 1.0, "cacos 0.5");
    pair(orb_test_catan(MAKE(1.0, 0.0)), MAKE(0.7853981633974483, 0.0), 1.0, "catan 1");
    pair(orb_test_casinh(MAKE(1.0, 0.0)), MAKE(0.881373587019543, 0.0), 1.0, "casinh 1");
    pair(orb_test_cacosh(MAKE(1.0, 0.0)), MAKE(0.0, 0.0), 1.0, "cacosh 1");
    assert(orb_test_cproj(MAKE((double)INFINITY, 2.0))
           == MAKE((double)INFINITY, 0.0));
    assert(signbit(imag_part(orb_test_cproj(MAKE((double)INFINITY, -2.0)))));
    printf("C complex core: %u component comparisons plus exact cases\n", checks);
    return 0;
}

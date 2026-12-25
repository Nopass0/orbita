/* Bound the SDK long double functions against the host C library. */
#include <assert.h>
#include <errno.h>
#include <float.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

long double orb_test_fabsl(long double);
long double orb_test_floorl(long double);
long double orb_test_ceill(long double);
long double orb_test_truncl(long double);
long double orb_test_roundl(long double);
long double orb_test_sqrtl(long double);
long double orb_test_fmodl(long double, long double);
long double orb_test_expl(long double);
long double orb_test_exp2l(long double);
long double orb_test_logl(long double);
long double orb_test_log2l(long double);
long double orb_test_log10l(long double);
long double orb_test_powl(long double, long double);
long double orb_test_sinl(long double);
long double orb_test_cosl(long double);
long double orb_test_tanl(long double);
long double orb_test_atanl(long double);
long double orb_test_atan2l(long double, long double);
long double orb_test_asinl(long double);
long double orb_test_acosl(long double);
long double orb_test_sinhl(long double);
long double orb_test_coshl(long double);
long double orb_test_tanhl(long double);
long double orb_test_acoshl(long double);
long double orb_test_asinhl(long double);
long double orb_test_atanhl(long double);
long double orb_test_expm1l(long double);
long double orb_test_log1pl(long double);
long double orb_test_cbrtl(long double);
long double orb_test_hypotl(long double, long double);
long double orb_test_fminl(long double, long double);
long double orb_test_fmaxl(long double, long double);

static int error_slot;
int *orb_errno_location(void) { return &error_slot; }

/* Windows represents long double as double, so the host reference narrows. */
#ifdef _WIN32
#define HOST(name, value) ((long double)name((double)(value)))
#define HOST2(name, left, right) ((long double)name((double)(left), (double)(right)))
#else
#define HOST(name, value) name##l(value)
#define HOST2(name, left, right) name##l(left, right)
#endif

#if LDBL_MANT_DIG == 64
#define ORB_NEXTAFTERL nextafterl
#else
static long double ORB_NEXTAFTERL(long double value, long double toward) {
    return (long double)nextafter((double)value, (double)toward);
}
#endif

struct bound {
    const char *name;
    uint64_t worst;
    long double input;
};

static struct bound fabsl_bound = {"fabsl", 0, 0};
static struct bound floorl_bound = {"floorl", 0, 0};
static struct bound ceill_bound = {"ceill", 0, 0};
static struct bound truncl_bound = {"truncl", 0, 0};
static struct bound roundl_bound = {"roundl", 0, 0};
static struct bound sqrtl_bound = {"sqrtl", 0, 0};
static struct bound fmodl_bound = {"fmodl", 0, 0};
static struct bound expl_bound = {"expl", 0, 0};
static struct bound exp2l_bound = {"exp2l", 0, 0};
static struct bound logl_bound = {"logl", 0, 0};
static struct bound log2l_bound = {"log2l", 0, 0};
static struct bound log10l_bound = {"log10l", 0, 0};
static struct bound powl_bound = {"powl", 0, 0};
static struct bound sinl_bound = {"sinl", 0, 0};
static struct bound cosl_bound = {"cosl", 0, 0};
static struct bound tanl_bound = {"tanl", 0, 0};
static struct bound atanl_bound = {"atanl", 0, 0};
static struct bound atan2l_bound = {"atan2l", 0, 0};
static struct bound asinl_bound = {"asinl", 0, 0};
static struct bound acosl_bound = {"acosl", 0, 0};
static struct bound sinhl_bound = {"sinhl", 0, 0};
static struct bound coshl_bound = {"coshl", 0, 0};
static struct bound tanhl_bound = {"tanhl", 0, 0};
static struct bound acoshl_bound = {"acoshl", 0, 0};
static struct bound asinhl_bound = {"asinhl", 0, 0};
static struct bound atanhl_bound = {"atanhl", 0, 0};
static struct bound expm1l_bound = {"expm1l", 0, 0};
static struct bound log1pl_bound = {"log1pl", 0, 0};
static struct bound cbrtl_bound = {"cbrtl", 0, 0};
static struct bound hypotl_bound = {"hypotl", 0, 0};

static uint64_t to_ulp(long double ratio) {
    return ratio >= 1.8e19L ? UINT64_MAX : (uint64_t)(ratio + 0.5L);
}

/* Smallest normalized error: relative to the result, or to an optional
 * absolute unit (used near trigonometric zeros where the result ulp is tiny). */
static uint64_t distance(long double got, long double want, long double absolute_unit) {
    if (isnan(want)) return isnan(got) ? 0 : UINT64_MAX;
    if (isinf(want)) return (isinf(got) && signbit(got) == signbit(want)) ? 0 : UINT64_MAX;
    if (isinf(got)) return UINT64_MAX;
    const long double error = fabsl(got - want);
    uint64_t result = UINT64_MAX;
    const long double reference = fabsl(want);
    if (reference > 0.0L) {
        const long double unit = ORB_NEXTAFTERL(reference, INFINITY) - reference;
        result = to_ulp(error / unit);
    } else if (got == want) {
        result = 0;
    }
    if (absolute_unit > 0.0L) {
        const uint64_t absolute = to_ulp(error / absolute_unit);
        if (absolute < result) result = absolute;
    }
    return result;
}

#define MEASURE(record, name, value, floor) do { \
    const long double got = orb_test_##name##l(value); \
    const long double want = HOST(name, value); \
    const uint64_t d = distance(got, want, floor); \
    if (d > (record).worst) { (record).worst = d; (record).input = (value); } \
} while (0)

#define MEASURE2(record, name, left, right) do { \
    const long double got = orb_test_##name##l(left, right); \
    const long double want = HOST2(name, left, right); \
    const uint64_t d = distance(got, want, 0.0L); \
    if (d > (record).worst) { (record).worst = d; (record).input = (left); } \
} while (0)

static unsigned long long state = UINT64_C(0x13198a2e03707344);
static double next_random(void) {
    state ^= state << 13;
    state ^= state >> 7;
    state ^= state << 17;
    double value;
    memcpy(&value, &state, sizeof value);
    return value;
}

static void check(long double input) {
    const long double trig_floor = LDBL_EPSILON * (fabsl(input) > 1.0L ? fabsl(input) : 1.0L);
    MEASURE(fabsl_bound, fabs, input, 0.0L);
    MEASURE(floorl_bound, floor, input, 0.0L);
    MEASURE(ceill_bound, ceil, input, 0.0L);
    MEASURE(truncl_bound, trunc, input, 0.0L);
    MEASURE(roundl_bound, round, input, 0.0L);
    if (input >= 0.0L && isfinite(input)) MEASURE(sqrtl_bound, sqrt, input, 0.0L);
    if (isfinite(input) && input > -10000.0L && input < 10000.0L) {
        MEASURE(expl_bound, exp, input, 0.0L);
        MEASURE(exp2l_bound, exp2, input, 0.0L);
        MEASURE(expm1l_bound, expm1, input, 0.0L);
        MEASURE(sinhl_bound, sinh, input, 0.0L);
        MEASURE(coshl_bound, cosh, input, 0.0L);
        MEASURE(asinhl_bound, asinh, input, 0.0L);
        MEASURE2(hypotl_bound, hypot, input, 3.0L);
        MEASURE2(hypotl_bound, hypot, input, input);
    }
    if (input > 0.0L && isfinite(input)) {
        MEASURE(logl_bound, log, input, 0.0L);
        MEASURE(log2l_bound, log2, input, 0.0L);
        MEASURE(log10l_bound, log10, input, 0.0L);
        MEASURE2(fmodl_bound, fmod, input, 3.0L);
        MEASURE(acoshl_bound, acosh, input, 0.0L);
        MEASURE(cbrtl_bound, cbrt, input, 0.0L);
    }
    if (input > -1.0L && isfinite(input)) MEASURE(log1pl_bound, log1p, input, 0.0L);
    if (input > 1.0L && isfinite(input)) MEASURE(acoshl_bound, acosh, input, 0.0L);
    if (input > -1.0L && input < 1.0L) MEASURE(atanhl_bound, atanh, input, 0.0L);
    if (isfinite(input)) {
        MEASURE(atanl_bound, atan, input, 0.0L);
        MEASURE2(atan2l_bound, atan2, input, 1.5L);
        MEASURE(tanhl_bound, tanh, input, 0.0L);
        if (fabsl(input) < 100.0L) {
            MEASURE(sinl_bound, sin, input, trig_floor);
            MEASURE(cosl_bound, cos, input, trig_floor);
            const long double tangent = HOST(tan, input);
            if (fabsl(tangent) < 1e10L) MEASURE(tanl_bound, tan, input, trig_floor);
        }
        for (long double power = -4.5L; power <= 4.5L; power += 1.5L) {
            if (input > 0.0L) MEASURE2(powl_bound, pow, input, power);
        }
    }
    if (input >= -1.0L && input <= 1.0L) {
        MEASURE(asinl_bound, asin, input, 0.0L);
        MEASURE(acosl_bound, acos, input, 0.0L);
    }
}

int main(void) {
    static const long double interesting[] = {
        0.0L, -0.0L, 1.0L, -1.0L, 0.5L, -0.5L, 2.0L, -2.0L, 0.1L,
        1.0L / 3.0L, 2.0L / 3.0L, 123.456L, 1e300L, 1e-300L,
        1.414213562373095048801688724209698L, 0.693147180559945309417232121458176L,
        3.141592653589793238462643383279502L, 1.570796326794896619231321691639751L,
        0.7853981633974483096156608458198757L, 0.4142135623730950488016887242096981L,
        LDBL_EPSILON, 1.0L + LDBL_EPSILON, LDBL_MIN, LDBL_MAX, -LDBL_MAX,
    };
    for (size_t i = 0; i < sizeof interesting / sizeof *interesting; ++i) check(interesting[i]);
#if LDBL_MAX_EXP > 1024
    static const long double extended_only[] = {
        1e4000L, -1e4000L, 1e-4000L, 1e-4930L,
        6047.32582405123685021L, -6047.32582405123685021L,
        2.33462364181139357503e-302L,
    };
    for (size_t i = 0; i < sizeof extended_only / sizeof *extended_only; ++i) check(extended_only[i]);
#endif
    for (unsigned i = 0; i < 5000; ++i) check((long double)next_random());

    assert(orb_test_expl(0.0L) == 1.0L);
    assert(orb_test_logl(1.0L) == 0.0L);
    assert(orb_test_powl(2.0L, 10.0L) == 1024.0L);
    assert(orb_test_sinl(0.0L) == 0.0L && orb_test_cosl(0.0L) == 1.0L);
    assert(orb_test_sqrtl(9.0L) == 3.0L);
    assert(orb_test_floorl(-0.25L) == -1.0L && orb_test_ceill(-0.25L) == 0.0L);
    assert(orb_test_roundl(2.5L) == 3.0L && orb_test_roundl(-2.5L) == -3.0L);
    assert(orb_test_fmodl(7.5L, 2.0L) == 1.5L);
    assert(isnan(orb_test_sqrtl(-1.0L)) && isnan(orb_test_logl(-1.0L)));
    assert(orb_test_tanhl(INFINITY) == 1.0L);
    assert(orb_test_fminl(1.0L, 2.0L) == 1.0L && orb_test_fmaxl(1.0L, 2.0L) == 2.0L);
    assert(signbit(orb_test_fminl(-0.0L, 0.0L)) && !signbit(orb_test_fmaxl(-0.0L, 0.0L)));
    assert(orb_test_hypotl(3.0L, 4.0L) == 5.0L && orb_test_hypotl(INFINITY, NAN) == INFINITY);
    assert(orb_test_cbrtl(27.0L) == 3.0L && orb_test_cbrtl(-8.0L) == -2.0L);
    assert(orb_test_acoshl(1.0L) == 0.0L && orb_test_expm1l(0.0L) == 0.0L);
    assert(orb_test_log1pl(0.0L) == 0.0L && orb_test_log1pl(-1.0L) == -INFINITY);
    assert(orb_test_expm1l(INFINITY) == INFINITY && orb_test_expm1l(-INFINITY) == -1.0L);
    assert(isnan(orb_test_acoshl(0.5L)) && isnan(orb_test_atanhl(2.0L)) && isnan(orb_test_log1pl(-2.0L)));

    struct bound *bounds[] = {
        &fabsl_bound, &floorl_bound, &ceill_bound, &truncl_bound, &roundl_bound,
        &sqrtl_bound, &fmodl_bound, &expl_bound, &exp2l_bound, &logl_bound,
        &log2l_bound, &log10l_bound, &powl_bound, &sinl_bound, &cosl_bound,
        &tanl_bound, &atanl_bound, &atan2l_bound, &asinl_bound, &acosl_bound,
        &sinhl_bound, &coshl_bound, &tanhl_bound, &acoshl_bound, &asinhl_bound,
        &atanhl_bound, &expm1l_bound, &log1pl_bound, &cbrtl_bound, &hypotl_bound,
    };
    uint64_t worst = 0;
    for (size_t i = 0; i < sizeof bounds / sizeof *bounds; ++i) {
        if (bounds[i]->worst > worst) worst = bounds[i]->worst;
        if (bounds[i]->worst > 8) {
            fprintf(stderr, "%s: %llu ulp at %.21Lg\n", bounds[i]->name,
                    (unsigned long long)bounds[i]->worst, bounds[i]->input);
        }
        assert(bounds[i]->worst <= 8);
    }
    printf("C long double: 30 functions, worst %llu ulp over 5025 inputs\n",
           (unsigned long long)worst);
    return 0;
}

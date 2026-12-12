#ifndef ORBITA_COMPLEX_PROBE_H
#define ORBITA_COMPLEX_PROBE_H
#include <complex.h>
#include <math.h>

/* Verify the C complex core in the guest. */
static int complex_probe(void) {
    const double complex z = 3.0 + 4.0 * I;
    if (creal(z) != 3.0 || cimag(z) != 4.0 || cabs(z) != 5.0) return 0;
    if (creal(conj(z)) != 3.0 || cimag(conj(z)) != -4.0) return 0;
    const double complex sum = cadd(z, conj(z));
    if (creal(sum) != 6.0 || cimag(sum) != 0.0) return 0;
    const double complex difference = csub(z, conj(z));
    if (creal(difference) != 0.0 || cimag(difference) != 8.0) return 0;
    const double complex product = cmul(z, conj(z));
    if (creal(product) != 25.0 || cimag(product) != 0.0) return 0;
    const double complex quotient = cdiv(z, z);
    if (creal(quotient) != 1.0 || cimag(quotient) != 0.0) return 0;
    const double complex exponential = cexp(0.0 + 0.0 * I);
    if (creal(exponential) != 1.0 || cimag(exponential) != 0.0) return 0;
    const double complex logarithm = clog(1.0 + 0.0 * I);
    if (creal(logarithm) != 0.0 || cimag(logarithm) != 0.0) return 0;
    const double complex root = csqrt(-1.0 + 0.0 * I);
    if (fabs(creal(root)) > 1e-16 || fabs(cimag(root) - 1.0) > 1e-16) return 0;
    const double complex power = cpow(2.0 + 0.0 * I, 10.0 + 0.0 * I);
    if (fabs(creal(power) - 1024.0) > 1e-10 || fabs(cimag(power)) > 1e-10) return 0;
    if (cabs(csin(0.0 + 0.0 * I)) != 0.0) return 0;
    if (cabs(ccos(0.0 + 0.0 * I) - 1.0) != 0.0) return 0;
    const double complex sine = csin(1.0 + 0.5 * I);
    const double complex expected_sine = __builtin_complex(
        sin(1.0) * cosh(0.5), cos(1.0) * sinh(0.5));
    if (cabs(sine - expected_sine) > 1e-15) return 0;
    const double complex cosine = ccos(1.0 + 0.5 * I);
    const double complex expected_cosine = __builtin_complex(
        cos(1.0) * cosh(0.5), -sin(1.0) * sinh(0.5));
    if (cabs(cosine - expected_cosine) > 1e-15) return 0;
    const double tan_denominator = cos(1.0) + cosh(0.5);
    const double complex expected_tangent = __builtin_complex(
        sin(1.0) / tan_denominator, sinh(0.5) / tan_denominator);
    if (cabs(ctan(0.5 + 0.25 * I) - expected_tangent) > 1e-15) return 0;
    const double complex expected_sinh = __builtin_complex(
        sinh(0.5) * cos(1.0), cosh(0.5) * sin(1.0));
    if (cabs(csinh(0.5 + 1.0 * I) - expected_sinh) > 1e-14) return 0;
    if (cabs(catanh(0.5 + 0.0 * I) - 0.5493061443340549) > 1e-14) return 0;
    const double complex arc_sine = casin(0.5 + 0.0 * I);
    if (fabs(creal(arc_sine) - 0.5235987755982989) > 1e-15
        || fabs(cimag(arc_sine)) > 1e-15) return 0;
    const double complex arc_tangent = catan(1.0 + 0.0 * I);
    if (fabs(creal(arc_tangent) - 0.7853981633974483) > 1e-15
        || fabs(cimag(arc_tangent)) > 1e-15) return 0;
    const double complex arc_hyperbolic = casinh(1.0 + 0.0 * I);
    if (fabs(creal(arc_hyperbolic) - 0.881373587019543) > 1e-14
        || fabs(cimag(arc_hyperbolic)) > 1e-15) return 0;
    if (cabs(cacosh(1.0 + 0.0 * I)) != 0.0) return 0;
    const double complex projected =
        cproj(__builtin_complex((double)INFINITY, -2.0));
    if (!isinf(creal(projected)) || !signbit(cimag(projected))) return 0;

    const float complex float_sine = csinf(__builtin_complex(0.5f, 0.25f));
    const float complex float_sine_expected = __builtin_complex(
        sinf(0.5f) * coshf(0.25f), cosf(0.5f) * sinhf(0.25f));
    if (cabsf(csubf(float_sine, float_sine_expected)) > 1e-6f) return 0;
    const float complex float_tangent = ctanf(__builtin_complex(0.5f, 0.25f));
    const float float_denominator = cosf(1.0f) + coshf(0.5f);
    const float complex float_tangent_expected = __builtin_complex(
        sinf(1.0f) / float_denominator, sinhf(0.5f) / float_denominator);
    if (cabsf(csubf(float_tangent, float_tangent_expected)) > 1e-6f) return 0;
    const float complex float_arc = casinf(__builtin_complex(0.5f, 0.0f));
    if (fabsf(crealf(float_arc) - 0.5235988f) > 1e-6f
        || fabsf(cimagf(float_arc)) > 1e-6f) return 0;
    const float complex float_projected =
        cprojf(__builtin_complex((float)INFINITY, -2.0f));
    if (!isinf(crealf(float_projected)) || !signbit(cimagf(float_projected)))
        return 0;

    const long double complex long_sine =
        csinl(__builtin_complex(0.5L, 0.25L));
    const long double complex long_sine_expected = __builtin_complex(
        sinl(0.5L) * coshl(0.25L), cosl(0.5L) * sinhl(0.25L));
    if (cabsl(csubl(long_sine, long_sine_expected)) > 1e-18L) return 0;
    const long double complex long_cosine =
        ccosl(__builtin_complex(0.5L, 0.25L));
    const long double complex long_cosine_expected = __builtin_complex(
        cosl(0.5L) * coshl(0.25L), -sinl(0.5L) * sinhl(0.25L));
    if (cabsl(csubl(long_cosine, long_cosine_expected)) > 1e-18L) return 0;
    const long double complex long_arc = casinl(__builtin_complex(0.5L, 0.0L));
    if (fabsl(creall(long_arc) - 0.5235987755982988731L) > 1e-18L
        || fabsl(cimagl(long_arc)) > 1e-19L) return 0;
    const long double complex long_hyperbolic =
        casinhl(__builtin_complex(1.0L, 0.0L));
    if (fabsl(creall(long_hyperbolic) - 0.8813735870195430252L) > 1e-17L
        || fabsl(cimagl(long_hyperbolic)) > 1e-19L) return 0;
    const long double complex long_projected =
        cprojl(__builtin_complex((long double)INFINITY, -2.0L));
    if (!isinf(creall(long_projected))
        || !signbit(cimagl(long_projected))) return 0;
    return 1;
}
#endif

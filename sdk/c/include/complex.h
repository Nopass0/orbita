#ifndef ORBITA_FREESTANDING_COMPLEX_H
#define ORBITA_FREESTANDING_COMPLEX_H

/* ISO C complex subset for x86-64 Orbita. C++ uses its own <complex>, which
 * this freestanding SDK does not ship, so the C complex macros stay C-only. */
#ifndef __cplusplus
#define complex _Complex
#define _Complex_I (__builtin_complex(0.0F, 1.0F))
#define I _Complex_I
#endif

#ifdef __cplusplus
extern "C" {
#endif

/* Real and imaginary parts, conjugate and magnitude. cabs scales like
 * hypot and does not overflow for large components. */
double creal(double _Complex value);
double cimag(double _Complex value);
double _Complex conj(double _Complex value);
double cabs(double _Complex value);
/* Argument in [-pi, pi]; zero for a zero value. */
double carg(double _Complex value);

/* Explicit arithmetic helpers (extensions; C also has the operators).
 * cdiv scales by the larger denominator component and reports a zero
 * divisor as NAN with EDOM. */
double _Complex cadd(double _Complex left, double _Complex right);
double _Complex csub(double _Complex left, double _Complex right);
double _Complex cmul(double _Complex left, double _Complex right);
double _Complex cdiv(double _Complex left, double _Complex right);

/* Transcendental core built from the real math subset:
 * cexp(x+iy) = exp(x)(cos y + i sin y), clog = log|z| + i arg z,
 * csqrt has nonnegative real part (imaginary zero keeps the input sign),
 * cpow(a,b) = cexp(b clog a). Branch cuts follow the principal values. */
double _Complex cexp(double _Complex value);
double _Complex clog(double _Complex value);
double _Complex csqrt(double _Complex value);
double _Complex cpow(double _Complex base, double _Complex power);

/* Trigonometric, hyperbolic and inverse families. The inverse functions
 * use the principal branches of csqrt and clog:
 * casin(z) = -i log(iz + sqrt(1 - z^2)),
 * cacos(z) = pi/2 - casin(z),
 * catan(z) = (i/2) log((i + z)/(i - z)),
 * casinh(z) = log(z + sqrt(z^2 + 1)),
 * cacosh(z) = log(z + sqrt(z + 1) sqrt(z - 1)),
 * catanh(z) = (1/2) log((1 + z)/(1 - z)).
 * cproj maps an infinite component to (+inf, copysign(0, imag)). */
double _Complex csin(double _Complex value);
double _Complex ccos(double _Complex value);
double _Complex ctan(double _Complex value);
double _Complex csinh(double _Complex value);
double _Complex ccosh(double _Complex value);
double _Complex ctanh(double _Complex value);
double _Complex casin(double _Complex value);
double _Complex cacos(double _Complex value);
double _Complex catan(double _Complex value);
double _Complex casinh(double _Complex value);
double _Complex cacosh(double _Complex value);
double _Complex catanh(double _Complex value);
double _Complex cproj(double _Complex value);

#ifdef __cplusplus
}
#endif

#endif

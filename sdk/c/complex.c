/* Complex arithmetic and the transcendental core over the real math subset. */
#include "complex.h"
#include "math.h"
#include "errno.h"

double creal(double complex value) {
    return __real__ value;
}

double cimag(double complex value) {
    return __imag__ value;
}

double complex conj(double complex value) {
    return __builtin_complex(__real__ value, -__imag__ value);
}

double carg(double complex value) {
    return atan2(cimag(value), creal(value));
}

double cabs(double complex value) {
    return hypot(creal(value), cimag(value));
}

double complex cadd(double complex left, double complex right) {
    return __builtin_complex(creal(left) + creal(right), cimag(left) + cimag(right));
}

double complex csub(double complex left, double complex right) {
    return __builtin_complex(creal(left) - creal(right), cimag(left) - cimag(right));
}

/* Written out so the freestanding link never needs compiler-rt's __muldc3. */
double complex cmul(double complex left, double complex right) {
    const double ar = creal(left), ai = cimag(left);
    const double br = creal(right), bi = cimag(right);
    return __builtin_complex(ar * br - ai * bi, ar * bi + ai * br);
}

/* Smith's algorithm keeps the intermediate values bounded. */
double complex cdiv(double complex left, double complex right) {
    const double ar = creal(left), ai = cimag(left);
    const double br = creal(right), bi = cimag(right);
    if (fabs(br) >= fabs(bi)) {
        if (br == 0.0) {
            errno = EDOM;
            return __builtin_complex(NAN, NAN);
        }
        const double ratio = bi / br;
        const double denominator = br + bi * ratio;
        return __builtin_complex((ar + ai * ratio) / denominator,
                                 (ai - ar * ratio) / denominator);
    }
    const double ratio = br / bi;
    const double denominator = bi + br * ratio;
    return __builtin_complex((ar * ratio + ai) / denominator,
                             (ai * ratio - ar) / denominator);
}

double complex cexp(double complex value) {
    const double magnitude = exp(creal(value));
    return __builtin_complex(magnitude * cos(cimag(value)),
                             magnitude * sin(cimag(value)));
}

double complex clog(double complex value) {
    return __builtin_complex(log(cabs(value)), carg(value));
}

double complex csqrt(double complex value) {
    const double x = creal(value), y = cimag(value);
    if (x == 0.0 && y == 0.0) return __builtin_complex(0.0, y);
    if (x == 0.0) {
        /* Symmetric components keep the squared real part exactly zero. */
        const double symmetric = sqrt(fabs(y) / 2.0);
        return __builtin_complex(symmetric, copysign(symmetric, y));
    }
    const double radius = hypot(x, y);
    /* Pick the branch without cancellation: r + x is huge when x < 0,
     * while r - x is huge when x > 0. */
    if (x > 0.0) {
        const double real = sqrt((radius + x) / 2.0);
        return __builtin_complex(real, y / (2.0 * real));
    }
    const double imaginary = sqrt((radius - x) / 2.0);
    const double real = fabs(y) / (2.0 * imaginary);
    return __builtin_complex(real, copysign(imaginary, y));
}

double complex cpow(double complex base, double complex power) {
    return cexp(cmul(power, clog(base)));
}

double complex csin(double complex value) {
    const double x = creal(value), y = cimag(value);
    return __builtin_complex(sin(x) * cosh(y), cos(x) * sinh(y));
}

double complex ccos(double complex value) {
    const double x = creal(value), y = cimag(value);
    return __builtin_complex(cos(x) * cosh(y), -sin(x) * sinh(y));
}

double complex ctan(double complex value) {
    return cdiv(csin(value), ccos(value));
}

double complex csinh(double complex value) {
    const double x = creal(value), y = cimag(value);
    return __builtin_complex(sinh(x) * cos(y), cosh(x) * sin(y));
}

double complex ccosh(double complex value) {
    const double x = creal(value), y = cimag(value);
    return __builtin_complex(cosh(x) * cos(y), sinh(x) * sin(y));
}

double complex ctanh(double complex value) {
    return cdiv(csinh(value), ccosh(value));
}

/* -i log(iz + sqrt(1 - z^2)) with the principal square root and log. */
double complex casin(double complex value) {
    const double complex one = __builtin_complex(1.0, 0.0);
    const double complex imaginary_value =
        __builtin_complex(-cimag(value), creal(value));
    const double complex inside = cadd(
        imaginary_value, csqrt(csub(one, cmul(value, value))));
    const double complex logarithm = clog(inside);
    return __builtin_complex(cimag(logarithm), -creal(logarithm));
}

double complex cacos(double complex value) {
    const double complex half_pi = __builtin_complex(1.57079632679489661923, 0.0);
    return csub(half_pi, casin(value));
}

/* (i/2) log((i + z) / (i - z)). */
double complex catan(double complex value) {
    const double complex imaginary_unit = __builtin_complex(0.0, 1.0);
    const double complex logarithm = clog(cdiv(
        cadd(imaginary_unit, value), csub(imaginary_unit, value)));
    return __builtin_complex(-0.5 * cimag(logarithm), 0.5 * creal(logarithm));
}

double complex casinh(double complex value) {
    const double complex one = __builtin_complex(1.0, 0.0);
    return clog(cadd(value, csqrt(cadd(cmul(value, value), one))));
}

double complex cacosh(double complex value) {
    const double complex one = __builtin_complex(1.0, 0.0);
    return clog(cadd(value,
                     cmul(csqrt(cadd(value, one)), csqrt(csub(value, one)))));
}

double complex catanh(double complex value) {
    const double complex one = __builtin_complex(1.0, 0.0);
    const double complex logarithm = clog(cdiv(
        cadd(one, value), csub(one, value)));
    return __builtin_complex(0.5 * creal(logarithm), 0.5 * cimag(logarithm));
}

double complex cproj(double complex value) {
    if (isinf(creal(value)) || isinf(cimag(value)))
        return __builtin_complex((double)INFINITY, copysign(0.0, cimag(value)));
    return value;
}

/* ---- float variants: compute through the double core ---- */
#define ORB_FLOAT_UNARY(name) \
    float complex name##f(float complex value) { \
        const double complex wide = name(__builtin_complex( \
            (double)__real__ value, (double)__imag__ value)); \
        return __builtin_complex((float)__real__ wide, (float)__imag__ wide); \
    }
#define ORB_FLOAT_BINARY(name) \
    float complex name##f(float complex left, float complex right) { \
        const double complex wide = name( \
            __builtin_complex((double)__real__ left, (double)__imag__ left), \
            __builtin_complex((double)__real__ right, (double)__imag__ right)); \
        return __builtin_complex((float)__real__ wide, (float)__imag__ wide); \
    }

float crealf(float complex value) { return __real__ value; }
float cimagf(float complex value) { return __imag__ value; }
float complex conjf(float complex value) {
    return __builtin_complex(__real__ value, -__imag__ value);
}
float cabsf(float complex value) {
    return (float)cabs(__builtin_complex((double)__real__ value,
                                         (double)__imag__ value));
}
float cargf(float complex value) {
    return atan2f(__imag__ value, __real__ value);
}
ORB_FLOAT_BINARY(cadd)
ORB_FLOAT_BINARY(csub)
ORB_FLOAT_BINARY(cmul)
ORB_FLOAT_BINARY(cdiv)
ORB_FLOAT_BINARY(cpow)
ORB_FLOAT_UNARY(cexp)
ORB_FLOAT_UNARY(clog)
ORB_FLOAT_UNARY(csqrt)
ORB_FLOAT_UNARY(csin)
ORB_FLOAT_UNARY(ccos)
ORB_FLOAT_UNARY(ctan)
ORB_FLOAT_UNARY(csinh)
ORB_FLOAT_UNARY(ccosh)
ORB_FLOAT_UNARY(ctanh)
ORB_FLOAT_UNARY(casin)
ORB_FLOAT_UNARY(cacos)
ORB_FLOAT_UNARY(catan)
ORB_FLOAT_UNARY(casinh)
ORB_FLOAT_UNARY(cacosh)
ORB_FLOAT_UNARY(catanh)
ORB_FLOAT_UNARY(cproj)

/* ---- long double variants: native x87 precision ---- */
static long double complex ld_make(long double real, long double imaginary) {
    return __builtin_complex(real, imaginary);
}

static long double ld_copysign(long double magnitude, long double sign) {
    return signbit(sign) ? -fabsl(magnitude) : fabsl(magnitude);
}

static long double ld_abs(long double real, long double imaginary) {
    real = fabsl(real);
    imaginary = fabsl(imaginary);
    if (isinf(real) || isinf(imaginary)) return (long double)INFINITY;
    if (isnan(real) || isnan(imaginary)) return (long double)NAN;
    if (real < imaginary) {
        const long double swap = real;
        real = imaginary;
        imaginary = swap;
    }
    if (real == 0.0L) return 0.0L;
    const long double ratio = imaginary / real;
    return real * sqrtl(1.0L + ratio * ratio);
}

long double creall(long double complex value) { return __real__ value; }
long double cimagl(long double complex value) { return __imag__ value; }
long double complex conjl(long double complex value) {
    return ld_make(__real__ value, -__imag__ value);
}
long double cabsl(long double complex value) {
    return ld_abs(__real__ value, __imag__ value);
}
long double cargl(long double complex value) {
    return atan2l(__imag__ value, __real__ value);
}

long double complex caddl(long double complex left, long double complex right) {
    return ld_make(__real__ left + __real__ right,
                   __imag__ left + __imag__ right);
}
long double complex csubl(long double complex left, long double complex right) {
    return ld_make(__real__ left - __real__ right,
                   __imag__ left - __imag__ right);
}
long double complex cmull(long double complex left, long double complex right) {
    const long double ar = __real__ left, ai = __imag__ left;
    const long double br = __real__ right, bi = __imag__ right;
    return ld_make(ar * br - ai * bi, ar * bi + ai * br);
}
long double complex cdivl(long double complex left, long double complex right) {
    const long double ar = __real__ left, ai = __imag__ left;
    const long double br = __real__ right, bi = __imag__ right;
    if (fabsl(br) >= fabsl(bi)) {
        if (br == 0.0L) {
            errno = EDOM;
            return ld_make((long double)NAN, (long double)NAN);
        }
        const long double ratio = bi / br;
        const long double denominator = br + bi * ratio;
        return ld_make((ar + ai * ratio) / denominator,
                       (ai - ar * ratio) / denominator);
    }
    const long double ratio = br / bi;
    const long double denominator = bi + br * ratio;
    return ld_make((ar * ratio + ai) / denominator,
                   (ai * ratio - ar) / denominator);
}

long double complex cexpl(long double complex value) {
    const long double magnitude = expl(__real__ value);
    return ld_make(magnitude * cosl(__imag__ value),
                   magnitude * sinl(__imag__ value));
}
long double complex clogl(long double complex value) {
    return ld_make(logl(ld_abs(__real__ value, __imag__ value)),
                   atan2l(__imag__ value, __real__ value));
}
long double complex csqrtl(long double complex value) {
    const long double x = __real__ value, y = __imag__ value;
    if (x == 0.0L && y == 0.0L) return ld_make(0.0L, y);
    if (x == 0.0L) {
        const long double symmetric = sqrtl(fabsl(y) / 2.0L);
        return ld_make(symmetric, ld_copysign(symmetric, y));
    }
    const long double radius = ld_abs(x, y);
    if (x > 0.0L) {
        const long double real = sqrtl((radius + x) / 2.0L);
        return ld_make(real, y / (2.0L * real));
    }
    const long double imaginary = sqrtl((radius - x) / 2.0L);
    return ld_make(fabsl(y) / (2.0L * imaginary),
                   ld_copysign(imaginary, y));
}
long double complex cpowl(long double complex base, long double complex power) {
    return cexpl(cmull(power, clogl(base)));
}

long double complex csinl(long double complex value) {
    const long double x = __real__ value, y = __imag__ value;
    return ld_make(sinl(x) * coshl(y), cosl(x) * sinhl(y));
}
long double complex ccosl(long double complex value) {
    const long double x = __real__ value, y = __imag__ value;
    return ld_make(cosl(x) * coshl(y), -sinl(x) * sinhl(y));
}
long double complex ctanl(long double complex value) {
    return cdivl(csinl(value), ccosl(value));
}
long double complex csinhl(long double complex value) {
    const long double x = __real__ value, y = __imag__ value;
    return ld_make(sinhl(x) * cosl(y), coshl(x) * sinl(y));
}
long double complex ccoshl(long double complex value) {
    const long double x = __real__ value, y = __imag__ value;
    return ld_make(coshl(x) * cosl(y), sinhl(x) * sinl(y));
}
long double complex ctanhl(long double complex value) {
    return cdivl(csinhl(value), ccoshl(value));
}
long double complex casinl(long double complex value) {
    const long double complex one = ld_make(1.0L, 0.0L);
    const long double complex imaginary_value =
        ld_make(-__imag__ value, __real__ value);
    const long double complex inside = caddl(
        imaginary_value, csqrtl(csubl(one, cmull(value, value))));
    const long double complex logarithm = clogl(inside);
    return ld_make(__imag__ logarithm, -__real__ logarithm);
}
long double complex cacosl(long double complex value) {
    const long double complex half_pi =
        ld_make(1.5707963267948966192313216916397514L, 0.0L);
    return csubl(half_pi, casinl(value));
}
long double complex catanl(long double complex value) {
    const long double complex imaginary_unit = ld_make(0.0L, 1.0L);
    const long double complex logarithm = clogl(cdivl(
        caddl(imaginary_unit, value), csubl(imaginary_unit, value)));
    return ld_make(-0.5L * __imag__ logarithm, 0.5L * __real__ logarithm);
}
long double complex casinhl(long double complex value) {
    const long double complex one = ld_make(1.0L, 0.0L);
    return clogl(caddl(value, csqrtl(caddl(cmull(value, value), one))));
}
long double complex cacoshl(long double complex value) {
    const long double complex one = ld_make(1.0L, 0.0L);
    return clogl(caddl(value, cmull(csqrtl(caddl(value, one)),
                                    csqrtl(csubl(value, one)))));
}
long double complex catanhl(long double complex value) {
    const long double complex one = ld_make(1.0L, 0.0L);
    const long double complex logarithm = clogl(cdivl(
        caddl(one, value), csubl(one, value)));
    return ld_make(0.5L * __real__ logarithm, 0.5L * __imag__ logarithm);
}
long double complex cprojl(long double complex value) {
    if (isinf(__real__ value) || isinf(__imag__ value))
        return ld_make((long double)INFINITY,
                       ld_copysign(0.0L, __imag__ value));
    return value;
}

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

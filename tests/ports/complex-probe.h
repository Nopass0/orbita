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
    return 1;
}
#endif

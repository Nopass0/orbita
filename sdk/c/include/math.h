#ifndef ORBITA_FREESTANDING_MATH_H
#define ORBITA_FREESTANDING_MATH_H

/* Core ISO C math subset for x86-64 Orbita: exact rounding, remainder,
 * hardware square root and the classification macros. No libm is linked. */

#define FP_NAN 0
#define FP_INFINITE 1
#define FP_ZERO 2
#define FP_SUBNORMAL 3
#define FP_NORMAL 4

#define INFINITY (__builtin_inff())
#define NAN (__builtin_nanf(""))
#define HUGE_VAL (__builtin_huge_val())
#define HUGE_VALF (__builtin_huge_valf())
#define HUGE_VALL (__builtin_huge_vall())
#define FP_ILOGB0 (-2147483647 - 1)
#define FP_ILOGBNAN 2147483647

/* Type-generic compiler operations; they never call a library function. */
#define fpclassify(value) __builtin_fpclassify(FP_NAN, FP_INFINITE, FP_NORMAL, FP_SUBNORMAL, FP_ZERO, (value))
#define isfinite(value) __builtin_isfinite(value)
#define isinf(value) __builtin_isinf(value)
#define isnan(value) __builtin_isnan(value)
#define isnormal(value) __builtin_isnormal(value)
#define signbit(value) __builtin_signbit(value)
#define isgreater(left, right) __builtin_isgreater((left), (right))
#define isgreaterequal(left, right) __builtin_isgreaterequal((left), (right))
#define isless(left, right) __builtin_isless((left), (right))
#define islessequal(left, right) __builtin_islessequal((left), (right))
#define islessgreater(left, right) __builtin_islessgreater((left), (right))
#define isunordered(left, right) __builtin_isunordered((left), (right))

#ifdef __cplusplus
extern "C" {
#endif

/* Absolute value and sign transfer preserve the result's sign bit. */
double fabs(double value);
float fabsf(float value);
double copysign(double magnitude, double sign);
float copysignf(float magnitude, float sign);

/* Round toward -infinity, +infinity, zero, or the nearest integer with
 * halfway values away from zero. The integer-valued result is exact. */
double floor(double value);
float floorf(float value);
double ceil(double value);
float ceilf(float value);
double trunc(double value);
float truncf(float value);
double round(double value);
float roundf(float value);

/* IEEE square root using the x86 sqrtsd/sqrtss instruction. A negative
 * operand returns NAN and sets EDOM; -0.0 returns -0.0. */
double sqrt(double value);
float sqrtf(float value);

/* Exact floating remainder of numerator / denominator. A zero denominator,
 * infinite numerator or NaN operand returns NAN and sets EDOM. An infinite
 * denominator returns the numerator unchanged. The result has the
 * numerator's sign, including signed zero. */
double fmod(double numerator, double denominator);
float fmodf(float numerator, float denominator);

/* Smaller/larger operand, ignoring a NaN operand. For equal zeros the
 * result follows IEEE 754: fmin keeps -0.0 and fmax keeps +0.0. */
double fmin(double left, double right);
float fminf(float left, float right);
double fmax(double left, double right);
float fmaxf(float left, float right);

/* Scaled sqrt(x^2 + y^2) without intermediate overflow. An infinite
 * operand wins over a NaN one, as required by ISO C. */
double hypot(double x, double y);
float hypotf(float x, float y);

/* Decomposition and scaling. frexp returns a fraction in [0.5, 1) and
 * writes the corresponding exponent; ldexp/scalbn multiply by a power of
 * two with gradual underflow. The float variants report ERANGE for
 * finite nonzero inputs outside the float range or rounded to zero,
 * even if the intermediate double is representable. modf splits into
 * integral and signed fractional parts. */
double frexp(double value, int *exponent);
float frexpf(float value, int *exponent);
double ldexp(double value, int exponent);
float ldexpf(float value, int exponent);
double scalbn(double value, int exponent);
float scalbnf(float value, int exponent);
double scalbln(double value, long exponent);
float scalblnf(float value, long exponent);
double modf(double value, double *integral);
float modff(float value, float *integral);

/* Unbiased binary exponent and the next representable value. nextafter
 * returns the adjacent value in the direction of the second argument;
 * nexttoward does the same with an extended-precision destination. */
double logb(double value);
float logbf(float value);
int ilogb(double value);
int ilogbf(float value);
double nextafter(double from, double to);
float nextafterf(float from, float to);
double nexttoward(double from, long double to);
float nexttowardf(float from, long double to);

/* Rounding with the current direction, the nearest-even IEEE remainder,
 * and the combined quotient low bits for remquo. */
double rint(double value);
float rintf(float value);
double nearbyint(double value);
float nearbyintf(float value);
long lrint(double value);
long lrintf(float value);
long long llrint(double value);
long long llrintf(float value);
long lround(double value);
long lroundf(float value);
long long llround(double value);
long long llroundf(float value);
double remainder(double numerator, double denominator);
float remainderf(float numerator, float denominator);
double remquo(double numerator, double denominator, int *quotient);
float remquof(float numerator, float denominator, int *quotient);

/* Positive difference, fused multiply-add and NaN with an ignored tag. */
double fdim(double left, double right);
float fdimf(float left, float right);
double fma(double left, double right, double addend);
float fmaf(float left, float right, float addend);
double nan(const char *tag);
float nanf(const char *tag);

/* Error function and Gamma family in double/float. lgamma writes the sign
 * of Gamma(x) to signgam and to the optional lgamma_r output. */
double erf(double value);
float erff(float value);
double erfc(double value);
float erfcf(float value);
double tgamma(double value);
float tgammaf(float value);
double lgamma(double value);
float lgammaf(float value);
double lgamma_r(double value, int *sign);
float lgammaf_r(float value, int *sign);
extern int signgam;

/* Transcendental core in double-double arithmetic. Results are within a
 * few ulp of the correctly rounded value (the host test reports the bound);
 * domains follow ISO C and set errno (EDOM/ERANGE) where C permits it.
 * Trigonometric reduction is bounded to |x| <= 2^30; larger finite inputs
 * return NAN with EDOM. float variants round the double result once. */
double exp(double value);
float expf(float value);
double exp2(double value);
float exp2f(float value);
double log(double value);
float logf(float value);
double log2(double value);
float log2f(float value);
double log10(double value);
float log10f(float value);
double pow(double base, double power);
float powf(float base, float power);
double sin(double value);
float sinf(float value);
double cos(double value);
float cosf(float value);
double tan(double value);
float tanf(float value);
double atan(double value);
float atanf(float value);
double atan2(double y, double x);
float atan2f(float y, float x);
double asin(double value);
float asinf(float value);
double acos(double value);
float acosf(float value);
double sinh(double value);
float sinhf(float value);
double cosh(double value);
float coshf(float value);
double tanh(double value);
float tanhf(float value);

/* Inverse hyperbolic functions and the accurate small-argument helpers.
 * Domains follow ISO C: acosh needs x >= 1, atanh |x| <= 1, log1p x >= -1. */
double acosh(double value);
float acoshf(float value);
double asinh(double value);
float asinhf(float value);
double atanh(double value);
float atanhf(float value);
double expm1(double value);
float expm1f(float value);
double log1p(double value);
float log1pf(float value);
double cbrt(double value);
float cbrtf(float value);
float acosf(float value);
float asinf(float value);

/* long double variants. The ELF target uses the x87 80-bit format; the
 * rounding helpers fall back to double precision when the host represents
 * long double as double. Same domains and error reporting as the double
 * versions; transcendental results come from the x87 extended instructions. */
long double fabsl(long double value);
long double floorl(long double value);
long double ceill(long double value);
long double truncl(long double value);
long double roundl(long double value);
long double sqrtl(long double value);
long double fmodl(long double numerator, long double denominator);
long double expl(long double value);
long double exp2l(long double value);
long double logl(long double value);
long double log2l(long double value);
long double log10l(long double value);
long double powl(long double base, long double power);
long double sinl(long double value);
long double cosl(long double value);
long double tanl(long double value);
long double atanl(long double value);
long double atan2l(long double y, long double x);
long double asinl(long double value);
long double acosl(long double value);
long double sinhl(long double value);
long double coshl(long double value);
long double tanhl(long double value);
long double acoshl(long double value);
long double asinhl(long double value);
long double atanhl(long double value);
long double expm1l(long double value);
long double log1pl(long double value);
long double cbrtl(long double value);
long double hypotl(long double x, long double y);
long double fminl(long double left, long double right);
long double fmaxl(long double left, long double right);

/* Extended decomposition, rounding, remainder, Gamma and error functions.
 * On the ELF target long double is the x87 80-bit format; the Gamma and
 * error wrappers reuse the double core and therefore promise double
 * precision, while frexp/ldexp/nextafter preserve all 64 significand bits. */
long double copysignl(long double magnitude, long double sign);
long double frexpl(long double value, int *exponent);
long double ldexpl(long double value, int exponent);
long double scalbnl(long double value, int exponent);
long double scalblnl(long double value, long exponent);
long double modfl(long double value, long double *integral);
long double logbl(long double value);
int ilogbl(long double value);
long double nextafterl(long double from, long double to);
long double nexttowardl(long double from, long double to);
long double rintl(long double value);
long double nearbyintl(long double value);
long lrintl(long double value);
long long llrintl(long double value);
long lroundl(long double value);
long long llroundl(long double value);
long double remainderl(long double numerator, long double denominator);
long double remquol(long double numerator, long double denominator, int *quotient);
long double fdiml(long double left, long double right);
long double fmal(long double left, long double right, long double addend);
long double nanl(const char *tag);
long double erfl(long double value);
long double erfcl(long double value);
long double tgammal(long double value);
long double lgammal(long double value);
long double lgammal_r(long double value, int *sign);

#ifdef __cplusplus
}
#endif

#endif

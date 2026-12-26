/* Host check of the <cmath> overloads and classification replacements. */
#include <cassert>
#include <cfloat>
#include <cmath>
#include <cstdint>
#include <type_traits>

static_assert(std::is_same<decltype(std::sqrt(1.0f)), float>::value, "sqrt(float)");
static_assert(std::is_same<decltype(std::sqrt(1.0)), double>::value, "sqrt(double)");
static_assert(std::is_same<decltype(std::sqrt(1.0L)), long double>::value, "sqrt(long double)");
static_assert(std::is_same<decltype(std::abs(1.0f)), float>::value, "abs(float)");
static_assert(std::is_same<decltype(std::abs(1.0L)), long double>::value, "abs(long double)");
static_assert(std::is_same<decltype(std::abs(1)), int>::value, "abs(int)");
static_assert(std::is_same<decltype(std::abs(1L)), long>::value, "abs(long)");
static_assert(std::is_same<decltype(std::abs(1LL)), long long>::value, "abs(long long)");
static_assert(std::is_same<decltype(std::abs(1u)), unsigned int>::value, "abs(unsigned int)");
static_assert(std::is_same<decltype(std::abs(1UL)), unsigned long>::value, "abs(unsigned long)");
static_assert(std::is_same<decltype(std::abs(1ULL)), unsigned long long>::value, "abs(unsigned long long)");
static_assert(std::is_same<decltype(std::pow(1.0f, 2.0f)), float>::value, "pow(float)");
static_assert(std::is_same<decltype(std::lround(1.0L)), long>::value, "lround(long double)");

int main() {
    assert(std::sqrt(4.0f) == 2.0f);
    assert(std::sqrt(4.0L) == 2.0L);
    assert(std::sin(0.0f) == 0.0f && std::sin(0.0L) == 0.0L);
    assert(std::cos(0.0) == 1.0);
    assert(std::exp(0.0L) == 1.0L);
    assert(std::log(1.0f) == 0.0f);
    assert(std::pow(2.0f, 10.0f) == 1024.0f);
    assert(std::atan2(0.0f, 1.0f) == 0.0f);
    assert(std::fmod(7.5L, 2.0L) == 1.5L);
    assert(std::copysign(3.0f, -1.0f) == -3.0f);

    assert(std::floor(-1.5f) == -2.0f);
    assert(std::ceil(-1.5L) == -1.0L);
    assert(std::trunc(-1.9) == -1.0);
    assert(std::round(2.5f) == 3.0f);
    assert(std::rint(2.5L) == 2.0L);
    assert(std::lround(2.6f) == 3L);
    assert(std::llrint(2.4L) == 2LL);
    assert(std::lround(-2.6) == -3L);

    assert(std::abs(-3.5f) == 3.5f);
    assert(std::abs(-3.5L) == 3.5L);
    assert(std::abs(-7) == 7);
    assert(std::abs(-7L) == 7L);
    assert(std::abs(-7LL) == 7LL);
#if defined(__clang__)
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wabsolute-value"
#endif
    assert(std::abs(0u) == 0u);
    assert(std::abs(123u) == 123u);
    assert(std::abs(4294967295u) == 4294967295u);
    assert(std::abs(0UL) == 0UL);
    assert(std::abs(~0UL) == ~0UL);
    assert(std::abs(0ULL) == 0ULL);
    assert(std::abs(0xFFFFFFFFFFFFFFFFULL) == 0xFFFFFFFFFFFFFFFFULL);
#if defined(__clang__)
#pragma clang diagnostic pop
#endif
    assert(std::fabs(-2.5) == 2.5);

    assert(std::fmin(1.0f, 2.0f) == 1.0f);
    assert(std::fmax(1.0L, 2.0L) == 2.0L);
    assert(std::hypot(3.0f, 4.0f) == 5.0f);
    assert(std::hypot(3.0L, 4.0L) == 5.0L);
    assert(std::fdim(5.0f, 2.0f) == 3.0f);
    assert(std::fma(2.0f, 3.0f, 4.0f) == 10.0f);
    assert(std::acosh(1.0L) == 0.0L);
    assert(std::expm1(0.0L) == 0.0L);
    assert(std::log1p(0.0f) == 0.0f);
    assert(std::cbrt(27.0f) == 3.0f);
    assert(std::acosh(2.0L) > 1.3169578969248167L && std::acosh(2.0L) < 1.3169578969248169L);
    assert(std::asinh(1.0L) > 0.8813735870195429L && std::asinh(1.0L) < 0.8813735870195431L);
    assert(std::atanh(0.5L) > 0.5493061443340548L && std::atanh(0.5L) < 0.5493061443340550L);
    assert(std::expm1(1.0L) > 1.718281828459045L && std::expm1(1.0L) < 1.718281828459046L);
    assert(std::log1p(1.0L) > 0.6931471805599452L && std::log1p(1.0L) < 0.6931471805599454L);
    assert(std::cbrt(-8.0L) == -2.0L);
    assert(std::fmin(1.0L, 2.0L) == 1.0L && std::fmax(1.0L, 2.0L) == 2.0L);
    assert(std::hypot(5.0L, 12.0L) == 13.0L);
#if LDBL_MANT_DIG > DBL_MANT_DIG
    assert(std::acosh(1.0L + 1e-18L) > 1.0e-9L);
    assert(std::asinh(1e-18L) > 0.99e-18L && std::asinh(1e-18L) < 1.01e-18L);
    assert(std::atanh(1e-18L) > 0.99e-18L && std::atanh(1e-18L) < 1.01e-18L);
    assert(std::expm1(1e-18L) > 0.99e-18L && std::expm1(1e-18L) < 1.01e-18L);
    assert(std::log1p(1e-18L) > 0.99e-18L && std::log1p(1e-18L) < 1.01e-18L);
#endif

    int exponent = 0;
    assert(std::frexp(8.0L, &exponent) == 0.5L && exponent == 4);
    float integral = 0;
    assert(std::modf(1.25f, &integral) == 0.25f && integral == 1.0f);
    int quotient = 0;
    assert(std::remquo(7.0f, 2.0f, &quotient) == -1.0f);
    assert((quotient & 3) == 0);
    assert(std::scalbn(1.0f, 3) == 8.0f);
    assert(std::ldexp(1.0L, 4) == 16.0L);

    assert(std::isfinite(1.0));
    assert(std::isfinite(1.0f));
    assert(std::isfinite(1.0L));
    assert(!std::isfinite(INFINITY));
    assert(std::isinf(INFINITY));
    assert(std::isnan(std::nan("")));
    assert(std::signbit(-0.0));
    assert(!std::signbit(0.0));
    assert(std::fpclassify(0.0) == FP_ZERO);
    assert(std::fpclassify(1.0f) == FP_NORMAL);
    assert(std::fpclassify(std::nan("")) == FP_NAN);
    assert(std::isgreater(2.0, 1.0));
    assert(std::isgreater(2, 1));
    assert(std::isgreaterequal(1.0f, 1.0f));
    assert(std::isless(1.0L, 2.0L));
    assert(std::islessequal(1.0, 1.0));
    assert(!std::islessgreater(1.0, 1.0));
    assert(!std::isunordered(1.0, 2.0));
    assert(std::isunordered(std::nan(""), 1.0));

    const float low = std::nextafter(1.0f, 2.0f);
    assert(low > 1.0f);
    const long double toward = std::nexttoward(1.0L, 2.0L);
    assert(toward > 1.0L);
    return 0;
}

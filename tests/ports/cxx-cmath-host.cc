/* Host check of the <cmath> overloads and classification replacements. */
#include <cassert>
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

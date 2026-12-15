/* Host compile/run check for the C++ wrappers around the C headers. */
#include <cassert>
#include <cctype>
#include <cerrno>
#include <cfloat>
#include <cinttypes>
#include <climits>
#include <cstdarg>
#include <cstddef>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <cwchar>
#include <cwctype>

#include "assert-mode-probe.h"

static int host_errno_slot;
extern "C" int *orb_errno_location(void) { return &host_errno_slot; }

int main() {
    assert(2 + 2 == 4);
    if (!assert_mode_probe()) return 9;
    if (std::strlen("orbita") != 6 || std::strcmp("a", "b") >= 0) return 1;
    char *copy = static_cast<char *>(std::malloc(8));
    if (copy == nullptr) return 2;
    std::strcpy(copy, "bytes");
    if (std::strlen(copy) != 5) return 2;
    std::free(copy);
    if (!std::isalpha('A') || std::isdigit('A')) return 3;
    if (std::tolower('Q') != 'q' || std::toupper('q') != 'Q') return 3;
    if (std::strtol("2a", nullptr, 16) != 42 || std::atoll("-7") != -7) return 4;
    if (std::abs(-5) != 5 || std::labs(-6L) != 6L) return 4;
#if defined(__clang__)
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wabsolute-value"
#endif
    if (std::abs(123u) != 123u || std::abs(4294967295u) != 4294967295u) return 4;
    if (std::abs(123UL) != 123UL || std::abs(~0UL) != ~0UL) return 4;
    if (std::abs(123ULL) != 123ULL
        || std::abs(0xFFFFFFFFFFFFFFFFULL) != 0xFFFFFFFFFFFFFFFFULL) return 4;
#if defined(__clang__)
#pragma clang diagnostic pop
#endif
    if (std::abs(-5LL) != 5LL || std::labs(-6L) != 6L) return 4;
    if (std::wcslen(L"wide") != 4 || !std::iswalpha(L'A')) return 5;
    if (std::towupper(L'z') != L'Z') return 5;
    if (CHAR_BIT != 8 || FLT_RADIX != 2) return 6;
    std::intmax_t greatest = INTMAX_MAX;
    std::uintptr_t address = reinterpret_cast<std::uintptr_t>(&greatest);
    if (address == 0 || sizeof(std::intmax_t) < 8) return 7;
    errno = 0;
    std::div_t part = std::div(7, 2);
    if (part.quot != 3 || part.rem != 1) return 8;
    std::va_list list;
    (void)list;
    std::size_t count = 0;
    (void)count;
    return 0;
}

#include <array>
#include <orbita.h>

extern "C" int orb_app_main() {
    constexpr std::array<int, 3> parts{{12, 13, 17}};
    int total = 0;
    for (const auto part : parts) total += part;
    const char line[] = "Hello from native C++17";
    if (orb_stdout_ascii(line, sizeof line - 1)) return 1;
    return total;
}

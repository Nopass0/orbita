// Optional work inside the initial browser batch. No clock or timing data
// is exposed to JavaScript. Only fixed-size aggregates leave the worker.
#pragma once
#include <algorithm>
#include <cstdint>
#include <ctime>

namespace orbita {
__attribute__((used,retain,aligned(16)))
static const char timing_protocol[] = "OBV1:TIMING__001";
constexpr std::uint8_t kTiming = 0x20;

class Timing {
public:
    enum Phase { Setup, Bootstrap, Message, Script, Module, Ready, Flush, Count };
    std::uint32_t calls[Count]{}, us[Count]{};

private:
    Phase phase = Setup;
    std::uint64_t start = UINT64_MAX;

    static std::uint64_t micros() {
        std::timespec t{};
        if (clock_gettime(CLOCK_MONOTONIC, &t) != 0 || t.tv_sec < 0 ||
            t.tv_nsec < 0 || t.tv_nsec >= 1000000000) return UINT64_MAX;
        const auto sec = std::uint64_t(t.tv_sec);
        const auto frac = std::uint64_t(t.tv_nsec) / 1000;
        if (sec > (UINT64_MAX - frac) / 1000000) return UINT64_MAX;
        return sec * 1000000 + frac;
    }

public:
    void resume() { start = micros(); }
    void begin(Phase next) {
        phase = next;
        if (calls[phase] != UINT32_MAX) ++calls[phase];
        resume();
    }
    void pause() {
        if (start == UINT64_MAX) return;
        const auto end = micros();
        if (end != UINT64_MAX && end > start) {
            const std::uint64_t room = UINT32_MAX - us[phase];
            us[phase] += std::uint32_t(std::min(room, end - start));
        }
        start = UINT64_MAX;
    }
};
} // namespace orbita

// One private browser process, one bounded account for immutable source
// packets retained by V8. SDK, terminal and module delivery stay unchanged.
#pragma once
#include "v8-values.h"
#include <atomic>
#include <new>

namespace orbita {
#if defined(ORBITA_V8_STATIC) && defined(ORBITA_NATIVE_V8)
class ScriptText final : public v8::String::ExternalOneByteStringResource {
    static constexpr size_t overhead = 4096;
    static constexpr size_t ceiling = kClassic + overhead;
    static_assert(ceiling <= kRequest && kClassic <= v8::String::kMaxLength);
    static inline std::atomic<size_t> live{0};
    const size_t offset;
    Bytes storage;

    ScriptText(Bytes &packet, size_t prefix) : offset(prefix) {
        // Only the final command can take ownership. Discard the header
        // and any preceding document or URL commands, already processed.
        std::fill_n(packet.begin(), prefix, 0);
        storage.swap(packet);
    }
public:
    ~ScriptText() override {
        const size_t bytes = storage.capacity();
        Bytes().swap(storage);
        live.fetch_sub(bytes, std::memory_order_relaxed);
    }
    const char *data() const override {
        return reinterpret_cast<const char *>(storage.data() + offset);
    }
    size_t length() const override { return storage.size() - offset; }

    static bool read(v8::Isolate *vm, const Byte *src, size_t len, Bytes &packet, Text &out) {
        // An external one-byte resource is Latin-1. Only ASCII has exactly
        // the same byte and character sequence as the original UTF-8.
        const size_t capacity = packet.capacity();
        if (len >= (1u << 20) && len <= kClassic && len <= packet.size()
            && packet.size() - len <= overhead && capacity <= ceiling
            && src == packet.data() + (packet.size() - len)
            && std::all_of(src, src + len, [](Byte b) { return b < 128; })) {
            size_t used = live.load(std::memory_order_relaxed);
            while (used <= ceiling - capacity) {
                if (!live.compare_exchange_weak(used, used + capacity, std::memory_order_relaxed))
                    continue;
                auto *body = new(std::nothrow) ScriptText(packet, packet.size() - len);
                if (!body) {
                    live.fetch_sub(capacity, std::memory_order_relaxed);
                    break;
                }
                // V8 owns this resource from here until its final reference
                // disappears. Never reuse the incoming packet as scratch.
                return v8::String::NewExternalOneByte(vm, body).ToLocal(&out);
            }
        }
        return text(vm, src, len, out, kClassic);
    }
};
#endif
} // namespace orbita

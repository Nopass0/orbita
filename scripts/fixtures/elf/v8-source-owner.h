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
    static constexpr size_t wide_ceiling = 12u << 20;

    static bool reserve(size_t bytes, size_t limit) {
        if (bytes > limit) return false;
        size_t used = live.load(std::memory_order_relaxed);
        while (used <= limit - bytes) {
            if (live.compare_exchange_weak(used, used + bytes, std::memory_order_relaxed))
                return true;
        }
        return false;
    }

    // Convert in bounded V8 handle scopes. Never put a full second UTF-16
    // rendition of this source on the managed heap. Charge the allocation
    // by capacity even when multi-byte characters need fewer code units.
    class Wide final : public v8::String::ExternalStringResource {
        const size_t capacity;
        std::unique_ptr<uint16_t[]> units;
        size_t used = 0;
    public:
        explicit Wide(size_t len)
            : capacity(len), units(new(std::nothrow) uint16_t[len]) {}
        ~Wide() override {
            units.reset();
            live.fetch_sub(capacity * sizeof(uint16_t), std::memory_order_relaxed);
        }
        const uint16_t *data() const override { return units.get(); }
        size_t length() const override { return used; }
        bool convert(v8::Isolate *vm, const Byte *src) {
            if (!units) return false;
            constexpr size_t chunk = 16u << 10;
            for (size_t offset = 0; offset < capacity;) {
                size_t end = std::min(capacity, offset + chunk);
                // A continuation byte cannot begin the next V8 conversion.
                // Leave abnormal sequences to the existing whole-string path.
                if (end < capacity) {
                    while (end > offset && (src[end] & 0xc0) == 0x80) --end;
                    if (end <= offset || end + 3 < offset + chunk) return false;
                }
                v8::HandleScope scope(vm);
                Text part;
                if (!text(vm, src + offset, end - offset, part, chunk)) return false;
                const auto count = static_cast<size_t>(part->Length());
                if (count > capacity - used) return false;
                part->Write(vm, 0, static_cast<uint32_t>(count), units.get() + used);
                used += count;
                offset = end;
            }
            return used != 0;
        }
    };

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
            && src == packet.data() + (packet.size() - len)) {
            if (std::all_of(src, src + len, [](Byte b) { return b < 128; })) {
                if (reserve(capacity, ceiling)) {
                    auto *body = new(std::nothrow) ScriptText(packet, packet.size() - len);
                    if (body) return v8::String::NewExternalOneByte(vm, body).ToLocal(&out);
                    live.fetch_sub(capacity, std::memory_order_relaxed);
                }
            } else if (len <= wide_ceiling / sizeof(uint16_t)
                       && reserve(len * sizeof(uint16_t), wide_ceiling)) {
                std::unique_ptr<Wide> body(new(std::nothrow) Wide(len));
                if (!body) {
                    live.fetch_sub(len * sizeof(uint16_t), std::memory_order_relaxed);
                } else if (body->convert(vm, src)) {
                    Bytes().swap(packet);
                    return v8::String::NewExternalTwoByte(vm, body.release()).ToLocal(&out);
                }
            }
        }
        // Never extend the external string accounts with the wire limit.
        // The largest documents use the ordinary checked V8 conversion.
        return text(vm, src, len, out, classic_limit());
    }
};
#endif
} // namespace orbita

// Framing between a single document's V8 process and the Orbita broker.
// Only test builds on the build host use a 32-bit size on fd 0/1.
// No script, document or diagnostic text may be written to stderr.
#pragma once
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>
#include <unistd.h>
#ifdef ORBITA_V8_STATIC
#include <memory>
#include <new>
#include "v8-timing.h"
#endif

namespace orbita {
using Byte = std::uint8_t;
using Bytes = std::vector<Byte>;
using U32 = std::uint32_t;

constexpr size_t kBody = 512u << 10;
constexpr size_t kBundle = 4u << 20;
constexpr size_t kLegacyRequest = kBundle + kBody;
#if defined(ORBITA_V8_STATIC) && defined(ORBITA_NATIVE_V8)
__attribute__((used,retain,aligned(16)))
static const char wide_classic_protocol[] = "OBV1:CLASSIC08MB";
static_assert(sizeof(wide_classic_protocol) - 1 == 16);
constexpr size_t kClassic = 8u << 20;
__attribute__((used,retain,aligned(16)))
static const char large_classic_protocol[] = "OBV1:CLASSIC12MB";
static_assert(sizeof(large_classic_protocol) - 1 == 16);
constexpr size_t kLargeClassic = 12u << 20;
// Set once from the unprivileged document startup, never by an OBV1 frame.
inline bool large_document = false;
inline size_t classic_limit() { return large_document ? kLargeClassic : kClassic; }
#else
constexpr size_t kClassic = kBundle;
inline size_t classic_limit() { return kClassic; }
#endif
constexpr size_t kRequest = kClassic + kBody;
constexpr size_t kHeader = 9;
enum : Byte { kDone = 0, kBatch = 1, kInvalid = 2, kCapacity = 3,
              kUrl = 16, kCss = 17, kEntropy = 18, kCanvas = 19,
              kResolve = 20, kLoad = 21, kPause = 22, kServiceReply = 128 };

inline U32 number(const Byte *p) {
    return U32(p[0]) | (U32(p[1]) << 8) | (U32(p[2]) << 16) | (U32(p[3]) << 24);
}

inline void append(Bytes &dest, U32 value) {
    for (unsigned i = 0; i < 32; i += 8) dest.push_back(Byte(value >> i));
}

inline Bytes header(U32 sequence, Byte kind) {
    Bytes data{'O', 'B', 'V', '1'};
    append(data, sequence);
    data.push_back(kind);
    return data;
}

#if defined(ORBITA_NATIVE_V8) && !defined(ORBITA_V8_TEST_PIPE)
// The static worker sends one complete message per system call. These
// operations live outside the Linux syscall table. A normal process has
// no access to the endpoint even if it executes the same instructions.
constexpr long kRead = 0x4f5200be;
constexpr long kWrite = 0x4f5200bf;
constexpr long kReady = 0x4f42563800000001;
constexpr long kAck = 0x4f42563800000002;

inline bool transmit(const Bytes &data) {
    return data.size() >= kHeader && data.size() <= kBody
        && ::syscall(kWrite, data.data(), data.size()) == kAck;
}

inline bool receive(Bytes &data, U32 expected, Byte kind, size_t limit = kLegacyRequest) {
    // A worker has one thread and only one in-flight request. Avoid
    // touching the entire allowance on every nested URL/CSS query.
    // Copy only the bytes the kernel actually wrote. No pointer into
    // this scratch area survives a nested callback or a parked read.
    static Byte normal[kRequest];
    static size_t ceiling = classic_limit() + kBody;
    limit = std::min(limit, ceiling);
    Byte *scratch = normal;
#ifdef ORBITA_V8_STATIC
    // Do not enlarge the process BSS on compact machines or SDK launches.
    // One extra buffer only on the document channel that negotiated it.
    if (limit > kRequest) {
        static std::unique_ptr<Byte[]> large(new(std::nothrow) Byte[kLargeClassic + kBody]);
        if (!large) std::_Exit(122);
        scratch = large.get();
    }
#endif
    long n;
    do {
        n = ::syscall(kRead, scratch, limit);
        // Older kernels reject an oversized read capacity before touching
        // the channel. Retry only the very first read, never page execution.
        if (n == -1 && expected == 1 && limit > kLegacyRequest) {
            ceiling = limit = kLegacyRequest;
            n = kReady;
        }
    } while (n == kReady);
    if (n < long(kHeader) || n > long(limit)) return false;
    data.assign(scratch, scratch + n);
    return !std::memcmp(data.data(), "OBV1", 4)
        && number(data.data() + 4) == expected && data[8] == kind;
}
#else
inline bool read_exact(Byte *p, size_t left) {
    while (left) {
        const auto n = ::read(0, p, left);
        if (n <= 0 || size_t(n) > left) return false;
        p += n;
        left -= n;
    }
    return true;
}

inline bool write_exact(const Byte *p, size_t left) {
    while (left) {
        const auto n = ::write(1, p, left);
        if (n <= 0 || size_t(n) > left) return false;
        p += n;
        left -= n;
    }
    return true;
}

inline bool transmit(const Bytes &data) {
    if (data.size() < kHeader || data.size() > kBody) return false;
    Bytes length;
    append(length, U32(data.size()));
    return write_exact(length.data(), length.size()) && write_exact(data.data(), data.size());
}

inline bool receive(Bytes &data, U32 expected, Byte kind, size_t limit = kLegacyRequest) {
    Byte length[4];
    if (!read_exact(length, 4)) return false;
    const U32 n = number(length);
    if (n < kHeader || n > std::min(limit, classic_limit() + kBody)) return false;
    data.resize(n);
    return read_exact(data.data(), n) && !std::memcmp(data.data(), "OBV1", 4)
        && number(data.data() + 4) == expected && data[8] == kind;
}

#endif

// Synchronous from the guest's perspective. The browser handles this one
// bounded, typed request without running a nested browser event loop.
struct Channel {
    U32 seq = 0;
    U32 calls = 0;
    bool failed = false;
#ifdef ORBITA_V8_STATIC
    std::unique_ptr<Timing> timing;
#endif

    bool call(Byte kind, const Bytes &args, Bytes &result) {
        if (failed || calls++ >= 256 || args.size() > kBody - kHeader) return false;
        Bytes request = header(seq, kind);
        request.insert(request.end(), args.begin(), args.end());
#ifdef ORBITA_V8_STATIC
        // Exclude the browser round trip, including pauses in the inspector.
        if (timing) timing->pause();
#endif
        const bool ok = transmit(request) && receive(result, seq, kind | kServiceReply);
#ifdef ORBITA_V8_STATIC
        if (timing) timing->resume();
#endif
        if (!ok || result.size() < kHeader + 1 || result[kHeader] > 1) {
            failed = true;
            return false;
        }
        if (!result[kHeader]) return false;
        result.erase(result.begin(), result.begin() + kHeader + 1);
        return true;
    }
};
} // namespace orbita

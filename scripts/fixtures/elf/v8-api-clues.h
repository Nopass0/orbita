// Optional, fixed-vocabulary diagnostics. Never forward a page string, a
// filename, a source position, or an arbitrary identifier to the host.
#pragma once
#include "v8-values.h"
#include "v8-api-receiver.h"
#include <string_view>

namespace orbita {
__attribute__((used,retain,aligned(16)))
static const char clue_protocol[] = "OBV1:APICLUES001";
static_assert(sizeof(clue_protocol) - 1 == 16);
constexpr Byte kApiClues = 0x08;
__attribute__((used,retain,aligned(16)))
static const char receiver_protocol[] = "OBV1:RECEIVER001";
static_assert(sizeof(receiver_protocol) - 1 == 16);
constexpr Byte kApiReceiver = 0x04;

class ApiClues {
    using View = std::string_view;
    U32 ordinal = 0;
    U32 first[2]{};
    Byte receiver = 0;

    // Wire values 1..683, zero for names outside the fixed vocabulary.
    static U32 id(View name) {
        static constexpr const char *names[] = {
#include "v8-api-names.inc"
        };
        constexpr unsigned size = sizeof(names) / sizeof(*names);
        static_assert(size == 683);
        for (unsigned i = 0; i < size; ++i)
            if (name == names[i]) return i + 1;
        return 0;
    }

    static bool strip(View &s, View prefix, View suffix) {
        if (s.size() < prefix.size() + suffix.size() ||
            !s.starts_with(prefix) || !s.ends_with(suffix)) return false;
        s.remove_prefix(prefix.size());
        s.remove_suffix(suffix.size());
        return true;
    }

    // Only classify a bounded, inert, own message field. The operation
    // remains useful when the particular identifier is application-specific.
    static U32 classify(View &s, bool reference) {
        unsigned operation;
        if (reference) {
            if (strip(s, "", " is not defined")) operation = 1;
            else if (strip(s, "Cannot access '", "' before initialization")) operation = 2;
            else return 0;
        } else {
            if (strip(s, "Cannot read properties of undefined (reading '", "')")) operation = 3;
            else if (strip(s, "Cannot read properties of null (reading '", "')")) operation = 4;
            else if (strip(s, "Cannot set properties of undefined (setting '", "')")) operation = 5;
            else if (strip(s, "Cannot set properties of null (setting '", "')")) operation = 6;
            else if (strip(s, "", " is not a function")) operation = 7;
            else if (strip(s, "", " is not a constructor")) operation = 8;
            else if (strip(s, "Class extends value ", " is not a constructor or null"))
                return 9 << 12;
            else if (s == "Illegal invocation") return 10 << 12;
            else if (s == "Cannot convert undefined or null to object") return 11 << 12;
            else return 0;
            if (operation == 7 || operation == 8) {
                auto dot = s.rfind('.');
                if (dot != View::npos) s.remove_prefix(dot + 1);
            }
        }
        return (operation << 12) | id(s);
    }

public:
    void script() {
        if (ordinal != 0xffff) ++ordinal;
    }
    void observe(v8::Isolate *vm, Context ctx, bool reference, Text message,
                 const v8::TryCatch *caught = nullptr) {
        U32 &out = first[reference ? 0 : 1];
        if (out) return;
        out = ordinal << 16;
        char local[192];
        if (message.IsEmpty() || size_t(message->Length()) > sizeof(local)) return;
        const size_t len = message->Utf8Length(vm);
        if (!len || len > sizeof(local)) return;
        if (message->WriteUtf8(vm, local, len, v8::String::WriteFlags::kReplaceInvalidUtf8) != len)
            return;
        View key(local, len);
        const auto clue = classify(key, reference);
        out |= clue;
        // Keep the historical property ID intact. Only an exact read of
        // undefined can yield a separate receiver hint, even for ID zero.
        if (caught && (clue >> 12) == 3) receiver = ApiReceiver::observe(vm, ctx, *caught, key);
    }
    void finish(Bytes &response, bool with_receiver) const {
        if (response.size() + sizeof(first) + 1 > kBody) return;
        for (auto word : first) append(response, word);
        response.push_back(0xfd);
        if (with_receiver && response.size() + 2 <= kBody) {
            response.push_back(receiver);
            response.push_back(0xfc);
        }
    }
};
} // namespace orbita

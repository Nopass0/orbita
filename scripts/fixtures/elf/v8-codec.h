// Matches encoding.c in the Wasm engine. Bounded and local to the realm.
#pragma once
#include "v8-values.h"

namespace orbita {
inline int digit64(unsigned c) {
    if (c >= 'A' && c <= 'Z') return int(c - 'A');
    if (c >= 'a' && c <= 'z') return int(c - 'a') + 26;
    if (c >= '0' && c <= '9') return int(c - '0') + 52;
    if (c == '+') return 62;
    if (c == '/') return 63;
    return -1;
}

inline bool decode64(const Bytes &input, Bytes &output) {
    unsigned acc = 0, bits = 0, padding = 0, count = 0;
    output.reserve(input.size());
    for (auto value : input) {
        if (value == ' ' || value == '\n' || value == '\t' || value == '\r' || value == '\f')
            continue;
        if (value == '=') {
            if (++padding > 2) return false;
            continue;
        }
        const int d = digit64(value);
        if (padding || d < 0) return false;
        ++count;
        acc = (acc << 6) | unsigned(d);
        bits += 6;
        if (bits >= 8) {
            bits -= 8;
            output.push_back(Byte(acc >> bits));
        }
    }
    return count % 4 != 1 && (!padding || (count + padding) % 4 == 0);
}

inline void encode64(const Bytes &input, Bytes &output) {
    constexpr char alphabet[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    unsigned acc = 0, bits = 0;
    output.reserve((input.size() + 2) / 3 * 4);
    for (auto value : input) {
        acc = (acc << 8) | value;
        bits += 8;
        while (bits >= 6) {
            bits -= 6;
            output.push_back(alphabet[(acc >> bits) & 63]);
        }
    }
    if (bits) output.push_back(alphabet[(acc << (6 - bits)) & 63]);
    while (output.size() % 4) output.push_back('=');
}

inline void array_result(Args args, const Bytes &data) {
    auto buf = v8::ArrayBuffer::New(args.GetIsolate(), data.size());
    if (!data.empty()) std::memcpy(buf->Data(), data.data(), data.size());
    args.GetReturnValue().Set(v8::Uint8Array::New(buf, 0, data.size()));
}

inline void codec(Args args) {
    args.GetReturnValue().SetNull();
    if (args.Length() != 2 || !args[0]->IsUint32()) return;
    const auto mode = args[0].As<v8::Uint32>()->Value();
    auto *vm = args.GetIsolate();
    Bytes input, output;
    // Private bridge sizing only. Use the same operation as utf8() in the
    // final write, without converting page objects or allocating byte views.
    if (mode == 7) {
        if (!args[1]->IsString()) return;
        const auto text = args[1].As<v8::String>();
        if (text->Length() > int(kBody)) return;
        return args.GetReturnValue().Set(static_cast<std::uint32_t>(text->Utf8Length(vm)));
    }
    if (mode == 0) {
        if (!utf8(vm, args[1], kBody * 3, input) || args[1].As<v8::String>()->Length() > int(kBody))
            return invalid(args);
        return array_result(args, input);
    }
    if (mode == 1 || mode == 2 || mode == 6) {
        if (!view_bytes(args[1], kBody, input)) return invalid(args);
        if (mode != 6) {
            Text value;
            if (!text(vm, input.data(), input.size(), value)) return invalid(args);
            if (mode == 2 && (!utf8(vm, value, kBody, output) || output != input))
                return invalid(args);
            return args.GetReturnValue().Set(value);
        }
    } else {
        if (mode > 5 || !args[1]->IsString() ||
            args[1].As<v8::String>()->Length() > int(kBody)) return;
        v8::String::Value units(vm, args[1]);
        if (!*units && units.length()) return;
        input.reserve(units.length());
        for (decltype(units.length()) i = 0; i < units.length(); ++i) {
            if ((*units)[i] > 255) return;
            input.push_back(Byte((*units)[i]));
        }
    }
    if (mode == 3 || mode == 6) encode64(input, output);
    else if (!decode64(input, output)) return;
    if (mode == 5) return array_result(args, output);
    if (output.empty()) return args.GetReturnValue().Set(v8::String::Empty(vm));
    Text latin;
    if (v8::String::NewFromOneByte(vm, output.data(), v8::NewStringType::kNormal,
                                  int(output.size())).ToLocal(&latin))
        args.GetReturnValue().Set(latin);
}
} // namespace orbita

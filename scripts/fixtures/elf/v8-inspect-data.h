// Read inspector JSON only in a private, unregistered context. Never
// inspect the page's JS objects via Get, stringify, getters or eval.
#pragma once
#include "v8-values.h"
#include <v8-inspector.h>
#include <bit>

// Use the pinned binding's plain C shim. The direct JSON::Parse C++
// overload would pass a std::optional across two different C++ runtimes.
extern "C" const v8::Value *v8__JSON__Parse(const v8::Context &, const v8::String &);

namespace orbita {
namespace probe {
using View = v8_inspector::StringView;
inline View view(const char *s) {
    return View(reinterpret_cast<const Byte *>(s), std::strlen(s));
}
class Reader {
    v8::Isolate *vm;
    Context ctx;
    v8::Context::Scope use;
    Value empty() { return v8::Undefined(vm); }
public:
    Reader(v8::Isolate *vm, Context ctx) : vm(vm), ctx(ctx), use(ctx) {}
    Value parse(View data) {
        Text raw;
        if (!data.length() || data.length() > kBody) return empty();
        const auto size = int(data.length());
        if (data.is8Bit()) {
            if (!v8::String::NewFromOneByte(vm, data.characters8(),
                    v8::NewStringType::kNormal, size).ToLocal(&raw)) return empty();
        } else if (!v8::String::NewFromTwoByte(vm, data.characters16(),
                    v8::NewStringType::kNormal, size).ToLocal(&raw)) return empty();
        const auto *result = v8__JSON__Parse(**ctx, **raw);
        return result ? std::bit_cast<Value>(result) : empty();
    }
    Value field(Value row, const char *name) {
        Text key;
        Value result;
        if (row->IsObject() && v8::String::NewFromUtf8(vm, name).ToLocal(&key)
            && row.As<v8::Object>()->HasOwnProperty(ctx, key).FromMaybe(false)
            && row.As<v8::Object>()->Get(ctx, key).ToLocal(&result)) return result;
        return empty();
    }
    U32 length(Value a) { return a->IsArray() ? a.As<v8::Array>()->Length() : 0; }
    Value at(Value a, U32 i) {
        Value row;
        if (i < length(a) && a.As<v8::Array>()->Get(ctx, i).ToLocal(&row)) return row;
        return empty();
    }
    bool equal(Value value, const char *ascii) {
        Text expected;
        return value->IsString() && v8::String::NewFromUtf8(vm, ascii).ToLocal(&expected)
            && value->StrictEquals(expected);
    }
    // CDP command templates accept only inspector-generated decimal ids
    // and their separators. No filename or author text enters a command.
    template <size_t N> bool id(Value value, char (&dest)[N]) {
        Bytes raw;
        if (!utf8(vm, value, N - 1, raw) || raw.empty()) return false;
        for (auto c : raw)
            if ((c < '0' || c > '9') && c != ':' && c != '.' && c != '-') return false;
        std::memcpy(dest, raw.data(), raw.size());
        dest[raw.size()] = 0;
        return true;
    }
    U32 script(Value frame) {
        U32 value = 0;
        char buf[11];
        if (!id(field(field(frame, "location"), "scriptId"), buf)) return 0;
        for (auto *c = buf; *c; ++c) {
            if (*c < '0' || *c > '9' || value > (UINT32_MAX - U32(*c - '0')) / 10) return 0;
            value = value * 10 + U32(*c - '0');
        }
        return value;
    }
    U32 line(Value frame) {
        Value n = field(field(frame, "location"), "lineNumber");
        if (!n->IsUint32()) return 0;
        const auto line = n.As<v8::Uint32>()->Value();
        return line <= kClassic ? line + 1 : 0;
    }
    void label(Bytes &out, Value value, const char *fallback, bool quote = false) {
        char buf[96];
        size_t n = 0;
        if (value->IsString()) {
            n = value.As<v8::String>()->WriteUtf8(vm, buf, sizeof(buf) - (quote ? 2 : 0),
                v8::String::WriteFlags::kReplaceInvalidUtf8);
        }
        if (!n && !quote) {
            n = std::strlen(fallback);
            std::memcpy(buf, fallback, n);
        }
        out.push_back(Byte(n + (quote ? 2 : 0)));
        if (quote) out.push_back('"');
        out.insert(out.end(), buf, buf + n);
        if (quote) out.push_back('"');
    }
    void preview(Bytes &out, Value remote) {
        auto type = field(remote, "type");
        auto data = field(remote, "value");
        if (equal(type, "string")) return label(out, data, "", true);
        if (equal(type, "number") || equal(type, "bigint"))
            return label(out, field(remote, "description"), "?");
        const char *name = data->IsTrue() ? "true" : data->IsFalse() ? "false"
            : data->IsNull() ? "null" : equal(type, "undefined") ? "undefined"
            : equal(type, "function") ? "[function]" : equal(type, "symbol") ? "[symbol]"
            : equal(field(remote, "subtype"), "array") ? "[array]" : "[object]";
        label(out, empty(), name);
    }
};
} // namespace probe
} // namespace orbita

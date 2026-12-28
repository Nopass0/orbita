// Private V8 functions consumed by the same browser bootstrap as QuickJS.
// Data copies respect typed-array offsets. No view survives a JS call.
#pragma once
#include "v8-channel.h"
#include <v8.h>

namespace orbita {
using Args = const v8::FunctionCallbackInfo<v8::Value> &;
using Value = v8::Local<v8::Value>;
using Context = v8::Local<v8::Context>;
using Text = v8::Local<v8::String>;

inline Channel &channel(Args args) {
    return *static_cast<Channel *>(args.GetIsolate()->GetData(0));
}

inline void invalid(Args args) {
    auto *vm = args.GetIsolate();
    vm->ThrowException(v8::Exception::TypeError(
        v8::String::NewFromUtf8Literal(vm, "Invalid web data")));
}

inline bool utf8(v8::Isolate *vm, Value value, size_t max, Bytes &out) {
    if (!value->IsString()) return false;
    auto text = value.As<v8::String>();
    if (size_t(text->Length()) > max) return false;
    auto len = text->Utf8Length(vm);
    if (size_t(len) > max) return false;
    const size_t first = out.size();
    out.resize(first + len);
    if (!len) return true;
#ifdef ORBITA_V8_STATIC
    return text->WriteUtf8(vm, reinterpret_cast<char *>(out.data() + first), len,
                           v8::String::WriteFlags::kReplaceInvalidUtf8) == len;
#else
    return text->WriteUtf8(vm, reinterpret_cast<char *>(out.data() + first), len,
                           nullptr, v8::String::NO_NULL_TERMINATION |
                                    v8::String::REPLACE_INVALID_UTF8) == len;
#endif
}

inline bool text(v8::Isolate *vm, const Byte *data, size_t len, Text &out,
                 size_t limit = kBundle) {
    if (!len) {
        out = v8::String::Empty(vm);
        return true;
    }
    return len <= limit && v8::String::NewFromUtf8(vm, reinterpret_cast<const char *>(data),
        v8::NewStringType::kNormal, int(len)).ToLocal(&out);
}

inline bool view_bytes(Value value, size_t max, Bytes &out) {
    if (!value->IsUint8Array() && !value->IsUint8ClampedArray()) return false;
    auto view = value.As<v8::ArrayBufferView>();
    const size_t n = view->ByteLength();
    if (n > max || view->Buffer()->WasDetached()) return false;
    const size_t first = out.size();
    out.resize(first + n);
    return !n || view->CopyContents(out.data() + first, n) == n;
}

inline void string_bytes(Args args) {
    if (args.Length() != 1 || !args[0]->IsString()) return invalid(args);
    auto *vm = args.GetIsolate();
    auto value = args[0].As<v8::String>();
    if (value->Length() > int(kBody)) return invalid(args);
    v8::String::Value units(vm, value);
    if (!*units && units.length()) return invalid(args);
    for (decltype(units.length()) i = 0; i < units.length(); ++i) {
        const auto unit = (*units)[i];
        if (unit < 0xd800 || unit > 0xdfff) continue;
        if (unit >= 0xdc00 || ++i >= units.length() || ((*units)[i] & 0xfc00) != 0xdc00)
            return invalid(args);
    }
    args.GetReturnValue().Set(U32(value->Utf8Length(vm)));
}

inline void resolve_url(Args args) {
    auto *vm = args.GetIsolate();
    Bytes in, name, out;
    Text result;
    if (args.Length() != 2 || !utf8(vm, args[0], 2048, name)) return invalid(args);
    append(in, U32(name.size()));
    in.insert(in.end(), name.begin(), name.end());
    if (!utf8(vm, args[1], 2048, in) || !channel(args).call(kUrl, in, out) ||
        out.size() > 2048 || out.empty() || !text(vm, out.data(), out.size(), result))
        return invalid(args);
    args.GetReturnValue().Set(result);
}

inline void query_style(Args args) {
    Bytes in, out;
    args.GetReturnValue().Set(false);
    if (args.Length() != 5) return;
    for (int i = 1; i <= 4; ++i) {
        if (!args[i]->IsUint32()) return;
        append(in, args[i].As<v8::Uint32>()->Value());
    }
    if (utf8(args.GetIsolate(), args[0], 1024, in) && channel(args).call(kCss, in, out))
        args.GetReturnValue().Set(out.size() == 1 && out[0] == 1);
}

inline void entropy(Args args) {
    args.GetReturnValue().Set(2);
    if (args.Length() != 1 || !args[0]->IsTypedArray()) return;
    auto view = args[0].As<v8::TypedArray>();
    const auto n = view->ByteLength();
    if (n > 65536) return args.GetReturnValue().Set(1);
    if (!n) return args.GetReturnValue().Set(0);
    auto buf = view->Buffer();
    if (buf->WasDetached() || buf->IsSharedArrayBuffer()) return;
    Bytes in, out;
    append(in, U32(n));
    if (!channel(args).call(kEntropy, in, out) || out.size() != n) return;
    const auto first = view->ByteOffset();
    // Keep the Local<ArrayBuffer> alive for this synchronous copy. Data()
    // avoids transferring a shared_ptr across the library's C++ ABI.
    const auto length = buf->ByteLength();
    if (first > length || n > length - first) return;
    auto *bytes = static_cast<Byte *>(buf->Data());
    if (!bytes) return;
    std::memcpy(bytes + first, out.data(), n);
    args.GetReturnValue().Set(0);
}

inline void canvas(Args args) {
    args.GetReturnValue().SetNull();
    if (args.Length() != 4 || !args[0]->IsInt32()) return;
    const auto key = args[0].As<v8::Int32>()->Value();
    Bytes in, out;
    append(in, U32(key));
    for (int i = 1; i <= 2; ++i) {
        if (!args[i]->IsUint32()) return;
        append(in, args[i].As<v8::Uint32>()->Value());
    }
    if (key == -1 ? !utf8(args.GetIsolate(), args[3], 128, in)
                  : !view_bytes(args[3], 65536 * 4, in)) return;
    if (!channel(args).call(kCanvas, in, out)) return;
    if (key > 0) return args.GetReturnValue().Set(true);
    Text value;
    if (text(args.GetIsolate(), out.data(), out.size(), value)) args.GetReturnValue().Set(value);
}
} // namespace orbita

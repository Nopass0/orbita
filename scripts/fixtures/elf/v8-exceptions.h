// Optional counters for the browser's initial batch. No page values,
// messages, source locations or identifiers are sent to the host.
#pragma once
#include "v8-values.h"

namespace orbita {
__attribute__((used,retain,aligned(16)))
static const char exception_protocol[] = "OBV1:EXCEPTIONS1";
constexpr Byte kExceptionKinds = 0x40;

class ExceptionKinds {
    enum : unsigned { Compile, Module, Reference, Type, Range, Syntax, Other, Count };
    U32 counts[Count]{};
    v8::Global<v8::Value> prototypes[Other - Reference];

    unsigned classify(v8::Isolate *vm, Value exception) const {
        using NoScript = v8::Isolate::DisallowJavascriptExecutionScope;
        NoScript guard(vm, NoScript::THROW_ON_FAILURE);
        if (exception.IsEmpty() || exception->IsProxy() || !exception->IsNativeError())
            return Other;
        // Exactly one internal prototype lookup. Never walk a page-supplied
        // prototype, read an Error property, stringify or invoke instanceof.
        Value proto = exception.As<v8::Object>()->GetPrototype();
        if (!proto.IsEmpty()) {
            for (unsigned i = Reference; i < Other; ++i)
                if (proto->StrictEquals(prototypes[i - Reference].Get(vm))) return i;
        }
        return Other;
    }
public:
    // This is called only on sequence one, before the bootstrap or any JS.
    bool capture(v8::Isolate *vm, Context ctx) {
        const char *names[] = {"ReferenceError", "TypeError", "RangeError", "SyntaxError"};
        const auto key = v8::String::NewFromUtf8Literal(vm, "prototype");
        for (unsigned i = 0; i < Other - Reference; ++i) {
            Text name;
            Value ctor, proto;
            if (!v8::String::NewFromUtf8(vm, names[i]).ToLocal(&name)
                || !ctx->Global()->Get(ctx, name).ToLocal(&ctor) || !ctor->IsFunction()
                || !ctor.As<v8::Object>()->Get(ctx, key).ToLocal(&proto) || !proto->IsObject())
                return false;
            prototypes[i].Reset(vm, proto);
        }
        return true;
    }
    void record(v8::Isolate *vm, Byte mode, bool compile, const v8::TryCatch &caught) {
        // A rejected module evaluation need not have a synchronous exception.
        if (mode == 2 || mode == 6) ++counts[Module];
        else if (compile) ++counts[Compile];
        else ++counts[classify(vm, caught.Exception())];
    }
    void finish(Bytes &response) const {
        // Only the final DONE gets a trailer. A valid JSON document cannot
        // end in NUL. A full DOM always takes precedence over diagnostics.
        if (response.size() + sizeof(counts) + 1 > kBody) return;
        for (auto count : counts) append(response, count);
        response.push_back(0);
    }
};
} // namespace orbita

// Optional counters for the browser's initial or negotiated later batches. No page values,
// messages, source locations or identifiers are sent to the host.
#pragma once
#include "v8-values.h"
#include "v8-api-clues.h"

namespace orbita {
__attribute__((used,retain,aligned(16)))
static const char exception_protocol[] = "OBV1:EXCEPTIONS1";
constexpr Byte kExceptionKinds = 0x40;
// Bit 12 of the command count, separate from the one-byte request flags.
__attribute__((used,retain,aligned(16)))
static const char late_protocol[] = "OBV1:LATEKINDS01";
static_assert(sizeof(late_protocol) - 1 == 16);
constexpr Byte kLateKinds = 0x10;
__attribute__((used,retain,aligned(16)))
static const char globals_protocol[] = "OBV1:REFGLOBALS1";
static_assert(sizeof(globals_protocol) - 1 == 16);
constexpr Byte kReferenceGlobals = 0x10;

class ExceptionKinds {
    enum : unsigned { Compile, Module, Reference, Type, Range, Syntax, Other, Count };
    U32 counts[Count]{};
    v8::Global<v8::Value> prototypes[Other - Reference];
    const bool globals;
    U32 mask[2]{};
    const bool clues;
    bool receiver, misses, site, read, filter;
    ApiClues api;

    // A match is a hint, not proof: scripts can construct a ReferenceError.
    // Inspect only an inert own data string. Never call toString, follow
    // an inherited property, or export the value outside this process.
    void observe(v8::Isolate *vm, Context ctx, v8::Local<v8::Object> error, bool reference,
                 const v8::TryCatch &caught) {
        v8::HandleScope local(vm);
        const auto key = v8::String::NewFromUtf8Literal(vm, "message");
        Value value;
        if (!error->HasRealNamedProperty(ctx, key).FromMaybe(false)
            || error->HasRealNamedCallbackProperty(ctx, key).FromMaybe(true)
            || !error->TryGetWithNoSideEffects(ctx, key).ToLocal(&value)
            || !value->IsString()) {
            if (clues) api.observe(vm, ctx, reference, {});
            return;
        }
        if (clues) api.observe(vm, ctx, reference, value.As<v8::String>(),
                               receiver && !reference ? &caught : nullptr);
        if (!reference) return;
        static constexpr const char *signatures[] = {
#define WEB_API(name) #name " is not defined",
#include "v8-globals.h"
#undef WEB_API
        };
        constexpr unsigned count = sizeof(signatures) / sizeof(*signatures);
        static_assert(count == 64);
        const auto actual = value.As<v8::String>();
        const auto length = size_t(actual->Length());
        for (unsigned i = 0; i < count; ++i) {
            if (length != std::strlen(signatures[i])) continue;
            Text expected;
            if (!v8::String::NewFromUtf8(vm, signatures[i]).ToLocal(&expected)) return;
            if (actual->StringEquals(expected)) {
                mask[i / 32] |= U32(1) << (i % 32);
                return;
            }
        }
    }

    unsigned classify(v8::Isolate *vm, Context ctx, const v8::TryCatch &caught) {
        const auto exception = caught.Exception();
        using NoScript = v8::Isolate::DisallowJavascriptExecutionScope;
        NoScript guard(vm, NoScript::THROW_ON_FAILURE);
        if (exception.IsEmpty() || exception->IsProxy() || !exception->IsNativeError())
            return Other;
        // Exactly one internal prototype lookup. Never walk a page-supplied
        // prototype, stringify the exception or invoke instanceof.
        Value proto = exception.As<v8::Object>()->GetPrototype();
        if (!proto.IsEmpty()) {
            for (unsigned i = Reference; i < Other; ++i) {
                if (!proto->StrictEquals(prototypes[i - Reference].Get(vm))) continue;
                if ((globals && i == Reference) || (clues && i == Type))
                    observe(vm, ctx, exception.As<v8::Object>(), i == Reference, caught);
                return i;
            }
        }
        return Other;
    }
public:
    ExceptionKinds(bool globals, bool clues, bool receiver, bool misses, bool site, bool read, bool filter)
        : globals(globals), clues(clues), receiver(receiver), misses(misses), site(site), read(read),
          filter(filter) {
        api.enable_site(site, read, filter);
    }
    // Keep only the original intrinsic prototypes. Looking them up again
    // after publication could invoke page code. Late batches have no stack
    // capture, syntax classification or global-property instrumentation.
    void next_batch() {
        for (auto &n : counts) n = 0;
        for (auto &word : mask) word = 0;
        receiver = misses = site = read = filter = false;
        api = ApiClues{};
    }
    bool site_enabled() const { return site; }
    bool read_enabled() const { return read; }
    bool filter_enabled() const { return filter; }
    bool misses_enabled() const { return misses; }
    void installed(v8::Isolate *vm, Context ctx) { if (misses) api.installed(vm, ctx); }
    bool receiver_enabled() const { return receiver; }
    bool capture_message() const { return receiver && counts[Type] == 0; }
    bool clues_enabled() const { return clues; }
    void script() { if (clues) api.script(); }
    bool globals_enabled() const { return globals; }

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
    void record(v8::Isolate *vm, Context ctx, Byte mode, bool compile, const v8::TryCatch &caught) {
        // A rejected module evaluation need not have a synchronous exception.
        if (mode == 2 || mode == 6) ++counts[Module];
        else if (compile) ++counts[Compile];
        else ++counts[classify(vm, ctx, caught)];
    }
    bool finish(Bytes &response) const {
        // Only the final DONE gets a trailer. A valid JSON document cannot
        // end in NUL. A full DOM always takes precedence over diagnostics.
        if (response.size() + sizeof(counts) + 1 > kBody) return false;
        for (auto count : counts) append(response, count);
        response.push_back(0);
        return true;
    }
    void finish_globals(Bytes &response) const {
        if (!globals || response.size() + sizeof(mask) + 1 > kBody) return;
        for (auto word : mask) append(response, word);
        response.push_back(0xfe);
        if (clues) api.finish(response, receiver, misses);
    }
};
} // namespace orbita

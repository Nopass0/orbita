// Optional counters for the browser's initial or negotiated later batches. No page values,
// messages, source locations or identifiers are sent to the host.
#pragma once
#include "v8-values.h"
#include "v8-api-clues.h"
#include <memory>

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

// Mark the first non-standard thrown value in a late author batch.
// No stack trace, author text, file name or argument crosses this boundary.
__attribute__((used,retain,aligned(16)))
static const char throw_protocol[] = "OBV1:LATETHROW02";
static_assert(sizeof(throw_protocol) - 1 == 16);
constexpr Byte kLateThrow = 0x08;

class LateThrow {
    enum : Byte {
        NoValue = 1, Nullish, TextValue, Scalar, Object, Proxy,
        Error, Eval, URI, Aggregate, Derived, DOM
    };
    v8::Global<v8::Value> prototypes[DOM - Error + 1];
    U32 ordinal = 0;
    U32 first = 0;
    bool late = false;

    // A fixed local label can narrow a quota failure. Don't request stack,
    // cause, toString or any user getter. All unknown text stays category 17.
    static Byte quota(v8::Isolate *vm, Context ctx, v8::Local<v8::Object> error) {
        constexpr Byte generic = DOM + 5;
        auto key = v8::String::NewFromUtf8Literal(vm, "message");
        Value raw;
        if (!error->HasRealNamedProperty(ctx, key).FromMaybe(false)
            || error->HasRealNamedCallbackProperty(ctx, key).FromMaybe(true)
            || !error->TryGetWithNoSideEffects(ctx, key).ToLocal(&raw)
            || !raw->IsString()) return generic;
        const auto label = raw.As<v8::String>();
        static constexpr const char *known[] = {
            "Definition limit",
            "Web storage quota exceeded",
            "Fragment limit",
            "Style sheet limit",
            "Message task limit",
            "Message queue full",
            "Clone limit",
            "History limit",
            "Canvas path limit",
            "WebSocket limit",
            "WebSocket queue limit",
            "Too many media controls",
            "Too many video callbacks",
            "Media buffer is full",
            "Random byte quota exceeded",
        };
        for (unsigned i = 0; i < sizeof(known) / sizeof(*known); ++i) {
            if (size_t(label->Length()) != std::strlen(known[i])) continue;
            Text fixed;
            if (v8::String::NewFromUtf8(vm, known[i]).ToLocal(&fixed)
                && label->StringEquals(fixed)) return 25 + i;
        }
        return generic;
    }

    // The DOM bootstrap defines DOMException as an Error subclass. Inspect
    // inert own fields. An author can construct the same error, so
    // this is a hint about the thrown value, not proof of a failing API.
    static Byte dom(v8::Isolate *vm, Context ctx, v8::Local<v8::Object> error) {
        auto key = v8::String::NewFromUtf8Literal(vm, "name");
        Value raw;
        if (!error->HasRealNamedProperty(ctx, key).FromMaybe(false)
            || error->HasRealNamedCallbackProperty(ctx, key).FromMaybe(true)
            || !error->TryGetWithNoSideEffects(ctx, key).ToLocal(&raw)
            || !raw->IsString()) return DOM;
        const auto name = raw.As<v8::String>();
        static constexpr const char *names[] = {
            "HierarchyRequestError", "NotFoundError", "NotSupportedError", "InvalidStateError",
            "QuotaExceededError", "SecurityError", "SyntaxError", "InvalidCharacterError",
            "DataCloneError", "InvalidAccessError", "AbortError", "NetworkError"
        };
        for (unsigned i = 0; i < sizeof(names) / sizeof(*names); ++i) {
            if (size_t(name->Length()) != std::strlen(names[i])) continue;
            Text fixed;
            if (v8::String::NewFromUtf8(vm, names[i]).ToLocal(&fixed)
                && name->StringEquals(fixed))
                return i == 4 ? quota(vm, ctx, error) : DOM + 1 + i;
        }
        return DOM;
    }

    Byte category(v8::Isolate *vm, Context ctx, Value value) const {
        if (value.IsEmpty()) return NoValue;
        if (value->IsNullOrUndefined()) return Nullish;
        if (value->IsString()) return TextValue;
        if (value->IsProxy()) return Proxy;
        if (!value->IsObject()) return Scalar;
        if (!value->IsNativeError()) return Object;
        auto object = value.As<v8::Object>();
        auto proto = object->GetPrototype();
        if (!proto.IsEmpty()) {
            for (Byte i = Error; i <= DOM; ++i) {
                const auto &saved = prototypes[i - Error];
                if (saved.IsEmpty() || !proto->StrictEquals(saved.Get(vm))) continue;
                return i == DOM ? dom(vm, ctx, object) : i;
            }
        }
        return Derived;
    }
public:
    void installed(v8::Isolate *vm, Context ctx) {
        // Resolve only our trusted bootstrap, never repeat after page code.
        const char *names[] = {"Error", "EvalError", "URIError", "AggregateError", nullptr, "DOMException"};
        static_assert(sizeof(names) / sizeof(*names) == DOM - Error + 1);
        auto key = v8::String::NewFromUtf8Literal(vm, "prototype");
        for (unsigned i = 0; i < DOM - Error + 1; ++i) {
            Text name;
            Value ctor, proto;
            if (names[i] && v8::String::NewFromUtf8(vm, names[i]).ToLocal(&name)
                && ctx->Global()->Get(ctx, name).ToLocal(&ctor) && ctor->IsFunction()
                && ctor.As<v8::Object>()->Get(ctx, key).ToLocal(&proto) && proto->IsObject())
                prototypes[i].Reset(vm, proto);
        }
    }
    void next_batch() { late = true; ordinal = first = 0; }
    void script() { if (late && ordinal < 0xffff) ++ordinal; }
    void record(v8::Isolate *vm, Context ctx, const v8::TryCatch &caught) {
        if (!late || first) return;
        v8::HandleScope local(vm);
        using NoScript = v8::Isolate::DisallowJavascriptExecutionScope;
        NoScript guard(vm, NoScript::THROW_ON_FAILURE);
        first = (ordinal << 16) | category(vm, ctx, caught.Exception());
    }
    void finish(Bytes &response) const {
        if (!first || response.empty() || response.back() != 0xfd
            || response.size() + sizeof(first) + 1 > kBody) return;
        append(response, first);
        response.push_back(0xf9);
    }
};

class ExceptionKinds {
    enum : unsigned { Compile, Module, Reference, Type, Range, Syntax, Other, Count };
    U32 counts[Count]{};
    v8::Global<v8::Value> prototypes[Other - Reference];
    const bool globals;
    U32 mask[2]{};
    const bool clues;
    bool receiver, misses, site, read, filter;
    ApiClues api;
    std::unique_ptr<LateThrow> thrown;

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
    ExceptionKinds(bool globals, bool clues, bool receiver, bool misses, bool site, bool read, bool filter, bool extra)
        : globals(globals), clues(clues), receiver(receiver), misses(misses), site(site), read(read),
          filter(filter) {
        api.enable_site(site, read, filter);
        if (extra) thrown = std::make_unique<LateThrow>();
    }
    // Keep only the original intrinsic prototypes. Looking them up again
    // after publication could invoke page code. Late batches have no stack
    // capture, syntax classification or global-property instrumentation.
    void next_batch() {
        for (auto &n : counts) n = 0;
        for (auto &word : mask) word = 0;
        receiver = misses = site = read = filter = false;
        api = ApiClues{};
        if (thrown) thrown->next_batch();
    }
    bool site_enabled() const { return site; }
    bool read_enabled() const { return read; }
    bool filter_enabled() const { return filter; }
    bool misses_enabled() const { return misses; }
    bool throw_enabled() const { return bool(thrown); }
    void installed(v8::Isolate *vm, Context ctx) {
        if (misses) api.installed(vm, ctx);
        if (thrown) thrown->installed(vm, ctx);
    }
    bool receiver_enabled() const { return receiver; }
    bool capture_message() const { return receiver && counts[Type] == 0; }
    bool clues_enabled() const { return clues; }
    void script() {
        if (clues) api.script();
        if (thrown) thrown->script();
    }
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
        else {
            const auto kind = classify(vm, ctx, caught);
            ++counts[kind];
            if (kind == Other && thrown) thrown->record(vm, ctx, caught);
        }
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
        if (thrown) thrown->finish(response);
    }
};
} // namespace orbita

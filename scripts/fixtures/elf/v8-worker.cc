// Trusted user-mode entry point for the isolated browser and CLI. No node
// runtime, filesystem loader, network binding or JIT.
#include <libplatform/libplatform.h>
#include "v8-codec.h"
#include "v8-source-owner.h"
#if defined(ORBITA_V8_STATIC) && defined(ORBITA_NATIVE_V8)
#include "v8-worker-failure.h"
#endif
#include "v8-sources.inc"
#ifdef ORBITA_V8_STATIC
#include "v8-exceptions.h"
#include "v8-modules.h"
#include "v8-dedicated.h"
#endif

#ifdef ORBITA_NATIVE_V8
#include "v8-console.h"
#include "v8-client.h"
// V8 already provides its own C++ runtime. The header-only containers
// of the bridge use this one libstdc++ fatal path with -fno-exceptions.
// Fail closed without linking a second, incompatible exception runtime.
extern "C" [[noreturn]] void orbita_bad_length(const char *)
    asm("_ZSt20__throw_length_errorPKc");
extern "C" [[noreturn]] void orbita_bad_length(const char *) {
    std::_Exit(125);
}
#endif

namespace orbita {
class Buffers final : public v8::ArrayBuffer::Allocator {
    size_t available_ = 16u << 20;
    void *reserve(size_t length, bool clear) {
        if (length > available_) return nullptr;
        const size_t n = length ? length : 1;
        void *p = clear ? std::calloc(1, n) : std::malloc(n);
        if (p) available_ -= length;
        return p;
    }
public:
    void *Allocate(size_t n) override { return reserve(n, true); }
    void *AllocateUninitialized(size_t n) override { return reserve(n, false); }
    void Free(void *p, size_t n) override {
        std::free(p);
        available_ += n;
    }
};

// The browser builds the command list. Never evaluate DOM messages as code.
struct Command {
    Byte mode;
    const Byte *data;
    U32 length;
    unsigned source;
};

bool commands(const Bytes &input, std::vector<Command> &steps) {
    if (input.size() < 12) return false;
    const bool inspected = input[9] & 0x80;
#ifdef ORBITA_V8_STATIC
    if ((input[9] & kReferenceGlobals) && !(input[9] & kExceptionKinds)) return false;
    if ((input[9] & kApiClues) && !(input[9] & kReferenceGlobals)) return false;
    if ((input[9] & kApiReceiver) && !(input[9] & kApiClues)) return false;
    if ((input[9] & kApiMisses) && !(input[9] & kApiReceiver)) return false;
    if ((input[11] & kApiSite) && !(input[9] & kApiMisses)) return false;
    if ((input[11] & kApiRead) && !(input[11] & kApiSite)) return false;
    if ((input[11] & kApiFilter) && !(input[11] & kApiRead)) return false;
    if ((input[11] & kLateKinds) && !(input[9] & kApiClues)) return false;
    if ((input[11] & kLateThrow) && !(input[11] & kLateKinds)) return false;
    const auto high = input[11] & ~(kApiSite | kApiRead | kApiFilter | kLateKinds | kLateThrow);
    const auto count = unsigned(input[10]) | (unsigned(high) << 8);
#else
    if (input[9] & 0xfe) return false;
    const auto count = unsigned(input[10]) | (unsigned(input[11]) << 8);
#endif
    if (count > 1024 || (!count && !(input[9] & 1))) return false;
    size_t offset = 12;
    if (inspected) {
        if (input.size() < 14 || input[13] > 16) return false;
        offset = 14 + 6 * input[13];
        if (offset > input.size()) return false;
    }
    for (unsigned i = 0; i < count; ++i) {
        if (input.size() - offset < 5) return false;
        const Byte mode = input[offset];
        const auto length = number(input.data() + offset + 1);
        offset += 5;
        unsigned source = 0;
        if (inspected) {
            if (input.size() - offset < 2) return false;
            source = unsigned(input[offset]) | (unsigned(input[offset + 1]) << 8);
            if (source && mode != 0 && mode != 2 && mode != 6) return false;
            offset += 2;
        }
        if (length > input.size() - offset) return false;
        switch (mode) {
            case 0: if (length > classic_limit()) return false; break;
#ifdef ORBITA_V8_STATIC
            case 2: case 6: if (length > kBody) return false; break;
#endif
            case 3: if (length || i) return false; break;
            case 4: if (length > kBody || !length) return false; break;
            case 5: if (length > 2048) return false; break;
            default: return false;
        }
        steps.push_back({mode, input.data() + offset, length, source});
        offset += length;
    }
    return offset == input.size();
}

#ifdef ORBITA_V8_STATIC
Timing::Phase phase(Command step) {
    switch (step.mode) {
        case 0: return Timing::Script;
        case 2: case 6: return Timing::Module;
        case 3: return Timing::Bootstrap;
        case 4:
            if (step.length == 3 && !std::memcmp(step.data, "[2]", 3)) return Timing::Ready;
            break;
    }
    return Timing::Message;
}

bool append_timing(Bytes &response, const Timing &timing) {
    // Both the DOM and exception counters take precedence. 0xff cannot
    // terminate UTF-8 and is distinct from the exception trailer's NUL.
    constexpr size_t length = 2 * Timing::Count * sizeof(U32) + 1;
    static_assert(length == 57);
    if (response.size() > kBody - length) return false;
    for (auto count : timing.calls) append(response, count);
    for (auto us : timing.us) append(response, us);
    response.push_back(0xff);
    return true;
}
#endif

class Page {
    v8::Isolate *vm;
    Context ctx;
    Channel &link;
    v8::Global<v8::Object> bridge;
    v8::Global<v8::Function> dispatch, flush, finish;
#ifdef ORBITA_V8_STATIC
    Modules modules;
    DedicatedWorkers dedicated;
    Inspector inspector;
    std::unique_ptr<ExceptionKinds> kinds;
    bool late_kinds = false;
    v8::Global<v8::Function> parse;
#endif
    v8::Global<v8::String> filename;
    // One closed category only for a terminal diagnostic reply. Never
    // stringify exceptions, inspect their properties or include source.
    enum Rejection : Byte {
        Setup = 1, DecodeText, DecodeMessage, Dispatch, RunScript, FinishScript,
        Microtasks, MissingName, BindScript
    };
    Byte rejected = Setup;

    bool bind(const char *name, v8::FunctionCallback callback) {
        Text key;
        v8::Local<v8::Function> fn;
        return v8::String::NewFromUtf8(vm, name).ToLocal(&key)
            && v8::Function::New(ctx, callback).ToLocal(&fn)
            && ctx->Global()->DefineOwnProperty(ctx, key, fn,
                v8::PropertyAttribute(v8::ReadOnly | v8::DontEnum)).FromMaybe(false);
    }
    bool method(v8::Global<v8::Function> &slot, const char *name) {
        Text key;
        Value fn;
        if (!v8::String::NewFromUtf8(vm, name).ToLocal(&key)
            || !bridge.Get(vm)->Get(ctx, key).ToLocal(&fn) || !fn->IsFunction()) return false;
        slot.Reset(vm, fn.As<v8::Function>());
        return true;
    }
    bool install() {
#ifdef ORBITA_V8_STATIC
        // Capture the intrinsic before any script can change the global.
        Value object, fn;
        if (!ctx->Global()->Get(ctx, v8::String::NewFromUtf8Literal(vm, "JSON")).ToLocal(&object)
            || !object->IsObject() || !object.As<v8::Object>()->Get(ctx,
                v8::String::NewFromUtf8Literal(vm, "parse")).ToLocal(&fn) || !fn->IsFunction()) return false;
        parse.Reset(vm, fn.As<v8::Function>());
        if (!dedicated.bind()) return false;
#endif
        if (!bridge.IsEmpty() || !bind("__orbitaURL", resolve_url)
            || !bind("__orbitaBytes", string_bytes) || !bind("__orbitaStyle", query_style)
            || !bind("__orbitaRandom", entropy) || !bind("__orbitaCanvas", canvas)
            || !bind("__orbitaCodec", codec)) return false;
        Text code;
        v8::Local<v8::Script> script;
        Value root;
        if (!v8::String::NewFromUtf8(vm, bootstrap, v8::NewStringType::kNormal,
                                     int(sizeof(bootstrap) - 1)).ToLocal(&code)
            || !v8::Script::Compile(ctx, code).ToLocal(&script) || script->Run(ctx).IsEmpty()
            || !ctx->Global()->Get(ctx, v8::String::NewFromUtf8Literal(vm, "__orbita"))
                .ToLocal(&root) || !root->IsObject()) return false;
        bridge.Reset(vm, root.As<v8::Object>());
        return method(dispatch, "dispatch") && method(flush, "flush") && method(finish, "finishScript");
    }
    bool run(Command step, U32 &errors, [[maybe_unused]] Bytes &packet) {
        v8::HandleScope scope(vm);
        v8::TryCatch caught(vm);
        rejected = Setup;
        if (step.mode == 3) {
            if (!install()) return false;
#ifdef ORBITA_V8_STATIC
            if (kinds) kinds->installed(vm, ctx);
#endif
            return true;
        }
        Text value;
        if (bridge.IsEmpty()) return false;
        rejected = DecodeText;
#if defined(ORBITA_V8_STATIC) && defined(ORBITA_NATIVE_V8)
        if (step.mode == 0) {
            if (!ScriptText::read(vm, step.data, step.length, packet, value)) return false;
        } else
#endif
        if (!text(vm, step.data, step.length, value, step.mode == 0 ? kClassic : kBody))
            return false;
        if (step.mode == 5) {
            filename.Reset(vm, value);
            return true;
        }
        if (step.mode == 4) {
            rejected = DecodeMessage;
            Value json;
#ifdef ORBITA_V8_STATIC
            Value data = value;
            if (!parse.Get(vm)->Call(ctx, v8::Undefined(vm), 1, &data).ToLocal(&json) || !json->IsArray()
#else
            if (!v8::JSON::Parse(ctx, value).ToLocal(&json) || !json->IsArray()
#endif
            ) return false;
            rejected = Dispatch;
            if (dispatch.Get(vm)->Call(ctx, bridge.Get(vm), 1, &json).IsEmpty()) {
#ifdef ORBITA_V8_STATIC
                // Only a cycle ([3,...]) can refine this bucket. IsUint32
                // and Value do not coerce an object or invoke page code.
                if (late_kinds && step.length >= 3 && !std::memcmp(step.data, "[3,", 3)
                    && caught.HasCaught() && !caught.HasTerminated()) {
                    Value value = caught.Exception();
                    if (!value.IsEmpty() && value->IsUint32()) {
                        U32 code = value.As<v8::Uint32>()->Value();
                        if (code >= 0x4f520010 && code <= 0x4f52001a) rejected = Byte(code & 255);
                    }
                }
#endif
                return false;
            }
        } else {
            rejected = MissingName;
            if (filename.IsEmpty()) return false;
            rejected = RunScript;
#ifdef ORBITA_V8_STATIC
            v8::ScriptOrigin origin(filename.Get(vm));
#else
            v8::ScriptOrigin origin(vm, filename.Get(vm));
#endif
            bool failed;
            Value completion = v8::Undefined(vm);
#ifdef ORBITA_V8_STATIC
            ApiMisses::Read read;
            bool compile_failed = false;
            if (kinds) {
                caught.SetCaptureMessage(step.mode == 0 && kinds->capture_message());
                kinds->script();
            }
            if (step.mode == 2 || step.mode == 6) {
                v8::Local<v8::Promise> result;
                failed = !modules.evaluate(value, filename.Get(vm), step.mode == 6,
                                           inspector, step.source, result);
                if (!failed) completion = result;
            } else
#endif
            {
                v8::Local<v8::Script> script;
                failed = !v8::Script::Compile(ctx, value, &origin).ToLocal(&script);
#ifdef ORBITA_V8_STATIC
                compile_failed = failed;
                if (!failed && step.source && !inspector.bind(step.source,
                        script->GetUnboundScript()->GetId())) {
                    rejected = BindScript;
                    return false;
                }
#endif
                if (!failed) {
#ifdef ORBITA_V8_STATIC
                    const bool capture = kinds && kinds->misses_enabled() && kinds->capture_message();
                    if (capture) vm->SetCaptureStackTraceForUncaughtExceptions(true, 3);
                    if (capture && kinds->site_enabled()) read.start(vm, kinds->filter_enabled());
#endif
                    failed = script->Run(ctx).IsEmpty();
#ifdef ORBITA_V8_STATIC
                    read.stop();
                    if (capture) vm->SetCaptureStackTraceForUncaughtExceptions(false);
#endif
                }
            }
            if (failed) {
                if (!caught.CanContinue() || caught.HasTerminated()) return false;
                ++errors;
#ifdef ORBITA_V8_STATIC
                if (kinds) kinds->record(vm, ctx, step.mode, compile_failed, caught);
#endif
                caught.Reset();
            }
            // The DOM waits for top-level await before firing load/error.
            // Classic script results stay private to the author.
            Value args[] = {v8::Boolean::New(vm, failed), completion};
            rejected = FinishScript;
            if (finish.Get(vm)->Call(ctx, bridge.Get(vm), 2, args).IsEmpty()) return false;
        }
        rejected = Microtasks;
        vm->PerformMicrotaskCheckpoint();
        return !caught.HasCaught() && !link.failed;
    }
public:
    Page(v8::Isolate *vm, Context ctx, Channel &link) : vm(vm), ctx(ctx), link(link)
#ifdef ORBITA_V8_STATIC
        , modules(vm, ctx, link), dedicated(vm, ctx), inspector(vm, ctx, link)
#endif
    {}
    bool cycle(Bytes input) {
        v8::HandleScope scope(vm);
        v8::TryCatch caught(vm);
        if (++link.seq == 0) return false;
        link.calls = 0;
#ifdef ORBITA_V8_STATIC
        // The isolate already exists. Count only setup after the first
        // request, never time spent waiting for the next fragment.
        if (input.size() < 12) return false;
        const bool timed = input[9] & kTiming;
        if (timed && link.seq == 1) {
            link.timing = std::make_unique<Timing>();
            link.timing->begin(Timing::Setup);
        }
        if (timed != bool(link.timing)) return false;
#endif
        std::vector<Command> steps;
        if (!commands(input, steps)) return false;
#ifdef ORBITA_V8_STATIC
        const bool extra = input[11] & kLateThrow;
        const bool late = input[11] & kLateKinds;
        if (link.seq == 1) late_kinds = late;
        if (late != late_kinds) return false;
        const bool requested = input[9] & kExceptionKinds;
        const bool globals = input[9] & kReferenceGlobals;
        const bool clues = input[9] & kApiClues;
        const bool receiver = input[9] & kApiReceiver;
        const bool misses = input[9] & kApiMisses;
        const bool site = input[11] & kApiSite;
        const bool read = input[11] & kApiRead;
        const bool filter = input[11] & kApiFilter;
        if (requested && link.seq == 1) {
            kinds = std::make_unique<ExceptionKinds>(globals, clues, receiver, misses, site, read, filter, extra);
            if (!kinds->capture(vm, ctx)) return false;
        }
        if (requested != bool(kinds) || (kinds && (kinds->globals_enabled() != globals ||
            kinds->clues_enabled() != clues || kinds->receiver_enabled() != receiver ||
            kinds->misses_enabled() != misses || kinds->site_enabled() != site ||
            kinds->read_enabled() != read || kinds->filter_enabled() != filter ||
            kinds->throw_enabled() != extra))) return false;
        if ((input[9] & 0x80)
            && !inspector.configure(input.data() + 12, 2 + 6 * input[13])) return false;
        if (timed && link.seq == 1) link.timing->pause();
#endif
        // A final large classic command can move input into a V8 string.
        const bool flush_requested = input[9] & 1;
        U32 errors = 0;
        for (const auto step : steps) {
#ifdef ORBITA_V8_STATIC
            if (timed) link.timing->begin(phase(step));
#endif
            if (!run(step, errors, input)) {
                if (!link.failed) {
                    Bytes failure = header(link.seq, kInvalid);
#ifdef ORBITA_V8_STATIC
                    if (late_kinds && link.seq > 1) failure.push_back(rejected);
#endif
                    transmit(failure);
                }
                return false;
            }
#ifdef ORBITA_V8_STATIC
            if (timed) link.timing->pause();
#endif
        }
        Bytes response = header(link.seq, kDone);
        append(response, errors);
        if (flush_requested) {
            Value result;
#ifdef ORBITA_V8_STATIC
            if (timed) link.timing->begin(Timing::Flush);
#endif
            if (bridge.IsEmpty() || !flush.Get(vm)->Call(ctx, bridge.Get(vm), 0, nullptr)
                .ToLocal(&result) || !utf8(vm, result, kBody - response.size(), response)) {
                if (!link.failed) transmit(header(link.seq, kCapacity));
                return false;
            }
#ifdef ORBITA_V8_STATIC
            if (timed) link.timing->pause();
            // Optional trailers form a prefix in priority order. Never let
            // the mask displace DOM data, exception counters or timing.
            bool complete = !kinds || kinds->finish(response);
            if (timed) {
                if (!append_timing(response, *link.timing)) complete = false;
                link.timing.reset();
            }
            if (kinds && complete) kinds->finish_globals(response);
            if (late_kinds) kinds->next_batch();
            else kinds.reset();
#endif
        }
        return !link.failed && !caught.HasCaught() && transmit(response);
    }
};

void serve(v8::Isolate *vm) {
    v8::Isolate::Scope entered(vm);
    v8::HandleScope handles(vm);
    Channel channel;
    Bytes input;
    if (!receive(input, 1, kBatch, classic_limit() + kBody)) return;
    vm->SetData(0, &channel);
    vm->SetMicrotasksPolicy(v8::MicrotasksPolicy::kExplicit);
    // The initial packet selects the global object template. With site
    // diagnostics disabled, ordinary lookups never enter a handler.
    v8::Local<v8::ObjectTemplate> global;
#ifdef ORBITA_V8_STATIC
    if (input.size() >= 12 && (input[11] & kApiSite) && (input[9] & kApiMisses))
        global = ApiMisses::Read::window(vm);
#endif
    auto ctx = v8::Context::New(vm, nullptr, global);
    if (!ctx.IsEmpty()) {
        v8::Context::Scope current(ctx);
        Page page(vm, ctx, channel);
        while (page.cycle(std::move(input)) && channel.seq != UINT32_MAX &&
               receive(input, channel.seq + 1, kBatch, classic_limit() + kBody)) {}
    }
    vm->SetData(0, nullptr);
}
} // namespace orbita

#ifdef ORBITA_V8_STATIC
extern "C" v8::Platform *v8__Platform__NewSingleThreadedDefaultPlatform(bool);
extern "C" size_t v8__Isolate__CreateParams__SIZEOF();
#endif

int main([[maybe_unused]] int argc, [[maybe_unused]] char **argv) {
    v8::V8::SetFlagsFromString("--jitless --single-threaded --single-threaded-gc");
#ifdef ORBITA_V8_STATIC
    if (v8__Isolate__CreateParams__SIZEOF() != sizeof(v8::Isolate::CreateParams)) return 4;
    std::unique_ptr<v8::Platform> platform(v8__Platform__NewSingleThreadedDefaultPlatform(false));
#else
    auto platform = v8::platform::NewSingleThreadedDefaultPlatform();
#endif
    v8::V8::InitializePlatform(platform.get());
    if (!v8::V8::Initialize()) return 1;
    orbita::Buffers buffers;
    v8::Isolate::CreateParams params;
#if defined(ORBITA_V8_STATIC) && defined(ORBITA_NATIVE_V8)
    orbita::failure::configure(params, argc);
#endif
    params.array_buffer_allocator = &buffers;
    // A ceiling, never a preallocation. The kernel selects this profile
    // after checking physical and kernel heap headroom for large scripts.
    // Old kernels, compact workers, CLI and SDK clients keep the same limit.
    size_t old_mib = 32;
#if defined(ORBITA_V8_STATIC) && defined(ORBITA_NATIVE_V8)
    if (argc == 1) {
        const char *profile = std::getenv("ORBITA_V8_DOCUMENT_HEAP");
        if (profile && std::strcmp(profile, "96") == 0) {
            old_mib = 96;
            const char *bytes = std::getenv("ORBITA_V8_CLASSIC_MIB");
            orbita::large_document = bytes && std::strcmp(bytes, "12") == 0;
        }
    }
#endif
    params.constraints.set_max_old_generation_size_in_bytes(old_mib << 20);
    params.constraints.set_max_young_generation_size_in_bytes(2u << 20);
    auto *vm = v8::Isolate::New(params);
    if (!vm) return 2;
    int status = 0;
#ifdef ORBITA_NATIVE_V8
    if (argc == 2 && std::strcmp(argv[1], "--sdk-client") == 0) orbita::serve_client(vm);
    else if (argc > 1) status = orbita::console(vm, argc, argv);
    else
#endif
        orbita::serve(vm);
    vm->Dispose();
    if (!v8::V8::Dispose()) return 3;
    v8::V8::DisposePlatform();
    return status;
}

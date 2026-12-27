// An SDK document uses its own DOM and resource policy. Only source, data
// and replies cross the process boundary. No native object or function
// pointer from the SDK is installed in V8.
#pragma once
#include "v8-modules.h"

namespace orbita {
#ifndef ORBITA_V8_TEST_PIPE
__attribute__((used,retain,aligned(16)))
static const char client_protocol[] = "OBV1:WEB-CLIENT1";
#endif

namespace client {
enum Mode : Byte { Strict, Classic, Module, Markup, Tasks, Bootstrap };
constexpr U32 kSources = 209;
constexpr U32 kLabel = 4096;

struct Step {
    Byte kind;
    const Byte *name;
    U32 label;
    const Byte *source;
    U32 length;
};

inline bool decode(const Bytes &in, bool web, bool initialized, std::vector<Step> &out) {
    if (in.size() < 12 || in[9] != Byte(web)) return false;
    const auto count = unsigned(in[10]) | (unsigned(in[11]) << 8);
    if (!count || count > (web ? kSources : 33)) return false;
    size_t off = 12;
    for (U32 i = 0; i < count; ++i) {
        if (in.size() - off < 9) return false;
        const Byte kind = in[off];
        const U32 label = number(in.data() + off + 1);
        const U32 length = number(in.data() + off + 5);
        off += 9;
        if (kind > Bootstrap || ((!web || i + 1 == count) && kind != Strict)
            || !label || label > kLabel || label > in.size() - off
            || length > (web ? kBundle : kBody) || length > in.size() - off - label)
            return false;
        if (kind == Bootstrap) {
            if (initialized || !length) return false;
            initialized = true;
        }
        if (kind == Tasks && length > 128) return false;
        out.push_back({kind, in.data() + off, label, in.data() + off + label, length});
        off += label + length;
    }
    return off == in.size();
}

inline void parse_web(Args args) {
    args.GetReturnValue().SetNull();
    if (args.Length() != 2 || !args[0]->IsString() || !args[1]->IsString()) return;
    auto *vm = args.GetIsolate();
    Bytes request, result;
    append(request, 0);
    if (!utf8(vm, args[0], kLabel + 24, request)) return;
    const auto size = U32(request.size() - 4);
    for (unsigned i = 0; i < 4; ++i) request[i] = Byte(size >> (i * 8));
    const bool canvas = size >= 7 && !std::memcmp(request.data() + 4, "canvas\n", 7);
    if (!utf8(vm, args[1], canvas ? 4 * ((4 * 65536 + 2) / 3) : kLabel, request)
        || !channel(args).call(kUrl, request, result)) return;
    Text value;
    if (text(vm, result.data(), result.size(), value)) args.GetReturnValue().Set(value);
}

inline void detach(Args args) {
    if (!args.Length() || !args[0]->IsArrayBuffer()) return;
    auto buf = args[0].As<v8::ArrayBuffer>();
    if (buf->IsDetachable() && !buf->WasDetached())
        buf->Detach(v8::Local<v8::Value>()).FromMaybe(false);
}

class Document {
    v8::Isolate *vm;
    Context ctx;
    Channel &link;
    Modules modules;
    Inspector inspector;
    bool started = false, web = false, initialized = false;

    bool bind(const char *name, v8::FunctionCallback callback) {
        Text key;
        v8::Local<v8::Function> fn;
        return v8::String::NewFromUtf8(vm, name).ToLocal(&key)
            && v8::Function::New(ctx, callback).ToLocal(&fn)
            && ctx->Global()->Set(ctx, key, fn).FromMaybe(false);
    }
    bool install() {
        return bind("__parseWeb", parse_web) && bind("__detachBuffer", detach)
            && bind("__orbitaRandom", entropy);
    }
    bool report(Value error, Text name) {
        Value fn;
        Value args[]{error, name};
        return ctx->Global()->Get(ctx, v8::String::NewFromUtf8Literal(vm, "__reportError")).ToLocal(&fn)
            && fn->IsFunction() && !fn.As<v8::Function>()->Call(ctx, ctx->Global(), 2, args).IsEmpty();
    }
    bool tasks(Text function) {
        Value fn;
        if (!ctx->Global()->Get(ctx, function).ToLocal(&fn) || !fn->IsFunction()) return false;
        for (unsigned i = 0; i < 98; ++i) {
            v8::HandleScope scope(vm);
            Value more;
            if (!fn.As<v8::Function>()->Call(ctx, v8::Undefined(vm), 0, nullptr).ToLocal(&more))
                return false;
            vm->PerformMicrotaskCheckpoint();
            if (link.failed) return false;
            if (!more->BooleanValue(vm)) break;
        }
        return true;
    }
    bool run(const Step &step, Bytes *output) {
        v8::HandleScope scope(vm);
        v8::TryCatch caught(vm);
        Text label, source;
        if (!text(vm, step.name, step.label, label)
            || !text(vm, step.source, step.length, source)) return false;
        if (step.kind == Markup)
            return ctx->Global()->Set(ctx, v8::String::NewFromUtf8Literal(vm, "__html"), source)
                .FromMaybe(false);
        if (step.kind == Tasks) return tasks(source) && !caught.HasCaught();
        if (step.kind == Bootstrap) initialized = true;
        Value result;
        bool ok;
        if (step.kind == Module) {
            v8::Local<v8::Promise> evaluated;
            ok = modules.evaluate(source, label, true, inspector, 0, evaluated);
        } else {
            v8::ScriptOrigin origin(label);
            v8::Local<v8::Script> script;
            ok = v8::Script::Compile(ctx, source, &origin).ToLocal(&script)
                && script->Run(ctx).ToLocal(&result);
        }
        if (!ok || caught.HasCaught()) {
            if (link.failed || (step.kind != Classic && step.kind != Module)) return false;
            Value error = caught.HasCaught() ? caught.Exception() :
                v8::Exception::Error(v8::String::NewFromUtf8Literal(vm, "Module failed"));
            caught.Reset();
            if (!report(error, label)) return false;
        }
        if (output) {
            Text string;
            return !result.IsEmpty() && result->ToString(ctx).ToLocal(&string)
                && utf8(vm, string, kBody - kHeader, *output);
        }
        vm->PerformMicrotaskCheckpoint();
        return !caught.HasCaught() && !link.failed;
    }

public:
    Document(v8::Isolate *vm, Context ctx, Channel &link)
        : vm(vm), ctx(ctx), link(link), modules(vm, ctx, link), inspector(vm, ctx, link) {}
    bool cycle() {
        v8::HandleScope handles(vm);
        v8::TryCatch caught(vm);
        if (!++link.seq) return false;
        link.calls = 0;
        Bytes input;
        if (!receive(input, link.seq, kBatch) || input.size() < 12) return false;
        if (!started) web = input[9] == 1;
        std::vector<Step> steps;
        if (!decode(input, web, initialized, steps)) return false;
        if (!started && web && !install()) return false;
        started = true;
        Bytes reply = header(link.seq, kDone);
        for (size_t i = 0; i < steps.size(); ++i) {
            if (!run(steps[i], i + 1 == steps.size() ? &reply : nullptr) || link.failed) {
                if (!link.failed) transmit(header(link.seq, kInvalid));
                return false;
            }
        }
        return !caught.HasCaught() && transmit(reply);
    }
};
} // namespace client

inline void serve_client(v8::Isolate *vm) {
    v8::Isolate::Scope entered(vm);
    v8::HandleScope handles(vm);
    Channel channel;
    vm->SetData(0, &channel);
    vm->SetMicrotasksPolicy(v8::MicrotasksPolicy::kExplicit);
    auto ctx = v8::Context::New(vm);
    if (!ctx.IsEmpty()) {
        v8::Context::Scope current(ctx);
        client::Document page(vm, ctx, channel);
        while (page.cycle()) {}
    }
    vm->SetData(0, nullptr);
}
} // namespace orbita

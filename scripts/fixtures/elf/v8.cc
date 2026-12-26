// Native x86-64 guest probe. Link the distribution's V8 API directly.
// No node::Start, libuv loop, extension, user input, file or network binding.
#include <cstdint>
#include <cstdio>
#include <ctime>
#include <memory>
#include <libplatform/libplatform.h>
#include <v8.h>

static std::uint64_t micros() {
    std::timespec t{};
    if (clock_gettime(CLOCK_MONOTONIC, &t) != 0) return 0;
    return static_cast<std::uint64_t>(t.tv_sec) * 1000000 + t.tv_nsec / 1000;
}

static int check(v8::Isolate *isolate, std::uint64_t begin) {
    v8::Isolate::Scope entered(isolate);
    v8::HandleScope handles(isolate);
    v8::Local<v8::Context> context = v8::Context::New(isolate);
    if (context.IsEmpty()) return 10;
    v8::Context::Scope current(context);
    v8::TryCatch errors(isolate);
    constexpr char source[] = R"JS(
        (async () => {
            if (typeof process !== "undefined" || typeof require !== "undefined"
                || typeof fetch !== "undefined" || typeof read !== "undefined")
                throw Error("unexpected host binding");
            const data = await Promise.resolve(new Uint8Array([3, 4, 5, 6]));
            const product = JSON.parse('{"count": 6}').count;
            const summary = data.filter(x => x > 4).reduce((a, b) => a + b, 0);
            return new Map([["ответ", (summary - 4) * product]]).get("ответ");
        })()
    )JS";
    const auto before = micros();
    auto text = v8::String::NewFromUtf8Literal(isolate, source);
    v8::Local<v8::Script> program;
    v8::Local<v8::Value> value;
    if (!v8::Script::Compile(context, text).ToLocal(&program)) return 11;
    const auto compiled = micros();
    if (!program->Run(context).ToLocal(&value) || !value->IsPromise()) return 12;
    auto promise = value.As<v8::Promise>();
    if (promise->State() != v8::Promise::kPending) return 13;
    isolate->PerformMicrotaskCheckpoint();
    if (promise->State() != v8::Promise::kFulfilled || errors.HasCaught()) return 14;
    auto result = promise->Result();
    if (!result->IsInt32() || result.As<v8::Int32>()->Value() != 42) return 15;
    const auto end = micros();
    if (begin > before || before > compiled || compiled > end || begin == end) return 16;
    std::printf("v8: init_us=%llu compile_us=%llu run_us=%llu\n",
                static_cast<unsigned long long>(before - begin),
                static_cast<unsigned long long>(compiled - before),
                static_cast<unsigned long long>(end - compiled));
    std::printf("v8: async result=%d no-node\n", result.As<v8::Int32>()->Value());
    return 0;
}

#ifdef ORBITA_V8_DOM
#include "v8-dom.inc"
#endif


int main() {
    std::setvbuf(stdout, nullptr, _IONBF, 0);
    std::printf("v8: engine=%s\n", v8::V8::GetVersion());
    const auto begin = micros();
    v8::V8::SetFlagsFromString("--jitless --single-threaded --single-threaded-gc");
    auto platform = v8::platform::NewSingleThreadedDefaultPlatform();
    v8::V8::InitializePlatform(platform.get());
    if (!v8::V8::Initialize()) return 1;
    std::puts("v8: platform ready");
    int status;
    {
        std::unique_ptr<v8::ArrayBuffer::Allocator> allocator(
            v8::ArrayBuffer::Allocator::NewDefaultAllocator());
        v8::Isolate::CreateParams params;
        params.array_buffer_allocator = allocator.get();
        params.constraints.set_max_old_generation_size_in_bytes(32u << 20);
        params.constraints.set_max_young_generation_size_in_bytes(2u << 20);
        auto isolate = v8::Isolate::New(params);
        if (!isolate) return 2;
        std::puts("v8: isolate ready");
        isolate->SetMicrotasksPolicy(v8::MicrotasksPolicy::kExplicit);
        status = check(isolate, begin);
#ifdef ORBITA_V8_DOM
        if (status == 0) status = test_dom(isolate);
#endif
        isolate->Dispose();
    }
    if (!v8::V8::Dispose()) return 3;
    v8::V8::DisposePlatform();
    if (status == 0) std::puts("v8: disposed");
    return status;
}

// Additional test in a fresh context, still offline and without JIT. Only
// the fixed local script can emit these two message packets. No page input.
#include "v8-sources.inc"
#include <cstring>

namespace {
using Value = v8::Local<v8::Value>;
using Context = v8::Local<v8::Context>;

bool evaluate(Context ctx, const char *source, int phase, Value *out) {
    auto *isolate = ctx->GetIsolate();
    v8::TryCatch errors(isolate);
    v8::Local<v8::String> text;
    v8::Local<v8::Script> code;
    if (!v8::String::NewFromUtf8(isolate, source).ToLocal(&text) ||
        !v8::Script::Compile(ctx, text).ToLocal(&code) ||
        !code->Run(ctx).ToLocal(out)) {
        const auto msg = errors.Message();
        const int line = msg.IsEmpty() ? 0 : msg->GetLineNumber(ctx).FromMaybe(0);
        std::printf("v8.dom: failed phase=%d line=%d\n", phase, line);
        return false;
    }
    isolate->PerformMicrotaskCheckpoint();
    return !errors.HasCaught();
}

bool emit(Context ctx, int state) {
    v8::HandleScope handles(ctx->GetIsolate());
    Value value;
    if (!evaluate(ctx, "__orbita.flush()", state, &value) || !value->IsString()) return false;
    v8::String::Utf8Value bytes(ctx->GetIsolate(), value);
    if (!*bytes || bytes.length() > 16384 || bytes.length() < 20) return false;
    constexpr int chunk = 80;
    constexpr char hex[] = "0123456789abcdef";
    char data[2 * chunk + 1];
    for (int i = 0; i < bytes.length(); i += chunk) {
        const int n = std::min(chunk, bytes.length() - i);
        for (int j = 0; j < n; ++j) {
            auto b = static_cast<unsigned char>((*bytes)[i + j]);
            data[2 * j] = hex[b >> 4];
            data[2 * j + 1] = hex[b & 15];
        }
        data[2 * n] = 0;
        std::printf("v8.dom: %d %d %s\n", state, i, data);
    }
    return true;
}

int test_dom(v8::Isolate *isolate) {
    v8::Isolate::Scope entered(isolate);
    v8::HandleScope handles(isolate);
    auto ctx = v8::Context::New(isolate);
    if (ctx.IsEmpty()) return 21;
    v8::Context::Scope current(ctx);
    // about:blank only. There is no filesystem, network, URL parser, CSS,
    // entropy or canvas binding. No APIs are simulated by the host fixture.
    constexpr char mount[] = R"JS(
        __orbita.dispatch([0,[
            [1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],
            [4,3,"div",[["id","app"]],""]
        ],"about:blank",[480,920,true,true,false,"ru"],[],100]);
    )JS";
    constexpr char click[] = R"JS(
        __orbita.dispatch([3,200,null,null,
            ["click",document.getElementById("add")._key,null,null,0,0],null]);
    )JS";
    Value result;
    const auto begin = micros();
    if (!evaluate(ctx, bootstrap, 1, &result) || !evaluate(ctx, mount, 2, &result)) return 22;
    const auto ready = micros();
    if (!evaluate(ctx, framework, 3, &result)) return 23;
    const auto loaded = micros();
    if (!evaluate(ctx, counter, 4, &result)) return 24;
    const auto mounted = micros();
    if (!emit(ctx, 41)) return 25;
    const auto before = micros();
    if (!evaluate(ctx, click, 5, &result)) return 26;
    const auto clicked = micros();
    if (!emit(ctx, 42)) return 27;
    if (begin > ready || ready > loaded || loaded > mounted ||
        mounted > before || before > clicked || begin == clicked) return 28;
    std::printf("v8.dom: dom_us=%llu vue_us=%llu mount_us=%llu click_us=%llu\n",
                static_cast<unsigned long long>(ready - begin),
                static_cast<unsigned long long>(loaded - ready),
                static_cast<unsigned long long>(mounted - loaded),
                static_cast<unsigned long long>(clicked - before));
    return 0;
}
} // namespace

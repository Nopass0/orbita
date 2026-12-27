// An explicit terminal invocation gets a fresh isolate, no browser channel,
// no DOM and no native objects. Only bounded stdin and the final string cross
// the process boundary. Page workers never select this entry point.
#pragma once
#include "v8-values.h"

namespace orbita {
__attribute__((used,retain,aligned(16)))
static const char console_protocol[] = "OBV1:CONSOLE-JS1";

inline bool console_write(int fd, const Byte *data, size_t count) {
    while (count) {
        const auto n = ::write(fd, data, count);
        if (n <= 0 || size_t(n) > count) return false;
        data += size_t(n);
        count -= size_t(n);
    }
    return true;
}

inline bool console_run(v8::Isolate *vm, bool expression, Bytes &diagnostic) {
    // At most a 320 KiB node-libs bundle and 512 KiB of user code. The
    // initial LE32 length is the optional bundle's size, not executable JS.
    constexpr size_t kLibrary = 320u << 10;
    constexpr size_t kLimit = 4 + kLibrary + kBody;
    Bytes input;
    Byte block[4096];
    for (;;) {
        auto n = ::read(0, block, sizeof block);
        if (!n) break;
        if (n < 0 || size_t(n) > sizeof block || size_t(n) > kLimit - input.size()) return false;
        input.insert(input.end(), block, block + n);
    }
    if (input.size() < 4) return false;
    const auto library = number(input.data());
    if (library > kLibrary || library > input.size() - 4) return false;
    const auto length = input.size() - 4 - library;
    if (length > kBody) return false;
    v8::Isolate::Scope entered(vm);
    v8::HandleScope handles(vm);
    vm->SetMicrotasksPolicy(v8::MicrotasksPolicy::kExplicit);
    auto ctx = v8::Context::New(vm);
    if (ctx.IsEmpty()) return false;
    v8::Context::Scope current(ctx);
    v8::TryCatch caught(vm);
    Value value;
    auto failure = [&]() {
        // V8 formats the message without invoking an arbitrary JS toString
        // here. Do not copy source lines or dump the script on stderr.
        auto msg = caught.Message();
        if (!msg.IsEmpty()) {
            auto text = msg->Get();
            if (!text.IsEmpty() && utf8(vm, text, 1024, diagnostic)) {
                for (auto &c : diagnostic) if (c < 32 || c == 127) c = ' ';
            } else diagnostic.clear();
        }
        return false;
    };
    auto run = [&](const Byte *p, size_t size) {
        Text source;
        v8::Local<v8::Script> script;
        return (text(vm, p, size, source)
            && v8::Script::Compile(ctx, source).ToLocal(&script)
            && script->Run(ctx).ToLocal(&value)) || failure();
    };
    static constexpr char setup[] = R"js(
        (() => {
            const lines = [];
            const print = (...args) => { lines.push(args.map(String).join(' ')); };
            globalThis.print = print;
            globalThis.console = Object.freeze({log: print, warn: print, error: print});
            return () => lines.join('\n');
        })()
    )js";
    if (!run(reinterpret_cast<const Byte *>(setup), sizeof setup - 1)
        || !value->IsFunction()) return false;
    auto collect = value.As<v8::Function>();
    if (library && !run(input.data() + 4, library)) return false;
    const Byte *code = input.data() + 4 + library;
    if (expression) {
        // Preserve the CLI's expression grammar, including object literals.
        Bytes wrapped{'(', '\n'};
        wrapped.insert(wrapped.end(), code, code + length);
        wrapped.push_back('\n');
        wrapped.push_back(')');
        if (!run(wrapped.data(), wrapped.size())) return false;
    } else if (!run(code, length)) return false;
    vm->PerformMicrotaskCheckpoint();
    if (!expression && !collect->Call(ctx, v8::Undefined(vm), 0, nullptr).ToLocal(&value))
        return failure();
    Text result;
    Bytes bytes;
    if (!value->ToString(ctx).ToLocal(&result) || caught.HasCaught()) return failure();
    if (!utf8(vm, result, kBody, bytes)) return false;
    bytes.push_back('\n');
    return console_write(1, bytes.data(), bytes.size());
}

inline int console(v8::Isolate *vm, int argc, char **argv) {
    if (argc != 2 || (std::strcmp(argv[1], "--js-expression") != 0
                      && std::strcmp(argv[1], "--js-script") != 0)) return 2;
    Bytes diagnostic;
    if (console_run(vm, std::strcmp(argv[1], "--js-expression") == 0, diagnostic)) return 0;
    if (!diagnostic.empty()) {
        diagnostic.push_back('\n');
        console_write(2, diagnostic.data(), diagnostic.size());
        return 1;
    }
    static constexpr char error[] = "js: V8 input, exception or output limit\n";
    console_write(2, reinterpret_cast<const Byte *>(error), sizeof error - 1);
    return 1;
}
} // namespace orbita

#pragma once
#include <cstdlib>
#include <v8.h>

namespace orbita::failure {
// The native document role cannot write to descriptors, including stderr.
// Exit through the existing process boundary. Never enter V8, build a wire
// reply, clean up the isolate or inspect its diagnostic strings here.
[[noreturn]] inline void oom(const char *, const v8::OOMDetails &details) noexcept {
    std::_Exit(details.is_heap_oom ? 121 : 122);
}

[[noreturn]] inline void fatal(const char *, const char *) noexcept {
    std::_Exit(123);
}

inline void configure(v8::Isolate::CreateParams &params, int argc) noexcept {
    // CLI and SDK modes have an additional argument and a different owner.
    if (argc != 1) return;
    params.oom_error_callback = oom;
    params.fatal_error_callback = fatal;
}
} // namespace orbita::failure

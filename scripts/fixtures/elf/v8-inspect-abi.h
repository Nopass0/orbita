// libc++ (pinned V8 library) and the system C++ compiler disagree about
// how to pass unique_ptr. Use the same plain-pointer ABI as the matching
// rusty_v8 binding.cc for all transfers, including virtual callbacks.
#pragma once
#include "v8-inspect-data.h"

namespace orbita::probe {
using Host = v8_inspector::V8Inspector;
using Output = Host::Channel;
using Client = v8_inspector::V8InspectorClient;
using Session = v8_inspector::V8InspectorSession;
using Buffer = v8_inspector::StringBuffer;
using Message = std::unique_ptr<Buffer>;
extern "C" {
Host *v8_inspector__V8Inspector__create(v8::Isolate *, Client *);
Session *v8_inspector__V8Inspector__connect(Host *, int, Output *, View, Host::ClientTrustLevel);
void v8_inspector__V8Inspector__Channel__BASE__CONSTRUCT(void *);
void v8_inspector__V8InspectorClient__BASE__CONSTRUCT(void *);
}

struct Hooks {
    virtual void sendResponse(int id, Message msg) = 0;
    virtual void sendNotification(Message msg) = 0;
    virtual void runMessageLoopOnPause(int group) = 0;
    virtual Context ensureDefaultContextInGroup(int group) = 0;
    virtual ~Hooks() = default;
};

// Both BASE implementations in v158.1.0 are fieldless final adapters.
// Build them only when the user explicitly enables the inspector.
template<class T> struct Slot {
    static_assert(sizeof(T) == sizeof(void *));
    alignas(T) Byte storage[sizeof(T)];
    Hooks *owner;
    explicit Slot(Hooks *hooks) : owner(hooks) {
        if constexpr (std::is_same_v<T, Client>)
            v8_inspector__V8InspectorClient__BASE__CONSTRUCT(storage);
        else
            v8_inspector__V8Inspector__Channel__BASE__CONSTRUCT(storage);
    }
    T *get() { return std::launder(reinterpret_cast<T *>(storage)); }
    ~Slot() { get()->~T(); }
    Slot(const Slot &) = delete;
};
template<class T> inline Hooks *hooks(T *slot) {
    static_assert(std::is_standard_layout_v<Slot<T>>);
    return reinterpret_cast<Slot<T> *>(slot)->owner;
}

struct Endpoints {
    Slot<Client> client;
    Slot<Output> channel;
    explicit Endpoints(Hooks *owner) : client(owner), channel(owner) {}
};

extern "C" {
void v8_inspector__V8Inspector__Channel__BASE__sendResponse(Output *out, int id, Buffer *msg) {
    hooks(out)->sendResponse(id, Message(msg));
}
void v8_inspector__V8Inspector__Channel__BASE__sendNotification(Output *out, Buffer *msg) {
    hooks(out)->sendNotification(Message(msg));
}
void v8_inspector__V8Inspector__Channel__BASE__flushProtocolNotifications(Output *) {}
int64_t v8_inspector__V8InspectorClient__BASE__generateUniqueId(Client *) { return 0; }
void v8_inspector__V8InspectorClient__BASE__runMessageLoopOnPause(Client *c, int group) {
    hooks(c)->runMessageLoopOnPause(group);
}
void v8_inspector__V8InspectorClient__BASE__quitMessageLoopOnPause(Client *) {}
void v8_inspector__V8InspectorClient__BASE__runIfWaitingForDebugger(Client *, int) {}
void v8_inspector__V8InspectorClient__BASE__consoleAPIMessage(Client *, int,
    v8::Isolate::MessageErrorLevel, const View &, const View &, unsigned, unsigned,
    v8_inspector::V8StackTrace *) {}
Buffer *v8_inspector__V8InspectorClient__BASE__valueSubtype(Client *, v8::Context *, v8::Value *) {
    return nullptr;
}
Buffer *v8_inspector__V8InspectorClient__BASE__descriptionForValueSubtype(
    Client *, v8::Context *, v8::Value *) { return nullptr; }
v8::Context *v8_inspector__V8InspectorClient__BASE__ensureDefaultContextInGroup(Client *c, int id) {
    auto ctx = hooks(c)->ensureDefaultContextInGroup(id);
    return ctx.IsEmpty() ? nullptr : *ctx;
}
Buffer *v8_inspector__V8InspectorClient__BASE__resourceNameToUrl(Client *, const View &) {
    return nullptr;
}
}
} // namespace orbita::probe

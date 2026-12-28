// Optional, document-local V8 debugger. Only the trusted browser can
// choose source ordinals, set line breakpoints, step or continue.
// There is no protocol socket or arbitrary command channel.
#pragma once
#include "v8-inspect-abi.h"

namespace orbita {
__attribute__((used,retain,aligned(16)))
static const char inspector_protocol[] = "OBV1:INSPECTOR01";
// Optional extension of the pause reply, deliberately separate from v1.
__attribute__((used,retain,aligned(16)))
static const char stepping_protocol[] = "OBV1:STEPSTACK01";

class Inspector final : public probe::Hooks {
    using Host = v8_inspector::V8Inspector;
    using Message = std::unique_ptr<v8_inspector::StringBuffer>;
    struct Mark { unsigned source; U32 line; char id[96]; };
    struct Binding { unsigned source; U32 script; };
    v8::Isolate *vm;
    Context ctx;
    orbita::Channel &link;
    v8::Global<v8::Context> clean;
    std::unique_ptr<probe::Endpoints> endpoints;
    std::unique_ptr<Host> agent;
    std::unique_ptr<v8_inspector::V8InspectorSession> session;
    v8::Global<v8::Value> reply, frames;
    std::vector<Mark> marks;
    std::vector<Binding> bindings;
    bool enabled = false, next = false;
    bool dispatch(const char *command) {
        reply.Reset();
        session->dispatchProtocolMessage(probe::view(command));
        return !reply.IsEmpty();
    }
    bool open() {
        if (session) return true;
        auto private_ctx = v8::Context::New(vm);
        if (private_ctx.IsEmpty()) return false;
        clean.Reset(vm, private_ctx);
        endpoints = std::make_unique<probe::Endpoints>(this);
        agent.reset(probe::v8_inspector__V8Inspector__create(vm, endpoints->client.get()));
        if (!agent) return false;
        agent->contextCreated(v8_inspector::V8ContextInfo(ctx, 1, probe::view("Document")));
        session.reset(probe::v8_inspector__V8Inspector__connect(
            agent.get(), 1, endpoints->channel.get(), {}, Host::kUntrusted));
        return session && dispatch(R"({"id":1,"method":"Debugger.enable"})");
    }
    void sendResponse(int id, Message msg) override {
        if (id != 1 || !msg) return;
        v8::HandleScope scope(vm);
        probe::Reader reader(vm, clean.Get(vm));
        auto result = reader.field(reader.parse(msg->string()), "result");
        if (result->IsObject()) reply.Reset(vm, result);
    }
    void sendNotification(Message msg) override {
        if (!enabled || !msg) return;
        v8::HandleScope scope(vm);
        probe::Reader reader(vm, clean.Get(vm));
        auto event = reader.parse(msg->string());
        if (!reader.equal(reader.field(event, "method"), "Debugger.paused")) return;
        auto a = reader.field(reader.field(event, "params"), "callFrames");
        if (reader.length(a)) frames.Reset(vm, a);
    }
    Context ensureDefaultContextInGroup(int group) override {
        return group == 1 ? ctx : Context();
    }
    unsigned lookup(U32 script) {
        for (auto bound : bindings) if (bound.script == script) return bound.source;
        return 0;
    }
    void clear() {
        for (auto &mark : marks) {
            if (!mark.id[0]) continue;
            char cmd[256];
            std::snprintf(cmd, sizeof(cmd),
                R"({"id":1,"method":"Debugger.removeBreakpoint","params":{"breakpointId":"%s"}})",
                mark.id);
            dispatch(cmd);
        }
        marks.clear();
    }
    void install(Binding bound) {
        for (auto &mark : marks) {
            if (mark.source != bound.source || mark.id[0]) continue;
            char cmd[224];
            std::snprintf(cmd, sizeof(cmd),
                R"({"id":1,"method":"Debugger.setBreakpoint","params":{"location":{"scriptId":"%u","lineNumber":%u,"columnNumber":0}}})",
                bound.script, mark.line - 1);
            // Blank/non-breakable lines and duplicates can be rejected by V8.
            if (!dispatch(cmd)) continue;
            probe::Reader reader(vm, clean.Get(vm));
            if (!reader.id(reader.field(reply.Get(vm), "breakpointId"), mark.id))
                link.failed = true;
        }
    }
    void locals(probe::Reader &r, Value frame, Bytes &data) {
        auto scopes = r.field(frame, "scopeChain");
        const auto count = data.size();
        data.push_back(0);
        for (U32 i = 0; i < std::min(r.length(scopes), 8u) && data[count] < 16; ++i) {
            auto scope = r.at(scopes, i);
            auto type = r.field(scope, "type");
            if (!r.equal(type, "local") && !r.equal(type, "block") && !r.equal(type, "catch"))
                continue;
            char id[100], cmd[256];
            if (!r.id(r.field(r.field(scope, "object"), "objectId"), id)) continue;
            std::snprintf(cmd, sizeof(cmd),
                R"({"id":1,"method":"Runtime.getProperties","params":{"objectId":"%s","ownProperties":true,"generatePreview":false}})",
                id);
            if (!dispatch(cmd)) continue;
            auto props = r.field(reply.Get(vm), "result");
            for (U32 j = 0; j < std::min(r.length(props), 64u) && data[count] < 16; ++j) {
                auto p = r.at(props, j);
                auto name = r.field(p, "name"), value = r.field(p, "value");
                if (!name->IsString() || !name.As<v8::String>()->Length() || !value->IsObject())
                    continue;
                r.label(data, name, "?");
                r.preview(data, value);
                ++data[count];
            }
        }
        reply.Reset();
    }
    bool capture(Bytes &data) {
        if (!enabled || frames.IsEmpty()) return false;
        probe::Reader r(vm, clean.Get(vm));
        auto a = frames.Get(vm);
        auto top = r.at(a, 0);
        auto source = lookup(r.script(top));
        if (!source || !r.line(top)) return false;
        data = {Byte(source), Byte(source >> 8), 0};
        for (U32 i = 0; i < std::min(r.length(a), 32u) && data[2] < 8; ++i) {
            auto frame = r.at(a, i);
            if (!lookup(r.script(frame)) || !r.line(frame)) continue;
            append(data, r.line(frame));
            r.label(data, r.field(frame, "functionName"), "(script)");
            ++data[2];
        }
        locals(r, top, data);
        return true;
    }
    void runMessageLoopOnPause(int group) override {
        v8::HandleScope scope(vm);
        Bytes data, result;
        Byte action = 0;
        if (group == 1 && capture(data)) {
            if (!link.call(kPause, data, result) ||
                !configure(result.data(), result.size(), true)) {
                link.failed = true;
            } else {
                action = result[0];
            }
        }
        frames.Reset();
        if (link.failed) return session->resume(true);
        // Only a reply to this exact suspension may request a depth change.
        // Never pass a browser string or a page expression to the protocol.
        if (enabled && (action == 5 || action == 9)) {
            next = false;
            if (!dispatch(action == 5
                    ? R"({"id":1,"method":"Debugger.stepInto"})"
                    : R"({"id":1,"method":"Debugger.stepOut"})")) {
                link.failed = true;
                session->resume(true);
            }
        } else if (next && enabled) {
            next = false;
            session->stepOver();
        } else {
            session->resume();
        }
    }
public:
    Inspector(v8::Isolate *vm, Context ctx, orbita::Channel &link)
        : vm(vm), ctx(ctx), link(link) {}
    ~Inspector() override {
        session.reset();
        if (agent) agent->contextDestroyed(ctx);
    }
    bool configure(const Byte *data, size_t size, bool paused = false) {
        if (size < 2 || size != size_t(2 + 6 * data[1]) || data[1] > 16)
            return false;
        if (data[0] != 1 && data[0] != 3 && (data[0] || data[1])
            && !(paused && (data[0] == 5 || data[0] == 9))) return false;
        if (!data[0]) {
            if (session) session->setSkipAllPauses(true);
            enabled = next = false;
            return true;
        }
        if ((!enabled && session) || !open()) return false;
        enabled = true;
        // A transport split can put the first author script in a later
        // batch than the bootstrap. Keep an unconsumed entry pause.
        next = next || (data[0] & 2) != 0;
        bool same = marks.size() == data[1];
        for (Byte i = 0; same && i < data[1]; ++i) {
            const auto *p = data + 2 + i * 6;
            same = marks[i].source == (unsigned(p[0]) | (unsigned(p[1]) << 8))
                && marks[i].line == number(p + 2);
        }
        // Ordinary DOM events should not trigger recompilation or new ids.
        if (same) return true;
        clear();
        for (Byte i = 0; i < data[1]; ++i) {
            const auto *p = data + 2 + i * 6;
            unsigned src = unsigned(p[0]) | (unsigned(p[1]) << 8);
            U32 line = number(p + 2);
            if (!src || !line || line > kClassic + 1) return false;
            marks.push_back({src, line, {}});
        }
        for (auto b : bindings) install(b);
        return !link.failed;
    }
    bool bind(unsigned source, int script) {
        if (!enabled || !source) return true;
        if (script <= 0 || bindings.size() >= 1024) return false;
        if (!lookup(U32(script))) {
            bindings.push_back({source, U32(script)});
            install(bindings.back());
        }
        if (next) {
            next = false;
            session->schedulePauseOnNextStatement(probe::view("other"), {});
        }
        return !link.failed;
    }
};
} // namespace orbita

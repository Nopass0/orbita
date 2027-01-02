// A page may own a small set of classic workers. They share its V8
// isolate and CPU quota, but each has its own globals and microtasks.
// Each pump handles one script, one incoming event or one timer task.
#pragma once
#include "v8-worker-message.h"
#include <cmath>
#include <cppgc/persistent.h>

namespace orbita {
#include "v8-worker-scope.inc"

class DedicatedWorkers {
    static constexpr auto tag = v8::kExternalPointerTypeTagDefault;
    v8::Isolate *vm;
    Context page;
    U32 next = 0;

    struct Worker {
        U32 number = 0;
        v8::Global<v8::String> source, url, name, origin;
        // This V8 revision allocates task queues on the cppgc heap.
        cppgc::Persistent<v8::MicrotaskQueue> queue;
        v8::Global<v8::Context> context;
        v8::Global<v8::Function> tick;
        WorkerMailbox input, output;
        bool closed = false, failure = false;
        double due = -1;
        bool previous_message = false;
        void release(v8::Isolate *vm) {
            tick.Reset();
            if (!context.IsEmpty()) {
                context.Get(vm)->DetachGlobal();
                context.Reset();
            }
            queue.Clear();
        }
    };
    std::unique_ptr<Worker> slots[4];

    Worker *find(U32 number) {
        for (auto &slot : slots) if (slot && slot->number == number) return slot.get();
        return nullptr;
    }
    void remove(U32 number) {
        for (auto &slot : slots) if (slot && slot->number == number) {
            slot->release(vm);
            slot.reset();
            break;
        }
    }
    // Only the JS bootstrap sees either native callable. Identify its
    // owner from the current context, never from a document-supplied id.
    static DedicatedWorkers &owner(Args args) {
        return *static_cast<DedicatedWorkers *>(args.Data().As<v8::External>()->Value(tag));
    }
    static void child(Args args) {
        auto &pool = owner(args);
        auto *vm = args.GetIsolate();
        auto ctx = vm->GetCurrentContext();
        for (auto &slot : pool.slots) {
            if (!slot || slot->context.IsEmpty() || slot->context.Get(vm) != ctx) continue;
            if (!args.Length()) {
                slot->closed = true;
                return;
            }
            if (slot->closed) return;
            Bytes data;
            WorkerTransfers transfer;
            int result = slot->output.full() ? -2 : transfer.read(ctx, args[1]);
            if (result == 1) result = WorkerMessage(vm).encode(ctx, args[0], data);
            if (!result) return;
            if (result == 1 && !slot->closed)
                result = slot->output.push(std::move(data), transfer);
            args.GetReturnValue().Set(result);
            return;
        }
        invalid(args);
    }
    U32 create(Args args) {
        if (args.Length() != 5 || next == UINT32_MAX) return 0;
        const int maximum[] = {0, 256 << 10, 4096, 256, 2048};
        for (int i = 1; i != 5; ++i)
            if (!args[i]->IsString() || args[i].As<v8::String>()->Length() > maximum[i]) return 0;
        for (auto &slot : slots) if (!slot) {
            slot = std::make_unique<Worker>();
            slot->source.Reset(vm, args[1].As<v8::String>());
            slot->url.Reset(vm, args[2].As<v8::String>());
            slot->name.Reset(vm, args[3].As<v8::String>());
            slot->origin.Reset(vm, args[4].As<v8::String>());
            return slot->number = ++next;
        }
        return 0;
    }
    int post(U32 id, Value value, Value list) {
        auto *w = find(id);
        if (!w || w->closed) return 1;
        if (w->input.full()) return -2;
        Bytes data;
        WorkerTransfers transfer;
        int result = transfer.read(page, list);
        if (result == 1) result = WorkerMessage(vm).encode(page, value, data);
        if (result != 1) return result;
        // An enumerable getter can post recursively, dispose this worker
        // and reuse its slot. Look up the non-recycled id after cloning.
        w = find(id);
        return w && !w->closed ? w->input.push(std::move(data), transfer) : 1;
    }

    bool start(Worker &w, Context ctx, double now) {
        Text code;
        Value factory, fn;
        v8::Local<v8::Script> setup, script;
        v8::Local<v8::Function> send;
        if (!v8::String::NewFromUtf8(vm, dedicated_scope, v8::NewStringType::kNormal,
                int(sizeof(dedicated_scope) - 1)).ToLocal(&code)
            || !v8::Script::Compile(ctx, code).ToLocal(&setup)
            || !setup->Run(ctx).ToLocal(&factory) || !factory->IsFunction()
            || !v8::Function::New(ctx, child, v8::External::New(vm, this, tag),
                    1, v8::ConstructorBehavior::kThrow).ToLocal(&send)) return false;
        Value fields[] = {send, w.url.Get(vm), w.name.Get(vm), w.origin.Get(vm), v8::Number::New(vm, now)};
        if (!factory.As<v8::Function>()->Call(ctx, v8::Undefined(vm), 5, fields).ToLocal(&fn)
            || !fn->IsFunction()) return false;
        w.tick.Reset(vm, fn.As<v8::Function>());
        auto source = w.source.Get(vm);
        w.source.Reset();
        w.url.Reset();
        w.name.Reset();
        w.origin.Reset();
        return v8::Script::Compile(ctx, source).ToLocal(&script) && !script->Run(ctx).IsEmpty();
    }
    bool turn(Worker &w, double now) {
        v8::HandleScope handles(vm);
        v8::TryCatch caught(vm);
        const bool first = w.context.IsEmpty();
        if (first) {
            w.queue = v8::MicrotaskQueue::New(vm, v8::MicrotasksPolicy::kExplicit);
            auto realm = v8::Context::New(vm, nullptr, {}, {}, {}, w.queue.Get());
            if (realm.IsEmpty()) return false;
            w.context.Reset(vm, realm);
        }
        auto ctx = w.context.Get(vm);
        v8::Context::Scope current(ctx);
        Value event = v8::Undefined(vm);
        Value args[] = {v8::Integer::New(vm, 0), v8::Number::New(vm, now), event};
        if (first) {
            if (!start(w, ctx, now)) return false;
        } else {
            // Alternate a due timer with incoming work so a full inbox
            // cannot indefinitely delay a timeout or an interval.
            const bool due = w.due >= 0 && w.due <= now;
            const bool incoming = !w.input.empty() && (!due || !w.previous_message);
            w.previous_message = incoming;
            if (incoming && !w.input.take(vm, ctx, event)) return false;
            args[0] = v8::Integer::New(vm, incoming ? 1 : 2);
            args[2] = event;
            if (w.tick.Get(vm)->Call(ctx, v8::Undefined(vm), 3, args).IsEmpty()) return false;
        }
        if (!w.closed) w.queue->PerformCheckpoint(vm);
        if (caught.HasCaught() || vm->IsExecutionTerminating()) return false;
        if (w.closed) return true;
        args[0] = v8::Integer::New(vm, 0);
        Value delay;
        if (!w.tick.Get(vm)->Call(ctx, v8::Undefined(vm), 2, args).ToLocal(&delay)
            || !delay->IsNumber()) return false;
        const double ms = delay.As<v8::Number>()->Value();
        if (!std::isfinite(ms) || ms < -1) return false;
        w.due = ms < 0 ? -1 : now + ms;
        return true;
    }
    void pump(Args args, U32 id, double now) {
        auto *w = find(id);
        if (!w || !std::isfinite(now)) return invalid(args);
        if (w->output.empty() && !w->closed && !turn(*w, now)) {
            if (vm->IsExecutionTerminating()) return;
            w->failure = w->closed = true;
        }
        Value payload = v8::Undefined(vm);
        int kind = 0;
        if (!w->output.empty()) {
            if (!w->output.take(vm, page, payload)) return invalid(args);
            kind = 1;
        } else if (w->failure) {
            kind = 2;
            w->failure = false;
        }
        const bool drained = w->closed && !w->failure && w->output.empty();
        // Draining an earlier reply must not restart an existing timer.
        double delay = w->due < 0 ? -1 : std::max(0., w->due - now);
        if (!w->output.empty() || w->failure || !w->input.empty()) delay = 0;
        Value fields[] = {v8::Integer::New(vm, kind), payload, v8::Number::New(vm, delay),
                          v8::Boolean::New(vm, drained)};
        args.GetReturnValue().Set(v8::Array::New(vm, fields, 4));
        if (drained) remove(id);
    }
    static void call(Args args) {
        auto &pool = owner(args);
        if (pool.vm->GetCurrentContext() != pool.page || !args[0]->IsUint32()) return invalid(args);
        U32 op = args[0].As<v8::Uint32>()->Value();
        if (!op) {
            args.GetReturnValue().Set(pool.create(args));
            return;
        }
        if (!args[1]->IsUint32()) return invalid(args);
        U32 id = args[1].As<v8::Uint32>()->Value();
        if (op == 1) {
            auto result = pool.post(id, args[2], args[3]);
            if (result) args.GetReturnValue().Set(result);
        } else if (op == 2 && args[2]->IsNumber()) {
            pool.pump(args, id, args[2].As<v8::Number>()->Value());
        } else if (op == 3) {
            pool.remove(id);
        } else invalid(args);
    }
public:
    DedicatedWorkers(v8::Isolate *vm, Context page) : vm(vm), page(page) {}
    ~DedicatedWorkers() {
        for (auto &slot : slots) if (slot) slot->release(vm);
    }
    bool bind() {
        v8::Local<v8::Function> native;
        auto key = v8::String::NewFromUtf8Literal(vm, "__orbitaDedicated");
        return v8::Function::New(page, call, v8::External::New(vm, this, tag),
                   0, v8::ConstructorBehavior::kThrow).ToLocal(&native)
            && page->Global()->DefineOwnProperty(page, key, native,
                v8::PropertyAttribute(v8::ReadOnly | v8::DontEnum)).FromMaybe(false);
    }
};
} // namespace orbita

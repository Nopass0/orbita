// Bounded structured-clone mailboxes for classic page workers. No
// object, function, promise or backing store crosses a context boundary.
#pragma once
#include "v8-values.h"

namespace orbita {
class WorkerMessage final : public v8::ValueSerializer::Delegate {
    static constexpr size_t max_bytes = 256u << 10;
    v8::Isolate *vm;
    bool excess = false, bad = false;
public:
    explicit WorkerMessage(v8::Isolate *vm) : vm(vm) {}
    void ThrowDataCloneError(Text) override {
        bad = true;
        vm->ThrowException(v8::Exception::TypeError(
            v8::String::NewFromUtf8Literal(vm, "Uncloneable message")));
    }
    void *ReallocateBufferMemory(void *p, size_t size, size_t *actual) override {
        if (size > max_bytes) {
            excess = true;
            return nullptr;
        }
        void *result = std::realloc(p, size);
        if (result) *actual = size;
        return result;
    }
    void FreeBufferMemory(void *p) override { std::free(p); }
    int encode(Context context, Value value, Bytes &data) {
        v8::TryCatch caught(vm);
        v8::ValueSerializer writer(vm, this);
        writer.WriteHeader();
        if (!writer.WriteValue(context, value).FromMaybe(false)) {
            if (caught.HasTerminated() || (!bad && !excess && caught.HasCaught())) {
                caught.ReThrow(); // preserve getter exceptions in their own context
                return 0;
            }
            return excess ? -2 : -1;
        }
        auto [p, length] = writer.Release();
        if (p && length && length <= max_bytes) data.assign(p, p + length);
        std::free(p);
        return data.empty() ? -2 : 1;
    }
};

// Save local handles only across the synchronous clone. No handle or
// original prototype reaches the other realm. Check again after getters
// and after queue admission, before detaching any sender buffer.
class WorkerTransfers {
    using Buffer = v8::Local<v8::ArrayBuffer>;
    Buffer buffers[32];
    U32 count = 0;
    static bool valid(Buffer b) {
        return b->IsDetachable() && !b->WasDetached() && !b->IsImmutable()
            && !b->IsResizableByUserJavaScript();
    }
public:
    int read(Context ctx, Value transfer) {
        if (transfer->IsUndefined()) return 1;
        if (!transfer->IsArray()) return -1;
        auto list = transfer.As<v8::Array>();
        if (list->Length() > 32) return -2;
        count = list->Length();
        for (U32 i = 0; i < count; ++i) {
            Value v;
            if (!list->Get(ctx, i).ToLocal(&v)) return 0;
            if (!v->IsArrayBuffer()) return -1;
            auto b = v.As<v8::ArrayBuffer>();
            if (!valid(b)) return -1;
            for (U32 j = 0; j < i; ++j) if (buffers[j] == b) return -1;
            buffers[i] = b;
        }
        return 1;
    }
    bool commit() {
        for (U32 i = 0; i < count; ++i) if (!valid(buffers[i])) return false;
        // The browser never issues buffer detach keys to the page. There
        // are no JS calls between this validation and the final detach.
        for (U32 i = 0; i < count; ++i)
            if (!buffers[i]->Detach({}).FromMaybe(false)) return false;
        return true;
    }
};

class WorkerMailbox {
    std::vector<Bytes> pending;
    size_t used = 0;
public:
    bool empty() const { return pending.empty(); }
    bool full() const { return pending.size() >= 16 || used >= (1u << 20); }
    int push(Bytes bytes, WorkerTransfers &transfer) {
        if (full() || bytes.size() > (1u << 20) - used) return -2;
        if (!transfer.commit()) return -1;
        used += bytes.size();
        pending.push_back(std::move(bytes));
        return 1;
    }
    bool take(v8::Isolate *vm, Context ctx, Value &value) {
        if (empty()) return false;
        Bytes data = std::move(pending.front());
        pending.erase(pending.begin());
        used -= data.size();
        v8::ValueDeserializer reader(vm, data.data(), data.size());
        return reader.ReadHeader(ctx).FromMaybe(false) && reader.ReadValue(ctx).ToLocal(&value);
    }
};
} // namespace orbita

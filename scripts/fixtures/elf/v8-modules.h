// ECMAScript module graph owned by one document. The application cannot
// read a file, choose HTTP headers or access the network. The browser
// owns the import map, resource policy, redirects and anonymous CORS.
#pragma once
#include "v8-inspector-local.h"

namespace orbita {
// Negotiation for older read-only boot disks. This marker grants no rights.
__attribute__((used,retain,aligned(16)))
static const char module_protocol[] = "OBV1:ES-MODULES1";

class Modules {
    using Module = v8::Local<v8::Module>;
    using Maybe = v8::MaybeLocal<v8::Module>;
    using Promise = v8::Local<v8::Promise>;
    using Attributes = v8::Local<v8::FixedArray>;
    struct Entry {
        // Only external modules are addressable. Multiple inline scripts
        // share the document URL but must each execute exactly once.
        bool external;
        v8::Global<v8::String> key, url;
        v8::Global<v8::Module> mod;
        v8::Global<v8::Promise> result;
    };
    static constexpr size_t kEntries = 128;
    v8::Isolate *vm;
    Context ctx;
    Channel &link;
    std::vector<Entry> entries;

    static Modules &get(Context) {
        return *static_cast<Modules *>(v8::Isolate::GetCurrent()->GetData(1));
    }
    Maybe deny(bool specifier = false) {
        vm->ThrowException(v8::Exception::TypeError(specifier
            ? v8::String::NewFromUtf8Literal(vm, "Unsupported module specifier")
            : v8::String::NewFromUtf8Literal(vm, "Module unavailable")));
        return {};
    }
    Entry *entry(Module mod) {
        for (auto &row : entries)
            if (row.mod.Get(vm) == mod) return &row;
        return nullptr;
    }
    bool cached(Text name, Module &mod) {
        for (auto &row : entries) {
            if (row.external && row.key.Get(vm)->StrictEquals(name)) {
                mod = row.mod.Get(vm);
                return true;
            }
        }
        return false;
    }
    Maybe compile(Text code, Text name, Text final_url, bool external) {
        // Store the module before instantiation so a cyclic import gets
        // the same V8 record and its live bindings.
        if (entries.size() >= kEntries) return deny();
        v8::ScriptOrigin origin(final_url, 0, 0, false, -1, {}, false, false, true);
        v8::ScriptCompiler::Source source(code, origin);
        Module mod;
        if (!v8::ScriptCompiler::CompileModule(vm, &source).ToLocal(&mod)) return {};
        entries.push_back({external, v8::Global<v8::String>(vm, name),
            v8::Global<v8::String>(vm, final_url), v8::Global<v8::Module>(vm, mod), {}});
        return mod;
    }
    // import.meta.resolve uses the same browser policy as an import,
    // but stops before looking up or fetching the module.
    bool normalize(Text base, Text specifier, Text &key) {
        Bytes args, normalized;
        append(args, 0);
        if (!utf8(vm, specifier, 2048, args)) return false;
        const auto n = U32(args.size() - 4);
        for (unsigned i = 0; i != 4; ++i) args[i] = Byte(n >> (8 * i));
        return utf8(vm, base, 2048, args)
            && link.call(kResolve, args, normalized) && !normalized.empty()
            && normalized.size() <= 2048 && text(vm, normalized.data(), normalized.size(), key);
    }
    Maybe dependency(Text base, Text specifier, Attributes attributes) {
        if (attributes->Length()) return deny();
        Text key;
        if (!normalize(base, specifier, key)) return deny(true);
        Module existing;
        if (cached(key, existing)) return existing;
        // An empty fetch consumes the last resolved address. A response
        // includes the final URL for relative imports after redirection.
        Bytes result;
        if (!link.call(kLoad, {}, result) || result.size() < 4) return deny();
        const auto length = number(result.data());
        Text url, source;
        if (!length || length > 2048 || length > result.size() - 4
            || result.size() - 4 - length > kBody
            || !text(vm, result.data() + 4, length, url)
            || !text(vm, result.data() + 4 + length, result.size() - 4 - length, source))
            return deny();
        return compile(source, key, url, true);
    }
    static Maybe resolve(Context ctx, Text specifier, Attributes attributes, Module referrer) {
        auto &self = get(ctx);
        auto *row = self.entry(referrer);
        if (!row) return self.deny();
        return self.dependency(row->url.Get(self.vm), specifier, attributes);
    }
    static void meta_resolve(Args args) {
        auto ctx = args.GetIsolate()->GetCurrentContext();
        auto &self = get(ctx);
        Text specifier, key;
        if (args.Length() && !args[0]->ToString(ctx).ToLocal(&specifier)) return;
        if (!args.Length() || !self.normalize(args.Data().As<v8::String>(), specifier, key)) {
            self.deny(true);
            return;
        }
        args.GetReturnValue().Set(key);
    }
    static void meta(Context ctx, Module mod, v8::Local<v8::Object> meta) {
        auto &self = get(ctx);
        if (auto *row = self.entry(mod)) {
            // Capture the final URL even if the resolver is detached or
            // import.meta.url is later overwritten by the page.
            const auto url = row->url.Get(self.vm);
            const auto key = v8::String::NewFromUtf8Literal(self.vm, "resolve");
            v8::Local<v8::Function> fn;
            if (!v8::Function::New(ctx, meta_resolve, url, 1, v8::ConstructorBehavior::kThrow)
                    .ToLocal(&fn)) return;
            fn->SetName(key);
            if (!meta->CreateDataProperty(ctx, v8::String::NewFromUtf8Literal(self.vm, "url"), url)
                    .FromMaybe(false) || !meta->CreateDataProperty(ctx, key, fn).FromMaybe(false))
                self.deny();
        } else {
            self.deny();
        }
    }
    bool start(Module mod, Promise &result, Inspector *inspector = nullptr, unsigned ordinal = 0) {
        auto *row = entry(mod);
        if (!row) return false;
        if (!row->result.IsEmpty()) {
            result = row->result.Get(vm);
            return true;
        }
        if (mod->GetStatus() == v8::Module::kUninstantiated
            && !mod->InstantiateModule(ctx, resolve).FromMaybe(false)) return false;
        if (mod->GetStatus() == v8::Module::kErrored) {
            vm->ThrowException(mod->GetException());
            return false;
        }
        if (mod->GetStatus() != v8::Module::kInstantiated &&
            mod->GetStatus() != v8::Module::kEvaluated) return false;
        if (inspector && ordinal && !inspector->bind(ordinal, mod->ScriptId())) return false;
        Value evaluated;
        if (!mod->Evaluate(ctx).ToLocal(&evaluated) || !evaluated->IsPromise()) return false;
        result = evaluated.As<v8::Promise>();
        // Instantiation or evaluation may have appended other entries.
        entry(mod)->result.Reset(vm, result);
        return true;
    }
    static void namespace_value(Args args) { args.GetReturnValue().Set(args.Data()); }
    static v8::MaybeLocal<v8::Promise> dynamic(Context ctx, v8::Local<v8::Data>,
                                              Value resource, Text specifier, Attributes attributes) {
        auto &self = get(ctx);
        auto *vm = self.vm;
        Value reason;
        {
            v8::TryCatch caught(vm);
            Module mod;
            Promise result;
            // Only the document owns the resource channel. A dedicated
            // context must never import through the page's module graph.
            if (ctx == self.ctx && resource->IsString()
                && self.dependency(resource.As<v8::String>(), specifier, attributes).ToLocal(&mod)
                && self.start(mod, result)) {
                v8::Local<v8::Function> done;
                if (v8::Function::New(ctx, namespace_value, mod->GetModuleNamespace()).ToLocal(&done)) {
                    Promise chain;
                    if (result->Then(ctx, done).ToLocal(&chain)) return chain;
                }
            }
            if (!caught.CanContinue() || caught.HasTerminated()) return {};
            if (caught.HasCaught()) reason = caught.Exception();
        }
        // A refused dynamic import rejects its own promise. It must not
        // discard earlier handlers or retry the document in another VM.
        if (reason.IsEmpty()) reason = v8::Exception::TypeError(
            v8::String::NewFromUtf8Literal(vm, "Import refused"));
        v8::Local<v8::Promise::Resolver> refused;
        if (!v8::Promise::Resolver::New(ctx).ToLocal(&refused)
            || !refused->Reject(ctx, reason).FromMaybe(false)) return {};
        return refused->GetPromise();
    }
public:
    Modules(v8::Isolate *vm, Context ctx, Channel &link) : vm(vm), ctx(ctx), link(link) {
        vm->SetData(1, this);
        vm->SetHostInitializeImportMetaObjectCallback(meta);
        vm->SetHostImportModuleDynamicallyCallback(dynamic);
    }
    ~Modules() { vm->SetData(1, nullptr); }
    bool evaluate(Text source, Text name, bool is_inline, Inspector &inspector, unsigned ordinal,
                  Promise &result) {
        Module mod;
        if ((is_inline || !cached(name, mod))
            && !compile(source, name, name, !is_inline).ToLocal(&mod)) return false;
        if (!start(mod, result, &inspector, ordinal)) return false;
        result->MarkAsHandled();
        vm->PerformMicrotaskCheckpoint();
        return result->State() != v8::Promise::kRejected;
    }
};
} // namespace orbita

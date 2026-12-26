/* Browser-owned QuickJS. Source modules can only come through the bounded
 * browser resolver during a web turn. No JS std/os library or native loader. */
#include "quickjs.h"
#include "browser-init.h"
#include <stdlib.h>
#include <string.h>
#include "../../../crates/orbita-js/engine/web_random.h"

/* Each realm has a fixed independent memory budget. Segregated free lists
 * and immediate coalescing keep short-lived JS allocations local. */
typedef struct Block {
    uint32_t size, prev_size, available, reserved;
} Block;
typedef struct Links { Block *next, *prev; } Links;
typedef struct Arena {
    uint8_t *end;
    Block *lists[32];
    int exhausted;
} Arena;

static int bucket(uint32_t size) { return 31 - __builtin_clz(size); }
static Links *links(Block *block) { return (Links *)(block + 1); }

static Block *following(Arena *arena, Block *block) {
    uint8_t *at = (uint8_t *)block + block->size;
    return at < arena->end ? (Block *)at : NULL;
}

static void unlink_free(Arena *a, Block *b) {
    Links list = *links(b);
    if (list.prev) links(list.prev)->next = list.next;
    else a->lists[bucket(b->size)] = list.next;
    if (list.next) links(list.next)->prev = list.prev;
    b->available = 0;
}

static void link_free(Arena *a, Block *b) {
    int slot = bucket(b->size);
    Block *head = a->lists[slot];
    *links(b) = (Links){ head, NULL };
    if (head) links(head)->prev = b;
    a->lists[slot] = b;
    b->available = 1;
    Block *after = following(a, b);
    if (after) after->prev_size = b->size;
}

static void *take_memory(JSMallocState *s, size_t bytes) {
    Arena *a = s->opaque;
    if (!bytes || bytes > UINT32_MAX - 32) return NULL;
    uint32_t total = (uint32_t)((bytes + sizeof(Block) + 15) & ~(size_t)15);
    for (int i = bucket(total); i < 32; ++i) {
        Block *b = a->lists[i];
        while (b && b->size < total) b = links(b)->next;
        if (!b) continue;
        unlink_free(a, b);
        if (b->size - total >= sizeof(Block) + sizeof(Links)) {
            Block *rest = (Block *)((uint8_t *)b + total);
            *rest = (Block){ .size = b->size - total, .prev_size = total };
            b->size = total;
            link_free(a, rest);
        }
        s->malloc_size += b->size;
        s->malloc_count++;
        return b + 1;
    }
    a->exhausted = 1;
    return NULL;
}

static void release_memory(JSMallocState *s, void *ptr) {
    if (!ptr) return;
    Arena *a = s->opaque;
    Block *b = (Block *)ptr - 1;
    s->malloc_size -= b->size;
    s->malloc_count--;
    Block *after = following(a, b);
    if (after && after->available) {
        unlink_free(a, after);
        b->size += after->size;
    }
    if (b->prev_size) {
        Block *before = (Block *)((uint8_t *)b - b->prev_size);
        if (before->available) {
            unlink_free(a, before);
            before->size += b->size;
            b = before;
        }
    }
    link_free(a, b);
}

static size_t capacity(const void *ptr) {
    return ptr ? ((const Block *)ptr)[-1].size - sizeof(Block) : 0;
}

static void *resize_memory(JSMallocState *s, void *ptr, size_t size) {
    if (!size) { release_memory(s, ptr); return NULL; }
    if (!ptr) return take_memory(s, size);
    size_t old = capacity(ptr);
    if (old >= size) return ptr;
    void *next = take_memory(s, size);
    if (!next) return NULL;
    memcpy(next, ptr, old);
    release_memory(s, ptr);
    return next;
}

typedef int (*Expired)(void *, int);
typedef struct Budget {
    Expired expired;
    void *deadline;
    unsigned checks;
    int stopped;
} Budget;

static int interrupt(JSRuntime *rt, void *opaque) {
    (void)rt;
    Budget *budget = opaque;
    if (budget->stopped || !budget->checks-- || budget->expired(budget->deadline, 0))
        budget->stopped = 1;
    return budget->stopped;
}

typedef struct Realm {
    Arena arena;
    JSRuntime *rt;
    JSContext *ctx;
    Block *mem;
    int web, initialized;
} Realm;

void orbita_js_close(Realm *realm) {
    if (realm->rt) {
        JS_UpdateStackTop(realm->rt);
        if (realm->ctx) JS_FreeContext(realm->ctx);
        JS_FreeRuntime(realm->rt);
    }
    free(realm->mem);
    free(realm);
}

Realm *orbita_js_open(size_t heap, uint64_t seed) {
    if (heap < 3u * 1024 * 1024 || heap > 24u * 1024 * 1024 || heap % 16) return NULL;
    Realm *realm = malloc(sizeof(*realm));
    if (!realm) return NULL;
    *realm = (Realm){0};
    Block *mem = malloc(heap);
    if (!mem) { free(realm); return NULL; }
    realm->mem = mem;
    realm->arena.end = (uint8_t *)mem + heap;
    *mem = (Block){ .size = heap };
    link_free(&realm->arena, mem);
    const JSMallocFunctions allocator = {
        take_memory, release_memory, resize_memory, capacity
    };
    JSRuntime *rt = realm->rt = JS_NewRuntime2(&allocator, &realm->arena);
    if (!rt) { orbita_js_close(realm); return NULL; }
    JS_SetMemoryLimit(rt, heap);
    JS_SetMaxStackSize(rt, 192 * 1024);
    realm->ctx = JS_NewContextWithSeed(rt, seed);
    if (!realm->ctx) { orbita_js_close(realm); return NULL; }
    return realm;
}

/* Pointers are valid only for one synchronous evaluation. Copy resolver
 * results before re-entering JavaScript or invoking the resolver again. */
typedef struct Script {
    const char *code;
    const char *name;
    uint8_t kind; /* Mode in engine.rs. Only the host can select an action. */
} Script;
typedef const char *(*Resolve)(void *, const char *, const char *);
typedef struct Modules {
    Resolve resolve;
    void *host;
    unsigned depth;
} Modules;

/* Pure web parsing helpers shared with CSS and URL navigation. No callbacks
 * can start a network request, reenter JS or retain a pointer after a turn. */
typedef struct Parser {
    Resolve parse;
    void *host;
    WebRandom random;
    size_t remaining;
} Parser;

static JSValue web_random(JSContext *ctx, JSValueConst self, int argc, JSValueConst *argv) {
    (void)self;
    Parser *p = JS_GetContextOpaque(ctx);
    if (!p) return JS_NewInt32(ctx, 2);
    return fill_random_view(ctx, argc, argv, &p->remaining, p->random, p->host);
}

/* Drop only the sender's in-realm data after a successful structured copy.
 * There are no external ArrayBuffers or shared memory in document realms. */
static JSValue web_detach(JSContext *ctx, JSValueConst self, int argc, JSValueConst *argv) {
    (void)self;
    if (argc) JS_DetachArrayBuffer(ctx, argv[0]);
    return JS_UNDEFINED;
}

static JSValue web_parse(JSContext *ctx, JSValueConst self, int argc, JSValueConst *argv) {
    (void)self;
    Parser *parser = JS_GetContextOpaque(ctx);
    if (!parser || argc != 2 || !JS_IsString(argv[0]) || !JS_IsString(argv[1]))
        return JS_NULL;
    size_t head_len, body_len;
    const char *head = JS_ToCStringLen(ctx, &head_len, argv[0]);
    if (!head) return JS_EXCEPTION;
    const char *body = JS_ToCStringLen(ctx, &body_len, argv[1]);
    JSValue result = body ? JS_NULL : JS_EXCEPTION;
    /* Only the in-memory PNG encoder accepts the base64 representation of
       up to 65536 RGBA pixels. URL, entity and CSS limits stay unchanged. */
    size_t max_body = head_len >= 7 && !memcmp(head, "canvas\n", 7)
        ? 4 * ((4 * 65536 + 2) / 3) : 4096;
    if (body && head_len <= 4120 && body_len <= max_body &&
        head_len == strlen(head) && body_len == strlen(body)) {
        const char *value = parser->parse(parser->host, head, body);
        if (value) result = JS_NewString(ctx, value);
    }
    if (body) JS_FreeCString(ctx, body);
    JS_FreeCString(ctx, head);
    return result;
}

static char *normalize(JSContext *ctx, const char *base, const char *name, void *opaque) {
    Modules *modules = opaque;
    const char *resolved = modules->resolve(modules->host, base, name);
    if (resolved) return js_strdup(ctx, resolved);
    JS_ThrowReferenceError(ctx, "Unsupported module specifier");
    return NULL;
}

static JSValue compile_module(JSContext *ctx, const char *code, const char *name) {
    JSValue fn = JS_Eval(ctx, code, strlen(code), name,
                         JS_EVAL_TYPE_MODULE | JS_EVAL_FLAG_COMPILE_ONLY);
    if (JS_IsException(fn)) return fn;
    JSValue meta = JS_GetImportMeta(ctx, JS_VALUE_GET_PTR(fn));
    if (JS_IsException(meta) ||
        JS_SetPropertyStr(ctx, meta, "url", JS_NewString(ctx, name)) < 0) {
        JS_FreeValue(ctx, meta);
        JS_FreeValue(ctx, fn);
        return JS_EXCEPTION;
    }
    JS_FreeValue(ctx, meta);
    return fn;
}

static JSModuleDef *load_module(JSContext *ctx, const char *name, void *opaque) {
    Modules *modules = opaque;
    if (modules->depth >= 12) {
        JS_ThrowRangeError(ctx, "Module nesting limit");
        return NULL;
    }
    const char *source = modules->resolve(modules->host, NULL, name);
    if (!source) {
        JS_ThrowReferenceError(ctx, "Module unavailable");
        return NULL;
    }
    char *copy = js_strdup(ctx, source);
    if (!copy) return NULL;
    ++modules->depth;
    JSValue fn = compile_module(ctx, copy, name);
    --modules->depth;
    js_free(ctx, copy);
    if (JS_IsException(fn)) return NULL;
    JSModuleDef *module = JS_VALUE_GET_PTR(fn);
    /* QuickJS holds its own reference in the module graph. */
    JS_FreeValue(ctx, fn);
    return module;
}

/* A page-script exception is observable, but the next script still runs.
 * Never recover after a watchdog interrupt or a failed bootstrap/host turn. */
static int report(JSContext *ctx, JSValue error, const char *name, Budget *budget) {
    if (budget->stopped) { JS_FreeValue(ctx, error); return -1; }
    JSValue global = JS_GetGlobalObject(ctx);
    JSValue reporter = JS_GetPropertyStr(ctx, global, "__reportError");
    JSValue args[2] = {error, JS_NewString(ctx, name)};
    JSValue result = JS_EXCEPTION;
    if (JS_IsFunction(ctx, reporter) && !JS_IsException(args[1]))
        result = JS_Call(ctx, reporter, global, 2, args);
    int ok = !JS_IsException(result) && !budget->stopped;
    JS_FreeValue(ctx, result);
    JS_FreeValue(ctx, args[0]);
    JS_FreeValue(ctx, args[1]);
    JS_FreeValue(ctx, reporter);
    JS_FreeValue(ctx, global);
    return ok ? 0 : -1;
}

/* An entire web turn, including every callback, shares a single job budget. */
static int checkpoint(JSRuntime *rt, Budget *budget, unsigned *jobs, size_t *result) {
    while (JS_IsJobPending(rt)) {
        JSContext *owner = NULL;
        if (!*jobs) {
            *result = SIZE_MAX - 3;
            return -1;
        }
        --*jobs;
        if (interrupt(rt, budget) || JS_ExecutePendingJob(rt, &owner) < 0) return -1;
    }
    return 0;
}

/* The sole bytecode entry point has no variable input. Page scripts and
 * modules always enter QuickJS through its ordinary source parser. */
static int install_browser(JSContext *ctx) {
#ifdef ORBITA_PRECOMPILED
    JSValue program = JS_ReadObject(ctx, browser_init, sizeof browser_init - 1,
                                    JS_READ_OBJ_BYTECODE);
    if (JS_IsException(program)) return -1;
    JSValue value = JS_EvalFunction(ctx, program);
#else
    JSRuntime *rt = JS_GetRuntime(ctx);
    int strip = JS_GetStripInfo(rt);
    JS_SetStripInfo(rt, JS_STRIP_DEBUG);
    JSValue value = JS_Eval(ctx, (const char *)browser_init, sizeof browser_init - 1,
                            "orbita:runtime", JS_EVAL_TYPE_GLOBAL);
    JS_SetStripInfo(rt, strip);
#endif
    if (JS_IsException(value)) return -1;
    JS_FreeValue(ctx, value);
    return 0;
}

/* Scripts are NUL-terminated UTF-8. The final expression follows pending
 * promise jobs. No object or pointer to the Rust host escapes this call. */
size_t orbita_js_eval(Realm *realm, const Script *scripts, size_t count,
                      uint8_t *out, size_t limit, Expired expired, void *host, Resolve resolve, Resolve parse,
                      WebRandom random) {
    Budget budget = { expired, host, 12000, 0 };
    Modules modules = { resolve, host, 0 };
    JSRuntime *rt = realm->rt;
    JSContext *ctx = realm->ctx;
    size_t result = SIZE_MAX;
    realm->arena.exhausted = 0;
    JS_UpdateStackTop(rt);
    JS_SetInterruptHandler(rt, interrupt, &budget);
    if (resolve) JS_SetModuleLoaderFunc(rt, normalize, load_module, &modules);
    Parser parser = { parse, host, random, WEB_RANDOM_BUDGET };
    if (parse) {
        JS_SetContextOpaque(ctx, &parser);
        if (!realm->web) {
            JSValue global = JS_GetGlobalObject(ctx);
            JSValue fn = JS_NewCFunction(ctx, web_parse, "__parseWeb", 2);
            int ok = !JS_IsException(fn) &&
                JS_SetPropertyStr(ctx, global, "__parseWeb", fn) >= 0;
            if (ok) {
                fn = JS_NewCFunction(ctx, web_detach, "__detachBuffer", 1);
                ok = !JS_IsException(fn) &&
                    JS_SetPropertyStr(ctx, global, "__detachBuffer", fn) >= 0;
            }
            if (ok) {
                fn = JS_NewCFunction(ctx, web_random, "__orbitaRandom", 1);
                ok = !JS_IsException(fn) &&
                    JS_SetPropertyStr(ctx, global, "__orbitaRandom", fn) >= 0;
            }
            JS_FreeValue(ctx, global);
            if (!ok) goto done;
            realm->web = 1;
        }
    }
    unsigned jobs = 256;
    for (size_t i = 0; i < count; i++) {
        if (interrupt(rt, &budget)) goto done;
        const Script *script = &scripts[i];
        if (script->kind == 5) {
            /* Only the host that constructs the batch can begin page time.
             * Instruction and microtask counters span both phases. */
            if (!resolve || !parse || i == count - 1 || realm->initialized) goto done;
            realm->initialized = 1;
            if (install_browser(ctx) < 0 || checkpoint(rt, &budget, &jobs, &result) < 0)
                goto done;
            if (expired(host, 1)) {
                budget.stopped = 1;
                goto done;
            }
            continue;
        }
        if (script->kind == 3) {
            if (!resolve || i == count - 1) goto done;
            JSValue text = JS_NewStringLen(ctx, script->code, strlen(script->code));
            if (JS_IsException(text)) goto done;
            JSValue global = JS_GetGlobalObject(ctx);
            int ok = JS_SetPropertyStr(ctx, global, "__html", text) >= 0;
            JS_FreeValue(ctx, global);
            if (!ok) goto done;
            continue;
        }
        if (script->kind == 4) {
            if (!resolve || i == count - 1) goto done;
            JSValue global = JS_GetGlobalObject(ctx);
            JSValue fn = JS_GetPropertyStr(ctx, global, script->code);
            JS_FreeValue(ctx, global);
            if (JS_IsException(fn)) goto done;
            /* Do not call back into QuickJS from a nested native function.
             * Finish each task, then drain all reactions, including promises
             * scheduled by other reactions, before starting the next one. */
            int more = 1;
            for (unsigned n = 0; more && n < 98; ++n) {
                if (interrupt(rt, &budget)) { more = -1; break; }
                JSValue step = JS_Call(ctx, fn, JS_UNDEFINED, 0, NULL);
                more = JS_IsException(step) ? -1 : JS_ToBool(ctx, step);
                JS_FreeValue(ctx, step);
                if (more < 0 || checkpoint(rt, &budget, &jobs, &result) < 0) {
                    more = -1;
                    break;
                }
            }
            JS_FreeValue(ctx, fn);
            if (more < 0) goto done;
            continue;
        }
        JSValue value;
        if (script->kind == 2) {
            value = compile_module(ctx, script->code, script->name);
            if (!JS_IsException(value)) value = JS_EvalFunction(ctx, value);
        } else {
            value = JS_Eval(ctx, script->code, strlen(script->code),
                            script->name, JS_EVAL_TYPE_GLOBAL);
        }
        if (JS_IsException(value)) {
            if (!script->kind || report(ctx, JS_GetException(ctx), script->name, &budget) < 0)
                goto done;
            value = JS_UNDEFINED;
        }
        if (i == count - 1) {
            size_t len;
            const char *text = JS_ToCStringLen(ctx, &len, value);
            if (text) {
                if (len <= limit && !interrupt(rt, &budget)) {
                    memcpy(out, text, len);
                    result = len;
                } else if (len > limit) result = SIZE_MAX - 4;
                JS_FreeCString(ctx, text);
            }
        } else {
            if (checkpoint(rt, &budget, &jobs, &result) < 0) {
                JS_FreeValue(ctx, value);
                goto done;
            }
            if (script->kind == 2 && JS_IsObject(value) &&
                JS_PromiseState(ctx, value) == JS_PROMISE_REJECTED &&
                report(ctx, JS_PromiseResult(ctx, value), script->name, &budget) < 0) {
                JS_FreeValue(ctx, value);
                goto done;
            }
        }
        JS_FreeValue(ctx, value);
    }
done:
    JS_SetContextOpaque(ctx, NULL);
    JS_SetModuleLoaderFunc(rt, NULL, NULL, NULL);
    JS_SetInterruptHandler(rt, NULL, NULL);
    /* Only expose the category. No source, pending exceptions or Web
       objects are read after interruption or an allocation failure. */
    if (budget.stopped) return SIZE_MAX - 1;
    if (result == SIZE_MAX && realm->arena.exhausted) return SIZE_MAX - 2;
    return result;
}

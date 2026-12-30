// The only data crossing the boundary is UTF-8 in private linear memory.
// The optional module callback yields to the tab for a web resource.
// No file APIs, process bindings or quickjs-libc.
#include "quickjs.h"
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "encoding.c"
#include "web_random.h"

#define EXPORT(name) __attribute__((export_name(#name)))
static const uint8_t bootstrap[] = {
#include "browser.inc"
};
#define CAPACITY (512u * 1024u)
#define BUNDLE_LIMIT (2u * 1024u * 1024u)
#define COMPILE_BUNDLE 6
#define EXECUTE_BUNDLE 7
#define BUNDLE_READY 2
static char message[CAPACITY + 1];

// Native DOM staging sends [9, start, shapes, strings, records]. Only
// records is an integer vector with four entries for each of <=1024 nodes.
// Keep the transport, ordinary JS Array semantics and QuickJS's full JSON
// handling for keys, text, other event types and non-canonical numbers.
static JSValue parse_event(JSContext *ctx, char *input, size_t length) {
    if (length < 128 || memcmp(input, "[9,", 3) ||
        input[length-1] != ']' || input[length-2] != ']')
        goto ordinary;
    size_t at = length - 2;
    unsigned count = 1;
    while (at > 4 && input[at-1] != '[') {
        char ch = input[--at];
        if (ch == ',') {
            if (++count > 4096) goto ordinary;
        } else if (ch < '0' || ch > '9') {
            goto ordinary;
        }
    }
    if (at <= 4 || input[at-2] != ',' || (count & 3))
        goto ordinary;

    JSRuntime *rt = JS_GetRuntime(ctx);
    JSValue *items = js_malloc_rt(rt, count * sizeof(*items));
    if (!items) goto ordinary;
    size_t cursor = at;
    for (unsigned i = 0; i < count; i++) {
        unsigned value = 0;
        if (cursor >= length - 2 || input[cursor] == ',') goto fallback;
        do {
            value = value * 10 + (input[cursor++] - '0');
            if (value > 65535) goto fallback;
            if (input[cursor] == ',' || input[cursor] == ']') break;
            if (!value) goto fallback; // JSON forbids leading zeroes
        } while (1);
        items[i] = JS_NewInt32(ctx, (int32_t)value);
        cursor++;
    }

    // Parse the unchanged header with the normal JSON parser. Restore the
    // input even on errors. The temporary vector contains only immediates.
    input[at-2] = ']';
    input[at-1] = 0;
    JSValue packet = JS_ParseJSON(ctx, input, at-1, "event.json");
    input[at-2] = ',';
    input[at-1] = '[';
    if (JS_IsException(packet)) {
        js_free_rt(rt, items);
        return packet;
    }
    int64_t size;
    if (JS_GetLength(ctx, packet, &size) < 0) {
        JS_FreeValue(ctx, packet);
        js_free_rt(rt, items);
        return JS_EXCEPTION;
    }
    if (size != 4) {
        JS_FreeValue(ctx, packet);
        goto fallback;
    }
    JSValue records = JS_NewArrayFrom(ctx, (int)count, items);
    js_free_rt(rt, items);
    if (JS_IsException(records) ||
        JS_DefinePropertyValueUint32(ctx, packet, 4, records, JS_PROP_C_W_E) < 0) {
        JS_FreeValue(ctx, packet);
        return JS_EXCEPTION;
    }
    return packet;

fallback:
    js_free_rt(rt, items);
ordinary:
    return JS_ParseJSON(ctx, input, length, "event.json");
}

static JSRuntime *runtime;
static JSContext *context;
// This callback belongs to the browser bootstrap in this Wasm heap.
// Plain script-only realms never install or consult it.
static JSValue finish_script, browser_dispatch;
// Only the reactor creates this bytecode. It stays inside a single realm
// and cannot be used by the page as an input or output channel.
static JSValue compiled_script;
static int have_compiled;
static int have_browser;

static const char *result;
static size_t result_len;
#define URL_MAX_BYTES 2048
static char script_url[URL_MAX_BYTES + 1] = "page.js";

#define WEB(name) __attribute__((import_module("orbita"), import_name(#name)))
// Only the host can select a source by using the high bits of mode.
// Exact buffer identity excludes eval, dependencies and nested compilations.
const uint8_t *orbita_buffer;
uint32_t orbita_source;
WEB(should_pause) int debug_break(uint32_t source, uint32_t line);
WEB(point) void debug_point(uint32_t source, uint32_t line, const void *rows, uint32_t count);
int orbita_break(uint32_t source, uint32_t line) {
    return debug_break(source, line);
}
void orbita_point(uint32_t source, uint32_t line, const void *rows, uint32_t count) {
    debug_point(source, line, rows, count);
}

WEB(bundle) int read_bundle(char *dst, int length);
WEB(web_random) int secure_random(uint8_t *dst, size_t length);

static size_t random_budget;

static int request_random(void *unused, uint8_t *dst, size_t length) {
    (void)unused;
    return secure_random(dst, length);
}

static JSValue web_random(JSContext *ctx, JSValueConst self, int argc, JSValueConst *argv) {
    (void)self;
    return fill_random_view(ctx, argc, argv, &random_budget, request_random, NULL);
}

WEB(resolve) int resolve_module(const char *base, int base_len,
                              const char *name, int name_len,
                              char *dst, int capacity);
WEB(url) int resolve_url(const char *base, int base_len, const char *name,
                         int length, char *dst, int capacity);
WEB(request) int request_module(const char *name, int length);
WEB(receive) int receive_module(char *dst, int length,
                              char *url, int url_capacity);

// The browser bootstrap consumes this private function before page scripts
// can run. Positive IDs submit RGBA snapshots. The two conversion modes
// have separate quotas and never receive a network address or file handle.
WEB(canvas) int write_canvas(int key, int width, int height, const void *input,
                             int length, void *output, int capacity);
static JSValue canvas_frame(JSContext *ctx, JSValueConst self, int argc, JSValueConst *argv) {
    int32_t key, w, h;
    if (argc != 4 || JS_ToInt32(ctx, &key, argv[0]) ||
        JS_ToInt32(ctx, &w, argv[1]) || JS_ToInt32(ctx, &h, argv[2]))
        return JS_EXCEPTION;
    if (key == -1) {
        size_t len;
        const char *value = JS_ToCStringLen(ctx, &len, argv[3]);
        if (!value) return JS_EXCEPTION;
        uint8_t rgba[4];
        int n = len <= 128 ? write_canvas(-1, 0, 0, value, len, rgba, 4) : 0;
        JS_FreeCString(ctx, value);
        if (n != 4) return JS_NULL;
        char hex[8];
        const char *digits = "0123456789abcdef";
        for (int i = 0; i < 4; i++) {
            hex[2*i] = digits[rgba[i] >> 4];
            hex[2*i+1] = digits[rgba[i] & 15];
        }
        return JS_NewStringLen(ctx, hex, sizeof(hex));
    }
    size_t offset, bytes, step, length;
    JSValue buffer = JS_GetTypedArrayBuffer(ctx, argv[3], &offset, &bytes, &step);
    if (JS_IsException(buffer)) return buffer;
    uint8_t *src = JS_GetArrayBuffer(ctx, &length, buffer);
    if (!src || step != 1 || offset > length || bytes > length - offset) {
        JS_FreeValue(ctx, buffer);
        return src ? JS_NULL : JS_EXCEPTION;
    }
    const int capacity = key == 0 ? 180224 : 0;
    char *out = capacity ? js_malloc(ctx, capacity) : NULL;
    if (capacity && !out) {
        JS_FreeValue(ctx, buffer);
        return JS_EXCEPTION;
    }
    int n = write_canvas(key, w, h, src + offset, bytes, out, capacity);
    JS_FreeValue(ctx, buffer);
    if (!capacity) return JS_NewBool(ctx, n == 1);
    JSValue result = n > 0 && n <= capacity ? JS_NewStringLen(ctx, out, n) : JS_NULL;
    js_free(ctx, out);
    return result;
}

WEB(style) int style_test(const char *text, int length, int flags,
                          int width, int height, int density);

// Declarative CSS feature tests. The browser supplies a pure parser.
// A query cannot see platform state beyond the page's own viewport.
static JSValue probe_style(JSContext *ctx, JSValueConst self, int argc, JSValueConst *argv) {
    if (argc != 5 || !JS_IsString(argv[0])) return JS_FALSE;
    int args[4] = {0};
    for (int i = 0; i < 4; i++) {
        if (JS_ToInt32(ctx, args + i, argv[i+1])) return JS_EXCEPTION;
    }
    size_t len = 0;
    const char *text = JS_ToCStringLen(ctx, &len, argv[0]);
    if (!text) return JS_EXCEPTION;
    int answer = len <= 1024 && style_test(text, len, args[0], args[1], args[2], args[3]);
    JS_FreeCString(ctx, text);
    return JS_NewBool(ctx, answer);
}

// Match the host's UTF-8 byte quotas without running an interpreted JS
// loop for every code point. This helper never leaves private Wasm memory.
static JSValue string_bytes(JSContext *ctx, JSValueConst self, int argc, JSValueConst *argv) {
    if (argc != 1 || !JS_IsString(argv[0]))
        return JS_ThrowTypeError(ctx, "A string is required");
    size_t len = 0;
    const char *text = JS_ToCStringLen(ctx, &len, argv[0]);
    if (!text) return JS_EXCEPTION;
    // JSON storage uses Unicode scalar values. The engine may also return
    // lone UTF-16 surrogates as three bytes when converting to a C string.
    const uint8_t *p = (const uint8_t *)text;
    int valid = 1;
    for (size_t i = 0; i + 1 < len; ++i) {
        if (p[i] == 0xed && (p[i + 1] & 0xe0) == 0xa0) {
            valid = 0;
            break;
        }
    }
    JS_FreeCString(ctx, text);
    if (!valid) return JS_ThrowTypeError(ctx, "Expected a Unicode string");
    return JS_NewUint32(ctx, (uint32_t)len);
}

// A pure URL parser shared with the native address bar. No network I/O.
static JSValue parse_url(JSContext *ctx, JSValueConst self, int argc, JSValueConst *argv) {
    if (argc != 2) return JS_ThrowTypeError(ctx, "URL input required");
    size_t name_len, base_len;
    const char *name = JS_ToCStringLen(ctx, &name_len, argv[0]);
    if (!name) return JS_EXCEPTION;
    const char *base = JS_ToCStringLen(ctx, &base_len, argv[1]);
    if (!base) {
        JS_FreeCString(ctx, name);
        return JS_EXCEPTION;
    }
    char url[URL_MAX_BYTES + 1];
    int n = resolve_url(base, base_len, name, name_len, url, URL_MAX_BYTES);
    JS_FreeCString(ctx, name);
    JS_FreeCString(ctx, base);
    if (n <= 0 || n > URL_MAX_BYTES) return JS_ThrowTypeError(ctx, "Invalid web URL");
    return JS_NewStringLen(ctx, url, n);
}

static char *normalize(JSContext *ctx, const char *base, const char *name, void *opaque) {
    if (base && name) {
        char url[URL_MAX_BYTES + 1];
        int n = resolve_module(base, strlen(base), name, strlen(name),
                               url, URL_MAX_BYTES);
        if (n > 0 && n <= URL_MAX_BYTES)
            return js_strndup(ctx, url, n);
    }
    JS_ThrowTypeError(ctx, "Unresolvable module specifier");
    return NULL;
}

// Capture the referrer at compile time. A detached resolver remains bound
// to that module, even if script later changes import.meta.url.
static JSValue meta_resolve(JSContext *ctx, JSValueConst self, int argc,
                            JSValueConst *argv, int magic, JSValueConst *data) {
    if (argc < 1) return JS_ThrowTypeError(ctx, "Module specifier required");
    size_t name_len, base_len;
    const char *name = JS_ToCStringLen(ctx, &name_len, argv[0]);
    if (!name) return JS_EXCEPTION;
    const char *base = JS_ToCStringLen(ctx, &base_len, data[0]);
    if (!base) {
        JS_FreeCString(ctx, name);
        return JS_EXCEPTION;
    }
    char url[URL_MAX_BYTES + 1];
    int n = resolve_module(base, base_len, name, name_len, url, URL_MAX_BYTES);
    JS_FreeCString(ctx, base);
    JS_FreeCString(ctx, name);
    if (n <= 0 || n > URL_MAX_BYTES)
        return JS_ThrowTypeError(ctx, "Unresolvable module specifier");
    return JS_NewStringLen(ctx, url, n);
}

// Compile before evaluating so import.meta.url is visible from the first line.
// Only the bundled DOM uses QuickJS bytecode. Network modules are UTF-8 text.
static JSValue compile_module(JSContext *ctx, const char *source, size_t length, const char *url) {
    JSValue value = JS_Eval(ctx, source, length, url,
                            JS_EVAL_TYPE_MODULE | JS_EVAL_FLAG_COMPILE_ONLY);
    if (JS_IsException(value)) return value;
    JSValue meta = JS_GetImportMeta(ctx, JS_VALUE_GET_PTR(value));
    if (JS_IsException(meta)) {
        JS_FreeValue(ctx, value);
        return JS_EXCEPTION;
    }
    JSValue referrer = JS_NewString(ctx, url);
    if (JS_IsException(referrer)) goto fail;
    JSValue resolver = JS_NewCFunctionData2(ctx, meta_resolve, "resolve", 1, 0, 1, &referrer);
    if (JS_IsException(resolver) ||
        JS_DefinePropertyValueStr(ctx, meta, "resolve", resolver, JS_PROP_C_W_E) < 0) {
        JS_FreeValue(ctx, referrer);
        goto fail;
    }
    if (JS_DefinePropertyValueStr(ctx, meta, "url", referrer, JS_PROP_C_W_E) < 0)
        goto fail;
    JS_FreeValue(ctx, meta);
    return value;
fail:
    JS_FreeValue(ctx, meta);
    JS_FreeValue(ctx, value);
    return JS_EXCEPTION;
}

static JSModuleDef *load_module(JSContext *ctx, const char *name, void *opaque) {
    // request_module suspends the Wasm invocation. The browser may return
    // UTF-8 or a refusal. Never recursively block a worker waiting for I/O.
    int n = request_module(name, strlen(name));
    if (n < 0 || n > CAPACITY) {
        JS_ThrowTypeError(ctx, "Cannot load module");
        return NULL;
    }
    char *source = js_malloc(ctx, (size_t)n + 1);
    if (!source) return NULL;
    char url[URL_MAX_BYTES + 1];
    int length = receive_module(source, n, url, URL_MAX_BYTES);
    if (length <= 0 || length > URL_MAX_BYTES) {
        js_free(ctx, source);
        JS_ThrowTypeError(ctx, "No module source");
        return NULL;
    }
    source[n] = 0;
    url[length] = 0;
    JSValue value = compile_module(ctx, source, n, url);
    js_free(ctx, source);
    if (JS_IsException(value)) return NULL;
    JSModuleDef *m = JS_VALUE_GET_PTR(value);
    // The runtime's module table already owns a reference.
    JS_FreeValue(ctx, value);
    return m;
}

EXPORT(input)
uintptr_t input(void) { return (uintptr_t)message; }

EXPORT(output)
uintptr_t output(void) { return (uintptr_t)result; }

EXPORT(size)
uint32_t size(void) { return result_len; }

static int copy_value(JSValue value, int status) {
    result = JS_ToCStringLen(context, &result_len, value);
    JS_FreeValue(context, value);
    if (!result || result_len > CAPACITY) {
        result_len = 0;
        return -1;
    }
    return status;
}

// The pinned engine polls periodically on backward branches and calls.
// Fuel also covers native built-ins and parsing. These counters protect
// against cheap spin loops and continually requeued Promise jobs. Reset
// them only on the host's next evaluate call, never on Wasm resume.
static unsigned polls_left;
static int exhausted;

static int interrupt(JSContext *ctx, void *opaque) {
    (void)ctx;
    (void)opaque;
    if (polls_left) {
        --polls_left;
        return 0;
    }
    exhausted = 1;
    return 1;
}

static int run(uint32_t length, int mode) {
    random_budget = WEB_RANDOM_BUDGET;
    int bundle = (mode & 255) == COMPILE_BUNDLE;
    if (length > (bundle ? BUNDLE_LIMIT : CAPACITY) ||
        have_compiled != ((mode & 255) == EXECUTE_BUNDLE))
        return -1;
    if (!runtime) {
        runtime = JS_NewRuntime();
        if (!runtime) return -1;
        JS_SetMemoryLimit(runtime, 8 * 1024 * 1024);
        JS_SetInterruptHandler(runtime, interrupt, NULL);
        JS_SetMaxStackSize(runtime, 384 * 1024);
        JS_SetModuleLoaderFunc(runtime, normalize, load_module, NULL);
        context = JS_NewContext(runtime);
        if (!context) return -1;
    }
    if (result) JS_FreeCString(context, result);
    result = NULL;
    result_len = 0;
    if (!bundle) message[length] = 0;
    orbita_source = (uint32_t)mode >> 8;
    mode &= 255;
    orbita_buffer = orbita_source && (mode == 0 || mode == 2) ? (const uint8_t *)message : NULL;
    int return_value = mode & 1;
    JSValue value;
    if (bundle) {
        // An admitted external source can need more compiler working
        // space. It remains inside the same 16 MiB Wasm and 48 MiB pool.
        JS_SetMemoryLimit(runtime, 13 * 1024 * 1024);
        // The fixed DOM mailbox remains 512 KiB. Allocate temporary
        // source space within this reactor's existing linear memory cap.
        char *code = malloc((size_t)length + 1);
        if (!code) return -1;
        if (read_bundle(code, length) != (int)length) {
            free(code);
            return -1;
        }
        code[length] = 0;
        orbita_buffer = orbita_source ? (const uint8_t *)code : NULL;
        compiled_script = JS_Eval(context, code, length, script_url,
                                   JS_EVAL_TYPE_GLOBAL | JS_EVAL_FLAG_COMPILE_ONLY);
        orbita_buffer = NULL;
        free(code);
        have_compiled = 1;
        // A separate host call will charge execution against runtime fuel.
        // Syntax errors use the normal finishScript and exception path.
        return BUNDLE_READY;
    } else if (mode == EXECUTE_BUNDLE) {
        mode = 0;
        return_value = 0;
        have_compiled = 0;
        value = compiled_script;
        compiled_script = JS_UNDEFINED;
        if (!JS_IsException(value)) value = JS_EvalFunction(context, value);
    } else if (mode == 5) {
        if (length > URL_MAX_BYTES) return -1;
        if (length) memcpy(script_url, message, length + 1);
        else strcpy(script_url, "page.js");
        return 0;
    } else if (mode == 2) {
        value = compile_module(context, message, length, script_url);
        if (!JS_IsException(value)) value = JS_EvalFunction(context, value);
    } else if (mode == 3) {
        if (length || have_browser) return -1;
        return_value = 0;
        JSValue global = JS_GetGlobalObject(context);
        int installed = JS_DefinePropertyValueStr(context, global, "__orbitaURL",
            JS_NewCFunction(context, parse_url, "parseURL", 2), JS_PROP_CONFIGURABLE);
        if (installed >= 0)
            installed = JS_DefinePropertyValueStr(context, global, "__orbitaBytes",
                JS_NewCFunction(context, string_bytes, "stringBytes", 1), JS_PROP_CONFIGURABLE);
        if (installed >= 0)
            installed = JS_DefinePropertyValueStr(context, global, "__orbitaStyle",
                JS_NewCFunction(context, probe_style, "styleTest", 5), JS_PROP_CONFIGURABLE);
        if (installed >= 0)
            installed = JS_DefinePropertyValueStr(context, global, "__orbitaRandom",
                JS_NewCFunction(context, web_random, "randomBytes", 1), JS_PROP_CONFIGURABLE);
        if (installed >= 0)
            installed = JS_DefinePropertyValueStr(context, global, "__orbitaCanvas",
                JS_NewCFunction(context, canvas_frame, "canvasFrame", 4), JS_PROP_CONFIGURABLE);
        if (installed >= 0)
            installed = JS_DefinePropertyValueStr(context, global, "__orbitaCodec",
                JS_NewCFunction(context, web_codec, "webCodec", 2), JS_PROP_CONFIGURABLE);
        JS_FreeValue(context, global);
        if (installed < 0) return -1;
        value = JS_ReadObject(context, bootstrap, sizeof(bootstrap), JS_READ_OBJ_BYTECODE);
        if (!JS_IsException(value)) value = JS_EvalFunction(context, value);
        if (!JS_IsException(value)) {
            JSValue root = JS_GetGlobalObject(context);
            JSValue bridge = JS_GetPropertyStr(context, root, "__orbita");
            // Capture the same private document dispatcher as the V8 worker.
            browser_dispatch = JS_GetPropertyStr(context, bridge, "dispatch");
            finish_script = JS_GetPropertyStr(context, bridge, "finishScript");
            JS_FreeValue(context, bridge);
            JS_FreeValue(context, root);
            if (!JS_IsFunction(context, finish_script) || !JS_IsFunction(context, browser_dispatch)) {
                JS_FreeValue(context, browser_dispatch);
                JS_FreeValue(context, finish_script);
                JS_FreeValue(context, value);
                return -1;
            }
            have_browser = 1;
        }
    } else if (mode == 4) {
        JSValue payload = parse_event(context, message, length);
        if (JS_IsException(payload)) return copy_value(JS_GetException(context), 1);
        if (have_browser) {
            value = JS_Call(context, browser_dispatch, JS_UNDEFINED, 1, &payload);
        } else {
            // Standalone realms can supply their own message handler.
            JSValue global = JS_GetGlobalObject(context);
            JSValue bridge = JS_GetPropertyStr(context, global, "__orbita");
            JSValue dispatch = JS_GetPropertyStr(context, bridge, "dispatch");
            value = JS_Call(context, dispatch, bridge, 1, &payload);
            JS_FreeValue(context, dispatch);
            JS_FreeValue(context, bridge);
            JS_FreeValue(context, global);
        }
        JS_FreeValue(context, payload);
    } else {
        value = JS_Eval(context, message, length, script_url, JS_EVAL_TYPE_GLOBAL);
    }
    int failed_script = 0;
    if (have_browser && (mode == 0 || mode == 2)) {
        // End currentScript before running queued promises. A module can
        // remain pending; its completion promise stays inside this realm.
        int failed = JS_IsException(value);
        JSValue exception = failed ? JS_GetException(context) : JS_UNDEFINED;
        JSValue args[2] = {JS_NewBool(context, failed),
                           mode == 2 && !failed ? value : JS_UNDEFINED};
        JSValue done = JS_Call(context, finish_script, JS_UNDEFINED, 2, args);
        if (JS_IsException(done)) {
            JS_FreeValue(context, exception);
            JS_FreeValue(context, value);
            return copy_value(JS_GetException(context), 1);
        }
        JS_FreeValue(context, done);
        // A classic script may throw after a successful download.
        // Keep its exception alive while finishScript's load notification
        // and the page's already queued jobs run before the next host step.
        if (failed) {
            failed_script = 1;
            value = exception;
        }
    }
    if (JS_IsException(value)) {
        return copy_value(JS_GetException(context), 1);
    }
    if (!failed_script && !return_value && mode != 2) {
        JS_FreeValue(context, value);
        value = JS_UNDEFINED;
    }
    JSContext *job_context = NULL;
    int more;
    unsigned jobs = 0;
    while ((more = JS_ExecutePendingJob(runtime, &job_context)) > 0) {
        if (exhausted || (++jobs == 1024 && JS_IsJobPending(runtime))) {
            JS_FreeValue(context, value);
            return -2;
        }
    }
    if (more < 0) {
        JS_FreeValue(context, value);
        return copy_value(JS_GetException(context), 1);
    }
    if (failed_script) return copy_value(value, 1);
    if (mode == 2) {
        // JS_EvalFunction on an ES module returns a promise. Surface
        // synchronous module failures after the first microtask checkpoint.
        if (JS_PromiseState(context, value) == JS_PROMISE_REJECTED) {
            JSValue reason = JS_PromiseResult(context, value);
            JS_FreeValue(context, value);
            return copy_value(reason, 1);
        }
        JS_FreeValue(context, value);
    }
    if (return_value) return copy_value(value, 0);
    return 0;
}

EXPORT(evaluate)
int evaluate(uint32_t length, int mode) {
    exhausted = 0;
    polls_left = 96;
    if ((mode & 255) == 0 && length < 88 * 1024)
        polls_left = 8 + length / 1024;
    int status = run(length, mode);
    return exhausted ? -2 : status;
}

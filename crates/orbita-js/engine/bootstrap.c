// Build tool. Compile only the browser's fixed bootstrap program using the
// same pinned QuickJS-NG revision as the WASI reactor. Never ship a generic
// bytecode deserializer as a WebAssembly export.
#include "quickjs.h"
#include <stdio.h>
#include <stdlib.h>

int main(void) {
    // Host-side build input only. Page mailboxes keep their own cap.
    static char input[320 * 1024 + 2];
    size_t len = fread(input, 1, sizeof(input) - 1, stdin);
    if (!feof(stdin) || ferror(stdin)) {
        fprintf(stderr, "Cannot read browser bootstrap (limit 320 KiB)\n");
        return 1;
    }
    input[len] = '\0';
    JSRuntime *runtime = JS_NewRuntime();
    if (!runtime) return 1;
    JSContext *ctx = JS_NewContext(runtime);
    if (!ctx) return 1;
    JSValue value = JS_Eval(ctx, input, len, "browser.js",
        JS_EVAL_TYPE_GLOBAL | JS_EVAL_FLAG_COMPILE_ONLY);
    size_t size = 0;
    if (JS_IsException(value)) {
        JSValue error = JS_GetException(ctx);
        const char *detail = JS_ToCString(ctx, error);
        fprintf(stderr, "Cannot compile browser bootstrap: %s\n", detail ? detail : "unknown error");
        if (detail) JS_FreeCString(ctx, detail);
        JS_FreeValue(ctx, error);
        JS_FreeContext(ctx);
        JS_FreeRuntime(runtime);
        return 1;
    }
    uint8_t *bytes = JS_WriteObject(ctx, &size, value,
        JS_WRITE_OBJ_BYTECODE | JS_WRITE_OBJ_STRIP_DEBUG | JS_WRITE_OBJ_STRIP_SOURCE);
    if (!bytes || !size || fwrite(bytes, 1, size, stdout) != size) return 1;
    js_free(ctx, bytes);
    JS_FreeValue(ctx, value);
    JS_FreeContext(ctx);
    JS_FreeRuntime(runtime);
    return 0;
}

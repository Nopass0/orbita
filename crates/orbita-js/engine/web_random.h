/* Shared by the in-process SDK QuickJS and the pinned QuickJS-NG reactor.
 * The JS bootstrap checks the integer element type. Only QuickJS supplies
 * the backing store and the actual view bounds, never page properties. */
#ifndef ORBITA_WEB_RANDOM_H
#define ORBITA_WEB_RANDOM_H

#define WEB_RANDOM_BUDGET (1024u * 1024u)

typedef int (*WebRandom)(void *, uint8_t *, size_t);

static JSValue fill_random_view(JSContext *ctx, int argc, JSValueConst *argv,
                                size_t *budget, WebRandom fill, void *host) {
    if (argc != 1) return JS_ThrowTypeError(ctx, "Expected an integer typed array");
    size_t offset, length, capacity;
    JSValue buffer = JS_GetTypedArrayBuffer(ctx, argv[0], &offset, &length, NULL);
    if (JS_IsException(buffer)) return JS_EXCEPTION;
    // Charge even small requests, so a loop cannot flood the kernel with
    // one-byte calls. Suspended evaluations retain their remaining budget.
    size_t cost = length < 256 ? 256 : length;
    if (length > 65536 || cost > *budget) {
        JS_FreeValue(ctx, buffer);
        return JS_NewInt32(ctx, 1);
    }
    if (!length) {
        JS_FreeValue(ctx, buffer);
        return JS_NewInt32(ctx, 0);
    }
    *budget -= cost;
    uint8_t *dst = JS_GetArrayBuffer(ctx, &capacity, buffer);
    if (!dst) {
        JS_FreeValue(ctx, buffer);
        return JS_EXCEPTION;
    }
    if (offset > capacity || length > capacity - offset) {
        JS_FreeValue(ctx, buffer);
        return JS_ThrowTypeError(ctx, "Invalid typed array bounds");
    }
    // The provider may have made partial progress on failure. Publish only
    // complete results. The host never calls back into the JS interpreter.
    uint8_t small[64] = {0};
    uint8_t *scratch = length <= sizeof small ? small : js_mallocz(ctx, length);
    if (!scratch) {
        JS_FreeValue(ctx, buffer);
        return JS_EXCEPTION;
    }
    int ok = fill && fill(host, scratch, length);
    if (ok) memcpy(dst + offset, scratch, length);
    memset(scratch, 0, length);
    if (scratch != small) js_free(ctx, scratch);
    JS_FreeValue(ctx, buffer);
    return JS_NewInt32(ctx, ok ? 0 : 2);
}

#endif

// Text and binary conversion in the private QuickJS heap. Linear scans are
// compiled into the same fuel-metered Wasm module as the runtime. No host
// memory, system APIs or platform codecs are exposed here.
#define CODEC_LIMIT (512u * 1024u)

static JSValue codec_limit(JSContext *ctx) {
    return JS_ThrowRangeError(ctx, "Web data exceeds the conversion limit");
}

// QuickJS may represent an unpaired surrogate as three bytes in an ordinary
// C string. The Encoding Standard requires the Unicode replacement character.
static JSValue utf8_bytes(JSContext *ctx, JSValueConst value) {
    size_t n;
    const char *s = JS_ToCStringLen(ctx, &n, value);
    if (!s) return JS_EXCEPTION;
    JSValue result = n > CODEC_LIMIT ? codec_limit(ctx)
        : JS_NewUint8ArrayCopy(ctx, (const uint8_t *)s, n);
    JS_FreeCString(ctx, s);
    if (JS_IsException(result) || n < 3) return result;
    uint8_t *out = JS_GetUint8Array(ctx, &n, result);
    if (!out) {
        JS_FreeValue(ctx, result);
        return JS_EXCEPTION;
    }
    for (size_t i = 0; i + 2 < n; ++i) {
        if (out[i] == 0xed && (out[i + 1] & 0xe0) == 0xa0) {
            out[i] = 0xef;
            out[i + 1] = 0xbf;
            out[i + 2] = 0xbd;
            i += 2;
        }
    }
    return result;
}

// Consume the maximal valid prefix of an invalid sequence. A later valid
// byte is reprocessed as a lead. The JS wrapper retains an incomplete final
// prefix for streaming calls, and strips the first BOM when requested.
static JSValue utf8_string(JSContext *ctx, JSValueConst value, int fatal) {
    size_t n;
    const uint8_t *s = JS_GetUint8Array(ctx, &n, value);
    if (!s) return JS_EXCEPTION;
    if (n > CODEC_LIMIT) return codec_limit(ctx);
    if (!n) return JS_NewString(ctx, "");
    uint16_t *out = js_malloc(ctx, n * sizeof(*out));
    if (!out) return JS_EXCEPTION;
    size_t used = 0;
    for (size_t i = 0; i < n;) {
        unsigned c = s[i++];
        if (c >= 0x80) {
            int valid = c >= 0xc2 && c <= 0xf4;
            unsigned need = c <= 0xdf ? 1 : c <= 0xef ? 2 : 3;
            unsigned lo = c == 0xe0 ? 0xa0 : c == 0xf0 ? 0x90 : 0x80;
            unsigned hi = c == 0xed ? 0x9f : c == 0xf4 ? 0x8f : 0xbf;
            c &= (1u << (6 - need)) - 1u;
            while (valid && need--) {
                if (i == n || s[i] < lo || s[i] > hi) {
                    valid = 0;
                    break;
                }
                c = (c << 6) | (s[i++] & 0x3f);
                lo = 0x80;
                hi = 0xbf;
            }
            if (!valid) {
                if (fatal) {
                    js_free(ctx, out);
                    return JS_ThrowTypeError(ctx, "Invalid UTF-8");
                }
                c = 0xfffd;
            }
        }
        if (c >= 0x10000) {
            c -= 0x10000;
            out[used++] = 0xd800 | (c >> 10);
            c = 0xdc00 | (c & 1023);
        }
        out[used++] = (uint16_t)c;
    }
    JSValue result = JS_NewStringUTF16(ctx, out, used);
    js_free(ctx, out);
    return result;
}

static int digit64(unsigned c) {
    if (c >= 'A' && c <= 'Z') return c - 'A';
    if (c >= 'a' && c <= 'z') return c - 'a' + 26;
    if (c >= '0' && c <= '9') return c - '0' + 52;
    if (c == '+') return 62;
    if (c == '/') return 63;
    return -1;
}

// Forgiving base64 decode permits ASCII whitespace and omitted padding,
// but never accepts trailing data after padding. Null denotes invalid input.
static JSValue unpack64(JSContext *ctx, const uint16_t *s, size_t n, int bytes) {
    if (!n) return bytes ? JS_NewUint8ArrayCopy(ctx, (const uint8_t *)"", 0)
                         : JS_NewString(ctx, "");
    size_t used = 0, count = 0;
    unsigned bits = 0, acc = 0, padding = 0;
    void *out = js_malloc(ctx, n * (bytes ? 1u : 2u));
    if (!out) return JS_EXCEPTION;
    JSValue result = JS_NULL;
    for (size_t i = 0; i < n; i++) {
        unsigned c = s[i];
        if (c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == '\f')
            continue;
        if (c == '=') {
            if (++padding > 2) goto done;
            continue;
        }
        int d = digit64(c);
        if (d < 0 || padding) goto done;
        ++count;
        acc = (acc << 6) | (unsigned)d;
        bits += 6;
        if (bits >= 8) {
            bits -= 8;
            uint8_t b = (uint8_t)(acc >> bits);
            if (bytes) ((uint8_t *)out)[used++] = b;
            else ((uint16_t *)out)[used++] = b;
        }
    }
    if (count % 4 == 1 || (padding && (count + padding) % 4)) goto done;
    result = bytes ? JS_NewUint8ArrayCopy(ctx, out, used)
                   : JS_NewStringUTF16(ctx, out, used);
done:
    js_free(ctx, out);
    return result;
}

// MediaSource copies a Uint8Array (including its real byteOffset) directly
// into its bounded JSON envelope. btoa keeps its Latin-1 input contract.
static JSValue pack64(JSContext *ctx, const uint16_t *s, const uint8_t *bytes, size_t n) {
    static const char alphabet[] =
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    size_t needed = ((n + 2) / 3) * 4;
    if (!n) return JS_NewString(ctx, "");
    char *out = js_malloc(ctx, needed);
    if (!out) return JS_EXCEPTION;
    unsigned bits = 0, acc = 0;
    size_t used = 0;
    for (size_t i = 0; i < n; i++) {
        unsigned byte = bytes ? bytes[i] : s[i];
        if (byte > 255) {
            js_free(ctx, out);
            return JS_NULL;
        }
        acc = (acc << 8) | byte;
        bits += 8;
        while (bits >= 6) {
            bits -= 6;
            out[used++] = alphabet[(acc >> bits) & 63];
        }
    }
    if (bits) out[used++] = alphabet[(acc << (6 - bits)) & 63];
    while (used < needed) out[used++] = '=';
    JSValue result = JS_NewStringLen(ctx, out, used);
    js_free(ctx, out);
    return result;
}

static JSValue web_codec(JSContext *ctx, JSValueConst self, int argc, JSValueConst *argv) {
    int mode;
    if (argc != 2) return JS_NULL;
    if (JS_ToInt32(ctx, &mode, argv[0])) return JS_EXCEPTION;
    if (mode == 1 || mode == 2) return utf8_string(ctx, argv[1], mode == 2);
    if (mode == 6) {
        size_t n;
        const uint8_t *data = JS_GetUint8Array(ctx, &n, argv[1]);
        if (!data) return JS_EXCEPTION;
        if (n > 256u * 1024u) return codec_limit(ctx);
        return pack64(ctx, NULL, data, n);
    }
    if (!JS_IsString(argv[1])) return JS_NULL;
    if (mode == 0) return utf8_bytes(ctx, argv[1]);
    if (mode < 3 || mode > 5) return JS_NULL;
    size_t n;
    const uint16_t *s = JS_ToCStringLenUTF16(ctx, &n, argv[1]);
    if (!s) return JS_EXCEPTION;
    JSValue result;
    if (n > CODEC_LIMIT) result = codec_limit(ctx);
    else if (mode == 3) result = pack64(ctx, s, NULL, n);
    else result = unpack64(ctx, s, n, mode == 5);
    JS_FreeCStringUTF16(ctx, s);
    return result;
}

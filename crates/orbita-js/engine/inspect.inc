/* Included only in the pinned QuickJS-NG reactor. This is an observer of
 * the current synchronous call stack, never an evaluator. No property read,
 * ToString, proxy operation, allocation or user callback is allowed here.
 * Pack at most 8 function names and 16 top-frame arguments or local slots.
 * The little-endian wire format is validated by src/debug/trace.rs. */
typedef struct {
    uint32_t kind;       /* 0 = frame. Bit 8 marks an argument. */
    uint32_t detail;     /* original line, or an untruncated string length */
    double number;
    char name[64];
    uint16_t text[48];
} OrbitaDebugRow;
_Static_assert(sizeof(OrbitaDebugRow) == 176, "unexpected debug record layout");

static void orbita_local(OrbitaDebugRow *row, JSValueConst val) {
    switch (JS_VALUE_GET_NORM_TAG(val)) {
    case JS_TAG_UNDEFINED: row->kind = 1; break;
    case JS_TAG_NULL: row->kind = 2; break;
    case JS_TAG_BOOL: row->kind = JS_VALUE_GET_BOOL(val) ? 3 : 4; break;
    case JS_TAG_INT: row->kind = 5; row->number = JS_VALUE_GET_INT(val); break;
    case JS_TAG_FLOAT64: row->kind = 5; row->number = JS_VALUE_GET_FLOAT64(val); break;
    case JS_TAG_STRING: {
        JSString *s = JS_VALUE_GET_STRING(val);
        row->kind = 6;
        row->detail = s->len;
        for (uint32_t i = 0; i < 48 && i < s->len; ++i)
            row->text[i] = string_get(s, i);
        break;
    }
    case JS_TAG_OBJECT: row->kind = 7; break;
    case JS_TAG_SYMBOL: row->kind = 8; break;
    case JS_TAG_BIG_INT:
    case JS_TAG_SHORT_BIG_INT: row->kind = 9; break;
    case JS_TAG_STRING_ROPE:
        row->kind = 10;
        row->detail = string_rope_get_len(val);
        break;
    default: row->kind = 11; break;
    }
}

static void orbita_capture(JSContext *ctx, JSStackFrame *top,
                           uint32_t source, uint32_t line) {
    /* Keep the buffer off QuickJS's bounded native stack. One instance
     * per reactor, cleared on resume. No page can access Wasm memory. */
    static OrbitaDebugRow rows[24];
    int n = 0;
    JSFunctionBytecode *active = NULL;
    for (JSStackFrame *f = top; f && n < 8; f = f->prev_frame) {
        if (!JS_IsObject(f->cur_func)) break;
        JSObject *fn = JS_VALUE_GET_OBJ(f->cur_func);
        if (!js_class_has_bytecode(fn->class_id)) break;
        JSFunctionBytecode *b = fn->u.func.function_bytecode;
        /* Never walk into the precompiled browser bootstrap or across
         * the engine's own backtrace barriers. */
        if (f != top && (!b->pc2line_buf || !f->cur_pc)) break;
        OrbitaDebugRow *row = &rows[n++];
        if (b->func_name != JS_ATOM_NULL)
            JS_AtomGetStr(ctx, row->name, sizeof row->name, b->func_name);
        if (f == top) {
            active = b;
            row->detail = line & 0x7fffffffu;
        } else {
            int column;
            uint32_t pc = f->cur_pc - b->byte_code_buf - 1;
            int caller = find_line_num(ctx, b, pc, &column);
            if (caller > 0) row->detail = caller;
        }
        if (b->backtrace_barrier) break;
    }
    if (active && active->vardefs) {
        const int count = active->arg_count + active->var_count;
        int written = 0;
        for (int i = 0; i < count && i < 64 && written < 16; ++i) {
            JSAtom atom = active->vardefs[i].var_name;
            if (atom == JS_ATOM_NULL) continue;
            bool arg = i < active->arg_count;
            if (arg && i >= top->arg_count) continue;
            JSValueConst value = arg ? top->arg_buf[i] : top->var_buf[i - active->arg_count];
            if (JS_VALUE_GET_TAG(value) == JS_TAG_UNINITIALIZED) continue;
            OrbitaDebugRow *row = &rows[n];
            JS_AtomGetStr(ctx, row->name, sizeof row->name, atom);
            if (!row->name[0] || row->name[0] == '<') continue;
            orbita_local(row, value);
            if (arg) row->kind |= 256;
            ++n;
            ++written;
        }
    }
    orbita_point(source, line, rows, n);
    memset(rows, 0, sizeof rows);
}

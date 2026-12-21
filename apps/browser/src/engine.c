/* The embedded interpreter has no JS std/os library, loader or native
 * objects. All memory and execution state belongs to this invocation. */
#include "quickjs.h"
#include <stdlib.h>
#include <string.h>

/* Orbita's general-purpose heap walks the allocation list when freeing a
 * block. Parsing a large script makes tens of thousands of short-lived
 * allocations. Keep those inside one bounded arena with segregated free lists
 * and immediate coalescing. 16-byte aligned sizes include the block header. */
typedef struct Block {
    uint32_t size, prev_size, available, reserved;
} Block;
typedef struct Links { Block *next, *prev; } Links;
typedef struct Arena {
    uint8_t *end;
    Block *lists[32];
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

typedef int (*Expired)(const void *);
typedef struct Budget {
    Expired expired;
    const void *deadline;
    unsigned checks;
    int stopped;
} Budget;

static int interrupt(JSRuntime *rt, void *opaque) {
    (void)rt;
    Budget *budget = opaque;
    if (budget->stopped || !budget->checks-- || budget->expired(budget->deadline))
        budget->stopped = 1;
    return budget->stopped;
}

/* Scripts are NUL-terminated UTF-8. The last one evaluates the result
 * expression after all earlier script jobs. No JS object escapes the realm. */
size_t orbita_js_eval(const char *const *scripts, size_t count, uint8_t *out,
                      size_t limit, Expired expired, const void *deadline) {
    const size_t heap = 3u * 1024 * 1024;
    Block *mem = malloc(heap);
    if (!mem) return SIZE_MAX;
    Arena arena = { .end = (uint8_t *)mem + heap };
    *mem = (Block){ .size = heap };
    link_free(&arena, mem);
    Budget budget = { expired, deadline, 12000, 0 };
    const JSMallocFunctions allocator = {
        take_memory, release_memory, resize_memory, capacity
    };
    size_t result = SIZE_MAX;
    JSRuntime *rt = JS_NewRuntime2(&allocator, &arena);
    if (!rt) { free(mem); return result; }
    JS_SetMemoryLimit(rt, heap);
    JS_SetMaxStackSize(rt, 192 * 1024);
    JS_SetInterruptHandler(rt, interrupt, &budget);
    JSContext *ctx = JS_NewContext(rt);
    if (!ctx) goto done;
    unsigned jobs = 256;
    for (size_t i = 0; i < count; i++) {
        if (interrupt(rt, &budget)) goto done;
        JSValue value = JS_Eval(ctx, scripts[i], strlen(scripts[i]),
                                "page.js", JS_EVAL_TYPE_GLOBAL);
        if (JS_IsException(value)) goto done;
        if (i == count - 1) {
            size_t len;
            const char *text = JS_ToCStringLen(ctx, &len, value);
            if (text) {
                if (len <= limit && !interrupt(rt, &budget)) {
                    memcpy(out, text, len);
                    result = len;
                }
                JS_FreeCString(ctx, text);
            }
        }
        JS_FreeValue(ctx, value);
        if (i != count - 1) {
            while (JS_IsJobPending(rt)) {
                JSContext *owner = NULL;
                if (interrupt(rt, &budget) || !jobs-- || JS_ExecutePendingJob(rt, &owner) < 0)
                    goto done;
            }
        }
    }
done:
    if (ctx) JS_FreeContext(ctx);
    JS_FreeRuntime(rt);
    free(mem);
    return result;
}

#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

/* Rust std declares its heap as a dedicated zero-fill segment. Keep the
 * historical layout for standalone C and C++ binaries. */
#ifdef ORBITA_STD_HEAP
extern unsigned char __orb_heap_start[], __orb_heap_end[];
#define HEAP_START __orb_heap_start
#define HEAP_BYTES ((uintptr_t)__orb_heap_end - (uintptr_t)__orb_heap_start)
#else
enum { HEAP_BYTES = 256 * 1024 };
#ifdef ORBITA_HEAP_HOST_TEST
_Alignas(max_align_t) static unsigned char test_heap[HEAP_BYTES];
#define HEAP_START test_heap
#else
#define HEAP_START ((unsigned char *)(uintptr_t)0x10080000)
#endif
#endif

typedef struct block {
    struct block *next;
    size_t size;
    int used;
} block;

static block *first;
static uintptr_t arena_end;
#if defined(ORBITA_HEAP_HOST_TEST) && !defined(ORBITA_HEAP_GROW_TEST)
static uintptr_t orb_heap_grow(size_t bytes) { (void)bytes; return 0; }
#else
extern uintptr_t orb_heap_grow(size_t bytes);
#endif

static uintptr_t align_up(uintptr_t p, size_t alignment) {
    return (p + alignment - 1) & ~(uintptr_t)(alignment - 1);
}

static void *out_of_memory(void) {
    errno = ENOMEM;
    return NULL;
}

static uintptr_t block_end(const block *b) {
    return (uintptr_t)(b + 1) + b->size;
}

/* The initial ELF heap and the private arena are disjoint. Even inside
 * the arena another client of HEAP_GROW may have claimed the next pages.
 * Only extend an existing block after proving exact adjacency. */
static int grow(block *tail, size_t needed, int extend) {
    if (needed > SIZE_MAX - 65535) return 0;
    size_t bytes = align_up(needed, 65536);
    uintptr_t address = orb_heap_grow(bytes);
    if (!address && bytes != align_up(needed, 4096)) {
        bytes = align_up(needed, 4096);
        address = orb_heap_grow(bytes);
    }
    if (!address) return 0;
    arena_end = address + bytes;
    if (extend && address == block_end(tail)) {
        tail->size += bytes;
    } else {
        block *more = (block *)address;
        *more = (block){NULL, bytes - sizeof(block), 0};
        tail->next = more;
    }
    return 1;
}

static void split_block(block *b, uintptr_t payload, size_t size) {
    uintptr_t end = block_end(b);
    uintptr_t split = align_up(payload + size, _Alignof(block));
    if (split <= end && end - split >= sizeof(block) + sizeof(block *) + _Alignof(max_align_t)) {
        block *next = (block *)split;
        *next = (block){b->next, end - split - sizeof(block), 0};
        b->next = next;
        b->size = split - (uintptr_t)(b + 1);
    }
}

/* Used by Rust Layout as well as C. A valid Rust layout need not have a
 * size divisible by alignment. All returned addresses can hold an owner pointer. */
void *orb_heap_alloc(size_t size, size_t alignment) {
    if (!alignment || (alignment & (alignment - 1))) {
        errno = EINVAL;
        return NULL;
    }
    if (alignment < _Alignof(max_align_t)) alignment = _Alignof(max_align_t);
    if (alignment > SIZE_MAX / 2 || size > SIZE_MAX - alignment - 65536 - sizeof(block) - sizeof(void *))
        return out_of_memory();
    if (!size) size = 1;
    if (!first) {
        first = (block *)HEAP_START;
        *first = (block){NULL, HEAP_BYTES - sizeof(block), 0};
    }
    for (block *b = first;;) {
        if (!b->used) {
            uintptr_t start = (uintptr_t)(b + 1);
            uintptr_t end = start + b->size;
            uintptr_t payload = align_up(start + sizeof(block *), alignment);
            if (payload <= end && size <= end - payload) {
                split_block(b, payload, size);
                b->used = 1;
                ((block **)payload)[-1] = b;
                return (void *)payload;
            }
            if (!b->next && end == arena_end) {
                if (!grow(b, size + (payload - start) - b->size, 1))
                    return out_of_memory();
                if (!b->next) continue;
            }
        }
        if (!b->next) {
            if (!grow(b, sizeof(block) + sizeof(void *) + alignment + size, 0))
                return out_of_memory();
        }
        b = b->next;
    }
}

void *malloc(size_t size) { return orb_heap_alloc(size, _Alignof(max_align_t)); }

void *aligned_alloc(size_t alignment, size_t size) {
    if (!alignment || size % alignment) { errno = EINVAL; return NULL; }
    return orb_heap_alloc(size, alignment);
}

void free(void *ptr) {
    if (!ptr) return;
    block *owner = ((block **)ptr)[-1];
    owner->used = 0;
    for (block *b = first; b && b->next; ) {
        if (!b->used && !b->next->used &&
            (uintptr_t)(b + 1) + b->size == (uintptr_t)b->next) {
            b->size += sizeof(block) + b->next->size;
            b->next = b->next->next;
        } else {
            b = b->next;
        }
    }
}

void *calloc(size_t count, size_t size) {
    if (size && count > SIZE_MAX / size) return out_of_memory();
    void *p = malloc(count * size);
    if (p) memset(p, 0, count * size);
    return p;
}

void *realloc(void *ptr, size_t size) {
    if (!ptr) return malloc(size);
    if (!size) { free(ptr); return NULL; }
    block *owner = ((block **)ptr)[-1];
    size_t available = (uintptr_t)(owner + 1) + owner->size - (uintptr_t)ptr;
    if (size <= available) return ptr;
    /* Include adjacent free space, then request only the missing suffix.
     * Leave owner and its bytes intact if growth fails or is discontinuous. */
    block *tail = owner;
    if (owner->next && !owner->next->used && block_end(owner) == (uintptr_t)owner->next)
        tail = owner->next;
    size_t room = block_end(tail) - (uintptr_t)ptr;
    if (room < size && !tail->next && block_end(tail) == arena_end)
        grow(tail, size - room, 1);
    if (size <= block_end(tail) - (uintptr_t)ptr) {
        if (tail != owner) {
            owner->size += sizeof(block) + tail->size;
            owner->next = tail->next;
        }
        split_block(owner, (uintptr_t)ptr, size);
        return ptr;
    }
    void *p = malloc(size);
    if (p) { memcpy(p, ptr, available); free(ptr); }
    return p;
}

void *reallocarray(void *ptr, size_t count, size_t size) {
    if (size != 0 && count > SIZE_MAX / size) return out_of_memory();
    return realloc(ptr, count * size);
}

int posix_memalign(void **out, size_t alignment, size_t size) {
    if (!out || !alignment || alignment % sizeof(void *) != 0
        || (alignment & (alignment - 1)) != 0) {
        return EINVAL;
    }
    const int saved = errno;
    void *allocated = orb_heap_alloc(size, alignment);
    const int result = allocated ? 0 : ENOMEM;
    errno = saved;
    if (allocated) *out = allocated;
    return result;
}

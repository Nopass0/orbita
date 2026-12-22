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
_Alignas(16) static unsigned char test_heap[HEAP_BYTES];
#define HEAP_START test_heap
#else
#define HEAP_START ((unsigned char *)(uintptr_t)0x10080000)
#endif
#endif

/* Physical neighbours give constant-time coalescing. Only free blocks have
 * bin links, stored where their payload used to be. The header and the
 * owner slot before a normally aligned allocation still cost 32 bytes on
 * x86-64. The low bit of the aligned block span records ownership. */
typedef struct block {
    struct block *prev, *next;
    size_t span;
} block;

typedef struct free_links {
    block *prev, *next;
} free_links;

enum { BASE_ALIGN = 16, BIN_COUNT = 64 };
_Static_assert(_Alignof(max_align_t) <= BASE_ALIGN, "unsupported C alignment");
_Static_assert((sizeof(block) + sizeof(block *)) % BASE_ALIGN == 0,
               "normal payloads must start on a quantum boundary");

static block *last;
static block *bins[BIN_COUNT];
static uint64_t occupied;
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

static size_t extent(const block *b) { return b->span & ~(size_t)1; }
static int used(const block *b) { return (int)(b->span & 1); }
static uintptr_t block_end(const block *b) { return (uintptr_t)b + extent(b); }
static free_links *links(block *b) { return (free_links *)(b + 1); }

/* Exact classes for the common small allocations, then powers of two.
 * Consult only occupied bins at or above the minimum payload size. */
static unsigned size_class(size_t payload) {
    if (payload <= 256) return (unsigned)((payload - 1) / 16);
    unsigned bit = 63u - (unsigned)__builtin_clzll(payload - 1);
    return bit < 55 ? 16 + bit - 8 : BIN_COUNT - 1;
}

static unsigned block_class(block *b) {
    return size_class(extent(b) - sizeof(block) - sizeof(block *));
}

static void insert_free(block *b) {
    unsigned index = block_class(b);
    block *head = bins[index];
    *links(b) = (free_links){NULL, head};
    if (head) links(head)->prev = b;
    bins[index] = b;
    occupied |= (uint64_t)1 << index;
}

static void remove_free(block *b) {
    free_links saved = *links(b);
    if (saved.prev) {
        links(saved.prev)->next = saved.next;
    } else {
        unsigned index = block_class(b);
        bins[index] = saved.next;
        if (!saved.next) occupied &= ~((uint64_t)1 << index);
    }
    if (saved.next) links(saved.next)->prev = saved.prev;
}

/* Both blocks must be out of their bins and adjacent in address space.
 * b may be the owner in realloc. Its ownership flag is retained. */
static void merge_next(block *b) {
    block *right = b->next;
    b->span += extent(right);
    b->next = right->next;
    if (b->next) b->next->prev = b;
    else last = b;
}

static int free_next(const block *b) {
    return b->next && !used(b->next) && block_end(b) == (uintptr_t)b->next;
}

/* The initial ELF heap and the private arena are disjoint. A direct call to
 * HEAP_GROW can also claim pages between allocator requests. In either case
 * add a separate physical range. Never merge across an unowned gap. */
static int grow(size_t needed, int extend) {
    if (needed > SIZE_MAX - 65535) return 0;
    size_t bytes = align_up(needed, 65536);
    uintptr_t address = orb_heap_grow(bytes);
    if (!address && bytes != align_up(needed, 4096)) {
        bytes = align_up(needed, 4096);
        address = orb_heap_grow(bytes);
    }
    if (!address) return 0;
    arena_end = address + bytes;
    if (extend && address == block_end(last)) {
        if (!used(last)) remove_free(last);
        last->span += bytes;
    } else {
        block *more = (block *)address;
        *more = (block){last, NULL, bytes};
        last->next = more;
        last = more;
    }
    if (!used(last)) insert_free(last);
    return 1;
}

static void split_block(block *b, uintptr_t payload, size_t size) {
    uintptr_t end = block_end(b);
    uintptr_t split = align_up(payload + size, BASE_ALIGN);
    if (split <= end && end - split >= sizeof(block) + sizeof(free_links)) {
        block *next = (block *)split;
        *next = (block){b, b->next, end - split};
        if (next->next) next->next->prev = next;
        else last = next;
        b->next = next;
        b->span = (split - (uintptr_t)b) | 1;
        /* A shrinking realloc may already have a free neighbour. */
        if (free_next(next)) {
            remove_free(next->next);
            merge_next(next);
        }
        insert_free(next);
    } else {
        b->span |= 1;
    }
}

static uintptr_t payload_of(block *b, size_t alignment) {
    return align_up((uintptr_t)(b + 1) + sizeof(block *), alignment);
}

/* Rust Layout does not require size to be a multiple of alignment. The
 * hidden owner slot permits over-alignment without a scan in free(). */
void *orb_heap_alloc(size_t size, size_t alignment) {
    if (!alignment || (alignment & (alignment - 1))) {
        errno = EINVAL;
        return NULL;
    }
    if (alignment < BASE_ALIGN) alignment = BASE_ALIGN;
    if (alignment > SIZE_MAX / 2 || size > SIZE_MAX - alignment - 65536 - sizeof(block) - sizeof(void *))
        return out_of_memory();
    if (!size) size = 1;
    if (!last) {
        last = (block *)HEAP_START;
        *last = (block){NULL, NULL, HEAP_BYTES};
        insert_free(last);
    }
    for (;;) {
        uint64_t candidates = occupied & (~(uint64_t)0 << size_class(size));
        while (candidates) {
            unsigned index = (unsigned)__builtin_ctzll(candidates);
            candidates &= candidates - 1;
            for (block *b = bins[index]; b; b = links(b)->next) {
                uintptr_t end = block_end(b);
                uintptr_t payload = payload_of(b, alignment);
                if (payload <= end && size <= end - payload) {
                    remove_free(b);
                    split_block(b, payload, size);
                    ((block **)payload)[-1] = b;
                    return (void *)payload;
                }
            }
        }
        if (!used(last) && block_end(last) == arena_end) {
            size_t offset = payload_of(last, alignment) - (uintptr_t)last;
            if (!grow(offset + size - extent(last), 1)) return out_of_memory();
        } else if (!grow(sizeof(block) + sizeof(void *) + alignment + size, 0)) {
            return out_of_memory();
        }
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
    owner->span &= ~(size_t)1;
    block *left = owner->prev;
    if (left && !used(left) && block_end(left) == (uintptr_t)owner) {
        remove_free(left);
        merge_next(left);
        owner = left;
    }
    if (free_next(owner)) {
        remove_free(owner->next);
        merge_next(owner);
    }
    insert_free(owner);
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
    size_t available = block_end(owner) - (uintptr_t)ptr;
    if (size <= available) {
        split_block(owner, (uintptr_t)ptr, size);
        return ptr;
    }
    /* Include adjacent free space, then request only the missing suffix.
     * Leave owner and its bytes intact if growth fails or is discontinuous. */
    block *tail = free_next(owner) ? owner->next : owner;
    size_t room = block_end(tail) - (uintptr_t)ptr;
    if (room < size && tail == last && block_end(tail) == arena_end)
        grow(size - room, 1);
    if (size <= block_end(tail) - (uintptr_t)ptr) {
        if (tail != owner) {
            remove_free(tail);
            merge_next(owner);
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

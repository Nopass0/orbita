/* x86-64 glibc Wayland probe. See qemu-wayland-pair.py for the build.
 * A click runs two pthreads. A second click repeats with a new worker.
 * Only the third click after both successful checks allows exit(0). */
#define _GNU_SOURCE
#include <asm/prctl.h>
#include <cpuid.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/rseq.h>
#include <sys/syscall.h>
#include <unistd.h>
#include <wayland-client.h>
#include "xdg-shell.h"

enum { PHASES = 4, BLOCKS = 512, TERMS = 16384 };
static _Thread_local volatile uint64_t subtotal;

struct team {
    unsigned paired;
    pid_t pid, worker;
    uintptr_t worker_fs;
    atomic_uint ready[2], pulse;
    atomic_uint_fast64_t total;
};

static volatile struct rseq *registration(void) {
    return (volatile struct rseq *)((char *)__builtin_thread_pointer() + __rseq_offset);
}

/* Read two different worker publications in one uninterrupted interval.
 * A timer anywhere between 1 and 4 redirects RIP to 5, discarding this
 * observation. No syscalls inside. Bits 7:0 of each publication identify
 * the worker's actual QEMU APIC (CPUID.1), independent of logical getcpu.
 * Return 0 for abort/no change, 1 for the same APIC, 2 for different APICs. */
static unsigned observe(atomic_uint *pulse) {
    struct rseq_cs cs = {0};
    unsigned result;
    __asm__ volatile(
        "lea 1f(%%rip), %%rax\n\t"
        "mov %%rax, 8(%[cs])\n\t"
        "movq $(4f-1f), 16(%[cs])\n\t"
        "lea 5f(%%rip), %%rax\n\t"
        "mov %%rax, 24(%[cs])\n\t"
        "mov %[cs], %[active]\n\t"
        "1: mov %[pulse], %%esi\n\t"
        "mov $4096, %%ecx\n\t"
        "2: mov %[pulse], %%edi\n\t"
        "cmp %%esi, %%edi\n\t"
        "jne 3f\n\t"
        "dec %%ecx\n\t"
        "jnz 2b\n\t"
        "jmp 5f\n\t"
        "3: mov $1, %%eax\n\t"
        "cpuid\n\t"
        "shr $24, %%ebx\n\t"
        "xor %%ecx, %%ecx\n\t"
        "cmp %%dil, %%bl\n\t"
        "setne %%cl\n\t"
        "inc %%ecx\n\t"
        "4: jmp 6f\n\t"
        ".byte 0x0f, 0xb9, 0x3d\n\t"
        ".long %c[sig]\n\t"
        "5: xor %%ecx, %%ecx\n\t"
        "6: movq $0, %[active]"
        : "=&c"(result), [active] "+m"(registration()->rseq_cs)
        : [cs] "r"(&cs), [pulse] "m"(*pulse), [sig] "i"(RSEQ_SIG)
        : "rax", "rbx", "rdx", "rsi", "rdi", "cc", "memory");
    return result;
}

static int identity(const struct team *team, unsigned worker, pid_t tid, uintptr_t fs) {
    unsigned cpu = ~0u, node = ~0u, expected = worker ? 0 : team->paired;
    uintptr_t base = 0;
    uint64_t mask = 0;
    volatile struct rseq *r = registration();
    return syscall(SYS_gettid) == tid && syscall(SYS_getpid) == team->pid &&
           syscall(SYS_arch_prctl, ARCH_GET_FS, &base) == 0 && base == fs &&
           syscall(SYS_sched_getaffinity, 0, sizeof mask, &mask) == sizeof mask &&
           mask == (team->paired ? 3u : 1u) &&
           syscall(SYS_getcpu, &cpu, &node, NULL) == 0 && cpu == expected && !node &&
           r->cpu_id_start == expected && r->cpu_id == expected &&
           r->node_id == 0 && r->mm_cid == expected && r->rseq_cs == 0;
}

static uint64_t squares(uint64_t n) {
    return (__uint128_t)n * (n + 1) * (2 * n + 1) / 6;
}

/* Sum the even and odd squares independently. Use unsigned arithmetic
 * modulo 2^64 throughout. Keep participating in every barrier on error. */
static int compute(struct team *team, unsigned worker) {
    pid_t tid = gettid();
    uintptr_t fs = (uintptr_t)__builtin_thread_pointer();
    if (worker) {
        team->worker = tid;
        team->worker_fs = fs;
    }
    unsigned seen = 0, block = 0;
    int ok = tid > 0 && (tid != team->pid) == worker;
    subtotal = 0;
    for (unsigned phase = 1; phase <= PHASES; ++phase) {
        ok &= identity(team, worker, tid, fs);
        atomic_store(&team->ready[worker], phase);
        while (atomic_load(&team->ready[!worker]) < phase) {}
        for (unsigned b = 0; b < BLOCKS; ++b) {
            uint64_t before = subtotal;
            uint64_t first = (uint64_t)block * TERMS;
            for (uint64_t j = 1; j <= TERMS; ++j) {
                uint64_t x = 2 * (first + j) - worker;
                subtotal += x * x;
            }
            atomic_fetch_add(&team->total, subtotal - before);
            ++block;
            if (worker) {
                unsigned a, b_id, c, d;
                __cpuid(1, a, b_id, c, d);
                atomic_store(&team->pulse, (block << 8) | (b_id >> 24));
            } else if (!seen) {
                seen = observe(&team->pulse);
            }
        }
        uint64_t n = (uint64_t)block * TERMS;
        uint64_t even = 4 * squares(n);
        ok &= subtotal == (worker ? squares(2 * n) - even : even);
    }
    return ok && identity(team, worker, tid, fs) && (worker || seen == 2 * team->paired);
}

static void *other(void *arg) {
    return compute(arg, 1) ? NULL : arg;
}

static int trial(unsigned paired) {
    struct team team = {.paired = paired, .pid = getpid()};
    uintptr_t fs = (uintptr_t)__builtin_thread_pointer();
    pthread_t thread;
    if (__rseq_size < 20 || !identity(&team, 0, team.pid, fs) ||
        pthread_create(&thread, NULL, other, &team)) return 1;
    int ok = compute(&team, 0);
    void *status;
    if (pthread_join(thread, &status) || status) return 2;
    if (!ok || !identity(&team, 0, team.pid, fs) || team.worker_fs == fs ||
        team.worker == team.pid || (atomic_load(&team.pulse) >> 8) != PHASES * BLOCKS ||
        atomic_load(&team.total) != squares(2ULL * PHASES * BLOCKS * TERMS)) return 3;
    return 0;
}

enum { WIDTH = 960, HEIGHT = 600, PIXELS = WIDTH * HEIGHT };
static struct wl_compositor *compositor;
static struct wl_shm *shm;
static struct wl_seat *seat;
static struct xdg_wm_base *shell;
static unsigned clicks, configured, closed;

static void global(void *data, struct wl_registry *reg, uint32_t name,
                   const char *iface, uint32_t version) {
    (void)data; (void)version;
    if (!strcmp(iface, "wl_compositor"))
        compositor = wl_registry_bind(reg, name, &wl_compositor_interface, 1);
    if (!strcmp(iface, "wl_shm"))
        shm = wl_registry_bind(reg, name, &wl_shm_interface, 1);
    if (!strcmp(iface, "wl_seat"))
        seat = wl_registry_bind(reg, name, &wl_seat_interface, 1);
    if (!strcmp(iface, "xdg_wm_base"))
        shell = wl_registry_bind(reg, name, &xdg_wm_base_interface, 1);
}

static void removed(void *data, struct wl_registry *reg, uint32_t name) {
    (void)data; (void)reg; (void)name;
}

static void ping(void *data, struct xdg_wm_base *wm, uint32_t serial) {
    (void)data;
    xdg_wm_base_pong(wm, serial);
}

static void configure(void *data, struct xdg_surface *surface, uint32_t serial) {
    (void)data;
    xdg_surface_ack_configure(surface, serial);
    configured = 1;
}

static void resize(void *data, struct xdg_toplevel *top, int32_t width,
                   int32_t height, struct wl_array *states) {
    (void)data; (void)top; (void)width; (void)height; (void)states;
}

static void closing(void *data, struct xdg_toplevel *top) {
    (void)data; (void)top;
    closed = 1;
}

static void enter(void *data, struct wl_pointer *p, uint32_t serial,
                  struct wl_surface *s, wl_fixed_t x, wl_fixed_t y) {
    (void)data; (void)p; (void)serial; (void)s; (void)x; (void)y;
}

static void leave(void *data, struct wl_pointer *p, uint32_t serial, struct wl_surface *s) {
    (void)data; (void)p; (void)serial; (void)s;
}

static void motion(void *data, struct wl_pointer *p, uint32_t time, wl_fixed_t x, wl_fixed_t y) {
    (void)data; (void)p; (void)time; (void)x; (void)y;
}

static void button(void *data, struct wl_pointer *p, uint32_t serial, uint32_t time,
                   uint32_t key, uint32_t state) {
    (void)data; (void)p; (void)serial; (void)time;
    if (key == 0x110 && state == WL_POINTER_BUTTON_STATE_RELEASED) ++clicks;
}

static void axis(void *data, struct wl_pointer *p, uint32_t time, uint32_t id, wl_fixed_t value) {
    (void)data; (void)p; (void)time; (void)id; (void)value;
}

static const struct wl_registry_listener registry_events = {global, removed};
static const struct xdg_wm_base_listener shell_events = {ping};
static const struct xdg_surface_listener surface_events = {configure};
static const struct xdg_toplevel_listener top_events = {.configure = resize, .close = closing};
static const struct wl_pointer_listener pointer_events = {
    .enter = enter, .leave = leave, .motion = motion, .button = button, .axis = axis
};

int main(void) {
    unsigned paired = ~0u;
    if (syscall(SYS_getcpu, &paired, NULL, NULL) || paired > 1) return 10;
    struct wl_display *display = wl_display_connect(NULL);
    if (!display) return 11;
    struct wl_registry *reg = wl_display_get_registry(display);
    if (!reg || wl_registry_add_listener(reg, &registry_events, NULL) ||
        wl_display_roundtrip(display) < 0 || !compositor || !shm || !shell || !seat) return 12;
    struct wl_pointer *pointer = wl_seat_get_pointer(seat);
    struct wl_surface *surface = wl_compositor_create_surface(compositor);
    if (!pointer || !surface || wl_pointer_add_listener(pointer, &pointer_events, NULL) ||
        xdg_wm_base_add_listener(shell, &shell_events, NULL)) return 13;
    struct xdg_surface *xdg = xdg_wm_base_get_xdg_surface(shell, surface);
    if (!xdg || xdg_surface_add_listener(xdg, &surface_events, NULL)) return 14;
    struct xdg_toplevel *top = xdg_surface_get_toplevel(xdg);
    if (!top || xdg_toplevel_add_listener(top, &top_events, NULL)) return 15;
    wl_surface_commit(surface);
    while (!configured && !closed)
        if (wl_display_dispatch(display) < 0) return 16;

    /* A separate buffer per state keeps published pixels immutable. */
    int fd = memfd_create("pair", MFD_CLOEXEC);
    int size = 3 * PIXELS * 4;
    if (fd < 0 || ftruncate(fd, size)) return 17;
    uint32_t *pixels = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (pixels == MAP_FAILED) return 18;
    struct wl_shm_pool *pool = wl_shm_create_pool(shm, fd, size);
    if (!pool) return 19;
    close(fd);
    const uint32_t colors[] = {0x2463df, paired ? 0x21bc6d : 0xe39526,
                              paired ? 0x14bed5 : 0xac4ed8};
    for (unsigned i = 0; i < 3; ++i) {
        if (i) {
            int error = trial(paired);
            if (error) return 20 + error;
        }
        struct wl_buffer *buffer = wl_shm_pool_create_buffer(
            pool, i * PIXELS * 4, WIDTH, HEIGHT, WIDTH * 4, WL_SHM_FORMAT_XRGB8888);
        if (!buffer) return 24;
        for (unsigned j = 0; j < PIXELS; ++j) pixels[i * PIXELS + j] = colors[i];
        wl_surface_attach(surface, buffer, 0, 0);
        wl_surface_damage(surface, 0, 0, WIDTH, HEIGHT);
        wl_surface_commit(surface);
        while (clicks == i && !closed)
            if (wl_display_dispatch(display) < 0) return 25;
        if (closed || clicks != i + 1) return 26;
        wl_buffer_destroy(buffer);
    }
    wl_shm_pool_destroy(pool);
    wl_display_disconnect(display);
    return 0;
}

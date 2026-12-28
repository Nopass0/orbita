/* Exercise the cooperative C11 thread subset with renamed SDK symbols. */
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>
#include "../../sdk/c/thread_fp.h"

/* Exercise orb_switch directly. A normal C call to thrd_yield may already
 * clobber caller-saved vector registers before reaching the switch. */
extern unsigned char orb_thread_avx;
extern void switch_vectors(const uint64_t *, uint64_t *, orb_fp_state *, const orb_fp_state *);
__asm__(
    ".text\n"
    "switch_vectors:\n"
    "  pushq %rsi\n"
    "  subq $16, %rsp\n"
    "  .irp reg,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15\n"
    "    vmovdqu 32*\\reg(%rdi), %ymm\\reg\n"
    "  .endr\n"
    "  movq %rsp, %rdi\n" /* saved_rsp slot */
    "  leaq -56(%rsp), %rsi\n" /* resume here after call + six GPR pushes */
    "  call orb_switch\n"
    "  addq $16, %rsp\n"
    "  popq %rsi\n"
    "  .irp reg,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15\n"
    "    vmovdqu %ymm\\reg, 32*\\reg(%rsi)\n"
    "  .endr\n"
    "  vzeroupper\n"
    "  ret\n"
);

static void check_vectors(void) {
    assert(orb_thread_avx == !!__builtin_cpu_supports("avx"));
    if (!orb_thread_avx) return;
    struct {
        _Alignas(64) unsigned char pad[16];
        orb_fp_state regs; /* deliberately 16 mod 64 */
    } saved, blank;
    __asm__ volatile("fxsave64 %0" : "=m"(blank.regs.fx));
    memset(blank.regs.fx + 160, 0, 16 * 16);
    memset(blank.regs.ymm_hi, 0, sizeof blank.regs.ymm_hi);
    uint64_t seed[64], observed[64];
    for (unsigned i = 0; i < 64; ++i) seed[i] = i + 1;
    switch_vectors(seed, observed, &saved.regs, &blank.regs);
    for (unsigned i = 0; i < 64; ++i) assert(observed[i] == 0);
    for (unsigned i = 0; i < 16; ++i)
        assert(!memcmp(saved.regs.ymm_hi[i], seed + 4 * i + 2, 16));
    switch_vectors(observed, observed, &blank.regs, &saved.regs);
    assert(!memcmp(observed, seed, sizeof seed));
}

typedef uintptr_t thrd_t;
typedef int (*thrd_start_t)(void *);
typedef struct { void *owner; int recursive; int count; } mtx_t;
typedef struct { int waiting; } cnd_t;
typedef struct { int state; } once_flag;
typedef unsigned tss_t;
typedef void (*tss_dtor_t)(void *);

#define ONCE_FLAG_INIT { 0 }
#define mtx_plain 0
#define mtx_recursive 1
enum { thrd_success = 0, thrd_busy = 1, thrd_error = 2, thrd_nomem = 3, thrd_timeout = 4 };

int orb_test_thrd_create(thrd_t *, thrd_start_t, void *);
int orb_test_thrd_join(thrd_t, int *);
int orb_test_thrd_equal(thrd_t, thrd_t);
thrd_t orb_test_thrd_current(void);
int orb_test_thrd_sleep(const struct timespec *, struct timespec *);
void orb_test_thrd_yield(void);
int orb_test_mtx_init(mtx_t *, int);
int orb_test_mtx_lock(mtx_t *);
int orb_test_mtx_trylock(mtx_t *);
int orb_test_mtx_unlock(mtx_t *);
void orb_test_mtx_destroy(mtx_t *);
int orb_test_cnd_init(cnd_t *);
int orb_test_cnd_signal(cnd_t *);
int orb_test_cnd_broadcast(cnd_t *);
int orb_test_cnd_wait(cnd_t *, mtx_t *);
void orb_test_cnd_destroy(cnd_t *);
void orb_test_call_once(once_flag *, void (*)(void));
int orb_test_tss_create(tss_t *, tss_dtor_t);
void *orb_test_tss_get(tss_t);
int orb_test_tss_set(tss_t, void *);
void orb_test_tss_delete(tss_t);

enum clock_mode { NORMAL_CLOCK, STOPPED_CLOCK, STEPPED_CLOCK, REVERSED_CLOCK, WRAPPING_CLOCK };
static enum clock_mode sleep_clock;
static unsigned clock_reads;

static int network_sleeps;
int64_t orb_net_sleep(uint64_t deadline, int check_only) {
    assert(deadline == 42 && !check_only);
    ++network_sleeps;
    return 1;
}
int64_t orb_park_network(uint64_t deadline);
uint64_t orb_std_millis(void) {
    if (sleep_clock == STOPPED_CLOCK) return 7;
    if (sleep_clock == STEPPED_CLOCK) return 7 + clock_reads++;
    if (sleep_clock == REVERSED_CLOCK) return clock_reads++ == 0 ? 7 : 6;
    if (sleep_clock == WRAPPING_CLOCK) return clock_reads++ == 0 ? UINT64_MAX : 0;
    return (uint64_t)clock() * 1000 / CLOCKS_PER_SEC;
}

static void check_sleep_clock(void) {
    const struct timespec delay = {0, 1000000};
    const struct timespec sub_ms = {0, 999999};
    const struct timespec zero = {0, 0};
    const struct timespec too_long = {INT64_MAX, 0};
    const struct timespec bad_nanos = {0, 1000000000};
    struct timespec remaining = {38, 742};

    sleep_clock = STOPPED_CLOCK;
    assert(orb_test_thrd_sleep(&delay, &remaining) < 0);
    assert(remaining.tv_sec == 38 && remaining.tv_nsec == 742);
    assert(orb_test_thrd_sleep(&zero, &remaining) == 0);
    assert(remaining.tv_sec == 0 && remaining.tv_nsec == 0);

    sleep_clock = STEPPED_CLOCK;
    clock_reads = 0;
    assert(orb_test_thrd_sleep(&sub_ms, NULL) == 0);
    assert(clock_reads >= 3);
    clock_reads = 0;
    assert(orb_test_thrd_sleep(&too_long, NULL) < 0);
    assert(clock_reads == 0);
    remaining = (struct timespec){38, 742};
    assert(orb_test_thrd_sleep(&bad_nanos, &remaining) == -2);
    assert(orb_test_thrd_sleep(NULL, &remaining) == -2);
    assert(remaining.tv_sec == 38 && remaining.tv_nsec == 742);
    assert(clock_reads == 0);

    sleep_clock = REVERSED_CLOCK;
    clock_reads = 0;
    assert(orb_test_thrd_sleep(&delay, NULL) < 0);
    assert(clock_reads == 2);

    sleep_clock = WRAPPING_CLOCK;
    clock_reads = 0;
    assert(orb_test_thrd_sleep(&delay, &remaining) == -2);
    assert(clock_reads == 2);
    assert(remaining.tv_sec == 38 && remaining.tv_nsec == 742);
    sleep_clock = NORMAL_CLOCK;
}

static int body(void *argument) {
    int *value = argument;
    for (int i = 0; i < 3; ++i) {
        *value += 1;
        orb_test_thrd_yield();
    }
    return *value;
}

static mtx_t mutex;
static cnd_t condition;
static int ready;
static int consumed;
static int consumer(void *unused) {
    (void)unused;
    orb_test_mtx_lock(&mutex);
    while (!ready) orb_test_cnd_wait(&condition, &mutex);
    consumed = 99;
    orb_test_mtx_unlock(&mutex);
    return 0;
}
static int producer(void *unused) {
    (void)unused;
    orb_test_mtx_lock(&mutex);
    ready = 1;
    orb_test_cnd_broadcast(&condition);
    orb_test_mtx_unlock(&mutex);
    return 0;
}

static int once_hits;
static void once_body(void) { ++once_hits; }

static int destructor_hits;
static void destructor(void *value) {
    assert(value == (void *)&destructor_hits);
    ++destructor_hits;
}

int main(void) {
    assert(orb_park_network(42) == 0 && network_sleeps == 1);
    check_vectors();
    thrd_t thread;
    int value = 0;
    assert(orb_test_thrd_create(&thread, body, &value) == thrd_success);
    int result = -1;
    assert(orb_test_thrd_join(thread, &result) == thrd_success);
    assert(result == 3 && value == 3);
    assert(orb_test_thrd_equal(orb_test_thrd_current(), orb_test_thrd_current()));

    assert(orb_test_mtx_init(&mutex, mtx_plain) == thrd_success);
    assert(orb_test_cnd_init(&condition) == thrd_success);
    thrd_t consumer_thread, producer_thread;
    assert(orb_test_thrd_create(&consumer_thread, consumer, 0) == thrd_success);
    assert(orb_test_thrd_create(&producer_thread, producer, 0) == thrd_success);
    assert(orb_test_thrd_join(producer_thread, 0) == thrd_success);
    assert(orb_test_thrd_join(consumer_thread, 0) == thrd_success);
    assert(consumed == 99);
    orb_test_mtx_destroy(&mutex);
    orb_test_cnd_destroy(&condition);

    once_flag once = ONCE_FLAG_INIT;
    orb_test_call_once(&once, once_body);
    orb_test_call_once(&once, once_body);
    assert(once_hits == 1);

    tss_t key;
    assert(orb_test_tss_create(&key, destructor) == thrd_success);
    assert(orb_test_tss_set(key, &destructor_hits) == thrd_success);
    assert(orb_test_tss_get(key) == &destructor_hits);
    orb_test_tss_delete(key);
    assert(orb_test_tss_get(key) == NULL);

    const struct timespec delay = {0, 1000000};
    assert(orb_test_thrd_sleep(&delay, 0) == 0);
    check_sleep_clock();
    printf("C threads: create/join, mutex, condvar, once, tss and sleep checked\n");
    return 0;
}

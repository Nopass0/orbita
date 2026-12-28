/* Cooperative C11 threads on one kernel thread. A context switch saves the
 * SysV callee-saved registers on the running thread's own stack. */
#include "threads.h"
#include "thread_fp.h"
#include "stdlib.h"
#include "string.h"
#include "errno.h"

extern uint64_t orb_std_millis(void);

enum {
    ORB_THREAD_LIMIT = 16,
    ORB_STACK_SIZE = 32 * 1024,
    ORB_TSS_LIMIT = 32
};

enum thread_state {
    THREAD_UNUSED = 0,
    THREAD_RUNNABLE,
    THREAD_RUNNING,
    THREAD_BLOCKED,
    THREAD_FINISHED
};

enum wait_kind { WAIT_NONE = 0, WAIT_MUTEX, WAIT_CONDITION, WAIT_JOIN, WAIT_ONCE, WAIT_NETWORK };

typedef struct orb_thread {
    void *saved_rsp;
    orb_fp_state fp_state;
    int error_slot;
    unsigned char *stack;
    thrd_start_t start;
    void *argument;
    int result;
    int state;
    int detached;
    void *waiting_on;
    int wait_kind;
    uint64_t network_deadline;
    int64_t network_result;
    void *tls[ORB_TSS_LIMIT];
    struct orb_thread *next;
} orb_thread;

/* Save callee-saved registers, publish the stack pointer, restore another. */
extern void orb_switch(void **save, void *restore, void *save_fp, const void *restore_fp);
__asm__(
    ".text\n"
    ".globl orb_switch\n"
    "orb_switch:\n"
    "  pushq %rbp\n"
    "  pushq %rbx\n"
    "  pushq %r12\n"
    "  pushq %r13\n"
    "  pushq %r14\n"
    "  pushq %r15\n"
    ORB_SAVE_FP("%rdx")
    ORB_RESTORE_FP("%rcx")
    "  movq %rsp, (%rdi)\n"
    "  movq %rsi, %rsp\n"
    "  popq %r15\n"
    "  popq %r14\n"
    "  popq %r13\n"
    "  popq %r12\n"
    "  popq %rbx\n"
    "  popq %rbp\n"
    "  ret\n"
);

static orb_thread orb_main_thread;
static orb_thread *orb_slots[ORB_THREAD_LIMIT];
static int orb_slot_count;
static int orb_current_slot;
static int orb_initialized;
unsigned char orb_thread_avx;
static orb_thread *orb_zombies;
static tss_dtor_t orb_tss_destructors[ORB_TSS_LIMIT];
static int orb_tss_used[ORB_TSS_LIMIT];

static orb_thread *orb_current_thread(void);

static int avx_enabled(void) {
    const unsigned required = (1u << 26) | (1u << 27) | (1u << 28); /* XSAVE, OSXSAVE, AVX */
    unsigned eax = 1, ecx = 0;
    __asm__ volatile("cpuid" : "+a"(eax), "+c"(ecx) : : "rbx", "rdx");
    if ((ecx & required) != required) return 0;
    /* XGETBV would fault without OSXSAVE. Require both SSE and YMM in XCR0. */
    __asm__ volatile("xgetbv" : "=a"(eax) : "c"(0) : "rdx");
    return (eax & 6u) == 6u;
}

void orb_thread_init(void) {
    if (orb_initialized) return;
    orb_thread_avx = avx_enabled();
    memset(&orb_main_thread, 0, sizeof orb_main_thread);
    orb_main_thread.state = THREAD_RUNNING;
    orb_slots[0] = &orb_main_thread;
    orb_slot_count = 1;
    orb_current_slot = 0;
    orb_initialized = 1;
}

static orb_thread *orb_current_thread(void) {
    orb_thread_init();
    return orb_slots[orb_current_slot];
}

/* Used by errno.c when the thread runtime is linked. */
int *orb_thread_errno(void) {
    return &orb_current_thread()->error_slot;
}

static void orb_reap(void) {
    while (orb_zombies) {
        orb_thread *dead = orb_zombies;
        orb_zombies = dead->next;
        free(dead->stack);
        free(dead);
    }
}

/* Next runnable slot after the current one, wrapping like round-robin. */
static int orb_pick(void) {
    for (int i = 1; i <= orb_slot_count; ++i) {
        const int index = (orb_current_slot + i) % orb_slot_count;
        orb_thread *candidate = orb_slots[index];
        if (candidate && candidate->state == THREAD_RUNNABLE) return index;
    }
    return -1;
}

static void orb_switch_to(int index) {
    if (index == orb_current_slot) {
        orb_slots[index]->state = THREAD_RUNNING;
        return;
    }
    orb_thread *previous = orb_slots[orb_current_slot];
    orb_thread *next = orb_slots[index];
    orb_current_slot = index;
    next->state = THREAD_RUNNING;
    orb_switch(&previous->saved_rsp, next->saved_rsp, &previous->fp_state, &next->fp_state);
}

extern int64_t orb_net_sleep(uint64_t deadline, int check_only);

/* Sleep only when no sibling can run. A single IRQ or local stack change
 * wakes every interested thread to recheck its own readiness predicate. */
static int orb_pick_with_network(void) {
    int next = orb_pick();
    int waiting = 0;
    uint64_t deadline = 0;
    for (int i = 0; i < orb_slot_count; ++i) {
        orb_thread *t = orb_slots[i];
        if (!t || t->state != THREAD_BLOCKED || t->wait_kind != WAIT_NETWORK) continue;
        waiting = 1;
        if (t->network_deadline && (!deadline || t->network_deadline < deadline))
            deadline = t->network_deadline;
    }
    if (!waiting) return next;
    int64_t result = orb_net_sleep(deadline, next >= 0);
    if (!result && next >= 0) return next;
    for (int i = 0; i < orb_slot_count; ++i) {
        orb_thread *t = orb_slots[i];
        if (!t || t->state != THREAD_BLOCKED || t->wait_kind != WAIT_NETWORK) continue;
        t->network_result = result < 0 ? result : 0;
        t->state = THREAD_RUNNABLE;
        t->wait_kind = WAIT_NONE;
    }
    return orb_pick();
}

/* Run other threads until this one is runnable again or nothing can run. */
static void orb_schedule(void) {
    orb_reap();
    const int next = orb_pick_with_network();
    if (next < 0) {
        orb_thread *current = orb_current_thread();
        if (current->state == THREAD_BLOCKED) abort(); /* deadlock */
        current->state = THREAD_RUNNING;
        return;
    }
    orb_switch_to(next);
}

int64_t orb_park_network(uint64_t deadline) {
    orb_thread *self = orb_current_thread();
    self->network_deadline = deadline;
    self->wait_kind = WAIT_NETWORK;
    self->state = THREAD_BLOCKED;
    orb_schedule();
    return self->network_result;
}

static void orb_wake(int kind, const void *object, int all) {
    for (int i = 0; i < orb_slot_count; ++i) {
        orb_thread *thread = orb_slots[i];
        if (!thread || thread->state != THREAD_BLOCKED) continue;
        if (thread->wait_kind != kind || thread->waiting_on != object) continue;
        thread->state = THREAD_RUNNABLE;
        thread->wait_kind = WAIT_NONE;
        thread->waiting_on = NULL;
        if (!all) break;
    }
}

static void orb_thread_finish(int result) __attribute__((noreturn));
static void orb_thread_entry(void) __attribute__((noreturn));

static int orb_prepare_stack(orb_thread *thread, size_t size) {
    thread->stack = malloc(size);
    if (thread->stack == NULL) return thrd_nomem;
    uintptr_t top = ((uintptr_t)thread->stack + size) & ~(uintptr_t)15;
    top -= 8; /* rsp % 16 == 8 at a normal function entry */
    uint64_t *frame = (uint64_t *)(top - 8);
    frame[0] = (uint64_t)(uintptr_t)orb_thread_entry;
    frame -= 6; /* six saved-register slots below the return address */
    for (int i = 0; i < 6; ++i) frame[i] = 0;
    /* Inherit the creator's environment with an empty x87 register stack.
     * Only fx is overwritten, leaving the calloc-initialized upper lanes zero. */
    __asm__ volatile("fxsave64 %0" : "=m"(thread->fp_state.fx));
    thread->fp_state.fx[4] = 0;
    thread->fp_state.fx[3] &= ~0x38u;
    thread->saved_rsp = frame;
    return thrd_success;
}

static void orb_thread_finish(int result) __attribute__((noreturn));
static void orb_thread_entry(void) __attribute__((noreturn));

static void orb_thread_finish(int result) {
    orb_thread *self = orb_current_thread();
    self->result = result;
    for (int round = 0; round < TSS_DTOR_ITERATIONS; ++round) {
        int ran = 0;
        for (int key = 0; key < ORB_TSS_LIMIT; ++key) {
            if (orb_tss_destructors[key] && self->tls[key]) {
                void *value = self->tls[key];
                self->tls[key] = NULL;
                orb_tss_destructors[key](value);
                ran = 1;
            }
        }
        if (!ran) break;
    }
    self->state = THREAD_FINISHED;
    orb_wake(WAIT_JOIN, self, 1);
    if (self->detached) {
        orb_slots[orb_current_slot] = NULL;
        self->next = orb_zombies;
        orb_zombies = self;
    }
    const int next = orb_pick_with_network();
    if (next < 0) abort(); /* last thread finished while others are blocked */
    orb_thread *target = orb_slots[next];
    orb_current_slot = next;
    target->state = THREAD_RUNNING;
    void *discard = NULL;
    orb_switch(&discard, target->saved_rsp, &self->fp_state, &target->fp_state);
    __builtin_unreachable();
}

static void orb_thread_entry(void) {
    orb_thread *self = orb_current_thread();
    orb_thread_finish(self->start(self->argument));
}

int thrd_create(thrd_t *thread, thrd_start_t start, void *argument) {
    return orb_thrd_create_stack(thread, start, argument, ORB_STACK_SIZE);
}

int orb_thrd_create_stack(thrd_t *thread, thrd_start_t start, void *argument, size_t size) {
    if (size < ORB_STACK_SIZE) size = ORB_STACK_SIZE;
    orb_thread_init();
    orb_reap();
    if (thread == NULL || start == NULL) return thrd_error;
    int slot = -1;
    for (int i = 0; i < ORB_THREAD_LIMIT; ++i) {
        if (orb_slots[i] == NULL) { slot = i; break; }
    }
    if (slot < 0) return thrd_nomem;
    orb_thread *created = calloc(1, sizeof *created);
    if (created == NULL) return thrd_nomem;
    created->start = start;
    created->argument = argument;
    created->state = THREAD_RUNNABLE;
    if (orb_prepare_stack(created, size) != thrd_success) {
        free(created);
        return thrd_nomem;
    }
    orb_slots[slot] = created;
    if (slot >= orb_slot_count) orb_slot_count = slot + 1;
    *thread = (thrd_t)(uintptr_t)created;
    return thrd_success;
}

int thrd_join(thrd_t handle, int *result) {
    orb_thread_init();
    orb_thread *target = (orb_thread *)handle;
    if (target == NULL || target == orb_current_thread() || target->detached) return thrd_error;
    while (target->state != THREAD_FINISHED) {
        orb_thread *self = orb_current_thread();
        self->waiting_on = target;
        self->wait_kind = WAIT_JOIN;
        self->state = THREAD_BLOCKED;
        orb_schedule();
    }
    if (result != NULL) *result = target->result;
    for (int i = 0; i < orb_slot_count; ++i) {
        if (orb_slots[i] == target) orb_slots[i] = NULL;
    }
    free(target->stack);
    free(target);
    return thrd_success;
}

int thrd_detach(thrd_t handle) {
    orb_thread_init();
    orb_thread *target = (orb_thread *)handle;
    if (target == NULL || target->detached) return thrd_error;
    target->detached = 1;
    if (target->state == THREAD_FINISHED) {
        for (int i = 0; i < orb_slot_count; ++i) {
            if (orb_slots[i] == target) orb_slots[i] = NULL;
        }
        target->next = orb_zombies;
        orb_zombies = target;
    }
    return thrd_success;
}

int thrd_equal(thrd_t left, thrd_t right) {
    return left == right;
}

thrd_t thrd_current(void) {
    return (thrd_t)(uintptr_t)orb_current_thread();
}

void thrd_exit(int result) {
    orb_thread_finish(result);
}

int thrd_sleep(const struct timespec *duration, struct timespec *remaining) {
    if (duration == NULL || duration->tv_sec < 0 || duration->tv_nsec < 0
        || duration->tv_nsec >= 1000000000L) return -2;
    const uint64_t seconds = (uint64_t)duration->tv_sec;
    const uint64_t nanos = (uint64_t)duration->tv_nsec;
    if (seconds != 0 || nanos != 0) {
        /* TIME_MS reports completed milliseconds. A new tick can arrive
         * immediately after the first sample, so allow an extra tick. */
        const uint64_t rounded = (nanos + 999999) / 1000000 + 1;
        if (seconds > (UINT64_MAX - rounded) / 1000) return -2;
        const uint64_t delay = seconds * 1000 + rounded;
        const uint64_t start = orb_std_millis();
        uint64_t last = start;
        unsigned stalled = 0;
        while (last - start < delay) {
            thrd_yield();
            const uint64_t now = orb_std_millis();
            if (now < last) return -2;
            if (now > last) {
                last = now;
                stalled = 0;
            } else if (++stalled > 100000) {
                return -2; /* the requested delay was not observed */
            }
        }
    }
    if (remaining != NULL) { remaining->tv_sec = 0; remaining->tv_nsec = 0; }
    return 0;
}

void thrd_yield(void) {
    orb_thread *self = orb_current_thread();
    self->state = THREAD_RUNNABLE;
    orb_schedule();
}

int mtx_init(mtx_t *mutex, int type) {
    if (mutex == NULL || (type & ~(mtx_plain | mtx_recursive | mtx_timed))) return thrd_error;
    mutex->owner = NULL;
    mutex->recursive = (type & mtx_recursive) != 0;
    mutex->count = 0;
    return thrd_success;
}

int mtx_lock(mtx_t *mutex) {
    if (mutex == NULL) return thrd_error;
    orb_thread *self = orb_current_thread();
    for (;;) {
        if (mutex->owner == NULL) {
            mutex->owner = self;
            return thrd_success;
        }
        if (mutex->owner == self) {
            if (!mutex->recursive) return thrd_error;
            ++mutex->count;
            return thrd_success;
        }
        self->waiting_on = mutex;
        self->wait_kind = WAIT_MUTEX;
        self->state = THREAD_BLOCKED;
        orb_schedule();
    }
}

int mtx_trylock(mtx_t *mutex) {
    if (mutex == NULL) return thrd_error;
    orb_thread *self = orb_current_thread();
    if (mutex->owner == NULL) {
        mutex->owner = self;
        return thrd_success;
    }
    if (mutex->owner == self && mutex->recursive) {
        ++mutex->count;
        return thrd_success;
    }
    return thrd_busy;
}

int mtx_unlock(mtx_t *mutex) {
    if (mutex == NULL) return thrd_error;
    orb_thread *self = orb_current_thread();
    if (mutex->owner != self) return thrd_error;
    if (mutex->count > 0) {
        --mutex->count;
        return thrd_success;
    }
    mutex->owner = NULL;
    orb_wake(WAIT_MUTEX, mutex, 0);
    return thrd_success;
}

void mtx_destroy(mtx_t *mutex) {
    if (mutex != NULL) mutex->owner = NULL;
}

int cnd_init(cnd_t *condition) {
    if (condition == NULL) return thrd_error;
    condition->waiting = 0;
    return thrd_success;
}

int cnd_signal(cnd_t *condition) {
    if (condition == NULL) return thrd_error;
    orb_wake(WAIT_CONDITION, condition, 0);
    return thrd_success;
}

int cnd_broadcast(cnd_t *condition) {
    if (condition == NULL) return thrd_error;
    orb_wake(WAIT_CONDITION, condition, 1);
    return thrd_success;
}

int cnd_wait(cnd_t *condition, mtx_t *mutex) {
    if (condition == NULL || mutex == NULL) return thrd_error;
    if (mutex->owner != orb_current_thread()) return thrd_error;
    mtx_unlock(mutex);
    orb_thread *self = orb_current_thread();
    ++condition->waiting;
    self->waiting_on = condition;
    self->wait_kind = WAIT_CONDITION;
    self->state = THREAD_BLOCKED;
    orb_schedule();
    --condition->waiting;
    mtx_lock(mutex);
    return thrd_success;
}

void cnd_destroy(cnd_t *condition) {
    if (condition != NULL) condition->waiting = 0;
}

void call_once(once_flag *flag, void (*function)(void)) {
    if (flag == NULL || function == NULL) return;
    if (flag->state == 2) return;
    if (flag->state == 1) {
        while (flag->state == 1) {
            orb_thread *self = orb_current_thread();
            self->waiting_on = flag;
            self->wait_kind = WAIT_ONCE;
            self->state = THREAD_BLOCKED;
            orb_schedule();
        }
        return;
    }
    flag->state = 1;
    function();
    flag->state = 2;
    orb_wake(WAIT_ONCE, flag, 1);
}

int tss_create(tss_t *key, tss_dtor_t destructor) {
    if (key == NULL) return thrd_error;
    for (int i = 0; i < ORB_TSS_LIMIT; ++i) {
        if (orb_tss_used[i]) continue;
        orb_tss_used[i] = 1;
        orb_tss_destructors[i] = destructor;
        *key = (tss_t)i;
        return thrd_success;
    }
    return thrd_error;
}

void *tss_get(tss_t key) {
    if (key >= ORB_TSS_LIMIT || !orb_tss_used[key]) return NULL;
    return orb_current_thread()->tls[key];
}

int tss_set(tss_t key, void *value) {
    if (key >= ORB_TSS_LIMIT || !orb_tss_used[key]) return thrd_error;
    orb_current_thread()->tls[key] = value;
    return thrd_success;
}

void tss_delete(tss_t key) {
    if (key >= ORB_TSS_LIMIT) return;
    for (int i = 0; i < orb_slot_count; ++i) {
        if (orb_slots[i]) orb_slots[i]->tls[key] = NULL;
    }
    orb_tss_used[key] = 0;
    orb_tss_destructors[key] = NULL;
}

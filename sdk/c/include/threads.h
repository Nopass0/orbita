#ifndef ORBITA_FREESTANDING_THREADS_H
#define ORBITA_FREESTANDING_THREADS_H

/* C11 threads as cooperative user-space threads on the single kernel thread
 * of an Orbita application. A thread runs until it yields, blocks or exits;
 * there is no preemption. Mutex and condition waits run other threads. */
#include <stdint.h>
#include <time.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef uintptr_t thrd_t;
typedef int (*thrd_start_t)(void *);
typedef unsigned tss_t;
typedef void (*tss_dtor_t)(void *);

/* Public objects stay plain data; the implementation interprets the fields. */
typedef struct orb_mtx { void *owner; int recursive; int count; } mtx_t;
typedef struct orb_cnd { int waiting; } cnd_t;
typedef struct orb_once_flag { int state; } once_flag;

#define ONCE_FLAG_INIT { 0 }
#define mtx_plain 0
#define mtx_recursive 1
#define mtx_timed 2

enum {
    thrd_success = 0,
    thrd_busy = 1,
    thrd_error = 2,
    thrd_nomem = 3,
    thrd_timeout = 4
};
#define TSS_DTOR_ITERATIONS 4

int thrd_create(thrd_t *thread, thrd_start_t start, void *argument);
/* Orbita extension used by Rust thread::Builder to request a stack size. */
int orb_thrd_create_stack(thrd_t *thread, thrd_start_t start, void *argument, size_t size);
int thrd_join(thrd_t thread, int *result);
int thrd_detach(thrd_t thread);
int thrd_equal(thrd_t left, thrd_t right);
thrd_t thrd_current(void);
#ifdef __cplusplus
[[noreturn]] void thrd_exit(int result);
#else
_Noreturn void thrd_exit(int result);
#endif
/* Zero after a completed wait (or zero duration). -2 on invalid duration,
 * overflow, or an unavailable/regressing millisecond clock; on failure
 * remaining is unchanged. Signal interruption is not supported. */
int thrd_sleep(const struct timespec *duration, struct timespec *remaining);
void thrd_yield(void);

int mtx_init(mtx_t *mutex, int type);
int mtx_lock(mtx_t *mutex);
int mtx_trylock(mtx_t *mutex);
int mtx_unlock(mtx_t *mutex);
void mtx_destroy(mtx_t *mutex);

int cnd_init(cnd_t *condition);
int cnd_signal(cnd_t *condition);
int cnd_broadcast(cnd_t *condition);
int cnd_wait(cnd_t *condition, mtx_t *mutex);
void cnd_destroy(cnd_t *condition);

void call_once(once_flag *flag, void (*function)(void));

int tss_create(tss_t *key, tss_dtor_t destructor);
void *tss_get(tss_t key);
int tss_set(tss_t key, void *value);
void tss_delete(tss_t key);

#ifdef __cplusplus
}
#endif

#endif

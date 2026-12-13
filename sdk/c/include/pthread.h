#ifndef ORBITA_FREESTANDING_PTHREAD_H
#define ORBITA_FREESTANDING_PTHREAD_H

/* POSIX threads layered over the SDK C11 threads. Each process is still a
 * single address space with cooperative-preemptive user threads; fork and
 * signals are not part of this facade. */
#include <stddef.h>
#include <stdint.h>
#include <threads.h>
#include <time.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef uintptr_t pthread_t;
typedef int pthread_key_t;
typedef struct { mtx_t mutex; } pthread_mutex_t;
typedef struct { cnd_t condition; int clock; unsigned long generation; } pthread_cond_t;
typedef struct { int state; } pthread_once_t;
typedef struct { int type; } pthread_mutexattr_t;
typedef struct { int clock; } pthread_condattr_t;
typedef struct { int detachstate; size_t stacksize; } pthread_attr_t;

#define PTHREAD_MUTEX_INITIALIZER { { 0, 0, 0 } }
#define PTHREAD_COND_INITIALIZER { { 0 }, 0, 0 }
#define PTHREAD_ONCE_INIT { 0 }

#define PTHREAD_CREATE_JOINABLE 0
#define PTHREAD_CREATE_DETACHED 1

#define PTHREAD_CANCEL_ENABLE 0
#define PTHREAD_CANCEL_DISABLE 1
#define PTHREAD_CANCEL_DEFERRED 0
#define PTHREAD_CANCEL_ASYNCHRONOUS 1

#define PTHREAD_MUTEX_NORMAL 0
#define PTHREAD_MUTEX_RECURSIVE 1
#define PTHREAD_MUTEX_ERRORCHECK 2
#define PTHREAD_MUTEX_DEFAULT PTHREAD_MUTEX_NORMAL

#define PTHREAD_CANCELED ((void *)(intptr_t)-1)

int pthread_attr_init(pthread_attr_t *attribute);
int pthread_attr_destroy(pthread_attr_t *attribute);
int pthread_attr_setdetachstate(pthread_attr_t *attribute, int state);
int pthread_attr_getdetachstate(const pthread_attr_t *attribute, int *state);
int pthread_attr_setstacksize(pthread_attr_t *attribute, size_t size);
int pthread_attr_getstacksize(const pthread_attr_t *attribute, size_t *size);

int pthread_create(pthread_t *thread, const pthread_attr_t *attribute,
                   void *(*start)(void *), void *argument);
int pthread_join(pthread_t thread, void **result);
int pthread_detach(pthread_t thread);
#ifdef __cplusplus
[[noreturn]] void pthread_exit(void *result);
#else
_Noreturn void pthread_exit(void *result);
#endif
pthread_t pthread_self(void);
int pthread_equal(pthread_t left, pthread_t right);

int pthread_mutex_init(pthread_mutex_t *mutex, const pthread_mutexattr_t *attribute);
int pthread_mutex_destroy(pthread_mutex_t *mutex);
int pthread_mutex_lock(pthread_mutex_t *mutex);
int pthread_mutex_trylock(pthread_mutex_t *mutex);
int pthread_mutex_unlock(pthread_mutex_t *mutex);
int pthread_mutexattr_init(pthread_mutexattr_t *attribute);
int pthread_mutexattr_destroy(pthread_mutexattr_t *attribute);
int pthread_mutexattr_settype(pthread_mutexattr_t *attribute, int type);
int pthread_mutexattr_gettype(const pthread_mutexattr_t *attribute, int *type);

int pthread_cond_init(pthread_cond_t *condition, const pthread_condattr_t *attribute);
int pthread_cond_destroy(pthread_cond_t *condition);
int pthread_cond_wait(pthread_cond_t *condition, pthread_mutex_t *mutex);
int pthread_cond_timedwait(pthread_cond_t *condition, pthread_mutex_t *mutex,
                           const struct timespec *deadline);
int pthread_cond_signal(pthread_cond_t *condition);
int pthread_cond_broadcast(pthread_cond_t *condition);
int pthread_condattr_init(pthread_condattr_t *attribute);
int pthread_condattr_destroy(pthread_condattr_t *attribute);
int pthread_condattr_setclock(pthread_condattr_t *attribute, clockid_t clock);
int pthread_condattr_getclock(const pthread_condattr_t *attribute, clockid_t *clock);

/* Cancellation: deferred cancellation runs cleanup handlers and exits with
 * PTHREAD_CANCELED at the next cancellation point. Asynchronous type is
 * accepted but still checked only at cancellation points. Points: pthread_join,
 * pthread_cond_wait/timedwait and pthread_testcancel. */
int pthread_cancel(pthread_t thread);
int pthread_setcancelstate(int state, int *old_state);
int pthread_setcanceltype(int type, int *old_type);
void pthread_testcancel(void);

struct pthread_cleanup_frame {
    void (*routine)(void *);
    void *argument;
    struct pthread_cleanup_frame *previous;
};
void __pthread_cleanup_push(struct pthread_cleanup_frame *frame,
                            void (*routine)(void *), void *argument);
void __pthread_cleanup_pop(struct pthread_cleanup_frame *frame, int execute);

#define pthread_cleanup_push(routine, argument)                               \
    do {                                                                      \
        struct pthread_cleanup_frame __pthread_cleanup_frame = {0, 0, 0};     \
        __pthread_cleanup_push(&__pthread_cleanup_frame, (routine), (argument));

#define pthread_cleanup_pop(execute)                                          \
        __pthread_cleanup_pop(&__pthread_cleanup_frame, (execute));           \
    } while (0)

int pthread_once(pthread_once_t *once, void (*initializer)(void));

int pthread_key_create(pthread_key_t *key, void (*destructor)(void *));
int pthread_key_delete(pthread_key_t key);
int pthread_setspecific(pthread_key_t key, const void *value);
void *pthread_getspecific(pthread_key_t key);

#ifdef __cplusplus
}
#endif

#endif

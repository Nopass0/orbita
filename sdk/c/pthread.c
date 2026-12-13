/* POSIX threads over the C11 thread runtime.
 *
 * pthread_t is the C11 thread handle. A small registry keeps the void*
 * return value, because thrd_join only reports an int. Detached threads
 * leave their registry context allocated; the runtime frees stacks itself. */
#include <errno.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>

struct pthread_context {
    pthread_t thread;
    void *(*start)(void *);
    void *argument;
    void *result;
    int used;
    int detached;
};

#define PTHREAD_CONTEXTS 32
static struct pthread_context contexts[PTHREAD_CONTEXTS];
static mtx_t registry_lock;
static int registry_ready;

static void lock_registry(void) {
    if (!registry_ready) {
        mtx_init(&registry_lock, mtx_plain);
        registry_ready = 1;
    }
    mtx_lock(&registry_lock);
}

static struct pthread_context *find_context(pthread_t thread) {
    for (int i = 0; i < PTHREAD_CONTEXTS; ++i) {
        if (contexts[i].used && contexts[i].thread == thread) return &contexts[i];
    }
    return NULL;
}

static int trampoline(void *raw) {
    struct pthread_context *context = raw;
    context->result = context->start(context->argument);
    return 0;
}

int pthread_attr_init(pthread_attr_t *attribute) {
    if (attribute == NULL) return EINVAL;
    attribute->detachstate = PTHREAD_CREATE_JOINABLE;
    attribute->stacksize = 0;
    return 0;
}

int pthread_attr_destroy(pthread_attr_t *attribute) {
    (void)attribute;
    return 0;
}

int pthread_attr_setdetachstate(pthread_attr_t *attribute, int state) {
    if (attribute == NULL ||
        (state != PTHREAD_CREATE_JOINABLE && state != PTHREAD_CREATE_DETACHED))
        return EINVAL;
    attribute->detachstate = state;
    return 0;
}

int pthread_attr_getdetachstate(const pthread_attr_t *attribute, int *state) {
    if (attribute == NULL || state == NULL) return EINVAL;
    *state = attribute->detachstate;
    return 0;
}

int pthread_attr_setstacksize(pthread_attr_t *attribute, size_t size) {
    if (attribute == NULL || size < 32768) return EINVAL;
    attribute->stacksize = size;
    return 0;
}

int pthread_attr_getstacksize(const pthread_attr_t *attribute, size_t *size) {
    if (attribute == NULL || size == NULL) return EINVAL;
    *size = attribute->stacksize;
    return 0;
}

int pthread_create(pthread_t *thread, const pthread_attr_t *attribute,
                   void *(*start)(void *), void *argument) {
    if (thread == NULL || start == NULL) return EINVAL;
    lock_registry();
    int free_slot = -1;
    for (int i = 0; i < PTHREAD_CONTEXTS; ++i) {
        if (!contexts[i].used) {
            free_slot = i;
            break;
        }
    }
    if (free_slot < 0) {
        mtx_unlock(&registry_lock);
        return EAGAIN;
    }
    contexts[free_slot].start = start;
    contexts[free_slot].argument = argument;
    contexts[free_slot].result = NULL;
    contexts[free_slot].detached = 0;
    contexts[free_slot].used = 1;
    struct pthread_context *context = &contexts[free_slot];
    mtx_unlock(&registry_lock);

    thrd_t handle;
    const size_t stack = attribute != NULL ? attribute->stacksize : 0;
    const int created = stack != 0
                            ? orb_thrd_create_stack(&handle, trampoline, context, stack)
                            : thrd_create(&handle, trampoline, context);
    if (created != thrd_success) {
        lock_registry();
        context->used = 0;
        mtx_unlock(&registry_lock);
        return EAGAIN;
    }
    lock_registry();
    context->thread = (pthread_t)handle;
    mtx_unlock(&registry_lock);
    *thread = (pthread_t)handle;
    if (attribute != NULL && attribute->detachstate == PTHREAD_CREATE_DETACHED) {
        pthread_detach(*thread);
    }
    return 0;
}

int pthread_join(pthread_t thread, void **result) {
    lock_registry();
    struct pthread_context *context = find_context(thread);
    if (context == NULL || context->detached) {
        mtx_unlock(&registry_lock);
        return EINVAL;
    }
    mtx_unlock(&registry_lock);
    int code = 0;
    if (thrd_join((thrd_t)thread, &code) != thrd_success) return EINVAL;
    lock_registry();
    if (result != NULL) *result = context->result;
    context->used = 0;
    mtx_unlock(&registry_lock);
    return 0;
}

int pthread_detach(pthread_t thread) {
    lock_registry();
    struct pthread_context *context = find_context(thread);
    if (context == NULL) {
        mtx_unlock(&registry_lock);
        return EINVAL;
    }
    context->detached = 1;
    context->used = 0;
    mtx_unlock(&registry_lock);
    return thrd_detach((thrd_t)thread) == thrd_success ? 0 : EINVAL;
}

void pthread_exit(void *result) {
    lock_registry();
    struct pthread_context *context = find_context((pthread_t)thrd_current());
    if (context != NULL) context->result = result;
    mtx_unlock(&registry_lock);
    thrd_exit(0);
}

pthread_t pthread_self(void) {
    return (pthread_t)thrd_current();
}

int pthread_equal(pthread_t left, pthread_t right) {
    return left == right;
}

int pthread_mutex_init(pthread_mutex_t *mutex, const pthread_mutexattr_t *attribute) {
    if (mutex == NULL) return EINVAL;
    int type = mtx_plain;
    if (attribute != NULL && attribute->type == PTHREAD_MUTEX_RECURSIVE) type = mtx_recursive;
    return mtx_init(&mutex->mutex, type) == thrd_success ? 0 : EINVAL;
}

int pthread_mutex_destroy(pthread_mutex_t *mutex) {
    if (mutex == NULL) return EINVAL;
    mtx_destroy(&mutex->mutex);
    return 0;
}

int pthread_mutex_lock(pthread_mutex_t *mutex) {
    if (mutex == NULL) return EINVAL;
    return mtx_lock(&mutex->mutex) == thrd_success ? 0 : EINVAL;
}

int pthread_mutex_trylock(pthread_mutex_t *mutex) {
    if (mutex == NULL) return EINVAL;
    int status = mtx_trylock(&mutex->mutex);
    if (status == thrd_success) return 0;
    return status == thrd_busy ? EBUSY : EINVAL;
}

int pthread_mutex_unlock(pthread_mutex_t *mutex) {
    if (mutex == NULL) return EINVAL;
    return mtx_unlock(&mutex->mutex) == thrd_success ? 0 : EINVAL;
}

int pthread_mutexattr_init(pthread_mutexattr_t *attribute) {
    if (attribute == NULL) return EINVAL;
    attribute->type = PTHREAD_MUTEX_NORMAL;
    return 0;
}

int pthread_mutexattr_destroy(pthread_mutexattr_t *attribute) {
    (void)attribute;
    return 0;
}

int pthread_mutexattr_settype(pthread_mutexattr_t *attribute, int type) {
    if (attribute == NULL || (type != PTHREAD_MUTEX_NORMAL &&
                              type != PTHREAD_MUTEX_RECURSIVE &&
                              type != PTHREAD_MUTEX_ERRORCHECK))
        return EINVAL;
    attribute->type = type == PTHREAD_MUTEX_RECURSIVE ? PTHREAD_MUTEX_RECURSIVE
                                                      : PTHREAD_MUTEX_NORMAL;
    return 0;
}

int pthread_mutexattr_gettype(const pthread_mutexattr_t *attribute, int *type) {
    if (attribute == NULL || type == NULL) return EINVAL;
    *type = attribute->type;
    return 0;
}

int pthread_cond_init(pthread_cond_t *condition, const pthread_condattr_t *attribute) {
    (void)attribute;
    if (condition == NULL) return EINVAL;
    return cnd_init(&condition->condition) == thrd_success ? 0 : EINVAL;
}

int pthread_cond_destroy(pthread_cond_t *condition) {
    if (condition == NULL) return EINVAL;
    cnd_destroy(&condition->condition);
    return 0;
}

int pthread_cond_wait(pthread_cond_t *condition, pthread_mutex_t *mutex) {
    if (condition == NULL || mutex == NULL) return EINVAL;
    return cnd_wait(&condition->condition, &mutex->mutex) == thrd_success ? 0 : EINVAL;
}

int pthread_cond_signal(pthread_cond_t *condition) {
    if (condition == NULL) return EINVAL;
    return cnd_signal(&condition->condition) == thrd_success ? 0 : EINVAL;
}

int pthread_cond_broadcast(pthread_cond_t *condition) {
    if (condition == NULL) return EINVAL;
    return cnd_broadcast(&condition->condition) == thrd_success ? 0 : EINVAL;
}

int pthread_condattr_init(pthread_condattr_t *attribute) {
    if (attribute == NULL) return EINVAL;
    attribute->clock = CLOCK_REALTIME;
    return 0;
}

int pthread_condattr_destroy(pthread_condattr_t *attribute) {
    (void)attribute;
    return 0;
}

int pthread_condattr_setclock(pthread_condattr_t *attribute, clockid_t clock) {
    if (attribute == NULL) return EINVAL;
    if (clock != CLOCK_REALTIME && clock != CLOCK_MONOTONIC) return EINVAL;
    attribute->clock = clock;
    return 0;
}

int pthread_condattr_getclock(const pthread_condattr_t *attribute, clockid_t *clock) {
    if (attribute == NULL || clock == NULL) return EINVAL;
    *clock = attribute->clock;
    return 0;
}

int pthread_once(pthread_once_t *once, void (*initializer)(void)) {
    static mtx_t once_lock;
    static int lock_ready;
    if (once == NULL || initializer == NULL) return EINVAL;
    if (!lock_ready) {
        mtx_init(&once_lock, mtx_plain);
        lock_ready = 1;
    }
    mtx_lock(&once_lock);
    if (once->state == 0) {
        once->state = 1;
        mtx_unlock(&once_lock);
        initializer();
        mtx_lock(&once_lock);
        once->state = 2;
        mtx_unlock(&once_lock);
        return 0;
    }
    while (once->state == 1) {
        mtx_unlock(&once_lock);
        thrd_yield();
        mtx_lock(&once_lock);
    }
    mtx_unlock(&once_lock);
    return 0;
}

int pthread_key_create(pthread_key_t *key, void (*destructor)(void *)) {
    if (key == NULL) return EINVAL;
    tss_t created = 0;
    if (tss_create(&created, destructor) != thrd_success) return EAGAIN;
    *key = (pthread_key_t)created;
    return 0;
}

int pthread_key_delete(pthread_key_t key) {
    tss_delete((tss_t)key);
    return 0;
}

int pthread_setspecific(pthread_key_t key, const void *value) {
    return tss_set((tss_t)key, (void *)value) == thrd_success ? 0 : EINVAL;
}

void *pthread_getspecific(pthread_key_t key) {
    return tss_get((tss_t)key);
}

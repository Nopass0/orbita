#ifndef ORBITA_THREADS_PROBE_H
#define ORBITA_THREADS_PROBE_H
#include <stdint.h>
#include <threads.h>
#include <time.h>

static int thread_result;
static mtx_t thread_mutex;
static cnd_t thread_condition;
static int producer_done;
static int consumer_value;
static int once_hits;

static int thread_body(void *argument) {
    int *counter = argument;
    for (int i = 0; i < 3; ++i) {
        *counter += 1;
        thrd_yield();
    }
    return *counter;
}

static int consumer_body(void *unused) {
    (void)unused;
    mtx_lock(&thread_mutex);
    while (!producer_done) cnd_wait(&thread_condition, &thread_mutex);
    consumer_value = 99;
    mtx_unlock(&thread_mutex);
    return 0;
}

static int producer_body(void *unused) {
    (void)unused;
    mtx_lock(&thread_mutex);
    producer_done = 1;
    cnd_broadcast(&thread_condition);
    mtx_unlock(&thread_mutex);
    return 0;
}

static void once_body(void) {
    ++once_hits;
}

/* Exercise cooperative create/join, mutex, condvar, once and sleep. */
static int threads_probe(void) {
    thrd_t thread;
    int counter = 0;
    if (thrd_create(&thread, thread_body, &counter) != thrd_success) return 0;
    if (thrd_join(thread, &thread_result) != thrd_success) return 0;
    if (thread_result != 3 || counter != 3) return 0;
    if (thrd_equal(thrd_current(), thrd_current()) == 0) return 0;

    if (mtx_init(&thread_mutex, mtx_plain) != thrd_success
        || cnd_init(&thread_condition) != thrd_success) return 0;
    thrd_t consumer, producer;
    if (thrd_create(&consumer, consumer_body, 0) != thrd_success) return 0;
    if (thrd_create(&producer, producer_body, 0) != thrd_success) return 0;
    if (thrd_join(producer, 0) != thrd_success) return 0;
    if (thrd_join(consumer, 0) != thrd_success) return 0;
    if (consumer_value != 99) return 0;

    once_flag once = ONCE_FLAG_INIT;
    call_once(&once, once_body);
    call_once(&once, once_body);
    if (once_hits != 1) return 0;

    const struct timespec delay = {0, 1000000};
    if (thrd_sleep(&delay, 0) != 0) return 0;
    return 1;
}
#endif

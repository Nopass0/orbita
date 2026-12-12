#ifndef ORBITA_THREADS_PROBE_H
#define ORBITA_THREADS_PROBE_H
#include <stdint.h>
#include <errno.h>
#include <fenv.h>
#include <threads.h>
#include <time.h>

static int thread_result;
static mtx_t thread_mutex;
static cnd_t thread_condition;
static int producer_done;
static int consumer_value;
static int once_hits;
static int thread_sleep_result;

extern uint64_t orb_std_millis(void);

static int thread_body(void *argument) {
    int *counter = argument;
    if (errno || fegetround() != FE_DOWNWARD || !fetestexcept(FE_INEXACT)) return -1;
    errno = ERANGE;
    if (fesetround(FE_UPWARD) || feclearexcept(FE_ALL_EXCEPT)) return -1;
    for (int i = 0; i < 3; ++i) {
        *counter += 1;
        thrd_yield();
        if (errno != ERANGE || fegetround() != FE_UPWARD || fetestexcept(FE_ALL_EXCEPT)) return -1;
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
    fenv_t original;
    fegetenv(&original);
    fesetround(FE_DOWNWARD);
    feraiseexcept(FE_INEXACT);
    errno = EDOM;
    if (thrd_create(&thread, thread_body, &counter) != thrd_success) return 0;
    if (thrd_join(thread, &thread_result) != thrd_success) return 0;
    if (errno != EDOM || fegetround() != FE_DOWNWARD || !fetestexcept(FE_INEXACT)) return 0;
    fesetenv(&original);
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

    const struct timespec zero = {0, 0};
    struct timespec remaining = {7, 9};
    if (thrd_sleep(&zero, &remaining) != 0 || remaining.tv_sec != 0
        || remaining.tv_nsec != 0) return 0;

    const struct timespec delay = {0, 1000000};
    remaining = (struct timespec){7, 9};
    const uint64_t before = orb_std_millis();
    thread_sleep_result = thrd_sleep(&delay, &remaining);
    const uint64_t after = orb_std_millis();
    if (thread_sleep_result == 0) {
        /* Two observed ticks prove at least one elapsed whole millisecond. */
        return after >= before && after - before >= 2
            && remaining.tv_sec == 0 && remaining.tv_nsec == 0;
    }
    return thread_sleep_result == -2 && remaining.tv_sec == 7
        && remaining.tv_nsec == 9;
}
#endif

/* Host check of pthread cancellation and timed condition waits. */
#include <assert.h>
#include <errno.h>
#include <pthread.h>
#include <stdint.h>
#include <time.h>

static uint64_t fake_ns = 1000000000ULL;
static uint64_t fake_ms = 1000;

uint64_t orb_std_millis(void) { return fake_ms++; }

int64_t orb_net_sleep(uint64_t deadline, int check_only) {
    (void)deadline;
    (void)check_only;
    return 1;
}

int orb_test_clock_gettime(clockid_t clock, struct timespec *out) {
    (void)clock;
    fake_ns += 1000000ULL;
    out->tv_sec = (time_t)(fake_ns / 1000000000ULL);
    out->tv_nsec = (long)(fake_ns % 1000000000ULL);
    return 0;
}

static int cleanup_count;
static int cancel_started;
static int disabled_ready;
static int release_disabled;
static pthread_mutex_t cond_mutex = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t cond = PTHREAD_COND_INITIALIZER;
static int cond_waiting;
static int cond_result = -1;

static void count_cleanup(void *argument) {
    ++*(int *)argument;
}

static void *cancel_worker(void *argument) {
    pthread_cleanup_push(count_cleanup, argument);
    ++cancel_started;
    for (;;) {
        pthread_testcancel();
        orb_test_thrd_yield();
    }
    pthread_cleanup_pop(0);
    return NULL;
}

static void *disabled_worker(void *argument) {
    pthread_cleanup_push(count_cleanup, argument);
    int old_state = -1;
    assert(pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, &old_state) == 0);
    assert(old_state == PTHREAD_CANCEL_ENABLE);
    ++disabled_ready;
    while (!release_disabled) orb_test_thrd_yield();
    assert(pthread_setcancelstate(PTHREAD_CANCEL_ENABLE, NULL) == 0);
    pthread_testcancel();
    pthread_cleanup_pop(0);
    return NULL;
}

static void *cond_worker(void *argument) {
    (void)argument;
    pthread_mutex_lock(&cond_mutex);
    cond_waiting = 1;
    struct timespec deadline;
    orb_test_clock_gettime(CLOCK_REALTIME, &deadline);
    deadline.tv_sec += 10;
    const int result = pthread_cond_timedwait(&cond, &cond_mutex, &deadline);
    pthread_mutex_unlock(&cond_mutex);
    cond_result = result;
    return NULL;
}

int main(void) {
    pthread_t worker;
    void *result = NULL;
    cancel_started = 0;
    cleanup_count = 0;
    assert(pthread_create(&worker, NULL, cancel_worker, &cleanup_count) == 0);
    while (!cancel_started) orb_test_thrd_yield();
    assert(pthread_cancel(worker) == 0);
    assert(pthread_join(worker, &result) == 0);
    assert(result == PTHREAD_CANCELED && cleanup_count == 1);

    int old_type = -1;
    assert(pthread_setcanceltype(PTHREAD_CANCEL_ASYNCHRONOUS, &old_type) == 0);
    assert(old_type == PTHREAD_CANCEL_DEFERRED);
    assert(pthread_setcanceltype(PTHREAD_CANCEL_DEFERRED, NULL) == 0);

    disabled_ready = 0;
    release_disabled = 0;
    cleanup_count = 0;
    assert(pthread_create(&worker, NULL, disabled_worker, &cleanup_count) == 0);
    while (!disabled_ready) orb_test_thrd_yield();
    assert(pthread_cancel(worker) == 0);
    release_disabled = 1;
    result = NULL;
    assert(pthread_join(worker, &result) == 0);
    assert(result == PTHREAD_CANCELED && cleanup_count == 1);

    int manual = 0;
    pthread_cleanup_push(count_cleanup, &manual);
    pthread_cleanup_pop(1);
    assert(manual == 1);
    pthread_cleanup_push(count_cleanup, &manual);
    pthread_cleanup_pop(0);
    assert(manual == 1);

    cond_waiting = 0;
    cond_result = -1;
    assert(pthread_create(&worker, NULL, cond_worker, NULL) == 0);
    while (!cond_waiting) orb_test_thrd_yield();
    struct timespec pause = {0, 2000000};
    orb_test_thrd_sleep(&pause, NULL);
    assert(pthread_cond_signal(&cond) == 0);
    assert(pthread_join(worker, &result) == 0);
    assert(cond_result == 0);

    pthread_mutex_lock(&cond_mutex);
    struct timespec deadline;
    orb_test_clock_gettime(CLOCK_MONOTONIC, &deadline);
    deadline.tv_nsec += 5000000L;
    if (deadline.tv_nsec >= 1000000000L) {
        deadline.tv_nsec -= 1000000000L;
        ++deadline.tv_sec;
    }
    assert(pthread_cond_timedwait(&cond, &cond_mutex, &deadline) == ETIMEDOUT);
    pthread_mutex_unlock(&cond_mutex);

    pthread_condattr_t attribute;
    clockid_t clock = CLOCK_REALTIME;
    assert(pthread_condattr_init(&attribute) == 0);
    assert(pthread_condattr_setclock(&attribute, CLOCK_MONOTONIC) == 0);
    assert(pthread_condattr_getclock(&attribute, &clock) == 0);
    assert(clock == CLOCK_MONOTONIC);
    assert(pthread_condattr_destroy(&attribute) == 0);
    return 0;
}

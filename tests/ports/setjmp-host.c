#include <assert.h>
#include <stdint.h>
#include <stdlib.h>

#include "setjmp.h"
#include "signal.h"
#include <sys/types.h>

/* The SDK targets x86-64 SysV. A Windows/MSVC host uses another ABI for
 * ordinary C, so the hand-written asm entry points are declared SysV here.
 * signal/raise are compiled from C and keep the host ABI. */
#if defined(_WIN32)
#define ORB_HOST_SYSV __attribute__((sysv_abi))
#else
#define ORB_HOST_SYSV
#endif

ORB_HOST_SYSV int orb_test_setjmp(jmp_buf env) __attribute__((returns_twice));
ORB_HOST_SYSV _Noreturn void orb_test_longjmp(jmp_buf env, int value);
void (*orb_test_signal(int signo, void (*handler)(int)))(int);
int orb_test_raise(int signo);

pid_t orb_test_getpid(void) { return 2718; }

_Noreturn void orb_test_abort(void) { _Exit(134); }

uint64_t orb_std_millis(void) {
    static uint64_t millis = 1000;
    return millis++;
}

int orb_test_thrd_sleep(const struct timespec *duration,
                        struct timespec *remaining) {
    (void)duration;
    (void)remaining;
    return 0;
}

static jmp_buf outer_env;
static jmp_buf inner_env;
static int trace[8];
static int trace_used;
static int jump_result;

static void record(int value) {
    assert(trace_used < (int)(sizeof trace / sizeof trace[0]));
    trace[trace_used++] = value;
}

/* A longjmp returns from the setjmp call, with the requested value. */
static void round_trip(int value) {
    jump_result = orb_test_setjmp(outer_env);
    if (jump_result == 0) orb_test_longjmp(outer_env, value);
}

/* Jump to the inner context first, then escape to the outer one. */
static void nested_jumps(void) {
    if (orb_test_setjmp(outer_env) == 0) {
        if (orb_test_setjmp(inner_env) == 0) {
            record(1);
            orb_test_longjmp(inner_env, 2);
        }
        record(2);
        orb_test_longjmp(outer_env, 3);
    }
    record(3);
}

/* Only volatile locals are guaranteed to hold their post-setjmp value. */
static void volatile_locals(void) {
    volatile int kept = 1;
    int scratch = 2;
    if (orb_test_setjmp(outer_env) == 0) {
        kept = 3;
        scratch = 4;
        assert(scratch == 4);
        orb_test_longjmp(outer_env, 1);
    }
    assert(kept == 3);
}

/* Keep two real frames between the setjmp and longjmp without relying on
 * recursion or a tail call. Each helper also has a normal return path. */
static __attribute__((noinline)) int inner_frame(int should_jump) {
    if (should_jump) orb_test_longjmp(outer_env, 7);
    return 3;
}

static __attribute__((noinline)) int outer_frame(int should_jump) {
    volatile int adjustment = 2;
    return inner_frame(should_jump) + adjustment;
}

static void deep_round_trip(void) {
    assert(outer_frame(0) == 5);
    jump_result = orb_test_setjmp(outer_env);
    if (jump_result == 0) {
        (void)outer_frame(1);
        assert(!"deep longjmp returned normally");
    }
}

static sig_atomic_t handler_calls;
static int handler_signo;

static void counting_handler(int signo) {
    handler_signo = signo;
    handler_calls += 1;
}

static void escaping_handler(int signo) {
    handler_signo = signo;
    orb_test_longjmp(outer_env, 99);
}

static void signal_tests(void) {
    assert(orb_test_signal(SIGINT, counting_handler) == SIG_DFL);
    assert(orb_test_signal(SIGINT, counting_handler) == counting_handler);
    assert(orb_test_raise(SIGINT) == 0);
    assert(handler_calls == 1 && handler_signo == SIGINT);

    /* An ignored signal is not delivered. */
    assert(orb_test_signal(SIGINT, SIG_IGN) == counting_handler);
    assert(orb_test_raise(SIGINT) == 0);
    assert(handler_calls == 1);

    /* A handler overrides a normally terminating default action. */
    assert(orb_test_signal(SIGABRT, counting_handler) == SIG_DFL);
    assert(orb_test_raise(SIGABRT) == 0);
    assert(handler_calls == 2 && handler_signo == SIGABRT);
    assert(orb_test_signal(SIGABRT, SIG_DFL) == counting_handler);

    /* SIG_DFL is retrieved and installed, but never raised: its default
     * action terminates the test process. */
    assert(orb_test_signal(SIGSEGV, SIG_DFL) == SIG_DFL);
    assert(orb_test_signal(SIGTERM, SIG_IGN) == SIG_DFL);
    assert(orb_test_signal(SIGTERM, SIG_IGN) == SIG_IGN);
    assert(orb_test_raise(SIGTERM) == 0);
    assert(handler_calls == 2);

    assert(orb_test_signal(0, counting_handler) == SIG_ERR);
    assert(orb_test_signal(-1, counting_handler) == SIG_ERR);
    assert(orb_test_signal(12345, counting_handler) == SIG_ERR);
    assert(orb_test_signal(SIGINT, SIG_ERR) == SIG_ERR);
    assert(orb_test_raise(0) != 0);
    assert(orb_test_raise(12345) != 0);

    /* Rejected calls did not disturb the installed SIGINT ignore action. */
    assert(orb_test_signal(SIGINT, SIG_DFL) == SIG_IGN);
}

/* A synchronous raise can be escaped with longjmp from its handler. */
static void handler_jump(void) {
    assert(orb_test_signal(SIGFPE, escaping_handler) == SIG_DFL);
    if (orb_test_setjmp(outer_env) == 0) orb_test_raise(SIGFPE);
    assert(handler_signo == SIGFPE);
    assert(orb_test_signal(SIGFPE, SIG_DFL) == escaping_handler);
}

int main(void) {
    round_trip(42);
    assert(jump_result == 42);
    round_trip(-7);
    assert(jump_result == -7);
    /* longjmp(env, 0) must make setjmp return 1. */
    round_trip(0);
    assert(jump_result == 1);

    nested_jumps();
    assert(trace_used == 3 && trace[0] == 1 && trace[1] == 2 && trace[2] == 3);

    volatile_locals();
    deep_round_trip();
    assert(jump_result == 7);

    signal_tests();
    handler_jump();
    return 0;
}

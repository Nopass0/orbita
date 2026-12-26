#include <stdlib.h>

/* One bounded LIFO stack per freestanding process: initialized with ELF BSS. */
enum { ORB_EXIT_HANDLER_LIMIT = 32 };
static void (*handlers[ORB_EXIT_HANDLER_LIMIT])(void);
static size_t used;
static void (*quick_handlers[ORB_EXIT_HANDLER_LIMIT])(void);
static size_t quick_used;

/* Internal runtime adapter. It performs the exit syscall without C callbacks.
 * Keeping this unchanged also preserves the Rust standard library exit path. */
extern _Noreturn void orb_std_exit(int code);

/* Internal C entry-point hook; not a link contract for applications. */
void orb_c_drain_exit_handlers(void) {
    while (used != 0) {
        void (*next)(void) = handlers[--used];
        handlers[used] = NULL;
        next();
    }
}

int atexit(void (*callback)(void)) {
    if (callback == NULL || used == ORB_EXIT_HANDLER_LIMIT) {
        return -1;
    }
    handlers[used++] = callback;
    return 0;
}

int at_quick_exit(void (*callback)(void)) {
    if (callback == NULL || quick_used == ORB_EXIT_HANDLER_LIMIT) {
        return -1;
    }
    quick_handlers[quick_used++] = callback;
    return 0;
}

_Noreturn void _Exit(int code) {
    orb_std_exit(code);
}

_Noreturn void exit(int code) {
    orb_c_drain_exit_handlers();
    _Exit(code);
}

_Noreturn void quick_exit(int code) {
    while (quick_used != 0) {
        void (*next)(void) = quick_handlers[--quick_used];
        quick_handlers[quick_used] = NULL;
        next();
    }
    _Exit(code);
}

/* No signal delivery exists in the application ABI. Report the conventional
 * 128 + SIGABRT shell status without running atexit or quick-exit handlers. */
_Noreturn void abort(void) {
    _Exit(134);
}

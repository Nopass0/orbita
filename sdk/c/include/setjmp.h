#ifndef ORBITA_FREESTANDING_SETJMP_H
#define ORBITA_FREESTANDING_SETJMP_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* x86-64 SysV non-local jump context: the callee-saved registers plus the
 * caller's stack pointer and resume address. uintptr_t is one machine word
 * on both LP64 Orbita and LLP64 hosts, so the layout is ABI-independent. */
typedef struct orb_jmp_frame {
    uintptr_t rbx;
    uintptr_t rbp;
    uintptr_t r12;
    uintptr_t r13;
    uintptr_t r14;
    uintptr_t r15;
    uintptr_t rsp;
    uintptr_t rip;
} jmp_buf[1];

/* Save the calling function's context and return zero. A later longjmp to
 * this buffer returns from this same call with its value (or 1 for zero).
 * The buffer is single-shot per saved context: longjmp may only target a
 * setjmp whose function invocation is still active, and each saved context
 * is consumed once. This is synchronous C only: longjmp does not run C++
 * destructors, atexit/at_quick_exit callbacks, or any other cleanup. */
#if defined(__GNUC__) || defined(__clang__)
int setjmp(jmp_buf env) __attribute__((returns_twice));
#else
int setjmp(jmp_buf env);
#endif

#ifdef __cplusplus
[[noreturn]] void longjmp(jmp_buf env, int value);
#else
_Noreturn void longjmp(jmp_buf env, int value);
#endif

#ifdef __cplusplus
}
#endif

#endif

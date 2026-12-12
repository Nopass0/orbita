#include <fenv.h>

/* FNSTENV in the native 32-bit operand size writes seven 32-bit words.
 * Preserve TOP, tags and instruction pointers belonging to the current stack. */
struct x87_env { unsigned short control, r0, status, r1; unsigned tail[5]; };
_Static_assert(sizeof(struct x87_env) == 28, "x87 environment layout");

int fegetenv(fenv_t *env) {
    __asm__ volatile("fnstcw %0" : "=m"(env->control));
    __asm__ volatile("fnstsw %0" : "=m"(env->status));
    __asm__ volatile("stmxcsr %0" : "=m"(env->mxcsr));
    return 0;
}

int fesetenv(const fenv_t *env) {
    const fenv_t initial = {0x037f, 0, 0x1f80};
    if (env == FE_DFL_ENV) env = &initial;
    struct x87_env x;
    __asm__ volatile("fnstenv %0" : "=m"(x));
    x.control = env->control;
    x.status = (x.status & ~0xffu) | (env->status & 0x3f);
    __asm__ volatile("fldenv %0" : : "m"(x));
    __asm__ volatile("ldmxcsr %0" : : "m"(env->mxcsr));
    return 0;
}

int fetestexcept(int exceptions) {
    fenv_t env;
    fegetenv(&env);
    return (env.status | env.mxcsr) & exceptions & FE_ALL_EXCEPT;
}

int fegetexceptflag(fexcept_t *flag, int exceptions) {
    *flag = (fexcept_t)fetestexcept(exceptions);
    return 0;
}

int fesetexceptflag(const fexcept_t *flag, int exceptions) {
    unsigned mask = (unsigned)exceptions & FE_ALL_EXCEPT;
    fenv_t env;
    fegetenv(&env);
    env.status = (env.status & ~mask) | (*flag & mask);
    env.mxcsr = (env.mxcsr & ~mask) | (*flag & mask);
    return fesetenv(&env);
}

int feclearexcept(int exceptions) {
    const fexcept_t clear = 0;
    return fesetexceptflag(&clear, exceptions);
}

int feraiseexcept(int exceptions) {
    const fexcept_t flags = (fexcept_t)exceptions;
    fesetexceptflag(&flags, exceptions);
    __asm__ volatile("fwait");
    return 0;
}

int fegetround(void) {
    fenv_t env;
    fegetenv(&env);
    int mode = env.control & 0xc00;
    return mode == (int)((env.mxcsr >> 3) & 0xc00) ? mode : -1;
}

int fesetround(int mode) {
    if ((mode & ~0xc00) != 0) return -1;
    fenv_t env;
    fegetenv(&env);
    env.control = (env.control & ~0xc00) | mode;
    env.mxcsr = (env.mxcsr & ~0x6000u) | (unsigned)mode << 3;
    return fesetenv(&env);
}

int feholdexcept(fenv_t *env) {
    fegetenv(env);
    fenv_t held = *env;
    held.control |= 0x3f;
    held.status &= ~0x3f;
    held.mxcsr = (held.mxcsr & ~0x3fu) | 0x1f80;
    return fesetenv(&held);
}

int feupdateenv(const fenv_t *env) {
    int raised = fetestexcept(FE_ALL_EXCEPT);
    fesetenv(env);
    return feraiseexcept(raised);
}

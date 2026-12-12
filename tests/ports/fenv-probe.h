#ifndef ORBITA_FENV_PROBE_H
#define ORBITA_FENV_PROBE_H
#include <fenv.h>

/* Exercise real x87/SSE rounding and masked exception state. */
static int fenv_probe(void) {
    fenv_t saved, held;
    fexcept_t flags;
    int ok = 0;
    if (fegetenv(&saved) || fesetenv(FE_DFL_ENV)) return 0;
    if (fegetround() != FE_TONEAREST || fetestexcept(FE_ALL_EXCEPT)) goto done;
    if (fesetround(FE_UPWARD) || !fesetround(7) || fegetround() != FE_UPWARD) goto done;
    {
        const double value = 1.25;
        int sse, x87;
        __asm__ volatile("cvtsd2si %1,%0" : "=r"(sse) : "x"(value));
        __asm__ volatile("fldl %1; fistpl %0" : "=m"(x87) : "m"(value) : "st");
        if (sse != 2 || x87 != 2 || !fetestexcept(FE_INEXACT)) goto done;
    }
    if (feholdexcept(&held) || fetestexcept(FE_ALL_EXCEPT)) goto done;
    if (feraiseexcept(FE_INVALID) || fegetexceptflag(&flags, FE_INVALID)) goto done;
    if (feclearexcept(FE_ALL_EXCEPT) || fetestexcept(FE_ALL_EXCEPT)) goto done;
    if (fesetexceptflag(&flags, FE_INVALID) || feupdateenv(&held)) goto done;
    ok = fetestexcept(FE_ALL_EXCEPT) == (FE_INEXACT | FE_INVALID);
done:
    fesetenv(&saved);
    return ok;
}
#endif

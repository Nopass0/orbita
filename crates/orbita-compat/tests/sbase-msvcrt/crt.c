/* Small C startup for a freestanding program linked to MSVCRT.
   No constructors, inherited environment handling or wildcard expansion. */
#include <stdio.h>
#include <stdlib.h>

__declspec(dllimport) int __cdecl __getmainargs(int *, char ***, char ***, int, int *);
extern int main(int, char **);

/* C-only application. Clang's GNU target calls this constructor hook. */
void __main(void) {}

/* MinGW-w64 headers name the stream-index adapter used by both CRTs. */
static FILE *stream(unsigned index) {
    return &__iob_func()[index];
}
FILE *(*__imp___acrt_iob_func)(unsigned) = stream;

void mainCRTStartup(void) {
    int count, mode = 0;
    char **args, **env;
    if (__getmainargs(&count, &args, &env, 0, &mode) != 0)
        exit(1);
    exit(main(count, args));
}
